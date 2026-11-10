//! Structural validation of a document (used by `sd-cli validate`, pre-show checklist and the
//! loader). Never fails hard: returns a list of issues.

use std::collections::HashSet;

use serde::Serialize;

use crate::cue::Cue;
use crate::document::Document;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    Warning,
    Error,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Issue {
    pub severity: Severity,
    /// JSON-pointer-like location, e.g. `sequences/Main/cue 3`.
    pub location: String,
    pub message: String,
}

fn issue(severity: Severity, location: impl Into<String>, message: impl Into<String>) -> Issue {
    Issue {
        severity,
        location: location.into(),
        message: message.into(),
    }
}

/// Checks: non-empty / unique ids, dangling asset references, a single Master bus, sane
/// screen sizes, playlists referencing existing assets.
pub fn validate(doc: &Document, known_cue_kinds: &dyn Fn(&str) -> bool) -> Vec<Issue> {
    let mut out = Vec::new();
    let mut ids: HashSet<String> = HashSet::new();
    let mut check_id = |out: &mut Vec<Issue>, id: &str, loc: &str| {
        if id.is_empty() {
            out.push(issue(Severity::Error, loc, "empty id"));
        } else if !ids.insert(id.to_owned()) {
            out.push(issue(Severity::Error, loc, format!("duplicate id `{id}`")));
        }
    };

    if doc.project.schema_version > crate::SCHEMA_VERSION {
        out.push(issue(
            Severity::Warning,
            "show.json",
            format!(
                "project schema v{} is newer than this app (v{}); opened read-only",
                doc.project.schema_version,
                crate::SCHEMA_VERSION
            ),
        ));
    }

    for a in &doc.library.assets {
        check_id(
            &mut out,
            a.id.as_str(),
            &format!("library/{}", a.display_name()),
        );
        if a.media_ref.path_rel.contains('\\') {
            out.push(issue(
                Severity::Error,
                format!("library/{}", a.display_name()),
                "path must use forward slashes (DAT-05)",
            ));
        }
    }

    let masters = doc
        .buses
        .buses
        .iter()
        .filter(|b| b.parent.is_none())
        .count();
    if masters != 1 {
        out.push(issue(
            Severity::Error,
            "buses.json",
            format!("expected exactly one Master bus, found {masters}"),
        ));
    }
    for b in &doc.buses.buses {
        check_id(&mut out, b.id.as_str(), &format!("buses/{}", b.name));
        if let Some(p) = &b.parent {
            if !doc.buses.buses.iter().any(|x| &x.id == p) {
                out.push(issue(
                    Severity::Error,
                    format!("buses/{}", b.name),
                    format!("parent bus `{p}` not found"),
                ));
            }
        }
    }

    for p in &doc.players {
        check_id(&mut out, p.id.as_str(), &format!("players/{}", p.name));
        if doc.buses.by_name_or_id(&p.bus).is_none() {
            out.push(issue(
                Severity::Error,
                format!("players/{}", p.name),
                format!("bus `{}` not found", p.bus),
            ));
        }
        for pl in &p.playlists {
            check_id(
                &mut out,
                pl.id.as_str(),
                &format!("players/{}/{}", p.name, pl.name),
            );
            for it in &pl.items {
                check_id(
                    &mut out,
                    it.id.as_str(),
                    &format!("players/{}/{}/item", p.name, pl.name),
                );
                if doc.asset(&it.asset).is_none() {
                    out.push(issue(
                        Severity::Error,
                        format!("players/{}/{}", p.name, pl.name),
                        format!("item references missing asset `{}`", it.asset),
                    ));
                }
            }
        }
    }

    for s in &doc.screens {
        check_id(&mut out, s.id.as_str(), &format!("screens/{}", s.name));
        if s.width == 0 || s.height == 0 || s.width > 16_384 || s.height > 16_384 {
            out.push(issue(
                Severity::Error,
                format!("screens/{}", s.name),
                "invalid resolution",
            ));
        }
        if ![24, 25, 30, 50, 60].contains(&s.fps) {
            out.push(issue(
                Severity::Warning,
                format!("screens/{}", s.name),
                format!("unusual frame rate {}", s.fps),
            ));
        }
        for l in &s.layers {
            check_id(
                &mut out,
                l.id.as_str(),
                &format!("screens/{}/{}", s.name, l.name),
            );
        }
    }
    for o in &doc.outputs.outputs {
        check_id(&mut out, o.id.as_str(), &format!("outputs/{}", o.name));
    }

    for seq in &doc.sequences {
        check_id(
            &mut out,
            seq.id.as_str(),
            &format!("sequences/{}", seq.name),
        );
        let mut numbers = HashSet::new();
        for c in seq.all_cues() {
            let loc = format!("sequences/{}/cue {}", seq.name, cue_label(c));
            check_id(&mut out, c.id.as_str(), &loc);
            if !c.number.is_empty() && !numbers.insert(c.number.clone()) {
                out.push(issue(
                    Severity::Warning,
                    &loc,
                    format!("duplicate cue number `{}`", c.number),
                ));
            }
            if !known_cue_kinds(&c.kind) {
                out.push(issue(
                    Severity::Warning,
                    &loc,
                    format!(
                        "unknown cue kind `{}` (plugin missing?) — kept as is",
                        c.kind
                    ),
                ));
            }
            if let Some(asset) = c.params.get("asset").and_then(|v| v.as_str()) {
                if !doc.library.assets.iter().any(|a| a.id.as_str() == asset) {
                    out.push(issue(
                        Severity::Error,
                        &loc,
                        format!("references missing asset `{asset}`"),
                    ));
                }
            }
        }
    }

    for m in &doc.mappings.mappings {
        check_id(&mut out, m.id.as_str(), "mappings.json");
    }
    for tl in &doc.timelines {
        let loc = format!("timelines/{}", tl.name);
        check_id(&mut out, tl.id.as_str(), &loc);
        for t in &tl.tracks {
            check_id(&mut out, t.id.as_str(), &format!("{loc}/{}", t.name));
            for c in &t.clips {
                check_id(&mut out, c.id.as_str(), &format!("{loc}/{}/clip", t.name));
            }
        }
        for m in &tl.markers {
            check_id(&mut out, m.id.as_str(), &format!("{loc}/marker {}", m.name));
        }
        validate_timeline(doc, tl, &mut out);
    }
    out
}

/// TL-01..03 structural rules of one timeline (ids are checked by the caller).
fn validate_timeline(doc: &Document, tl: &crate::timeline::Timeline, out: &mut Vec<Issue>) {
    use crate::timeline::{MarkerAction, TrackKind};
    let loc = format!("timelines/{}", tl.name);
    if tl.fps == 0 || tl.fps > 240 {
        out.push(issue(
            Severity::Error,
            &loc,
            format!("invalid fps {}", tl.fps),
        ));
    }
    for t in &tl.tracks {
        let tloc = format!("{loc}/{}", t.name);
        let mut prev_end = None;
        for c in &t.clips {
            if c.start_us.0 < 0 || c.duration_us.0 < 0 {
                out.push(issue(
                    Severity::Error,
                    &tloc,
                    "clip with negative start or length",
                ));
            }
            if prev_end.is_some_and(|e| c.start_us < e) {
                out.push(issue(
                    Severity::Error,
                    &tloc,
                    format!(
                        "clips overlap or are out of order at {}",
                        c.start_us.display()
                    ),
                ));
            }
            prev_end = Some(c.end());
            if let Some(a) = &c.asset {
                if doc.asset(a).is_none() {
                    out.push(issue(
                        Severity::Error,
                        &tloc,
                        format!("clip references missing asset `{a}`"),
                    ));
                }
            } else if matches!(t.kind, TrackKind::Audio | TrackKind::Media) {
                out.push(issue(
                    Severity::Error,
                    &tloc,
                    "audio/media clip without an asset",
                ));
            }
            if t.kind == TrackKind::Document && c.asset.is_none() && c.page.is_none() {
                out.push(issue(
                    Severity::Warning,
                    &tloc,
                    "document event without asset or page",
                ));
            }
        }
        if t.kind == TrackKind::Automation && t.target.is_none() && !t.keyframes.is_empty() {
            out.push(issue(
                Severity::Warning,
                &tloc,
                "automation track without a target",
            ));
        }
        if t.keyframes.windows(2).any(|w| w[1].t_us < w[0].t_us) {
            out.push(issue(
                Severity::Error,
                &tloc,
                "keyframes are not sorted by time",
            ));
        }
        for k in &t.keyframes {
            if let crate::timeline::Interp::Bezier { x1, x2, .. } = k.interp {
                if !(0.0..=1.0).contains(&x1) || !(0.0..=1.0).contains(&x2) {
                    out.push(issue(
                        Severity::Error,
                        &tloc,
                        "bezier x1/x2 must be within 0..1",
                    ));
                }
            }
        }
    }
    for m in &tl.markers {
        let mloc = format!("{loc}/marker {}", m.name);
        match &m.action {
            MarkerAction::Jump { to } if tl.marker(to).is_none() => out.push(issue(
                Severity::Error,
                &mloc,
                format!("jump target marker `{to}` not found"),
            )),
            MarkerAction::Loop { end_us, .. } if *end_us <= m.t_us => out.push(issue(
                Severity::Error,
                &mloc,
                "loop region must end after its start",
            )),
            _ => {}
        }
    }
}

fn cue_label(c: &Cue) -> String {
    if c.number.is_empty() {
        c.name.clone()
    } else {
        format!("{} «{}»", c.number, c.name)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cue::{Cue, kinds};
    use std::sync::Arc;

    #[test]
    fn default_document_is_valid() {
        let d = Document::new_default("t", "2026-01-01T00:00:00Z", "0.1.0");
        let issues = validate(&d, &|_| true);
        assert!(issues.is_empty(), "{issues:?}");
    }

    #[test]
    fn detects_missing_asset_and_unknown_kind() {
        let mut d = Document::new_default("t", "2026-01-01T00:00:00Z", "0.1.0");
        let seq = Arc::make_mut(&mut d.sequences[0]);
        seq.children
            .push(Cue::new(kinds::AUDIO, "a").with_params(serde_json::json!({"asset":"nope"})));
        seq.children.push(Cue::new("dmx.scene", "d"));
        let issues = validate(&d, &|k| k != "dmx.scene");
        assert!(issues.iter().any(|i| i.message.contains("missing asset")));
        assert!(
            issues
                .iter()
                .any(|i| i.message.contains("unknown cue kind"))
        );
    }

    #[test]
    fn tl_01_validation_detects_overlaps_missing_assets_and_bad_markers() {
        use crate::time::TimeUs;
        use crate::timeline::*;
        let mut d = Document::new_default("t", "2026-01-01T00:00:00Z", "0.1.0");
        let mut tl = Timeline::new("T");
        let mut a = Track::new(TrackKind::Audio, "A");
        a.clips.push(
            Clip::new(TimeUs(0), TimeUs(10)).with_asset(crate::ids::AssetId::from_raw("nope")),
        );
        a.clips.push(Clip::new(TimeUs(5), TimeUs(10)));
        tl.tracks.push(a);
        tl.markers.push(Marker::new(
            TimeUs(3),
            "j",
            MarkerAction::Jump {
                to: MarkerId::from_raw("missing"),
            },
        ));
        tl.markers.push(Marker::new(
            TimeUs(3),
            "l",
            MarkerAction::Loop {
                end_us: TimeUs(2),
                times: None,
            },
        ));
        d.timelines.push(Arc::new(tl));
        let msgs: Vec<String> = validate(&d, &|_| true)
            .into_iter()
            .map(|i| i.message)
            .collect();
        for want in [
            "overlap",
            "missing asset",
            "without an asset",
            "jump target",
            "loop region",
        ] {
            assert!(msgs.iter().any(|m| m.contains(want)), "{want}: {msgs:?}");
        }
    }
}
