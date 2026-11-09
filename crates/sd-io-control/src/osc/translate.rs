//! Pure OSC address → command translation (CTL-10/11, Appendix C).

use rosc::OscType;
use sd_model::entities::{PlaylistMode, RunMode};
use sd_model::ids::{CueId, PlaylistItemId};
use sd_model::{CommandPayload, CueRef, TimeUs};

/// Address prefix of the built-in scheme.
pub const PREFIX: &str = "/sd/v1";
/// Longest accepted address.
pub const MAX_ADDRESS_LEN: usize = 512;
/// Longest accepted `{name}` / `{number}` path segment.
pub const MAX_SEGMENT_LEN: usize = 128;
/// Longest accepted fade / ramp (1 hour).
pub const MAX_FADE_S: f64 = 3600.0;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum OscError {
    #[error("unknown OSC address `{0}`")]
    UnknownAddress(String),
    #[error("bad arguments for `{address}`: expected {expected}")]
    BadArguments {
        address: String,
        expected: &'static str,
    },
    #[error("invalid name segment in `{0}` (allowed: latin letters, digits, `-`, `_`, `.`)")]
    BadSegment(String),
    #[error("OSC address is too long")]
    TooLong,
}

fn num(a: &OscType) -> Option<f64> {
    match a {
        OscType::Int(i) => Some(f64::from(*i)),
        OscType::Float(f) => Some(f64::from(*f)),
        OscType::Long(l) => Some(*l as f64),
        OscType::Double(d) => Some(*d),
        OscType::Bool(b) => Some(if *b { 1.0 } else { 0.0 }),
        OscType::String(s) => s.trim().parse::<f64>().ok(),
        _ => None,
    }
    .filter(|v| v.is_finite())
}

fn boolean(a: &OscType) -> Option<bool> {
    match a {
        OscType::Bool(b) => Some(*b),
        OscType::String(s) => match s.trim().to_ascii_lowercase().as_str() {
            "1" | "true" | "on" | "yes" => Some(true),
            "0" | "false" | "off" | "no" => Some(false),
            _ => None,
        },
        other => num(other).map(|v| v >= 0.5),
    }
}

fn string(a: &OscType) -> Option<String> {
    match a {
        OscType::String(s) => Some(s.clone()),
        OscType::Int(i) => Some(i.to_string()),
        OscType::Long(l) => Some(l.to_string()),
        _ => None,
    }
}

fn seconds_to_us(s: f64) -> Option<TimeUs> {
    (s.is_finite() && (0.0..=MAX_FADE_S).contains(&s))
        .then(|| TimeUs((s * 1_000_000.0).round() as i64))
}

/// Optional argument `i` as seconds.
fn opt_secs(args: &[OscType], i: usize) -> Result<Option<TimeUs>, ()> {
    match args.get(i) {
        None | Some(OscType::Nil) => Ok(None),
        Some(a) => num(a).and_then(seconds_to_us).map(Some).ok_or(()),
    }
}

fn valid_segment(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= MAX_SEGMENT_LEN
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

fn looks_like_uuid(s: &str) -> bool {
    s.len() == 36
        && s.chars().enumerate().all(|(i, c)| match i {
            8 | 13 | 18 | 23 => c == '-',
            _ => c.is_ascii_hexdigit(),
        })
}

/// `{number}` segment → `CueRef`: UUID-shaped strings are ids, anything else a cue number.
/// Arbitrary ids can be addressed explicitly with `/cue/id/{id}/…`.
pub fn cue_ref(seg: &str) -> CueRef {
    if looks_like_uuid(seg) {
        CueRef::id(CueId::from_raw(seg))
    } else {
        CueRef::number(seg)
    }
}

fn parse_playlist_mode(s: &str) -> Option<PlaylistMode> {
    Some(match s {
        "sequential" => PlaylistMode::Sequential,
        "repeat_one" => PlaylistMode::RepeatOne,
        "repeat_all" => PlaylistMode::RepeatAll,
        "shuffle" => PlaylistMode::Shuffle,
        _ => return None,
    })
}

fn parse_run_mode(s: &str) -> Option<RunMode> {
    Some(match s {
        "manual" => RunMode::Manual,
        "semi_auto" => RunMode::SemiAuto,
        "auto" => RunMode::Auto,
        _ => return None,
    })
}

/// Translates one OSC message of the `/sd/v1/…` scheme into a command.
///
/// Arguments are converted leniently: numbers accept `i`, `f`, `h`, `d` (and numeric strings),
/// booleans accept `T`/`F`, numbers (`≥ 0.5` = on) and `true/false/on/off/1/0` strings.
/// Extra arguments are ignored. Fades are seconds in `0 ..= 3600`.
pub fn translate(address: &str, args: &[OscType]) -> Result<CommandPayload, OscError> {
    use CommandPayload as C;
    if address.len() > MAX_ADDRESS_LEN {
        return Err(OscError::TooLong);
    }
    let unknown = || OscError::UnknownAddress(address.to_owned());
    let rest = address.strip_prefix(PREFIX).ok_or_else(unknown)?;
    let rest = rest.strip_suffix('/').unwrap_or(rest);
    let parts: Vec<&str> = rest.split('/').skip(1).collect();
    if rest.is_empty() || !rest.starts_with('/') {
        return Err(unknown());
    }
    let bad = |expected: &'static str| OscError::BadArguments {
        address: address.to_owned(),
        expected,
    };
    let seg = |s: &str| -> Result<String, OscError> {
        if valid_segment(s) {
            Ok(s.to_owned())
        } else {
            Err(OscError::BadSegment(address.to_owned()))
        }
    };
    let fade = |i: usize| opt_secs(args, i).map_err(|_| bad("optional f fade_s in 0..=3600"));
    let flag = |i: usize| {
        args.get(i)
            .and_then(boolean)
            .ok_or_else(|| bad("i 0|1 (or T/F)"))
    };

    Ok(match parts.as_slice() {
        ["transport", "go"] => C::Go,
        ["transport", "pause"] => C::PauseAll,
        ["transport", "resume"] => C::ResumeAll,
        ["transport", "stop"] => C::StopAll { fade_us: fade(0)? },
        ["transport", "panic"] => C::Panic {
            hard: match args.first() {
                None => false,
                Some(a) => boolean(a).ok_or_else(|| bad("optional i hard"))?,
            },
        },
        ["transport", "next"] => C::StandbyNext,
        ["transport", "prev"] => C::StandbyPrev,

        ["cue", "id", id, verb] => {
            cue_verb(CueRef::id(CueId::from_raw(seg(id)?)), verb, args, address)?
        }
        ["cue", "number", n, verb] => cue_verb(CueRef::number(&seg(n)?), verb, args, address)?,
        ["cue", n, verb] => cue_verb(cue_ref(&seg(n)?), verb, args, address)?,

        ["player", name, verb] => {
            let target = seg(name)?;
            match *verb {
                "play" => C::PlayerPlay {
                    target,
                    playlist: None,
                    item: None,
                },
                "pause" => C::PlayerPause {
                    target,
                    fade_us: fade(0)?,
                },
                "resume" => C::PlayerResume { target },
                "stop" => C::PlayerStop {
                    target,
                    fade_us: fade(0)?,
                    hard: false,
                },
                "next" => C::PlayerNext { target, mode: None },
                "prev" => C::PlayerPrev { target, mode: None },
                "mode" => {
                    let mode = args
                        .first()
                        .and_then(string)
                        .as_deref()
                        .and_then(parse_playlist_mode)
                        .ok_or_else(|| bad("s sequential|repeat_one|repeat_all|shuffle"))?;
                    C::PlayerMode {
                        target,
                        playlist: None,
                        mode,
                    }
                }
                _ => return Err(unknown()),
            }
        }
        ["player", name, "queue", "add"] => {
            let item = args
                .first()
                .and_then(string)
                .filter(|s| valid_segment(s))
                .ok_or_else(|| bad("s item_id (or i)"))?;
            let next = match args.get(1) {
                None => false,
                Some(a) => boolean(a).ok_or_else(|| bad("optional i next"))?,
            };
            C::QueueAdd {
                target: seg(name)?,
                item: PlaylistItemId::from_raw(item),
                next,
            }
        }
        ["player", name, "queue", "clear"] => C::QueueClear { target: seg(name)? },

        ["bus", name, "gain"] => {
            let db = args.first().and_then(num).ok_or_else(|| bad("f db"))?;
            let ramp_us = opt_secs(args, 1).map_err(|_| bad("f db [f ramp_s]"))?;
            C::BusGain {
                target: seg(name)?,
                db: db.clamp(-200.0, 40.0) as f32,
                ramp_us,
            }
        }
        ["bus", name, "mute"] => C::BusMute {
            target: seg(name)?,
            on: flag(0)?,
        },
        ["bus", name, "solo"] => C::BusSolo {
            target: seg(name)?,
            on: flag(0)?,
        },

        ["screen", name, "blackout"] => C::ScreenBlackout {
            target: seg(name)?,
            on: flag(0)?,
            fade_us: fade(1)?,
        },
        ["screen", name, "freeze"] => C::ScreenFreeze {
            target: seg(name)?,
            on: flag(0)?,
        },
        ["screen", name, "testpattern"] => C::ScreenTestPattern {
            target: seg(name)?,
            on: flag(0)?,
        },
        ["screen", name, "layer", layer, "opacity"] => {
            let v = args.first().and_then(num).ok_or_else(|| bad("f 0..1"))?;
            C::LayerOpacity {
                screen: seg(name)?,
                layer: seg(layer)?,
                value: v.clamp(0.0, 1.0) as f32,
                fade_us: fade(1)?,
            }
        }

        ["doc", name, verb] => {
            let target = seg(name)?;
            let opt_flag = |i: usize| match args.get(i) {
                None => Ok(None),
                Some(a) => boolean(a).map(Some).ok_or_else(|| bad("optional i 0|1")),
            };
            match *verb {
                "next" => C::DocNext { target },
                "prev" => C::DocPrev { target },
                "first" => C::DocFirst { target },
                "last" => C::DocLast { target },
                "goto" => {
                    let p = args.first().and_then(num).ok_or_else(|| bad("i page"))?;
                    if !(0.0..=f64::from(u32::MAX)).contains(&p) {
                        return Err(bad("i page ≥ 0"));
                    }
                    C::DocGoto {
                        target,
                        page: p as u32,
                    }
                }
                "black" => C::DocBlack {
                    target,
                    on: opt_flag(0)?,
                },
                "white" => C::DocWhite {
                    target,
                    on: opt_flag(0)?,
                },
                _ => return Err(unknown()),
            }
        }

        // No dedicated command kind yet → named action (ActionRegistry, TRG-02).
        ["board", name, "column", col, "launch"] => C::Action {
            name: "board.column.launch".to_owned(),
            args: serde_json::json!({ "board": seg(name)?, "column": seg(col)? }),
        },

        ["show", "mode"] => {
            let mode = args
                .first()
                .and_then(string)
                .as_deref()
                .and_then(parse_run_mode)
                .ok_or_else(|| bad("s manual|semi_auto|auto"))?;
            C::SetRunMode { mode }
        }
        _ => return Err(unknown()),
    })
}

fn cue_verb(
    cue: CueRef,
    verb: &str,
    args: &[OscType],
    address: &str,
) -> Result<CommandPayload, OscError> {
    use CommandPayload as C;
    Ok(match verb {
        "start" => C::CueStart { cue },
        "stop" => C::CueStop {
            cue,
            fade_us: opt_secs(args, 0).map_err(|_| OscError::BadArguments {
                address: address.to_owned(),
                expected: "optional f fade_s in 0..=3600",
            })?,
            hard: false,
        },
        "pause" => C::CuePause { cue },
        "resume" => C::CueResume { cue },
        "arm" => C::CueArm { cue },
        "disarm" => C::CueDisarm { cue },
        "goto" => C::CueGoto { cue },
        _ => return Err(OscError::UnknownAddress(address.to_owned())),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use CommandPayload as C;
    use OscType::*;

    fn s(v: &str) -> OscType {
        String(v.to_owned())
    }
    fn t(name: &str) -> std::string::String {
        name.to_owned()
    }

    /// Appendix C, row by row: (address, args, expected command).
    #[test]
    fn ctl_10_ctl_11_appendix_c_table() {
        let uuid = "01890a5d-ac96-774b-bcce-b302099a8057";
        let uuid_addr = format!("/sd/v1/cue/{uuid}/start");
        let cases: Vec<(&str, Vec<OscType>, CommandPayload)> = vec![
            ("/sd/v1/transport/go", vec![], C::Go),
            ("/sd/v1/transport/go/", vec![], C::Go),
            ("/sd/v1/transport/pause", vec![], C::PauseAll),
            ("/sd/v1/transport/resume", vec![], C::ResumeAll),
            (
                "/sd/v1/transport/stop",
                vec![],
                C::StopAll { fade_us: None },
            ),
            (
                "/sd/v1/transport/stop",
                vec![Float(2.5)],
                C::StopAll {
                    fade_us: Some(TimeUs::from_millis(2500)),
                },
            ),
            (
                "/sd/v1/transport/stop",
                vec![Int(3)],
                C::StopAll {
                    fade_us: Some(TimeUs::from_secs(3)),
                },
            ),
            ("/sd/v1/transport/panic", vec![], C::Panic { hard: false }),
            (
                "/sd/v1/transport/panic",
                vec![Int(1)],
                C::Panic { hard: true },
            ),
            (
                "/sd/v1/transport/panic",
                vec![Bool(false)],
                C::Panic { hard: false },
            ),
            ("/sd/v1/transport/next", vec![], C::StandbyNext),
            ("/sd/v1/transport/prev", vec![], C::StandbyPrev),
            (
                "/sd/v1/cue/12/start",
                vec![],
                C::CueStart {
                    cue: CueRef::number("12"),
                },
            ),
            (
                "/sd/v1/cue/1.5/start",
                vec![],
                C::CueStart {
                    cue: CueRef::number("1.5"),
                },
            ),
            (
                uuid_addr.as_str(),
                vec![],
                C::CueStart {
                    cue: CueRef::id(CueId::from_raw(uuid)),
                },
            ),
            (
                "/sd/v1/cue/id/intro-cue/start",
                vec![],
                C::CueStart {
                    cue: CueRef::id(CueId::from_raw("intro-cue")),
                },
            ),
            (
                "/sd/v1/cue/number/7/goto",
                vec![],
                C::CueGoto {
                    cue: CueRef::number("7"),
                },
            ),
            (
                "/sd/v1/cue/12/stop",
                vec![],
                C::CueStop {
                    cue: CueRef::number("12"),
                    fade_us: None,
                    hard: false,
                },
            ),
            (
                "/sd/v1/cue/12/stop",
                vec![Float(1.0)],
                C::CueStop {
                    cue: CueRef::number("12"),
                    fade_us: Some(TimeUs::from_secs(1)),
                    hard: false,
                },
            ),
            (
                "/sd/v1/cue/12/pause",
                vec![],
                C::CuePause {
                    cue: CueRef::number("12"),
                },
            ),
            (
                "/sd/v1/cue/12/resume",
                vec![],
                C::CueResume {
                    cue: CueRef::number("12"),
                },
            ),
            (
                "/sd/v1/cue/12/arm",
                vec![],
                C::CueArm {
                    cue: CueRef::number("12"),
                },
            ),
            (
                "/sd/v1/cue/12/disarm",
                vec![],
                C::CueDisarm {
                    cue: CueRef::number("12"),
                },
            ),
            (
                "/sd/v1/cue/12/goto",
                vec![],
                C::CueGoto {
                    cue: CueRef::number("12"),
                },
            ),
            (
                "/sd/v1/player/main/play",
                vec![],
                C::PlayerPlay {
                    target: t("main"),
                    playlist: None,
                    item: None,
                },
            ),
            (
                "/sd/v1/player/main/pause",
                vec![Float(2.0)],
                C::PlayerPause {
                    target: t("main"),
                    fade_us: Some(TimeUs::from_secs(2)),
                },
            ),
            (
                "/sd/v1/player/main/resume",
                vec![],
                C::PlayerResume { target: t("main") },
            ),
            (
                "/sd/v1/player/main/stop",
                vec![],
                C::PlayerStop {
                    target: t("main"),
                    fade_us: None,
                    hard: false,
                },
            ),
            (
                "/sd/v1/player/main/next",
                vec![],
                C::PlayerNext {
                    target: t("main"),
                    mode: None,
                },
            ),
            (
                "/sd/v1/player/main/prev",
                vec![],
                C::PlayerPrev {
                    target: t("main"),
                    mode: None,
                },
            ),
            (
                "/sd/v1/player/main/mode",
                vec![s("shuffle")],
                C::PlayerMode {
                    target: t("main"),
                    playlist: None,
                    mode: PlaylistMode::Shuffle,
                },
            ),
            (
                "/sd/v1/player/main/mode",
                vec![s("repeat_one")],
                C::PlayerMode {
                    target: t("main"),
                    playlist: None,
                    mode: PlaylistMode::RepeatOne,
                },
            ),
            (
                "/sd/v1/player/main/queue/add",
                vec![s("item-1")],
                C::QueueAdd {
                    target: t("main"),
                    item: PlaylistItemId::from_raw("item-1"),
                    next: false,
                },
            ),
            (
                "/sd/v1/player/main/queue/add",
                vec![Int(42), Bool(true)],
                C::QueueAdd {
                    target: t("main"),
                    item: PlaylistItemId::from_raw("42"),
                    next: true,
                },
            ),
            (
                "/sd/v1/player/main/queue/clear",
                vec![],
                C::QueueClear { target: t("main") },
            ),
            (
                "/sd/v1/bus/music/gain",
                vec![Float(-6.0)],
                C::BusGain {
                    target: t("music"),
                    db: -6.0,
                    ramp_us: None,
                },
            ),
            (
                "/sd/v1/bus/music/gain",
                vec![Int(-3), Float(0.5)],
                C::BusGain {
                    target: t("music"),
                    db: -3.0,
                    ramp_us: Some(TimeUs::from_millis(500)),
                },
            ),
            (
                "/sd/v1/bus/music/mute",
                vec![Int(1)],
                C::BusMute {
                    target: t("music"),
                    on: true,
                },
            ),
            (
                "/sd/v1/bus/music/mute",
                vec![Bool(false)],
                C::BusMute {
                    target: t("music"),
                    on: false,
                },
            ),
            (
                "/sd/v1/bus/sfx/solo",
                vec![s("on")],
                C::BusSolo {
                    target: t("sfx"),
                    on: true,
                },
            ),
            (
                "/sd/v1/screen/main/blackout",
                vec![Int(1)],
                C::ScreenBlackout {
                    target: t("main"),
                    on: true,
                    fade_us: None,
                },
            ),
            (
                "/sd/v1/screen/main/blackout",
                vec![Int(1), Float(1.5)],
                C::ScreenBlackout {
                    target: t("main"),
                    on: true,
                    fade_us: Some(TimeUs::from_millis(1500)),
                },
            ),
            (
                "/sd/v1/screen/main/freeze",
                vec![Bool(true)],
                C::ScreenFreeze {
                    target: t("main"),
                    on: true,
                },
            ),
            (
                "/sd/v1/screen/main/testpattern",
                vec![Int(0)],
                C::ScreenTestPattern {
                    target: t("main"),
                    on: false,
                },
            ),
            (
                "/sd/v1/screen/main/layer/2/opacity",
                vec![Float(0.25)],
                C::LayerOpacity {
                    screen: t("main"),
                    layer: t("2"),
                    value: 0.25,
                    fade_us: None,
                },
            ),
            (
                "/sd/v1/screen/main/layer/top/opacity",
                vec![Float(7.0), Float(1.0)],
                C::LayerOpacity {
                    screen: t("main"),
                    layer: t("top"),
                    value: 1.0,
                    fade_us: Some(TimeUs::from_secs(1)),
                },
            ),
            (
                "/sd/v1/doc/presenter/next",
                vec![],
                C::DocNext {
                    target: t("presenter"),
                },
            ),
            (
                "/sd/v1/doc/presenter/prev",
                vec![],
                C::DocPrev {
                    target: t("presenter"),
                },
            ),
            (
                "/sd/v1/doc/slides/first",
                vec![],
                C::DocFirst {
                    target: t("slides"),
                },
            ),
            (
                "/sd/v1/doc/slides/last",
                vec![],
                C::DocLast {
                    target: t("slides"),
                },
            ),
            (
                "/sd/v1/doc/slides/goto",
                vec![Int(5)],
                C::DocGoto {
                    target: t("slides"),
                    page: 5,
                },
            ),
            (
                "/sd/v1/doc/presenter/black",
                vec![Int(1)],
                C::DocBlack {
                    target: t("presenter"),
                    on: Some(true),
                },
            ),
            (
                "/sd/v1/doc/presenter/black",
                vec![],
                C::DocBlack {
                    target: t("presenter"),
                    on: None,
                },
            ),
            (
                "/sd/v1/doc/presenter/white",
                vec![Bool(false)],
                C::DocWhite {
                    target: t("presenter"),
                    on: Some(false),
                },
            ),
            (
                "/sd/v1/board/main/column/3/launch",
                vec![],
                C::Action {
                    name: t("board.column.launch"),
                    args: serde_json::json!({"board": "main", "column": "3"}),
                },
            ),
            (
                "/sd/v1/show/mode",
                vec![s("manual")],
                C::SetRunMode {
                    mode: RunMode::Manual,
                },
            ),
            (
                "/sd/v1/show/mode",
                vec![s("semi_auto")],
                C::SetRunMode {
                    mode: RunMode::SemiAuto,
                },
            ),
            (
                "/sd/v1/show/mode",
                vec![s("auto")],
                C::SetRunMode {
                    mode: RunMode::Auto,
                },
            ),
        ];
        for (addr, args, want) in cases {
            assert_eq!(translate(addr, &args), Ok(want), "{addr} {args:?}");
        }
    }

    #[test]
    fn ctl_10_errors_never_panic() {
        let unknown = [
            "/sd/v1",
            "/sd/v1/",
            "/sd/v2/transport/go",
            "/transport/go",
            "/sd/v1/transport/explode",
            "/sd/v1/cue/12/launch",
            "/sd/v1/player/main/dance",
            "/sd/v1/doc/x/zoom",
            "",
            "sd/v1/transport/go",
        ];
        for a in unknown {
            assert!(
                matches!(translate(a, &[]), Err(OscError::UnknownAddress(_))),
                "{a}"
            );
        }
        let bad_args: Vec<(&str, Vec<OscType>)> = vec![
            ("/sd/v1/bus/music/gain", vec![]),
            ("/sd/v1/bus/music/gain", vec![Float(f32::NAN)]),
            ("/sd/v1/bus/music/gain", vec![s("loud")]),
            ("/sd/v1/bus/music/mute", vec![]),
            ("/sd/v1/transport/stop", vec![Float(-1.0)]),
            ("/sd/v1/transport/stop", vec![Float(1e9)]),
            ("/sd/v1/transport/panic", vec![s("maybe")]),
            ("/sd/v1/show/mode", vec![s("turbo")]),
            ("/sd/v1/show/mode", vec![]),
            ("/sd/v1/player/main/mode", vec![Int(1)]),
            ("/sd/v1/doc/x/goto", vec![Int(-1)]),
            ("/sd/v1/doc/x/goto", vec![]),
            ("/sd/v1/player/main/queue/add", vec![]),
            ("/sd/v1/screen/main/layer/1/opacity", vec![]),
        ];
        for (a, args) in bad_args {
            assert!(
                matches!(translate(a, &args), Err(OscError::BadArguments { .. })),
                "{a} {args:?}"
            );
        }
        assert!(matches!(
            translate("/sd/v1/bus/mu sic/gain", &[Float(1.0)]),
            Err(OscError::BadSegment(_))
        ));
        assert!(matches!(
            translate("/sd/v1/cue//start", &[]),
            Err(OscError::BadSegment(_))
        ));
        let long = format!("/sd/v1/cue/{}/start", "1".repeat(600));
        assert_eq!(translate(&long, &[]), Err(OscError::TooLong));
        let long_seg = format!("/sd/v1/cue/{}/start", "1".repeat(200));
        assert!(matches!(
            translate(&long_seg, &[]),
            Err(OscError::BadSegment(_))
        ));
    }

    #[test]
    fn gain_is_clamped() {
        assert_eq!(
            translate("/sd/v1/bus/m/gain", &[Double(1e6)]),
            Ok(C::BusGain {
                target: t("m"),
                db: 40.0,
                ramp_us: None
            })
        );
    }

    proptest::proptest! {
        #[test]
        fn never_panics_on_arbitrary_addresses(addr in "\\PC{0,80}", i in proptest::num::i32::ANY, f in proptest::num::f32::ANY) {
            let _ = translate(&addr, &[Int(i), Float(f)]);
            let _ = translate(&format!("/sd/v1/{addr}"), &[Float(f)]);
        }
    }
}
