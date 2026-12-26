//! Decoder thread of the ffmpeg pipe backend: probes the file, then runs
//! `ffmpeg … -f rawvideo -pix_fmt rgba -` and pushes frames into a small bounded queue
//! (back-pressure keeps memory bounded). Loops restart the process at the in point; seeks
//! restart it at the new position under a new *generation* so stale frames can be dropped.

use std::io::Read;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};

use crossbeam_channel::{Receiver, Sender, select};
use sd_core::engines::RgbaImage;
use sd_model::TimeUs;

use super::probe::{MediaProbe, probe_with};
use crate::compositor::scale::fit_within;
use crate::error::VideoError;
use crate::texture::Texture;

/// One decoded frame.
#[derive(Debug, Clone)]
pub struct DecodedFrame {
    pub generation: u64,
    pub iteration: u32,
    /// Presentation time relative to the in point.
    pub pts: TimeUs,
    pub texture: Texture,
}

#[derive(Debug)]
pub enum DecoderEvent {
    Probed(Box<MediaProbe>),
    Frame(DecodedFrame),
    /// The decoder reached the end of `iteration` (in `generation`).
    Eof {
        generation: u64,
        iteration: u32,
    },
    Failed(VideoError),
}

#[derive(Debug)]
enum Ctl {
    Seek {
        generation: u64,
        iteration: u32,
        rel: TimeUs,
    },
}

/// Static decode job description.
#[derive(Debug, Clone)]
pub struct DecodeJob {
    pub ffmpeg: PathBuf,
    pub ffprobe: PathBuf,
    pub path: PathBuf,
    pub in_point: TimeUs,
    pub out_point: Option<TimeUs>,
    /// Total plays; `None` = forever.
    pub plays: Option<u32>,
    /// Decode no larger than this (keeps aspect).
    pub max_size: (u32, u32),
    /// Screen refresh rate; caps decoded output fps so 60 fps 4K media on a 30 fps screen
    /// does not waste half the decoder/pipe bandwidth on frames that will be discarded.
    pub display_fps: u32,
    pub hw_decode: bool,
    pub queue_frames: usize,
}

/// Owner side of a decoder thread. Dropping it kills ffmpeg and ends the thread.
#[derive(Debug)]
pub struct DecoderHandle {
    pub events: Receiver<DecoderEvent>,
    ctl: Sender<Ctl>,
    child: SharedChild,
}

/// The running ffmpeg process tagged with its generation.
type SharedChild = Arc<Mutex<Option<(u64, Child)>>>;

impl DecoderHandle {
    pub fn spawn(job: DecodeJob) -> Result<Self, VideoError> {
        let (tx, events) = crossbeam_channel::bounded(job.queue_frames.max(1));
        let (ctl, ctl_rx) = crossbeam_channel::unbounded();
        let child = Arc::new(Mutex::new(None));
        let worker = Worker {
            job,
            tx,
            ctl: ctl_rx,
            child: Arc::clone(&child),
            pool: Vec::new(),
        };
        std::thread::Builder::new()
            .name("sd-video-ffmpeg".into())
            .spawn(move || worker.run())
            .map_err(|e| VideoError::BackendUnavailable(format!("cannot spawn decoder: {e}")))?;
        Ok(Self { events, ctl, child })
    }

    /// Restart decoding at `rel` (relative to the in point) in loop `iteration`. The message
    /// is queued and the running process (of an older generation) killed under one lock, so
    /// the worker always sees the seek after its read fails.
    pub fn seek(&self, generation: u64, iteration: u32, rel: TimeUs) {
        let mut g = lock(&self.child);
        let _ = self.ctl.send(Ctl::Seek {
            generation,
            iteration,
            rel,
        });
        kill_locked(&mut g, generation);
    }
}

impl Drop for DecoderHandle {
    fn drop(&mut self) {
        kill_locked(&mut lock(&self.child), u64::MAX);
    }
}

fn lock(c: &SharedChild) -> std::sync::MutexGuard<'_, Option<(u64, Child)>> {
    c.lock().unwrap_or_else(|e| e.into_inner())
}

/// Kills the stored process if it belongs to a generation older than `before`.
fn kill_locked(g: &mut Option<(u64, Child)>, before: u64) {
    if g.as_ref().is_some_and(|(gen_, _)| *gen_ < before) {
        if let Some((_, mut c)) = g.take() {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
}

struct Worker {
    job: DecodeJob,
    tx: Sender<DecoderEvent>,
    ctl: Receiver<Ctl>,
    child: SharedChild,
    /// Reusable frame buffers (`Arc<[u8]>`) so 1080p/4K frames do not trigger per-frame
    /// 8–33 MB `mmap`/`munmap` + `Arc::from(Vec)` copies.
    pool: Vec<Arc<[u8]>>,
}

/// What ended one ffmpeg run.
enum RunEnd {
    Eof,
    Seek(u64, u32, TimeUs),
    Quit,
}

impl Worker {
    fn run(mut self) {
        let probe = match probe_with(&self.job.ffprobe, &self.job.path) {
            Ok(p) if p.has_video() => p,
            Ok(_) => {
                return self.fail(VideoError::Unsupported {
                    path: self.job.path.clone(),
                    message: "file has no video stream".into(),
                });
            }
            Err(e) => return self.fail(e),
        };
        if self
            .tx
            .send(DecoderEvent::Probed(Box::new(probe.clone())))
            .is_err()
        {
            return;
        }
        let (mut generation, mut iteration, mut rel) = (0u64, 0u32, TimeUs::ZERO);
        loop {
            match self.run_once(&probe, generation, iteration, rel) {
                RunEnd::Quit => return,
                RunEnd::Seek(g, i, r) => (generation, iteration, rel) = (g, i, r),
                RunEnd::Eof => {
                    let ev = DecoderEvent::Eof {
                        generation,
                        iteration,
                    };
                    if self.tx.send(ev).is_err() {
                        return;
                    }
                    let more = self.job.plays.is_none_or(|n| iteration + 1 < n);
                    if more {
                        (iteration, rel) = (iteration + 1, TimeUs::ZERO);
                        continue;
                    }
                    // Idle until a seek (or the owner goes away).
                    match self.ctl.recv() {
                        Ok(Ctl::Seek {
                            generation: g,
                            iteration: i,
                            rel: r,
                        }) => (generation, iteration, rel) = (g, i, r),
                        Err(_) => return,
                    }
                }
            }
        }
    }

    fn fail(&self, e: VideoError) {
        let _ = self.tx.send(DecoderEvent::Failed(e));
    }

    fn alloc_frame(&mut self, n: usize) -> Arc<[u8]> {
        self.pool.retain(|b| b.len() == n);
        if let Some(i) = self.pool.iter().position(|b| Arc::strong_count(b) == 1) {
            return self.pool.swap_remove(i);
        }
        std::iter::repeat_n(0u8, n).collect()
    }

    fn recycle_frame(&mut self, buf: &Arc<[u8]>) {
        let cap = self.job.queue_frames.max(1) + 8;
        if self.pool.len() >= cap {
            let i = self
                .pool
                .iter()
                .position(|b| Arc::strong_count(b) > 1)
                .unwrap_or(0);
            self.pool.swap_remove(i);
        }
        self.pool.push(Arc::clone(buf));
    }

    fn run_once(
        &mut self,
        probe: &MediaProbe,
        generation: u64,
        iteration: u32,
        rel: TimeUs,
    ) -> RunEnd {
        let (w, h) = output_size(probe, self.job.max_size);
        let (num, den) = effective_rate(probe.frame_rate, self.job.display_fps);
        let mut cmd = ffmpeg_command(&self.job, probe, rel, (w, h), (num, den));
        let spawned = cmd.spawn();
        let mut child = match spawned {
            Ok(c) => c,
            Err(e) => {
                self.fail(VideoError::io(&self.job.ffmpeg, &e));
                return RunEnd::Quit;
            }
        };
        let stdout = child.stdout.take();
        let stderr = child.stderr.take().map(drain_stderr);
        *lock(&self.child) = Some((generation, child));
        let Some(mut out) = stdout else {
            return RunEnd::Quit;
        };
        let frame_bytes = w as usize * h as usize * 4;
        let mut index: i64 = 0;
        loop {
            let mut arc = self.alloc_frame(frame_bytes);
            let Some(buf) = Arc::get_mut(&mut arc) else {
                break;
            };
            if out.read_exact(buf).is_err() {
                self.recycle_frame(&arc);
                break;
            }
            self.recycle_frame(&arc);
            let img = RgbaImage {
                width: w,
                height: h,
                pixels: arc,
            };
            // pts = rel + index · den / num seconds
            let pts = rel + TimeUs(index * 1_000_000 * i64::from(den) / i64::from(num));
            index += 1;
            let frame = DecodedFrame {
                generation,
                iteration,
                pts,
                texture: Texture::new(img),
            };
            select! {
                send(self.tx, DecoderEvent::Frame(frame)) -> r => if r.is_err() {
                    kill_locked(&mut lock(&self.child), u64::MAX);
                    return RunEnd::Quit;
                },
                recv(self.ctl) -> m => {
                    kill_locked(&mut lock(&self.child), u64::MAX);
                    return match m {
                        Ok(Ctl::Seek { generation, iteration, rel }) => RunEnd::Seek(generation, iteration, rel),
                        Err(_) => RunEnd::Quit,
                    };
                }
            }
        }
        // EOF or killed: a pending seek takes priority.
        let status = lock(&self.child)
            .take()
            .and_then(|(_, mut c)| c.wait().ok());
        if let Ok(Ctl::Seek {
            generation,
            iteration,
            rel,
        }) = self.ctl.try_recv()
        {
            return RunEnd::Seek(generation, iteration, rel);
        }
        let err_text = stderr.and_then(|h| h.join().ok()).unwrap_or_default();
        if index == 0 && status.is_some_and(|s| !s.success()) {
            self.fail(VideoError::Decode {
                path: self.job.path.clone(),
                message: last_line(&err_text),
            });
            return RunEnd::Quit;
        }
        RunEnd::Eof
    }
}

fn last_line(s: &str) -> String {
    s.lines()
        .rev()
        .find(|l| !l.trim().is_empty())
        .unwrap_or("ffmpeg failed")
        .trim()
        .to_owned()
}

/// Effective decode frame rate: native rate, capped at `display_fps` when the source
/// exceeds the screen refresh rate (or has a bogus VFR timebase rate like 1000/1).
pub fn effective_rate(probed: Option<(u32, u32)>, display_fps: u32) -> (u32, u32) {
    let (num, den) = probed.unwrap_or((30, 1));
    let den = den.max(1);
    let num = num.max(1);
    let fps = f64::from(num) / f64::from(den);
    if display_fps > 0 && fps > f64::from(display_fps) * 1.01 {
        (display_fps, 1)
    } else {
        (num, den)
    }
}

/// Decode size: native, or downscaled to fit `max` (even dimensions for chroma subsampling).
pub fn output_size(p: &MediaProbe, max: (u32, u32)) -> (u32, u32) {
    let (w, h) = (p.width.unwrap_or(1), p.height.unwrap_or(1));
    let (fw, fh) = fit_within(w, h, max.0.max(2), max.1.max(2));
    if (fw, fh) == (w, h) {
        (w, h)
    } else {
        ((fw & !1).max(2), (fh & !1).max(2))
    }
}

fn fmt_secs(t: TimeUs) -> String {
    format!("{:.6}", t.as_secs_f64())
}

fn ffmpeg_command(
    job: &DecodeJob,
    probe: &MediaProbe,
    rel: TimeUs,
    size: (u32, u32),
    rate: (u32, u32),
) -> Command {
    let mut c = Command::new(&job.ffmpeg);
    c.args(["-hide_banner", "-loglevel", "error", "-nostdin"]);
    if job.hw_decode {
        c.args(["-hwaccel", "auto"]);
    }
    let start = job.in_point + rel;
    if start > TimeUs::ZERO {
        c.arg("-ss").arg(fmt_secs(start));
    }
    // Raw frames must have exactly the probed (coded) size: no autorotation.
    c.arg("-noautorotate").arg("-i").arg(&job.path);
    let end = match (job.out_point, probe.duration) {
        (Some(o), Some(d)) => Some(o.min(d)),
        (o, _) => o,
    };
    if let Some(end) = end {
        c.arg("-t").arg(fmt_secs((end - start).max(TimeUs(1))));
    }
    c.args(["-map", "0:v:0", "-an", "-sn", "-dn", "-fps_mode", "cfr"]);
    c.arg("-r").arg(format!("{}/{}", rate.0, rate.1));
    if (Some(size.0), Some(size.1)) != (probe.width, probe.height) {
        c.args(["-sws_flags", "fast_bilinear"]);
        c.arg("-s").arg(format!("{}x{}", size.0, size.1));
    }
    c.args(["-pix_fmt", "rgba", "-f", "rawvideo", "pipe:1"]);
    c.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    c
}

/// Keeps the last 4 KiB of stderr without ever blocking ffmpeg.
fn drain_stderr(mut e: std::process::ChildStderr) -> std::thread::JoinHandle<String> {
    std::thread::spawn(move || {
        let mut keep: Vec<u8> = Vec::new();
        let mut chunk = [0u8; 1024];
        while let Ok(n) = e.read(&mut chunk) {
            if n == 0 {
                break;
            }
            keep.extend_from_slice(&chunk[..n]);
            if keep.len() > 4096 {
                keep.drain(..keep.len() - 4096);
            }
        }
        String::from_utf8_lossy(&keep).into_owned()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn effective_rate_caps_above_display_fps() {
        assert_eq!(effective_rate(Some((24000, 1001)), 30), (24000, 1001));
        assert_eq!(effective_rate(Some((30, 1)), 30), (30, 1));
        assert_eq!(effective_rate(Some((60, 1)), 30), (30, 1));
        assert_eq!(effective_rate(Some((1000, 1)), 60), (60, 1));
        assert_eq!(effective_rate(None, 60), (30, 1));
    }
}
