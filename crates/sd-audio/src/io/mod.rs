//! IO/decode thread pool (§8.4 "IO/Decode pool", RT-03): opens files, decodes and resamples
//! into per-voice ring buffers, builds preload heads.

mod feeder;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::thread::JoinHandle;
use std::time::Duration;

use crossbeam_channel::{Receiver, RecvTimeoutError, Sender, TryRecvError};
use rtrb::Producer;
use sd_core::engines::VoiceId;
use sd_model::TimeUs;

pub use feeder::{Feeder, Fill, OpenRequest};

use crate::error::AudioError;
use crate::rt::{SourceShared, VoiceShared};

/// Identifies a preload: same file + same trim start.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct PreloadKey {
    pub path: PathBuf,
    pub start: TimeUs,
}

#[derive(Debug)]
pub struct PreloadData {
    pub head: Arc<[f32]>,
    /// Decoder positioned right after the head (continuity for the first voice).
    pub feeder: Box<Feeder>,
    pub duration: Option<TimeUs>,
}

#[derive(Debug)]
pub enum IoCmd {
    Attach {
        id: VoiceId,
        feeder: Box<Feeder>,
    },
    Open {
        id: VoiceId,
        req: OpenRequest,
        producer: Producer<f32>,
        shared: Arc<SourceShared>,
        voice: Arc<VoiceShared>,
    },
    Remove(VoiceId),
    Preload {
        key: PreloadKey,
        req: OpenRequest,
        frames: u64,
    },
    Shutdown,
}

#[derive(Debug)]
pub enum IoReply {
    Failed {
        id: VoiceId,
        error: AudioError,
    },
    Preloaded {
        key: PreloadKey,
        result: Result<PreloadData, AudioError>,
    },
}

/// Frames pushed per feeder per turn, so that many voices share a thread fairly.
const FILL_BUDGET: usize = 8192;
const IDLE_WAIT: Duration = Duration::from_millis(3);

struct Worker {
    rx: Receiver<IoCmd>,
    reply: Sender<IoReply>,
    rate: u32,
    prime: u64,
    feeders: HashMap<VoiceId, Box<Feeder>>,
}

impl Worker {
    /// Returns false on shutdown.
    fn handle(&mut self, cmd: IoCmd) -> bool {
        match cmd {
            IoCmd::Attach { id, feeder } => {
                self.feeders.insert(id, feeder);
            }
            IoCmd::Open {
                id,
                req,
                producer,
                shared,
                voice,
            } => match Feeder::open(&req, self.rate, self.prime) {
                Ok(mut f) => {
                    if let Some(d) = f.duration() {
                        voice.duration_us.store(d.as_micros(), Ordering::Relaxed);
                    }
                    f.attach(producer, shared, req.origin);
                    self.feeders.insert(id, Box::new(f));
                }
                Err(error) => {
                    shared.fail();
                    let _ = self.reply.send(IoReply::Failed { id, error });
                }
            },
            IoCmd::Remove(id) => {
                self.feeders.remove(&id);
            }
            IoCmd::Preload { key, req, frames } => {
                let result = preload(&req, self.rate, self.prime, frames);
                let _ = self.reply.send(IoReply::Preloaded { key, result });
            }
            IoCmd::Shutdown => return false,
        }
        true
    }

    fn fill_all(&mut self) -> bool {
        let mut progressed = false;
        let mut failed = Vec::new();
        for (id, f) in &mut self.feeders {
            match f.fill(FILL_BUDGET) {
                Ok(Fill::Progress) => progressed = true,
                Ok(_) => {}
                Err(error) => {
                    f.fail();
                    failed.push(*id);
                    let _ = self.reply.send(IoReply::Failed { id: *id, error });
                }
            }
        }
        for id in failed {
            self.feeders.remove(&id);
        }
        progressed
    }

    fn run(mut self) {
        loop {
            loop {
                match self.rx.try_recv() {
                    Ok(cmd) => {
                        if !self.handle(cmd) {
                            return;
                        }
                    }
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => return,
                }
            }
            if !self.fill_all() {
                match self.rx.recv_timeout(IDLE_WAIT) {
                    Ok(cmd) => {
                        if !self.handle(cmd) {
                            return;
                        }
                    }
                    Err(RecvTimeoutError::Timeout) => {}
                    Err(RecvTimeoutError::Disconnected) => return,
                }
            }
        }
    }
}

fn preload(
    req: &OpenRequest,
    rate: u32,
    prime: u64,
    frames: u64,
) -> Result<PreloadData, AudioError> {
    let mut feeder = Feeder::open(req, rate, prime)?;
    let mut head = Vec::with_capacity((frames as usize).saturating_mul(2).min(1 << 26));
    feeder.take_frames(frames, &mut head)?;
    Ok(PreloadData {
        head: Arc::from(head),
        duration: feeder.duration(),
        feeder: Box::new(feeder),
    })
}

#[derive(Debug)]
pub struct IoPool {
    txs: Vec<Sender<IoCmd>>,
    handles: Vec<JoinHandle<()>>,
    replies: Receiver<IoReply>,
    rr: usize,
}

impl IoPool {
    pub fn new(threads: usize, rate: u32, prime_frames: u64) -> Result<Self, AudioError> {
        let (reply_tx, replies) = crossbeam_channel::unbounded();
        let mut txs = Vec::new();
        let mut handles = Vec::new();
        for i in 0..threads.max(1) {
            let (tx, rx) = crossbeam_channel::unbounded();
            let w = Worker {
                rx,
                reply: reply_tx.clone(),
                rate,
                prime: prime_frames,
                feeders: HashMap::new(),
            };
            let h = std::thread::Builder::new()
                .name(format!("sd-audio-io-{i}"))
                .spawn(move || w.run())
                .map_err(|e| AudioError::Config(format!("cannot spawn IO thread: {e}")))?;
            txs.push(tx);
            handles.push(h);
        }
        Ok(Self {
            txs,
            handles,
            replies,
            rr: 0,
        })
    }

    fn worker_for(&self, id: VoiceId) -> usize {
        (id.0 % self.txs.len() as u64) as usize
    }

    /// Commands about a voice always go to the same worker (ordering per voice).
    pub fn send_voice(&self, id: VoiceId, cmd: IoCmd) {
        let _ = self.txs[self.worker_for(id)].send(cmd);
    }

    pub fn send_any(&mut self, cmd: IoCmd) {
        self.rr = (self.rr + 1) % self.txs.len();
        let _ = self.txs[self.rr].send(cmd);
    }

    pub fn try_reply(&self) -> Option<IoReply> {
        self.replies.try_recv().ok()
    }
}

impl Drop for IoPool {
    fn drop(&mut self) {
        for tx in &self.txs {
            let _ = tx.send(IoCmd::Shutdown);
        }
        for h in self.handles.drain(..) {
            let _ = h.join();
        }
    }
}
