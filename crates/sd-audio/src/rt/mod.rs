//! Real-time side of the engine (§8.4 RT-01..RT-05).
//!
//! Everything in this module that runs inside [`Mixer::render`] obeys the RT rules: no
//! allocation, no blocking locks, no I/O, no logging. Heap objects (voices, sources, graphs)
//! are allocated on the control thread, moved in through the [`Cmd`] SPSC queue and moved
//! back out through the [`Garbage`] queue so that they are dropped off the RT thread.

mod callback;
mod graph;
mod mixer;
mod source;
mod voice;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use sd_core::engines::VoiceId;
use sd_model::command::TestSignal;
use sd_model::entities::Curve;

pub use callback::RtCallback;
pub use graph::{BusRt, Graph, MeterTap, TapSnapshot};
pub use mixer::Mixer;
pub use source::{Source, SourceShared, VoiceShared};
pub use voice::{Voice, VoiceParams};

/// Largest block the mixer renders in one go; device buffers larger than this are split.
pub const MAX_BLOCK: usize = 2048;
/// Maximum number of buses (stable slots) in a graph.
pub const MAX_BUS_SLOTS: usize = 64;
/// Sentinel for "unknown / infinite" frame counts in atomics.
pub const UNKNOWN_FRAMES: u64 = u64::MAX;

/// Control → RT commands.
#[derive(Debug)]
pub enum Cmd {
    AddVoice(Box<Voice>),
    Stop {
        id: VoiceId,
        frames: u32,
        curve: Curve,
    },
    Pause {
        id: VoiceId,
        frames: u32,
        curve: Curve,
    },
    Resume {
        id: VoiceId,
        frames: u32,
        curve: Curve,
    },
    /// Replace the voice's source after a micro fade-out (AUD-23 seek).
    Seek {
        id: VoiceId,
        source: Box<Source>,
        fade: u32,
    },
    VoiceGain {
        id: VoiceId,
        gain: f32,
        frames: u32,
        curve: Curve,
    },
    BusGain {
        slot: u16,
        gain: f32,
        frames: u32,
        curve: Curve,
    },
    BusPan {
        slot: u16,
        pan: f32,
        frames: u32,
    },
    BusMute {
        slot: u16,
        mute: bool,
    },
    BusSoloMute {
        slot: u16,
        muted: bool,
    },
    BusTest {
        slot: u16,
        signal: Option<TestSignal>,
    },
    SetGraph(Box<Graph>),
    /// Test hook for RT-05.
    #[cfg(test)]
    Panic,
}

/// RT → control notifications (plain data).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RtEvent {
    Finished(VoiceId),
    Failed(VoiceId),
    /// No free voice slot in the RT pool.
    Rejected(VoiceId),
}

/// Heap objects handed back to the control thread to be dropped there.
#[derive(Debug)]
pub enum Garbage {
    Voice(Box<Voice>),
    Source(Box<Source>),
    Graph(Box<Graph>),
}

/// Counters and flags shared between all threads.
#[derive(Debug)]
pub struct EngineShared {
    pub rate: u32,
    /// Frames rendered since start — the master clock (CLK-02).
    pub frames: AtomicU64,
    pub xruns: AtomicU64,
    pub underruns: AtomicU64,
    pub panicked: AtomicBool,
    pub panics: AtomicU64,
    pub meters_enabled: AtomicBool,
    /// Objects that could not be returned through the garbage queue (should stay 0).
    pub leaked: AtomicU64,
}

impl EngineShared {
    pub fn new(rate: u32, meters_enabled: bool) -> Arc<Self> {
        Arc::new(Self {
            rate,
            frames: AtomicU64::new(0),
            xruns: AtomicU64::new(0),
            underruns: AtomicU64::new(0),
            panicked: AtomicBool::new(false),
            panics: AtomicU64::new(0),
            meters_enabled: AtomicBool::new(meters_enabled),
            leaked: AtomicU64::new(0),
        })
    }
}

/// Push to the garbage queue; if it is full the object is leaked rather than dropped on the
/// RT thread (counted in `EngineShared::leaked`).
pub(crate) fn dispose(tx: &mut rtrb::Producer<Garbage>, item: Garbage, shared: &EngineShared) {
    if let Err(rtrb::PushError::Full(item)) = tx.push(item) {
        shared.leaked.fetch_add(1, Ordering::Relaxed);
        std::mem::forget(item);
    }
}
