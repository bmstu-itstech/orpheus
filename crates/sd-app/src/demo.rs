//! A ready-to-run demo show for first launch (UI-13: the wizard and the welcome screen offer
//! it), `sd-cli demo <path>` and manual testing (`cargo xtask run` with no arguments opens it).
//!
//! Generated, not checked in: three sine-tone WAVs, an optional test video (only when `ffmpeg`
//! is on PATH), a player playlist and a Cue List that exercises player / fade / audio / memo /
//! media cues; plus a 4-slide PDF deck with document cues when a PDF renderer (PDFium or the
//! poppler fallback, ADR 0010) is available.

use std::path::Path;
use std::process::{Command, Stdio};

use anyhow::{Context, Result};
use sd_storage::project::{
    FileMap, SaveOptions, document_to_value, save_project, value_to_document,
};
use serde_json::{Value, json};

mod slides;

/// Writes `media/slides.pdf` if a PDF renderer is available. Returns whether it was created.
fn demo_slides(media: &Path) -> bool {
    let mut cfg = sd_docs::DocsConfig::new(std::env::temp_dir().join("orpheus-docs"));
    cfg.poppler_path = crate::shell::load_settings().poppler_path;
    if let Err(e) = sd_docs::detect_pdf_renderer(&cfg) {
        tracing::info!(error = %e, "no PDF renderer: the demo has no slides");
        return false;
    }
    std::fs::write(media.join("slides.pdf"), slides::slides_pdf()).is_ok()
}

/// Interleaved stereo 16-bit PCM WAV with a sine tone and short fade in/out.
fn sine_wav(freq: f32, seconds: f32, gain: f32) -> Vec<u8> {
    const RATE: u32 = 48_000;
    let frames = (RATE as f32 * seconds) as u32;
    let data_len = frames * 4;
    let mut b = Vec::with_capacity(44 + data_len as usize);
    b.extend_from_slice(b"RIFF");
    b.extend_from_slice(&(36 + data_len).to_le_bytes());
    b.extend_from_slice(b"WAVEfmt ");
    b.extend_from_slice(&16u32.to_le_bytes());
    b.extend_from_slice(&1u16.to_le_bytes()); // PCM
    b.extend_from_slice(&2u16.to_le_bytes()); // channels
    b.extend_from_slice(&RATE.to_le_bytes());
    b.extend_from_slice(&(RATE * 4).to_le_bytes());
    b.extend_from_slice(&4u16.to_le_bytes());
    b.extend_from_slice(&16u16.to_le_bytes());
    b.extend_from_slice(b"data");
    b.extend_from_slice(&data_len.to_le_bytes());
    let ramp = RATE as f32 * 0.05;
    for i in 0..frames {
        let t = i as f32 / RATE as f32;
        let edge = (i as f32 / ramp).min((frames - i) as f32 / ramp).min(1.0);
        let s = (t * freq * std::f32::consts::TAU).sin() * gain * edge;
        let v = (s.clamp(-1.0, 1.0) * 32767.0).round() as i16;
        b.extend_from_slice(&v.to_le_bytes());
        b.extend_from_slice(&v.to_le_bytes());
    }
    b
}

/// 20 s 1280×720 test video via ffmpeg, if available, with a sound track: a short 880 Hz
/// beep at the start of every second (VID-40 — the sound plays through the audio engine on
/// the Master bus; the beeps make A/V sync easy to judge). Returns whether it was created.
fn test_video(path: &Path) -> bool {
    Command::new("ffmpeg")
        .args([
            "-loglevel",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            "testsrc2=size=1280x720:rate=30:duration=20",
            "-f",
            "lavfi",
            "-i",
            "aevalsrc=exprs='0.25*sin(2*PI*880*t)*lt(mod(t,1),0.1)':s=48000:d=20",
            "-pix_fmt",
            "yuv420p",
            "-c:v",
            "libx264",
            "-preset",
            "veryfast",
            "-c:a",
            "aac",
            "-b:a",
            "128k",
            "-shortest",
        ])
        .arg(path)
        .stdin(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

fn asset(id: &str, kind: &str, file: &str) -> Value {
    json!({ "id": id, "kind": kind, "name": file,
            "media_ref": { "path_rel": format!("media/{file}"), "size": 0, "sha256": null },
            "probe": {} })
}

fn cue(id: &str, number: &str, name: &str, kind: &str, params: Value) -> Value {
    json!({ "id": id, "number": number, "name": name, "kind": kind, "params": params,
            "continue_mode": "none", "enabled": true })
}

/// Creates the demo project at `root` (must not exist or be empty).
pub fn create_demo(root: &Path, name: &str) -> Result<bool> {
    let loaded = sd_storage::create_project(root, name)
        .with_context(|| format!("creating {}", root.display()))?;
    let media = root.join("media");
    std::fs::create_dir_all(&media).with_context(|| format!("creating {}", media.display()))?;
    for (file, freq, secs, gain) in [
        ("music1.wav", 440.0, 30.0, 0.25),
        ("music2.wav", 523.25, 30.0, 0.25),
        ("jingle.wav", 880.0, 2.5, 0.35),
    ] {
        let p = media.join(file);
        std::fs::write(&p, sine_wav(freq, secs, gain))
            .with_context(|| format!("writing {}", p.display()))?;
    }
    let has_video = test_video(&media.join("test720.mp4"));

    let mut v = document_to_value(&loaded.document)?;
    let mut assets = vec![
        asset("music1", "audio", "music1.wav"),
        asset("music2", "audio", "music2.wav"),
        asset("jingle", "audio", "jingle.wav"),
    ];
    if has_video {
        assets.push(asset("video", "video", "test720.mp4"));
        // One display output fed by the main screen, so the video has somewhere to go.
        v["outputs"]["outputs"] = json!([{ "id": "out-1", "kind": "display", "device_id": "",
                                          "name": "Проектор", "enabled": true }]);
        v["screens"][0]["mappings"] = json!([{ "output": "out-1" }]);
    }
    let has_slides = demo_slides(&media);
    if has_slides {
        assets.push(asset("slides", "pdf", "slides.pdf"));
        if !has_video {
            v["outputs"]["outputs"] = json!([{ "id": "out-1", "kind": "display", "device_id": "",
                                              "name": "Проектор", "enabled": true }]);
            v["screens"][0]["mappings"] = json!([{ "output": "out-1" }]);
        }
    }
    v["library"]["assets"] = Value::Array(assets);
    v["players"][0]["playlists"][0]["items"] =
        json!([{ "id": "it1", "asset": "music1" }, { "id": "it2", "asset": "music2" }]);

    let mut fade = cue(
        "c2",
        "2",
        "Затухание музыки",
        "fade",
        json!({ "duration_us": 3_000_000, "stop_when_done": true,
                "target": { "bus": "Music" }, "to": -60.0 }),
    );
    fade["continue_mode"] = json!("auto_follow");
    let mut memo = cue("c4", "4", "Доклад (заметка)", "memo", json!({}));
    memo["hold"] = json!(true);
    let mut cues = Vec::new();
    if has_video {
        cues.push(cue(
            "c0",
            "0",
            "Тестовое видео",
            "media",
            json!({ "asset": "video", "screen": "Main", "loop": "forever" }),
        ));
    }
    cues.extend([
        cue(
            "c1",
            "1",
            "Музыка до начала",
            "player",
            json!({ "action": "play", "player": "Main" }),
        ),
        fade,
        cue(
            "c3",
            "3",
            "Джингл",
            "audio",
            json!({ "asset": "jingle", "bus": "Music" }),
        ),
        memo,
        cue(
            "c5",
            "5",
            "Фоновая музыка",
            "player",
            json!({ "action": "play", "player": "Main" }),
        ),
    ]);
    if has_slides {
        cues.extend([
            cue(
                "c6",
                "6",
                "Слайды (PDF)",
                "document",
                json!({ "asset": "slides", "screen": "Main", "layer": 2, "action": "open",
                        "page": 1, "on_end": "hold" }),
            ),
            cue(
                "c7",
                "7",
                "Следующий слайд",
                "document",
                json!({ "screen": "Main", "layer": 2, "action": "next" }),
            ),
        ]);
    }
    v["sequences"][0]["children"] = Value::Array(cues);

    let mut col1_children = vec![json!({
        "id": "b-cell-1-1",
        "number": "1.1",
        "name": "Фоновая музыка",
        "kind": "audio",
        "params": { "asset": "music1", "bus": "Music", "layer": "1" },
        "enabled": true,
        "continue_mode": "none",
        "children": []
    })];
    if has_slides {
        col1_children.push(json!({
            "id": "b-cell-1-2",
            "number": "1.2",
            "name": "Слайды интро",
            "kind": "document",
            "params": { "asset": "slides", "screen": "Main", "layer": "2", "action": "open" },
            "enabled": true,
            "continue_mode": "none",
            "children": []
        }));
    }

    let mut col2_children = Vec::new();
    if has_video {
        col2_children.push(json!({
            "id": "b-cell-2-1",
            "number": "2.1",
            "name": "Тестовое видео",
            "kind": "media",
            "params": { "asset": "video", "screen": "Main", "layer": "1", "loop": "forever" },
            "enabled": true,
            "continue_mode": "none",
            "children": []
        }));
    }
    col2_children.push(json!({
        "id": "b-cell-2-2",
        "number": "2.2",
        "name": "Таймер квиза 30с",
        "kind": "quiz.timer",
        "params": {
            "screen": "Main",
            "layer": "2",
            "duration_sec": 30,
            "text_color": "#ffcc00",
            "bg_color": "#181824ee",
            "show_bg": true,
            "font_style": "digital",
            "action": "start"
        },
        "enabled": true,
        "continue_mode": "none",
        "children": []
    }));

    let board_cols = vec![
        json!({
            "id": "b-col1",
            "number": "1",
            "name": "Интро",
            "kind": "board_column",
            "enabled": true,
            "continue_mode": "none",
            "children": col1_children,
        }),
        json!({
            "id": "b-col2",
            "number": "2",
            "name": "Сцена 1",
            "kind": "board_column",
            "enabled": true,
            "continue_mode": "none",
            "children": col2_children,
        }),
        json!({
            "id": "b-col3",
            "number": "3",
            "name": "Сцена 2",
            "kind": "board_column",
            "enabled": true,
            "continue_mode": "none",
            "children": [
                {
                    "id": "b-cell-3-1",
                    "number": "3.1",
                    "name": "Джингл",
                    "kind": "audio",
                    "params": { "asset": "jingle", "bus": "Music", "layer": "1" },
                    "enabled": true,
                    "continue_mode": "none",
                    "children": []
                }
            ]
        }),
    ];
    let board_seq = json!({
        "id": "seq-board",
        "kind": "board",
        "name": "Сетка сцен (Board)",
        "children": board_cols,
    });
    if let Some(arr) = v["sequences"].as_array_mut() {
        arr.push(board_seq);
    }

    let doc = value_to_document(v, root)?;
    let mut files = FileMap::default();
    save_project(root, &doc, &mut files, &SaveOptions::default())?;
    std::fs::write(root.join(".orpheus-demo"), b"Orpheus generated demo v1\n")?;
    Ok(has_video)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;

    #[test]
    fn demo_project_loads_and_validates() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("Demo.sdshow");
        create_demo(&root, "Demo").unwrap();
        let loaded = sd_storage::load_project(&root, &sd_storage::LoadOptions::new()).unwrap();
        assert!(loaded.document.sequences[0].children.len() >= 5);
        let reg = sd_core::registry::Registries::with_builtins();
        let issues = sd_model::validate::validate(&loaded.document, &|k| reg.cue_kinds.contains(k));
        assert!(
            !issues
                .iter()
                .any(|i| i.severity == sd_model::validate::Severity::Error),
            "{issues:?}"
        );
        assert!(root.join("media/jingle.wav").is_file());
    }

    #[test]
    fn vid_40_demo_video_has_a_sound_track() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("v.mp4");
        if !test_video(&p) {
            eprintln!("ffmpeg not available — skipping");
            return;
        }
        let info = sd_audio::probe(&p).unwrap();
        assert_eq!(info.sample_rate, 48_000);
        let d = info.duration.unwrap().as_secs_f64();
        assert!((d - 20.0).abs() < 0.1, "{d}");
    }
}
