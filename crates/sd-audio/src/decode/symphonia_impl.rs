//! [`Decoder`] implementation on top of `symphonia` (pure Rust): MP3, AAC/M4A, FLAC, WAV,
//! OGG Vorbis (+ ALAC/AIFF) — AUD-01.

use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use symphonia::core::codecs::audio::well_known::{CODEC_ID_AAC, CODEC_ID_MP3};
use symphonia::core::codecs::audio::{AudioDecoder, AudioDecoderOptions};
use symphonia::core::errors::{Error as SymError, SeekErrorKind};
use symphonia::core::formats::probe::Hint;
use symphonia::core::formats::{FormatOptions, FormatReader, SeekMode, SeekTo, TrackType};
use symphonia::core::io::{MediaSource, MediaSourceStream};
use symphonia::core::meta::{MetadataOptions, StandardTag};
use symphonia::core::units::{Time, TimeBase};

use super::{CoverArt, Decoder, MediaInfo, StreamFormat, to_stereo};
use crate::error::AudioError;

fn map_err(path: &Path, e: SymError) -> AudioError {
    match e {
        SymError::IoError(io) => AudioError::io(path, &io),
        SymError::Unsupported(what) => {
            AudioError::Unsupported(format!("{}: {what}", path.display()))
        }
        other => AudioError::Decode(format!("{}: {other}", path.display())),
    }
}

struct Opened {
    reader: Box<dyn FormatReader>,
    decoder: Box<dyn AudioDecoder>,
    track_id: u32,
    time_base: Option<TimeBase>,
    format: StreamFormat,
    bits: Option<u32>,
    /// Encoder delay to drop from the start of the decoded stream (frames).
    delay: u64,
}

/// AAC encoder delay ("priming") of 1024 frames. symphonia neither reads the MP4 edit list
/// nor trims it, so without this the sound of every AAC file (and of MP4/MOV/MKV videos)
/// would start ≈ 21 ms late — measured in `vid_40_video_containers_audio_track_decodes_in_sync`.
const AAC_PRIMING: u64 = 1024;

fn open_reader(path: &Path) -> Result<Opened, AudioError> {
    reader_with_art(path, false)
}

// Only set during preparation, never on a thread filling an audible ring.
// The MP3 demuxer's accurate seek scans packets inside a single blocking call.
type Preparation = (
    std::sync::Arc<crate::rt::SourceShared>,
    std::sync::Arc<crate::rt::VoiceShared>,
);
thread_local! {
    static SEEK_JOB: std::cell::RefCell<Option<Preparation>> = const { std::cell::RefCell::new(None) };
}
pub(crate) fn preparing_seek<T>(
    job: std::sync::Arc<crate::rt::SourceShared>,
    voice: std::sync::Arc<crate::rt::VoiceShared>,
    f: impl FnOnce() -> T,
) -> T {
    SEEK_JOB.with(|slot| {
        slot.replace(Some((job, voice)));
        let result = f();
        slot.replace(None);
        result
    })
}
struct SeekFile(File);
impl Read for SeekFile {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if SEEK_JOB.with(|s| {
            s.borrow().as_ref().is_some_and(|(j, v)| {
                j.superseded.load(std::sync::atomic::Ordering::Acquire)
                    || v.finished.load(std::sync::atomic::Ordering::Acquire)
            })
        }) {
            return Err(io::Error::other("seek superseded"));
        }
        self.0.read(buf)
    }
}
impl Seek for SeekFile {
    fn seek(&mut self, pos: SeekFrom) -> io::Result<u64> {
        self.0.seek(pos)
    }
}
impl MediaSource for SeekFile {
    fn is_seekable(&self) -> bool {
        self.0.is_seekable()
    }
    fn byte_len(&self) -> Option<u64> {
        self.0.byte_len()
    }
}

fn reader_with_art(path: &Path, art: bool) -> Result<Opened, AudioError> {
    let file = File::open(path).map_err(|e| AudioError::io(path, &e))?;
    let file: Box<dyn MediaSource> = if SEEK_JOB.with(|s| s.borrow().is_some()) {
        Box::new(SeekFile(file))
    } else {
        Box::new(file)
    };
    let mss = MediaSourceStream::new(file, Default::default());
    let mut hint = Hint::new();
    if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
        hint.with_extension(ext);
    }
    let reader = symphonia::default::get_probe()
        .probe(
            &hint,
            mss,
            FormatOptions::default(),
            if art {
                MetadataOptions::default()
            } else {
                MetadataOptions::default()
                    .limit_visual_bytes(symphonia::core::common::Limit::Maximum(0))
            },
        )
        .map_err(|e| map_err(path, e))?;
    let track = reader
        .default_track(TrackType::Audio)
        .ok_or_else(|| AudioError::NoAudioTrack(path.to_path_buf()))?;
    let params = track
        .codec_params
        .as_ref()
        .and_then(|p| p.audio())
        .ok_or_else(|| AudioError::NoAudioTrack(path.to_path_buf()))?
        .clone();
    let track_id = track.id;
    let time_base = track.time_base;
    let num_frames = track.num_frames;
    let decoder = symphonia::default::get_codecs()
        .make_audio_decoder(&params, &AudioDecoderOptions::default())
        .map_err(|e| map_err(path, e))?;
    let sample_rate = params.sample_rate.filter(|r| *r > 0).ok_or_else(|| {
        AudioError::Unsupported(format!("{}: unknown sample rate", path.display()))
    })?;
    let delay = if params.codec == CODEC_ID_AAC {
        AAC_PRIMING
    } else {
        0
    };
    let source_channels = params
        .channels
        .as_ref()
        .map(|c| c.count())
        .unwrap_or(2)
        .max(1);
    let format = StreamFormat {
        sample_rate,
        source_channels: u16::try_from(source_channels).unwrap_or(u16::MAX),
        total_frames: num_frames.map(|n| n.saturating_sub(delay)),
    };
    Ok(Opened {
        reader,
        decoder,
        track_id,
        time_base,
        format,
        bits: params.bits_per_sample,
        delay,
    })
}

/// Streaming symphonia decoder; output is interleaved stereo f32.
pub struct SymphoniaDecoder {
    path: PathBuf,
    reader: Box<dyn FormatReader>,
    decoder: Box<dyn AudioDecoder>,
    track_id: u32,
    time_base: Option<TimeBase>,
    format: StreamFormat,
    scratch: Vec<f32>,
    /// Frames to discard after an accurate seek landed before the target.
    skip: u64,
    /// Frame index of the next frame `read` returns.
    pos: u64,
    /// A seek happened and no packet decoded since (enables the reopen fallback).
    just_seeked: bool,
    seek_eof: bool,
    /// Encoder delay dropped at the start (frame 0 = first real frame).
    delay: u64,
}

impl std::fmt::Debug for SymphoniaDecoder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SymphoniaDecoder")
            .field("path", &self.path)
            .field("format", &self.format)
            .finish()
    }
}

impl SymphoniaDecoder {
    pub fn open(path: &Path) -> Result<Self, AudioError> {
        let o = open_reader(path)?;
        Ok(Self {
            path: path.to_path_buf(),
            reader: o.reader,
            decoder: o.decoder,
            track_id: o.track_id,
            time_base: o.time_base,
            format: o.format,
            scratch: Vec::new(),
            skip: o.delay,
            pos: 0,
            just_seeked: false,
            seek_eof: false,
            delay: o.delay,
        })
    }

    /// Fallback when a demuxer cannot resume after a seek: start over and discard frames up
    /// to the target (exact, slower).
    fn reopen_and_skip(&mut self) -> Result<(), AudioError> {
        let o = open_reader(&self.path)?;
        self.reader = o.reader;
        self.decoder = o.decoder;
        self.track_id = o.track_id;
        self.time_base = o.time_base;
        self.skip = self.pos + self.delay;
        self.just_seeked = false;
        Ok(())
    }

    /// Some demuxers report a malformed-stream error instead of EOF after a seek; accept it
    /// as the end when we are within 1 % (or 0.1 s) of the stated length.
    fn near_end(&self) -> bool {
        match self.format.total_frames {
            Some(t) => {
                let slack = (t / 100).max(u64::from(self.format.sample_rate) / 10);
                self.pos + slack >= t
            }
            None => false,
        }
    }

    fn ts_to_frame(&self, ts: symphonia::core::units::Timestamp) -> u64 {
        let rate = u128::from(self.format.sample_rate);
        match self.time_base.and_then(|tb| tb.calc_time(ts)) {
            Some(t) => {
                let ns = t.as_nanos().max(0) as u128;
                ((ns * rate + 500_000_000) / 1_000_000_000) as u64
            }
            None => ts.get().max(0) as u64,
        }
    }
}

impl Decoder for SymphoniaDecoder {
    fn format(&self) -> StreamFormat {
        self.format
    }

    fn seek(&mut self, frame: u64) -> Result<(), AudioError> {
        self.seek_eof = false;
        let rate = u128::from(self.format.sample_rate);
        // Position on the decoder's own timeline (which still includes the encoder delay).
        let raw = frame + self.delay;
        // Layer III frames can reference the preceding bit reservoir. Decode a short
        // lead-in off the RT thread and discard it up to `raw` before publishing PCM.
        let landing = if self.decoder.codec_params().codec == CODEC_ID_MP3 {
            raw.saturating_sub(10 * 1152)
        } else {
            raw
        };
        let ns = (u128::from(landing) * 1_000_000_000 / rate).min(i64::MAX as u128) as i64;
        let to = SeekTo::Time {
            time: Time::from_nanos(ns),
            track_id: Some(self.track_id),
        };
        let seeked = match self.reader.seek(SeekMode::Accurate, to) {
            Ok(s) => s,
            // A headerless VBR MP3 may have an estimated duration beyond its real
            // last frame. The accurate MP3 demuxer already scanned to the end.
            Err(SymError::SeekError(SeekErrorKind::OutOfRange))
                if self.decoder.codec_params().codec == CODEC_ID_MP3 =>
            {
                self.seek_eof = true;
                self.pos = frame;
                return Ok(());
            }
            Err(_) => {
                // Some demuxers (e.g. isomp4 after EOF) cannot seek from their current state:
                // reopen the file and retry once.
                let o = open_reader(&self.path)?;
                self.reader = o.reader;
                self.decoder = o.decoder;
                self.track_id = o.track_id;
                self.time_base = o.time_base;
                let to = SeekTo::Time {
                    time: Time::from_nanos(ns),
                    track_id: Some(self.track_id),
                };
                match self.reader.seek(SeekMode::Accurate, to) {
                    Ok(s) => s,
                    Err(_) => {
                        // Last resort: decode from the start and discard (exact, slower).
                        self.skip = raw;
                        self.pos = frame;
                        return Ok(());
                    }
                }
            }
        };
        self.decoder.reset();
        let actual = self.ts_to_frame(seeked.actual_ts);
        self.skip = raw.saturating_sub(actual);
        self.just_seeked = true;
        self.pos = frame;
        Ok(())
    }

    fn read(&mut self, out: &mut Vec<f32>) -> Result<usize, AudioError> {
        if self.seek_eof {
            return Ok(0);
        }
        loop {
            let packet = match self.reader.next_packet() {
                Ok(Some(p)) => p,
                Ok(None) | Err(SymError::ResetRequired) => return Ok(0),
                Err(SymError::IoError(e)) if e.kind() == std::io::ErrorKind::UnexpectedEof => {
                    return Ok(0);
                }
                Err(SymError::DecodeError(_)) if self.near_end() => return Ok(0),
                Err(_) if self.just_seeked => {
                    self.reopen_and_skip()?;
                    continue;
                }
                Err(e) => return Err(map_err(&self.path, e)),
            };
            if packet.track_id != self.track_id {
                continue;
            }
            let buf = match self.decoder.decode(&packet) {
                Ok(b) => b,
                // A corrupt packet is skipped, not fatal (keep the show running).
                Err(SymError::DecodeError(_)) | Err(SymError::IoError(_)) => continue,
                Err(e) => return Err(map_err(&self.path, e)),
            };
            let frames = buf.frames();
            if frames == 0 {
                continue;
            }
            let ch = buf.spec().channels().count().max(1);
            self.scratch.resize(buf.samples_interleaved(), 0.0);
            buf.copy_to_slice_interleaved(&mut self.scratch[..]);
            let skip = (self.skip.min(frames as u64)) as usize;
            self.skip -= skip as u64;
            if skip == frames {
                continue;
            }
            to_stereo(&self.scratch[skip * ch..frames * ch], ch, out);
            self.pos += (frames - skip) as u64;
            self.just_seeked = false;
            return Ok(frames - skip);
        }
    }
}

fn first_tag(revision_tags: &[symphonia::core::meta::Tag], info: &mut MediaInfo) {
    for tag in revision_tags {
        match &tag.std {
            Some(StandardTag::TrackTitle(s)) if info.title.is_none() => {
                info.title = Some(s.to_string());
            }
            Some(StandardTag::Artist(s)) if info.artist.is_none() => {
                info.artist = Some(s.to_string());
            }
            Some(StandardTag::Album(s)) if info.album.is_none() => {
                info.album = Some(s.to_string());
            }
            Some(StandardTag::ReplayGainTrackGain(s)) if info.replay_gain_track_db.is_none() => {
                let num = s
                    .trim()
                    .trim_end_matches("dB")
                    .trim_end_matches("db")
                    .trim();
                info.replay_gain_track_db = num.parse::<f32>().ok();
            }
            _ => {}
        }
    }
}

pub(super) fn probe(path: &Path, art: bool) -> Result<MediaInfo, AudioError> {
    let mut o = reader_with_art(path, art)?;
    let mut info = MediaInfo {
        path: path.to_path_buf(),
        duration: o.format.duration(),
        sample_rate: o.format.sample_rate,
        channels: o.format.source_channels,
        bits_per_sample: o.bits,
        codec: o.decoder.codec_info().short_name.to_owned(),
        title: None,
        artist: None,
        album: None,
        replay_gain_track_db: None,
        cover: None,
    };
    let mut meta = o.reader.metadata();
    if let Some(rev) = meta.skip_to_latest() {
        first_tag(&rev.media.tags, &mut info);
        for t in &rev.per_track {
            first_tag(&t.metadata.tags, &mut info);
        }
        if art && let Some(v) = rev.media.visuals.first() {
            info.cover = Some(CoverArt {
                media_type: v.media_type.clone(),
                data: v.data.to_vec(),
            });
        }
    }
    Ok(info)
}
