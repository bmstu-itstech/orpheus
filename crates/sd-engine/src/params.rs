//! Typed parameters of the built-in cue kinds (§14.1). Cues store params as raw JSON; these
//! structs are parsed on demand so unknown fields never break loading.

use serde::{Deserialize, Serialize};

use sd_core::engines::{LoopMode, OnEnd, Ramp, Transition};
use sd_model::TimeUs;
use sd_model::entities::{Curve, PlaylistMode};
use sd_model::ids::{AssetId, CueId, PlaylistItemId};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LoopSpec {
    #[default]
    None,
    Forever,
    Times(u32),
}

impl From<LoopSpec> for LoopMode {
    fn from(l: LoopSpec) -> Self {
        match l {
            LoopSpec::None => LoopMode::Once,
            LoopSpec::Forever => LoopMode::Forever,
            LoopSpec::Times(n) => LoopMode::Times(n),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AudioParams {
    pub asset: AssetId,
    /// Bus id or name; default `Music`.
    #[serde(default)]
    pub bus: Option<String>,
    #[serde(default)]
    pub gain_db: f32,
    #[serde(default)]
    pub start_us: TimeUs,
    #[serde(default)]
    pub end_us: Option<TimeUs>,
    #[serde(default)]
    pub fade_in_us: TimeUs,
    #[serde(default)]
    pub fade_out_us: TimeUs,
    #[serde(default)]
    pub curve: Curve,
    #[serde(default, rename = "loop")]
    pub looping: LoopSpec,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlayerAction {
    Play,
    Pause,
    Resume,
    Stop,
    Next,
    Prev,
    Mode,
    QueueAdd,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlayerParams {
    pub player: String,
    #[serde(default)]
    pub playlist: Option<String>,
    pub action: PlayerAction,
    #[serde(default)]
    pub mode: Option<PlaylistMode>,
    #[serde(default)]
    pub item: Option<PlaylistItemId>,
    #[serde(default)]
    pub fade_us: Option<TimeUs>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TransitionKind {
    #[default]
    Cut,
    Dissolve,
}

#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct TransitionSpec {
    #[serde(default)]
    pub kind: TransitionKind,
    #[serde(default)]
    pub duration_us: TimeUs,
    #[serde(default)]
    pub curve: Curve,
}

impl TransitionSpec {
    pub fn to_engine(self) -> Transition {
        match self.kind {
            TransitionKind::Cut => Transition::Cut,
            TransitionKind::Dissolve if self.duration_us > TimeUs::ZERO => {
                Transition::Dissolve(Ramp::new(self.duration_us, self.curve))
            }
            TransitionKind::Dissolve => Transition::Cut,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OnEndSpec {
    #[default]
    Hold,
    Clear,
    FadeOut,
}

impl From<OnEndSpec> for OnEnd {
    fn from(o: OnEndSpec) -> Self {
        match o {
            OnEndSpec::Hold => OnEnd::Hold,
            OnEndSpec::Clear => OnEnd::Clear,
            OnEndSpec::FadeOut => OnEnd::FadeOut,
        }
    }
}

/// Layer reference: index (0 = bottom… the file format uses 1-based numbers) or name.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum LayerRef {
    Number(usize),
    Name(String),
}

impl Default for LayerRef {
    fn default() -> Self {
        Self::Number(1)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MediaParams {
    pub asset: AssetId,
    #[serde(default)]
    pub screen: Option<String>,
    #[serde(default)]
    pub layer: LayerRef,
    #[serde(default)]
    pub transition: TransitionSpec,
    #[serde(default, rename = "loop")]
    pub looping: LoopSpec,
    #[serde(default)]
    pub on_end: OnEndSpec,
    #[serde(default)]
    pub in_us: TimeUs,
    #[serde(default)]
    pub out_us: Option<TimeUs>,
    /// Level of the video's own sound (VID-14/40), dB.
    #[serde(default)]
    pub volume_db: f32,
    /// No sound for this video (the audio track is not played at all).
    #[serde(default)]
    pub mute: bool,
    /// Bus id or name for the video's sound (VID-40); default: a bus named `Video` if the
    /// project has one, else `Master`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bus: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DocAction {
    #[default]
    Open,
    Goto,
    Next,
    Prev,
    First,
    Last,
    Black,
    White,
    Close,
}

/// DOC-14 end-of-document behaviour.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DocEnd {
    Stop,
    #[default]
    Hold,
    Loop,
    NextCue,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DocumentParams {
    #[serde(default)]
    pub asset: Option<AssetId>,
    #[serde(default)]
    pub screen: Option<String>,
    #[serde(default)]
    pub layer: LayerRef,
    #[serde(default)]
    pub action: DocAction,
    #[serde(default)]
    pub page: Option<u32>,
    #[serde(default)]
    pub on_end: DocEnd,
    #[serde(default)]
    pub transition: TransitionSpec,
    /// DOC-13: transition between slides while navigating (Cut by default; a dissolve is
    /// clamped to 0.3–1 s).
    #[serde(default)]
    pub page_transition: TransitionSpec,
}

/// DOC-13: shortest / longest slide dissolve.
pub const PAGE_DISSOLVE_MIN: TimeUs = TimeUs::from_millis(300);
pub const PAGE_DISSOLVE_MAX: TimeUs = TimeUs::from_millis(1_000);

impl TransitionSpec {
    /// DOC-13: the slide-to-slide transition — Cut, or a dissolve clamped to 0.3–1 s.
    pub fn page(self) -> Transition {
        match self.kind {
            TransitionKind::Cut => Transition::Cut,
            TransitionKind::Dissolve => Transition::Dissolve(Ramp::new(
                self.duration_us.clamp(PAGE_DISSOLVE_MIN, PAGE_DISSOLVE_MAX),
                self.curve,
            )),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum FadeTarget {
    Bus { bus: String },
    Layer { screen: String, layer: LayerRef },
    Cue { cue: CueId },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FadeParams {
    pub target: FadeTarget,
    /// `gain_db` (bus / cue) or `opacity` (layer).
    #[serde(default = "default_param")]
    pub param: String,
    pub to: f32,
    #[serde(default)]
    pub duration_us: TimeUs,
    #[serde(default)]
    pub curve: Curve,
    #[serde(default)]
    pub stop_when_done: bool,
}

fn default_param() -> String {
    "gain_db".to_owned()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScreenAction {
    Blackout,
    Freeze,
    TestPattern,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ScreenParams {
    pub screen: String,
    pub action: ScreenAction,
    #[serde(default = "yes")]
    pub on: bool,
    #[serde(default)]
    pub fade_us: TimeUs,
}

fn yes() -> bool {
    true
}

/// Outgoing control message (`control` cue, CTL-12 / CTL-21).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "protocol", rename_all = "snake_case")]
pub enum ControlMessage {
    Osc {
        target: String,
        address: String,
        #[serde(default)]
        args: Vec<serde_json::Value>,
    },
    Midi {
        port: String,
        #[serde(rename = "type")]
        msg: String,
        channel: u8,
        #[serde(default)]
        data1: u8,
        #[serde(default)]
        data2: u8,
    },
    Http {
        url: String,
        #[serde(default = "post")]
        method: String,
        #[serde(default)]
        body: Option<serde_json::Value>,
    },
}

fn post() -> String {
    "POST".to_owned()
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ControlParams {
    pub messages: Vec<ControlMessage>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TransportAction {
    Start,
    Stop,
    Pause,
    Resume,
    Arm,
    Disarm,
    Goto,
    StopAll,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TransportParams {
    pub action: TransportAction,
    #[serde(default)]
    pub cue: Option<sd_model::CueRef>,
    #[serde(default)]
    pub fade_us: Option<TimeUs>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct GroupParams {
    #[serde(default)]
    pub mode: sd_model::cue::GroupMode,
}

/// Parse params of a cue into `T`, mapping errors to a readable message.
pub fn parse<T: serde::de::DeserializeOwned>(params: &serde_json::Value) -> Result<T, String> {
    serde_json::from_value(params.clone()).map_err(|e| format!("invalid cue parameters: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn appendix_a3_params_parse() {
        let fade: FadeParams = parse(&serde_json::json!({
            "target": { "bus": "Music" }, "param": "gain_db", "to": -60.0,
            "duration_us": 3000000, "curve": "equal_power", "stop_when_done": true
        }))
        .unwrap();
        assert_eq!(
            fade.target,
            FadeTarget::Bus {
                bus: "Music".into()
            }
        );
        let media: MediaParams = parse(&serde_json::json!({
            "asset": "a3", "screen": "Main", "layer": 1,
            "transition": { "kind": "dissolve", "duration_us": 500000 }, "loop": "none", "on_end": "clear"
        }))
        .unwrap();
        assert_eq!(media.on_end, OnEndSpec::Clear);
        assert!(matches!(
            media.transition.to_engine(),
            Transition::Dissolve(_)
        ));
        let doc: DocumentParams = parse(&serde_json::json!({
            "asset": "a2", "screen": "Main", "layer": 1, "action": "open", "page": 1, "on_end": "hold"
        }))
        .unwrap();
        assert_eq!(doc.page, Some(1));
        let pl: PlayerParams = parse(
            &serde_json::json!({ "player": "main", "playlist": "pre-service", "action": "play" }),
        )
        .unwrap();
        assert_eq!(pl.action, PlayerAction::Play);
    }
}
