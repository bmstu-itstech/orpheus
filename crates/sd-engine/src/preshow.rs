//! Pre-show checklist (§14.8): one button, green / yellow / red with "fix" hints.

use serde::Serialize;

use sd_model::Document;
use sd_model::cue::kinds;
use sd_model::entities::AssetKind;

use crate::MediaResolver;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Ok,
    Warning,
    Error,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CheckItem {
    /// Requirement id, e.g. `PRE-01`.
    pub id: &'static str,
    pub status: Status,
    pub title: String,
    pub detail: String,
    /// Command palette action that fixes it (UI shows a "Fix" button).
    pub fix: Option<String>,
}

/// A physical display as seen by the app.
#[derive(Debug, Clone, Default)]
pub struct DisplayInfo {
    pub name: String,
    pub present: bool,
    pub resolution: Option<(u32, u32)>,
}

/// Environment facts gathered by the app (devices, LibreOffice, plugins…).
#[derive(Debug, Clone, Default)]
pub struct Environment {
    pub audio_device_ok: bool,
    pub audio_device_name: String,
    pub sample_rate: u32,
    pub buffer_frames: u32,
    pub displays: Vec<DisplayInfo>,
    pub libreoffice: Option<String>,
    /// Assets (PPTX) whose conversion is cached.
    pub converted_pptx: Vec<sd_model::ids::AssetId>,
    /// (plugin id, loaded & compatible, reason)
    pub plugins: Vec<(String, bool, String)>,
    pub known_cue_kind: Option<fn(&str) -> bool>,
}

fn item(
    id: &'static str,
    status: Status,
    title: &str,
    detail: impl Into<String>,
    fix: Option<&str>,
) -> CheckItem {
    CheckItem {
        id,
        status,
        title: title.to_owned(),
        detail: detail.into(),
        fix: fix.map(str::to_owned),
    }
}

/// Run all P0 checks (PRE-01..05).
pub fn run(doc: &Document, resolver: &dyn MediaResolver, env: &Environment) -> Vec<CheckItem> {
    let mut out = Vec::new();
    // PRE-01 files present; unknown cue kinds.
    let missing: Vec<String> = doc
        .library
        .assets
        .iter()
        .filter(|a| resolver.resolve(a).is_none())
        .map(|a| a.display_name().to_owned())
        .collect();
    out.push(if missing.is_empty() {
        item(
            "PRE-01",
            Status::Ok,
            "All media files found",
            format!("{} files", doc.library.assets.len()),
            None,
        )
    } else {
        item(
            "PRE-01",
            Status::Error,
            "Missing media files",
            missing.join(", "),
            Some("media.relink"),
        )
    });
    let builtin = [
        kinds::AUDIO,
        kinds::PLAYER,
        kinds::MEDIA,
        kinds::DOCUMENT,
        kinds::FADE,
        kinds::SCREEN,
        kinds::CONTROL,
        kinds::TRANSPORT,
        kinds::GROUP,
        kinds::WAIT,
        kinds::MEMO,
    ];
    let unknown: Vec<String> = doc
        .sequences
        .iter()
        .flat_map(|s| s.all_cues())
        .filter(|c| {
            !builtin.contains(&c.kind.as_str()) && !env.known_cue_kind.is_some_and(|f| f(&c.kind))
        })
        .map(|c| format!("{} «{}» ({})", c.number, c.name, c.kind))
        .collect();
    if !unknown.is_empty() {
        out.push(item(
            "PRE-01",
            Status::Error,
            "Cues of unknown kind (plugin missing)",
            unknown.join(", "),
            Some("plugins.open"),
        ));
    }
    // PRE-02 audio
    let ok_rate = (22_050..=192_000).contains(&env.sample_rate);
    let ok_buf = (64..=2048).contains(&env.buffer_frames);
    out.push(match (env.audio_device_ok, ok_rate && ok_buf) {
        (true, true) => item(
            "PRE-02",
            Status::Ok,
            "Audio device ready",
            format!(
                "{} · {} Hz · {} frames",
                env.audio_device_name, env.sample_rate, env.buffer_frames
            ),
            None,
        ),
        (true, false) => item(
            "PRE-02",
            Status::Warning,
            "Unusual audio settings",
            format!("{} Hz · {} frames", env.sample_rate, env.buffer_frames),
            Some("settings.audio"),
        ),
        (false, _) => item(
            "PRE-02",
            Status::Error,
            "Audio device unavailable",
            env.audio_device_name.clone(),
            Some("settings.audio"),
        ),
    });
    // PRE-03 displays
    for o in doc
        .outputs
        .outputs
        .iter()
        .filter(|o| o.enabled && o.kind == sd_model::entities::OutputKind::Display)
    {
        let found = env
            .displays
            .iter()
            .find(|d| d.name == o.name || d.name == o.device_id)
            .map(|d| (&d.name, d.present, &d.resolution));
        let st = match found {
            Some((_, true, res)) => {
                let screen = doc
                    .screens
                    .iter()
                    .find(|s| s.mappings.iter().any(|m| m.output == o.id));
                match (screen, res) {
                    (Some(s), Some((w, h))) if (s.width, s.height) != (*w, *h) => item(
                        "PRE-03",
                        Status::Warning,
                        "Resolution differs",
                        format!(
                            "{}: screen {}×{}, display {}×{}",
                            o.name, s.width, s.height, w, h
                        ),
                        Some("screens.mapping"),
                    ),
                    _ => item(
                        "PRE-03",
                        Status::Ok,
                        "Display output present",
                        o.name.clone(),
                        None,
                    ),
                }
            }
            _ => item(
                "PRE-03",
                Status::Error,
                "Display output missing",
                o.name.clone(),
                Some("settings.displays"),
            ),
        };
        out.push(st);
    }
    // PRE-04 PPTX
    let pptx: Vec<_> = doc
        .library
        .assets
        .iter()
        .filter(|a| a.kind == AssetKind::Pptx)
        .collect();
    if !pptx.is_empty() {
        if env.libreoffice.is_none() {
            out.push(item(
                "PRE-04",
                Status::Error,
                "LibreOffice not found",
                "Needed to convert PPTX",
                Some("settings.libreoffice"),
            ));
        }
        let pending: Vec<_> = pptx
            .iter()
            .filter(|a| !env.converted_pptx.contains(&a.id))
            .map(|a| a.display_name().to_owned())
            .collect();
        out.push(if pending.is_empty() {
            item(
                "PRE-04",
                Status::Ok,
                "Presentations converted",
                format!("{}", pptx.len()),
                None,
            )
        } else {
            item(
                "PRE-04",
                Status::Warning,
                "Presentations not converted yet",
                pending.join(", "),
                Some("docs.convert_all"),
            )
        });
    }
    // PRE-05 plugins
    for p in doc.project.plugins.iter().filter(|p| p.enabled) {
        let st = env.plugins.iter().find(|(id, _, _)| id == &p.id);
        out.push(match st {
            Some((_, true, _)) => item("PRE-05", Status::Ok, "Plugin loaded", p.id.clone(), None),
            Some((_, false, why)) => item(
                "PRE-05",
                Status::Error,
                "Plugin failed",
                format!("{}: {why}", p.id),
                Some("plugins.open"),
            ),
            None => item(
                "PRE-05",
                Status::Error,
                "Plugin missing",
                p.id.clone(),
                Some("plugins.open"),
            ),
        });
    }
    out
}

/// PRE-10: Auto mode must not start with critical errors unless confirmed.
pub fn may_start_auto(items: &[CheckItem], confirmed: bool) -> bool {
    confirmed || !items.iter().any(|i| i.status == Status::Error)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::FakeResolver;
    use sd_model::entities::{Asset, MediaRef, Probe};
    use std::sync::Arc;

    fn asset(kind: AssetKind, path: &str) -> Asset {
        Asset {
            id: sd_model::ids::AssetId::new(),
            kind,
            name: None,
            media_ref: MediaRef {
                path_rel: path.into(),
                ..Default::default()
            },
            probe: Probe::default(),
            tags: vec![],
            extra: Default::default(),
        }
    }

    #[test]
    fn pre_01_pre_02_pre_04_pre_10_checklist() {
        let mut d = Document::new_default("t", "2026-01-01T00:00:00Z", "0");
        let a = asset(AssetKind::Audio, "a.wav");
        let p = asset(AssetKind::Pptx, "talk.pptx");
        let missing = a.id.clone();
        Arc::make_mut(&mut d.library).assets.extend([a, p]);
        let resolver = FakeResolver {
            missing: vec![missing],
        };
        let env = Environment {
            audio_device_ok: true,
            audio_device_name: "Built-in".into(),
            sample_rate: 48_000,
            buffer_frames: 512,
            ..Default::default()
        };
        let items = run(&d, &resolver, &env);
        assert!(
            items.iter().any(|i| i.id == "PRE-01"
                && i.status == Status::Error
                && i.detail.contains("a.wav"))
        );
        assert!(
            items
                .iter()
                .any(|i| i.id == "PRE-02" && i.status == Status::Ok)
        );
        assert!(
            items
                .iter()
                .any(|i| i.id == "PRE-04" && i.title.contains("LibreOffice"))
        );
        assert!(!may_start_auto(&items, false));
        assert!(may_start_auto(&items, true));
    }
}

#[cfg(test)]
mod more_tests {
    use super::*;
    use crate::testing::FakeResolver;
    use sd_model::entities::{FitMode, Output, OutputKind, PluginRef, Rect, ScreenMapping};
    use std::sync::Arc;

    #[test]
    fn pre_03_display_missing_or_wrong_resolution_and_pre_05_plugins() {
        let mut d = Document::new_default("t", "2026-01-01T00:00:00Z", "0");
        let out = Output {
            id: sd_model::ids::OutputId::from_raw("o1"),
            kind: OutputKind::Display,
            device_id: "HDMI".into(),
            name: "Projector".into(),
            latency_ms: 0.0,
            enabled: true,
            fallback_to_default: false,
            extra: Default::default(),
        };
        Arc::make_mut(&mut d.outputs).outputs.push(out.clone());
        Arc::make_mut(&mut d.screens[0])
            .mappings
            .push(ScreenMapping {
                output: out.id.clone(),
                src: Rect::UNIT,
                dst: Rect::UNIT,
                fit: FitMode::Fit,
                warp: None,
            });
        Arc::make_mut(&mut d.project).plugins.push(PluginRef {
            id: "x.y".into(),
            version_req: "*".into(),
            enabled: true,
            config: serde_json::Value::Null,
            granted: vec![],
            extra: Default::default(),
        });
        let base = Environment {
            audio_device_ok: true,
            sample_rate: 48_000,
            buffer_frames: 512,
            ..Default::default()
        };
        let items = run(&d, &FakeResolver::default(), &base);
        assert!(
            items
                .iter()
                .any(|i| i.id == "PRE-03" && i.status == Status::Error),
            "missing display"
        );
        assert!(
            items
                .iter()
                .any(|i| i.id == "PRE-05" && i.status == Status::Error),
            "missing plugin"
        );
        let env = Environment {
            displays: vec![DisplayInfo {
                name: "Projector".into(),
                present: true,
                resolution: Some((1280, 720)),
            }],
            plugins: vec![("x.y".into(), true, String::new())],
            ..base
        };
        let items = run(&d, &FakeResolver::default(), &env);
        assert!(
            items
                .iter()
                .any(|i| i.id == "PRE-03" && i.status == Status::Warning),
            "resolution differs"
        );
        assert!(
            items
                .iter()
                .any(|i| i.id == "PRE-05" && i.status == Status::Ok)
        );
    }
}
