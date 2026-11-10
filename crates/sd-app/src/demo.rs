//! A ready-to-run demo show for first launch (UI-13: the wizard and the welcome screen offer
//! it), `sd-cli demo <path>` and manual testing (`cargo xtask run` with no arguments opens it).
//!
//! Generated, not checked in: three sine-tone WAVs, an optional test video (only when `ffmpeg`
//! is on PATH), a player playlist and a Cue List that exercises player / fade / audio / memo /
//! media cues.

use std::path::Path;
use std::process::{Command, Stdio};

use anyhow::{Context, Result};
use sd_storage::project::{
    FileMap, SaveOptions, document_to_value, save_project, value_to_document,
};
use serde_json::{Value, json};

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

/// 20 s 1280×720 test video via ffmpeg, if available. Returns whether it was created.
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
            "-pix_fmt",
            "yuv420p",
            "-c:v",
            "libx264",
            "-preset",
            "veryfast",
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
            json!({ "asset": "jingle", "bus": "SFX" }),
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
    v["sequences"][0]["children"] = Value::Array(cues);

    let doc = value_to_document(v, root)?;
    let mut files = FileMap::default();
    save_project(root, &doc, &mut files, &SaveOptions::default())?;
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
}
