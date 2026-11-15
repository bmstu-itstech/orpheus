//! Screens workspace gestures → commands (VID-01/02/04/10/16, P-4). Pure builders over a
//! document snapshot, unit tested. Layers and mappings live inside `Screen`, so every layer or
//! mapping edit is one `screen.update` (one undo step); edits touching several entities are an
//! `edit.batch`.
//!
//! Entry point: [`screen_op`]`(doc, op, args)`; `args` is the JSON object sent by QML.

use serde_json::{Value, json};

use sd_model::cue::{Cue, kinds};
use sd_model::entities::{
    BlendMode, FitMode, Layer, Output, OutputKind, Rect, Screen, ScreenMapping,
};
use sd_model::ids::{AssetId, OutputId, ScreenId};
use sd_model::{CommandPayload, Document};

/// Canvas edge limit (same as the video engine).
const MAX_EDGE: u64 = 8192;

fn arg<'a>(a: &'a Value, k: &str) -> Result<&'a str, String> {
    a.get(k)
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| format!("`{k}` is required"))
}

fn screen<'a>(doc: &'a Document, a: &Value) -> Result<&'a Screen, String> {
    let key = arg(a, "screen")?;
    doc.screen(key)
        .map(|s| &**s)
        .ok_or_else(|| format!("screen {key} not found"))
}

fn layer_index(s: &Screen, a: &Value) -> Result<usize, String> {
    let key = arg(a, "layer")?;
    s.layers
        .iter()
        .position(|l| l.id.as_str() == key || l.name == key)
        .ok_or_else(|| format!("layer {key} not found"))
}

fn output<'a>(doc: &'a Document, a: &Value) -> Result<&'a Output, String> {
    let key = arg(a, "output")?;
    doc.outputs
        .outputs
        .iter()
        .find(|o| o.id.as_str() == key || o.name == key)
        .ok_or_else(|| format!("output {key} not found"))
}

fn f32_arg(a: &Value, k: &str) -> Option<f32> {
    a.get(k)
        .and_then(|v| {
            v.as_f64().or_else(|| {
                v.as_str()
                    .and_then(|s| s.trim().replace(',', ".").parse::<f64>().ok())
            })
        })
        .filter(|f| f.is_finite())
        .map(|f| f as f32)
}

fn u32_arg(a: &Value, k: &str) -> Option<u64> {
    a.get(k).and_then(|v| {
        v.as_u64()
            .or_else(|| v.as_f64().filter(|f| *f >= 0.0).map(|f| f.round() as u64))
            .or_else(|| v.as_str().and_then(|s| s.trim().parse().ok()))
    })
}

fn size_arg(a: &Value, k: &str) -> Result<Option<u32>, String> {
    match u32_arg(a, k) {
        None if a.get(k).is_some() => Err(format!("`{k}` must be a number")),
        None => Ok(None),
        Some(v) if (1..=MAX_EDGE).contains(&v) => Ok(Some(v as u32)),
        Some(_) => Err(format!("resolution must be 1…{MAX_EDGE} pixels")),
    }
}

fn is_color(s: &str) -> bool {
    let h = s.strip_prefix('#').unwrap_or("");
    matches!(h.len(), 6 | 8) && h.chars().all(|c| c.is_ascii_hexdigit())
}

/// A name `<base> N` not used yet.
fn unique_name(base: &str, taken: &[&str]) -> String {
    (1..)
        .map(|n| format!("{base} {n}"))
        .find(|n| !taken.contains(&n.as_str()))
        .unwrap_or_else(|| base.to_owned())
}

fn update(s: Screen) -> CommandPayload {
    CommandPayload::ScreenUpdate { screen: s }
}

/// Every gesture of the Screens workspace. `op`:
///
/// * `screen.add` `{name?, width?, height?, fps?}` — 1920×1080@30 with two layers by default;
/// * `screen.set` `{screen, name?, width?, height?, fps?, background?}`;
/// * `screen.remove` `{screen}`;
/// * `layer.add` `{screen, name?}` — on top; `layer.remove` `{screen, layer}`;
/// * `layer.set` `{screen, layer, name?, opacity?, blend?, fit?, x?, y?, scaleX?, scaleY?,
///   rotation?, anchorX?, anchorY?, independent?}` (nothing changed → no command); the
///   interactive transform editor sends this too (one per live step, grouped into one undo
///   record per gesture by the bridge);
/// * `layer.nudge` `{screen, layer, dx, dy}` — move by canvas pixels (arrow keys);
/// * `layer.resetTransform` `{screen, layer}` — position 0, scale 1, rotation 0;
/// * `layer.move` `{screen, layer, index}` — `index` 0 = bottom;
/// * `output.add` `{name?, deviceId?, screen?}` — a display output, mapped to `screen`;
/// * `output.set` `{output, name?, deviceId?, enabled?}`; `output.remove` `{output}`;
/// * `output.map` `{output, screen}` — `screen` empty = not mapped;
/// * `cue.fromLayer` `{screen, layer, asset, loop?, fadeUs?}` — a `media` cue appended to the
///   Cue List that plays `asset` on that layer.
pub fn screen_op(doc: &Document, op: &str, a: &Value) -> Result<Vec<CommandPayload>, String> {
    Ok(match op {
        "screen.add" => {
            let taken: Vec<&str> = doc.screens.iter().map(|s| s.name.as_str()).collect();
            let name = a
                .get("name")
                .and_then(Value::as_str)
                .filter(|n| !n.trim().is_empty())
                .map_or_else(|| unique_name("Screen", &taken), |n| n.trim().to_owned());
            let w = size_arg(a, "width")?.unwrap_or(1920);
            let h = size_arg(a, "height")?.unwrap_or(1080);
            let fps = u32_arg(a, "fps").unwrap_or(30).clamp(1, 240) as u32;
            let mut s = Screen::new(&name, w, h, fps);
            s.layers.push(Layer::new("Layer 1"));
            s.layers.push(Layer::new("Layer 2"));
            vec![CommandPayload::ScreenAdd { screen: s }]
        }
        "screen.set" => {
            let mut s = screen(doc, a)?.clone();
            let before = s.clone();
            if let Some(n) = a.get("name").and_then(Value::as_str) {
                let n = n.trim();
                if n.is_empty() {
                    return Err("the name must not be empty".into());
                }
                s.name = n.to_owned();
            }
            if let Some(w) = size_arg(a, "width")? {
                s.width = w;
            }
            if let Some(h) = size_arg(a, "height")? {
                s.height = h;
            }
            if let Some(f) = u32_arg(a, "fps") {
                s.fps = f.clamp(1, 240) as u32;
            }
            if let Some(c) = a.get("background").and_then(Value::as_str) {
                let c = c.trim();
                if !is_color(c) {
                    return Err(format!("`{c}` is not a colour (#rrggbb)"));
                }
                s.background = c.to_lowercase();
            }
            if s == before {
                return Ok(Vec::new());
            }
            vec![update(s)]
        }
        "screen.remove" => vec![CommandPayload::ScreenRemove {
            id: screen(doc, a)?.id.clone(),
        }],
        "layer.add" => {
            let mut s = screen(doc, a)?.clone();
            let taken: Vec<&str> = s.layers.iter().map(|l| l.name.as_str()).collect();
            let name = a
                .get("name")
                .and_then(Value::as_str)
                .filter(|n| !n.trim().is_empty())
                .map_or_else(|| unique_name("Layer", &taken), |n| n.trim().to_owned());
            s.layers.push(Layer::new(&name));
            vec![update(s)]
        }
        "layer.remove" => {
            let mut s = screen(doc, a)?.clone();
            let i = layer_index(&s, a)?;
            let layer_id = s.layers[i].id.to_string();
            s.layers.remove(i);
            vec![
                CommandPayload::LayerClear {
                    screen: s.id.to_string(),
                    layer: layer_id,
                    fade_us: None,
                },
                update(s),
            ]
        }
        "layer.duplicate" => {
            let mut s = screen(doc, a)?.clone();
            let i = layer_index(&s, a)?;
            let src = &s.layers[i];
            let mut clone = src.clone();
            clone.id = sd_model::ids::LayerId::new();
            let taken: Vec<&str> = s.layers.iter().map(|l| l.name.as_str()).collect();
            clone.name = unique_name(&format!("{} (Copy)", src.name), &taken);
            s.layers.insert(i + 1, clone);
            vec![update(s)]
        }
        "layer.set" => {
            let mut s = screen(doc, a)?.clone();
            let i = layer_index(&s, a)?;
            let before = s.layers[i].clone();
            let l = &mut s.layers[i];
            if let Some(n) = a.get("name").and_then(Value::as_str) {
                let n = n.trim();
                if n.is_empty() {
                    return Err("the name must not be empty".into());
                }
                l.name = n.to_owned();
            }
            if let Some(o) = f32_arg(a, "opacity") {
                l.opacity = (o.clamp(0.0, 1.0) * 1000.0).round() / 1000.0;
            }
            if let Some(b) = a.get("blend") {
                l.blend = serde_json::from_value::<BlendMode>(b.clone())
                    .map_err(|_| format!("unknown blend mode {b}"))?;
            }
            if let Some(f) = a.get("fit") {
                l.transform.fit = serde_json::from_value::<FitMode>(f.clone())
                    .map_err(|_| format!("unknown fit mode {f}"))?;
            }
            let t = &mut l.transform;
            for (k, field) in [
                ("x", &mut t.x),
                ("y", &mut t.y),
                ("scaleX", &mut t.scale_x),
                ("scaleY", &mut t.scale_y),
                ("rotation", &mut t.rotation_deg),
                ("anchorX", &mut t.anchor_x),
                ("anchorY", &mut t.anchor_y),
            ] {
                if let Some(v) = f32_arg(a, k) {
                    *field = v;
                }
            }
            t.scale_x = t.scale_x.clamp(0.0, 100.0);
            t.scale_y = t.scale_y.clamp(0.0, 100.0);
            t.anchor_x = t.anchor_x.clamp(0.0, 1.0);
            t.anchor_y = t.anchor_y.clamp(0.0, 1.0);
            if let Some(v) = a.get("independent").and_then(Value::as_bool) {
                l.independent = v;
            }
            if s.layers[i] == before {
                return Ok(Vec::new());
            }
            vec![update(s)]
        }
        "layer.nudge" => {
            let mut s = screen(doc, a)?.clone();
            let i = layer_index(&s, a)?;
            let (dx, dy) = (
                f32_arg(a, "dx").unwrap_or(0.0),
                f32_arg(a, "dy").unwrap_or(0.0),
            );
            if dx == 0.0 && dy == 0.0 {
                return Ok(Vec::new());
            }
            let t = &mut s.layers[i].transform;
            t.x = ((t.x + dx) * 100.0).round() / 100.0;
            t.y = ((t.y + dy) * 100.0).round() / 100.0;
            vec![update(s)]
        }
        "layer.resetTransform" => {
            let mut s = screen(doc, a)?.clone();
            let i = layer_index(&s, a)?;
            let t = crate::transform_edit::reset(&s.layers[i].transform);
            if t == s.layers[i].transform {
                return Ok(Vec::new());
            }
            s.layers[i].transform = t;
            vec![update(s)]
        }
        "layer.move" => {
            let mut s = screen(doc, a)?.clone();
            let i = layer_index(&s, a)?;
            let to = u32_arg(a, "index").ok_or("`index` is required")? as usize;
            let to = to.min(s.layers.len().saturating_sub(1));
            if to == i {
                return Ok(Vec::new());
            }
            let l = s.layers.remove(i);
            s.layers.insert(to, l);
            vec![update(s)]
        }
        "output.add" => {
            let taken: Vec<&str> = doc
                .outputs
                .outputs
                .iter()
                .map(|o| o.name.as_str())
                .collect();
            let name = a
                .get("name")
                .and_then(Value::as_str)
                .filter(|n| !n.trim().is_empty())
                .map_or_else(|| unique_name("Display", &taken), |n| n.trim().to_owned());
            let out = Output {
                id: OutputId::new(),
                kind: OutputKind::Display,
                device_id: a
                    .get("deviceId")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned(),
                name,
                latency_ms: 0.0,
                enabled: true,
                fallback_to_default: false,
                extra: Default::default(),
            };
            let id = out.id.clone();
            let mut cmds = vec![CommandPayload::OutputAdd { output: out }];
            let target = match a.get("screen").and_then(Value::as_str) {
                Some(k) if !k.is_empty() => Some(
                    doc.screen(k)
                        .ok_or_else(|| format!("screen {k} not found"))?
                        .id
                        .clone(),
                ),
                Some(_) => None,
                None => doc.screens.first().map(|s| s.id.clone()),
            };
            cmds.extend(map_commands(doc, &id, target.as_ref()));
            batch("add output", cmds)
        }
        "output.set" => {
            let mut o = output(doc, a)?.clone();
            let before = o.clone();
            if let Some(n) = a.get("name").and_then(Value::as_str) {
                let n = n.trim();
                if n.is_empty() {
                    return Err("the name must not be empty".into());
                }
                o.name = n.to_owned();
            }
            if let Some(d) = a.get("deviceId").and_then(Value::as_str) {
                o.device_id = d.to_owned();
            }
            if let Some(e) = a.get("enabled").and_then(Value::as_bool) {
                o.enabled = e;
            }
            if o == before {
                return Ok(Vec::new());
            }
            vec![CommandPayload::OutputUpdate { output: o }]
        }
        "output.remove" => {
            let o = output(doc, a)?;
            let mut cmds = map_commands(doc, &o.id, None);
            cmds.push(CommandPayload::OutputRemove { id: o.id.clone() });
            batch("remove output", cmds)
        }
        "output.map" => {
            let o = output(doc, a)?;
            let target = match a.get("screen").and_then(Value::as_str) {
                Some(k) if !k.is_empty() => Some(
                    doc.screen(k)
                        .ok_or_else(|| format!("screen {k} not found"))?
                        .id
                        .clone(),
                ),
                _ => None,
            };
            batch("map output", map_commands(doc, &o.id, target.as_ref()))
        }
        "cue.fromLayer" => {
            let s = screen(doc, a)?;
            let i = layer_index(s, a)?;
            let asset_id = AssetId::from_raw(arg(a, "asset")?);
            let asset = doc
                .asset(&asset_id)
                .ok_or_else(|| format!("asset {} not found", asset_id.as_str()))?;
            let fade = a.get("fadeUs").and_then(Value::as_i64).unwrap_or(0).max(0);
            let mut params = json!({
                "asset": asset_id.as_str(),
                "screen": s.id.as_str(),
                "layer": s.layers[i].id.as_str(),
            });
            if fade > 0 {
                params["transition"] = json!({"kind": "dissolve", "duration_us": fade});
            }
            if a.get("loop").and_then(Value::as_bool) == Some(true) {
                params["loop"] = json!("forever");
            }
            let name = asset
                .display_name()
                .rsplit_once('.')
                .map_or(asset.display_name(), |(n, _)| n);
            let seq = crate::cue_lists::current(doc)
                .ok_or_else(|| "the project has no Cue List".to_owned())?;
            let cue = Cue::new(kinds::MEDIA, name)
                .with_number(&crate::actions::next_number(doc))
                .with_params(params);
            vec![CommandPayload::CueInsert {
                sequence: seq.id.clone(),
                parent: None,
                index: None,
                cue,
            }]
        }
        other => return Err(format!("unknown screen action `{other}`")),
    })
}

fn batch(label: &str, cmds: Vec<CommandPayload>) -> Vec<CommandPayload> {
    match cmds.len() {
        0 => Vec::new(),
        1 => cmds,
        _ => vec![CommandPayload::Batch {
            label: label.to_owned(),
            commands: cmds,
        }],
    }
}

/// VID-04: map `output` to `target` only (P0: one screen per output; default full-frame Fit
/// mapping), removing it from every other screen.
fn map_commands(
    doc: &Document,
    output: &OutputId,
    target: Option<&ScreenId>,
) -> Vec<CommandPayload> {
    let mut cmds = Vec::new();
    for s in &doc.screens {
        let has = s.mappings.iter().any(|m| &m.output == output);
        let want = target == Some(&s.id);
        if has == want {
            continue;
        }
        let mut n = (**s).clone();
        if want {
            n.mappings.push(ScreenMapping {
                output: output.clone(),
                src: Rect::UNIT,
                dst: Rect::UNIT,
                fit: FitMode::Fit,
                warp: None,
            });
        } else {
            n.mappings.retain(|m| &m.output != output);
        }
        cmds.push(update(n));
    }
    cmds
}

/// Mean luma (0…255) and share of non-black pixels of an RGBA8 image (preview diagnostics).
pub fn image_stats(rgba: &[u8]) -> (f64, f64) {
    let n = rgba.len() / 4;
    if n == 0 {
        return (0.0, 0.0);
    }
    let (mut sum, mut lit) = (0.0f64, 0usize);
    for p in rgba.chunks_exact(4) {
        let y = 0.2126 * f64::from(p[0]) + 0.7152 * f64::from(p[1]) + 0.0722 * f64::from(p[2]);
        sum += y;
        if y > 16.0 {
            lit += 1;
        }
    }
    (sum / n as f64, lit as f64 / n as f64)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;
    use sd_model::entities::{Asset, AssetKind, MediaRef};

    fn doc() -> Document {
        let mut d = Document::new_default("T", "2026-01-01T00:00:00Z", "0.1.0");
        std::sync::Arc::make_mut(&mut d.library).assets.push(Asset {
            id: AssetId::from_raw("clip"),
            kind: AssetKind::Video,
            name: None,
            media_ref: MediaRef {
                path_rel: "media/clip.mp4".into(),
                ..Default::default()
            },
            probe: Default::default(),
            tags: vec![],
            extra: Default::default(),
        });
        d
    }

    /// Apply the screen/output commands of `cmds` to `d` (enough for chained tests).
    fn apply(d: &mut Document, cmds: Vec<CommandPayload>) {
        for c in cmds {
            match c {
                CommandPayload::Batch { commands, .. } => apply(d, commands),
                CommandPayload::ScreenAdd { screen } => d.screens.push(screen.into()),
                CommandPayload::ScreenUpdate { screen } => {
                    let i = d.screens.iter().position(|s| s.id == screen.id).unwrap();
                    d.screens[i] = screen.into();
                }
                CommandPayload::OutputAdd { output } => std::sync::Arc::make_mut(&mut d.outputs)
                    .outputs
                    .push(output),
                CommandPayload::OutputUpdate { output } => {
                    let o = std::sync::Arc::make_mut(&mut d.outputs);
                    let i = o.outputs.iter().position(|x| x.id == output.id).unwrap();
                    o.outputs[i] = output;
                }
                CommandPayload::OutputRemove { id } => {
                    std::sync::Arc::make_mut(&mut d.outputs)
                        .outputs
                        .retain(|o| o.id != id);
                }
                CommandPayload::LayerClear { .. } => {}
                other => panic!("unexpected {other:?}"),
            }
        }
    }

    fn run(d: &mut Document, op: &str, a: &Value) {
        let c = screen_op(d, op, a).unwrap();
        apply(d, c);
    }

    fn sid(d: &Document) -> String {
        d.screens[0].id.as_str().to_owned()
    }

    #[test]
    fn vid_01_add_and_edit_screen() {
        let mut d = doc();
        let c = screen_op(
            &d,
            "screen.add",
            &json!({"width": 1280, "height": 720, "fps": 25}),
        )
        .unwrap();
        apply(&mut d, c);
        let s = d.screens.last().unwrap();
        assert_eq!((s.width, s.height, s.fps), (1280, 720, 25));
        assert_eq!(s.name, "Screen 1");
        assert_eq!(s.layers.len(), 2);
        let id = s.id.as_str().to_owned();
        let c = screen_op(
            &d,
            "screen.set",
            &json!({"screen": id, "name": "LED", "width": "3840", "height": 2160, "background": "#10AA20"}),
        )
        .unwrap();
        apply(&mut d, c);
        let s = d.screens.last().unwrap();
        assert_eq!((s.name.as_str(), s.width, s.height), ("LED", 3840, 2160));
        assert_eq!(s.background, "#10aa20");
        assert!(screen_op(&d, "screen.set", &json!({"screen": id, "width": 0})).is_err());
        assert!(
            screen_op(
                &d,
                "screen.set",
                &json!({"screen": id, "background": "red"})
            )
            .is_err()
        );
        assert!(
            screen_op(&d, "screen.set", &json!({"screen": id, "name": "LED"}))
                .unwrap()
                .is_empty(),
            "no change → no command (no empty undo step)"
        );
        let c = screen_op(&d, "screen.remove", &json!({"screen": id})).unwrap();
        assert!(matches!(c[0], CommandPayload::ScreenRemove { .. }));
    }

    #[test]
    fn vid_10_layer_add_set_move_remove() {
        let mut d = doc();
        let s = sid(&d);
        run(&mut d, "layer.add", &json!({"screen": s}));
        let names: Vec<_> = d.screens[0].layers.iter().map(|l| l.name.clone()).collect();
        assert_eq!(names, ["Layer 1", "Layer 2", "Layer 3"], "new layer on top");
        let top = d.screens[0].layers[2].id.as_str().to_owned();
        run(
            &mut d,
            "layer.set",
            &json!({"screen": s, "layer": top, "opacity": 0.4567, "blend": "add",
                        "fit": "fill", "x": "12,5", "scaleX": 2, "rotation": 90, "name": "FX",
                        "independent": true}),
        );
        let l = &d.screens[0].layers[2];
        assert_eq!(l.name, "FX");
        assert_eq!(l.opacity, 0.457);
        assert_eq!(l.blend, BlendMode::Add);
        assert_eq!(l.transform.fit, FitMode::Fill);
        assert_eq!((l.transform.x, l.transform.scale_x), (12.5, 2.0));
        assert_eq!(l.transform.rotation_deg, 90.0);
        assert!(l.independent);
        assert!(
            screen_op(
                &d,
                "layer.set",
                &json!({"screen": s, "layer": top, "blend": "weird"})
            )
            .is_err()
        );
        assert!(
            screen_op(
                &d,
                "layer.set",
                &json!({"screen": s, "layer": top, "opacity": 0.457})
            )
            .unwrap()
            .is_empty()
        );
        run(
            &mut d,
            "layer.move",
            &json!({"screen": s, "layer": top, "index": 0}),
        );
        assert_eq!(d.screens[0].layers[0].name, "FX");
        run(&mut d, "layer.remove", &json!({"screen": s, "layer": "FX"}));
        assert_eq!(d.screens[0].layers.len(), 2);
        assert!(screen_op(&d, "layer.remove", &json!({"screen": s, "layer": "nope"})).is_err());
    }

    #[test]
    fn vid_10_layer_nudge_reset_and_anchor() {
        let mut d = doc();
        let s = sid(&d);
        let l = d.screens[0].layers[0].id.as_str().to_owned();
        run(
            &mut d,
            "layer.nudge",
            &json!({"screen": s, "layer": l, "dx": 10, "dy": -1}),
        );
        run(
            &mut d,
            "layer.nudge",
            &json!({"screen": s, "layer": l, "dx": 0.1}),
        );
        let t = &d.screens[0].layers[0].transform;
        assert_eq!((t.x, t.y), (10.1, -1.0));
        assert!(
            screen_op(&d, "layer.nudge", &json!({"screen": s, "layer": l}))
                .unwrap()
                .is_empty()
        );
        run(
            &mut d,
            "layer.set",
            &json!({"screen": s, "layer": l, "scaleX": 0.5, "rotation": 45,
                    "anchorX": 0, "anchorY": 7}),
        );
        let t = &d.screens[0].layers[0].transform;
        assert_eq!(
            (t.anchor_x, t.anchor_y),
            (0.0, 1.0),
            "anchor clamped to 0…1"
        );
        run(
            &mut d,
            "layer.resetTransform",
            &json!({"screen": s, "layer": l}),
        );
        let t = &d.screens[0].layers[0].transform;
        assert_eq!(
            (t.x, t.y, t.scale_x, t.scale_y, t.rotation_deg),
            (0.0, 0.0, 1.0, 1.0, 0.0)
        );
        assert_eq!(t.anchor_x, 0.0, "anchor kept");
        assert!(
            screen_op(
                &d,
                "layer.resetTransform",
                &json!({"screen": s, "layer": l})
            )
            .unwrap()
            .is_empty(),
            "already reset → no undo step"
        );
    }

    #[test]
    fn vid_02_vid_04_outputs_add_map_disable_remove() {
        let mut d = doc();
        run(&mut d, "screen.add", &json!({"name": "Second"}));
        let (s1, s2) = (sid(&d), d.screens[1].id.as_str().to_owned());
        run(&mut d, "output.add", &json!({"deviceId": "DELL U2720Q"}));
        let o = d.outputs.outputs[0].clone();
        assert_eq!(o.kind, OutputKind::Display);
        assert_eq!(
            (o.name.as_str(), o.device_id.as_str()),
            ("Display 1", "DELL U2720Q")
        );
        assert_eq!(
            d.screens[0].mappings[0].output, o.id,
            "mapped to the first screen"
        );
        let oid = o.id.as_str().to_owned();
        run(&mut d, "output.map", &json!({"output": oid, "screen": s2}));
        assert!(
            d.screens[0].mappings.is_empty(),
            "one screen per output (P0)"
        );
        assert_eq!(d.screens[1].mappings.len(), 1);
        run(
            &mut d,
            "output.set",
            &json!({"output": oid, "enabled": false, "name": "Proj"}),
        );
        assert!(!d.outputs.outputs[0].enabled);
        assert_eq!(d.outputs.outputs[0].name, "Proj");
        run(&mut d, "output.map", &json!({"output": oid, "screen": ""}));
        assert!(d.screens.iter().all(|s| s.mappings.is_empty()));
        run(&mut d, "output.map", &json!({"output": oid, "screen": s1}));
        run(&mut d, "output.remove", &json!({"output": oid}));
        assert!(d.outputs.outputs.is_empty());
        assert!(
            d.screens.iter().all(|s| s.mappings.is_empty()),
            "mappings removed with the output"
        );
    }

    #[test]
    fn vid_06_preview_stats() {
        assert_eq!(image_stats(&[]), (0.0, 0.0));
        let (m, lit) = image_stats(&[0, 0, 0, 255, 255, 255, 255, 255]);
        assert!((m - 127.5).abs() < 0.01);
        assert_eq!(lit, 0.5);
    }

    #[test]
    fn vid_11_cue_from_layer_targets_the_layer_by_id() {
        let d = doc();
        let s = &d.screens[0];
        let asset = d.library.assets[0].id.as_str().to_owned();
        let c = screen_op(
            &d,
            "cue.fromLayer",
            &json!({"screen": s.id.as_str(), "layer": s.layers[1].id.as_str(),
                    "asset": asset, "loop": true, "fadeUs": 500000}),
        )
        .unwrap();
        let CommandPayload::CueInsert { cue, .. } = &c[0] else {
            panic!("{c:?}")
        };
        assert_eq!(cue.kind, kinds::MEDIA);
        assert_eq!(cue.name, "clip");
        assert_eq!(cue.params["layer"], s.layers[1].id.as_str());
        assert_eq!(cue.params["screen"], s.id.as_str());
        assert_eq!(cue.params["loop"], "forever");
        assert_eq!(cue.params["transition"]["kind"], "dissolve");
    }
}
