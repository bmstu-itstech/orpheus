//! IO/decode thread pool (§8.4 "IO/Decode pool", RT-03): opens files, decodes and resamples
//! into per-voice ring buffers, builds preload heads.

mod feeder;
pub(crate) mod priority;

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
    Prepared {
        id: VoiceId,
        feeder: Box<Feeder>,
        source: Arc<SourceShared>,
        voice: Arc<VoiceShared>,
    },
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
            } => {
                if shared.superseded.load(Ordering::Acquire) {
                    return true;
                }
                match Feeder::open(&req, self.rate, self.prime) {
                    Ok(mut f) => {
                        if let Some(d) = f.duration() {
                            voice.duration_us.store(d.as_micros(), Ordering::Relaxed);
                        }
                        f.attach(producer, shared, req.origin);
                        self.feeders.insert(id, Box::new(f));
                    }
                    Err(error) => {
                        if shared.superseded.load(Ordering::Acquire) {
                            return true;
                        }
                        shared.fail();
                        let _ = self.reply.send(IoReply::Failed { id, error });
                    }
                }
            }
            IoCmd::Remove(id) => {
                self.feeders.remove(&id);
            }
            IoCmd::Prepared {
                id,
                feeder,
                source,
                voice,
            } => {
                if !source.superseded.load(Ordering::Acquire)
                    && !voice.finished.load(Ordering::Acquire)
                {
                    if let Some(duration) = feeder.duration() {
                        voice
                            .duration_us
                            .store(duration.as_micros(), Ordering::Relaxed);
                    }
                    self.feeders.insert(id, feeder);
                }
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
    preload_tx: Sender<IoCmd>,
    seek_tx: Sender<IoCmd>,
    start_tx: Sender<IoCmd>,
    movie_tx: Sender<IoCmd>,
}

impl IoPool {
    pub fn new(threads: usize, rate: u32, prime_frames: u64) -> Result<Self, AudioError> {
        let (reply_tx, replies) = crossbeam_channel::unbounded();
        let mut txs = Vec::new();
        let mut handles = Vec::new();
        // The last refill worker serves video sound exclusively. Reading the next
        // MP4 packet must not drain a music ring, even after both files are primed.
        for i in 0..=threads.max(1) {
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
        // A slow seek must never occupy the worker streaming the audible source.
        let (seek_tx, seek_rx) = crossbeam_channel::unbounded();
        let (start_tx, start_rx) = crossbeam_channel::unbounded();
        let (movie_tx, movie_rx) = crossbeam_channel::unbounded();
        for (name, rx) in [
            ("sd-audio-seek", seek_rx),
            ("sd-audio-start", start_rx),
            ("sd-audio-movie", movie_rx),
        ] {
            let workers = if name == "sd-audio-movie" {
                txs[txs.len() - 1..].to_vec()
            } else {
                txs[..txs.len() - 1].to_vec()
            };
            let errors = reply_tx.clone();
            handles.push(
                std::thread::Builder::new()
                    .name(name.into())
                    .spawn(move || {
                        if name == "sd-audio-seek" {
                            sd_core::scheduling::set_worker_class(
                                sd_core::scheduling::WorkClass::Transport,
                            );
                        }
                        while let Ok(IoCmd::Open {
                            id,
                            req,
                            producer,
                            shared,
                            voice,
                        }) = rx.recv()
                        {
                            if shared.superseded.load(Ordering::Acquire)
                                || voice.finished.load(Ordering::Acquire)
                            {
                                continue;
                            }
                            let _seek_work =
                                (name == "sd-audio-seek").then(priority::SeekWork::begin);
                            let result = crate::decode::preparing_seek(
                                shared.clone(),
                                voice.clone(),
                                || {
                                    Feeder::open(&req, rate, prime_frames).and_then(|mut feeder| {
                                        feeder.attach(producer, shared.clone(), req.origin);
                                        feeder.fill(prime_frames.max(1) as usize)?;
                                        Ok(feeder)
                                    })
                                },
                            );
                            match result {
                                Ok(f) => {
                                    let _ = workers[id.0 as usize % workers.len()].send(
                                        IoCmd::Prepared {
                                            id,
                                            feeder: Box::new(f),
                                            source: shared,
                                            voice,
                                        },
                                    );
                                }
                                Err(error) if !shared.superseded.load(Ordering::Acquire) => {
                                    shared.fail();
                                    let _ = errors.send(IoReply::Failed { id, error });
                                }
                                _ => {}
                            }
                        }
                    })
                    .map_err(|e| AudioError::Config(format!("cannot spawn seek thread: {e}")))?,
            );
        }
        let (preload_tx, rx) = crossbeam_channel::unbounded();
        handles.push(
            std::thread::Builder::new()
                .name("sd-audio-preload".into())
                .spawn(move || {
                    while let Ok(IoCmd::Preload { key, req, frames }) = rx.recv() {
                        let result = preload(&req, rate, prime_frames, frames);
                        let _ = reply_tx.send(IoReply::Preloaded { key, result });
                    }
                })
                .map_err(|e| AudioError::Config(format!("cannot spawn preload thread: {e}")))?,
        );
        Ok(Self {
            txs,
            handles,
            replies,
            preload_tx,
            seek_tx,
            start_tx,
            movie_tx,
        })
    }

    pub fn attach(&self, id: VoiceId, movie: bool, feeder: Box<Feeder>) {
        let last = self.txs.len() - 1;
        let worker = if movie { last } else { id.0 as usize % last };
        let _ = self.txs[worker].send(IoCmd::Attach { id, feeder });
    }

    pub fn remove(&self, id: VoiceId) {
        let last = self.txs.len() - 1;
        for worker in [last, id.0 as usize % last] {
            let _ = self.txs[worker].send(IoCmd::Remove(id));
        }
    }

    pub fn send_any(&mut self, cmd: IoCmd) {
        let _ = self.preload_tx.send(cmd);
    }
    pub fn prepare_seek(&self, cmd: IoCmd) {
        let _ = self.seek_tx.send(cmd);
    }
    pub fn prepare_start(&self, cmd: IoCmd) {
        let _ = self.start_tx.send(cmd);
    }
    pub fn prepare_movie(&self, cmd: IoCmd) {
        let _ = self.movie_tx.send(cmd);
    }

    pub fn try_reply(&self) -> Option<IoReply> {
        self.replies.try_recv().ok()
    }
}

impl Drop for IoPool {
    fn drop(&mut self) {
        let _ = self.seek_tx.send(IoCmd::Shutdown);
        let _ = self.start_tx.send(IoCmd::Shutdown);
        let _ = self.movie_tx.send(IoCmd::Shutdown);
        let _ = self.preload_tx.send(IoCmd::Shutdown);
        for tx in &self.txs {
            let _ = tx.send(IoCmd::Shutdown);
        }
        for h in self.handles.drain(..) {
            let _ = h.join();
        }
    }
}
