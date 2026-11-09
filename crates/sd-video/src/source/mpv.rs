//! libmpv render-API backend — **skeleton only** (feature `mpv`, off by default).
//!
//! Status: libmpv is not available on the development machine, so this module only fixes the
//! shape of the integration (§7.1 hypothesis, risk R2). Plan:
//!
//! * binding: the `libmpv2` crate (LGPL-2.1-or-later wrapper; libmpv itself is LGPL-2.1+ when
//!   built without GPL parts — check the distributed build, §18.5);
//! * one `mpv_handle` per source with `vo=libmpv`, `hwdec=auto-safe` (VID-33), `pause=yes`,
//!   `keep-open=yes`, `start=<in>`, `end=<out>`, `loop-file=<n|inf>`;
//! * frames: `mpv_render_context` with the *software* render API (`MPV_RENDER_API_TYPE_SW`,
//!   RGBA) for the CPU compositor, or the OpenGL API when the UI provides a GL context;
//! * audio: mpv plays embedded audio (VID-40): `volume`, `mute` and fades through properties,
//!   so `VideoSource::set_volume` returns `true` here;
//! * clock: `time-pos` property / `MPV_EVENT_PLAYBACK_RESTART` for preroll (VID-30).

use sd_model::TimeUs;

use super::{SourceInfo, SourceStatus, VideoSource};
use crate::error::VideoError;
use crate::texture::Texture;

/// Placeholder source: always fails with `BackendUnavailable`.
#[derive(Debug, Default)]
pub struct MpvSource;

impl MpvSource {
    pub fn open(_path: &std::path::Path) -> Result<Self, VideoError> {
        Err(VideoError::BackendUnavailable(
            "libmpv backend is not implemented yet".into(),
        ))
    }
}

impl VideoSource for MpvSource {
    fn status(&mut self) -> SourceStatus {
        SourceStatus::Failed(VideoError::BackendUnavailable("libmpv".into()))
    }
    fn info(&self) -> Option<SourceInfo> {
        None
    }
    fn play(&mut self, _now: TimeUs) {}
    fn pause(&mut self, _now: TimeUs) {}
    fn seek(&mut self, _position: TimeUs, _now: TimeUs) {}
    fn frame_at(&mut self, _now: TimeUs) -> Option<Texture> {
        None
    }
    fn position(&self, _now: TimeUs) -> Option<TimeUs> {
        None
    }
    fn remaining(&self, _now: TimeUs) -> Option<TimeUs> {
        None
    }
    fn is_finished(&self, _now: TimeUs) -> bool {
        false
    }
}
