//! Project folder load/save tests (DAT-01..04, PLG-15, NFR-07).

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::fs;
use std::path::Path;
use std::sync::Arc;
use std::time::Instant;

use sd_model::cue::{Cue, Sequence, SequenceKind, kinds};
use sd_model::entities::{Player, Screen};
use sd_model::{Document, SCHEMA_VERSION};
use sd_storage::project::{self, FileMap};
use sd_storage::{LoadOptions, Migrations, SaveOptions, StorageError, load_project, save_project};
use serde_json::{Value, json};

fn doc() -> Document {
    Document::new_default("Test show", "2026-11-09T20:00:00Z", "0.1.0")
}

fn save_new(root: &Path, d: &Document) -> FileMap {
    let mut files = FileMap::default();
    save_project(root, d, &mut files, &SaveOptions::default()).unwrap();
    files
}

fn read(root: &Path, rel: &str) -> String {
    fs::read_to_string(root.join(rel)).unwrap()
}

fn data_files(root: &Path) -> Vec<String> {
    let mut out = Vec::new();
    for e in walk(root) {
        let rel = e
            .strip_prefix(root)
            .unwrap()
            .to_string_lossy()
            .replace('\\', "/");
        if !rel.starts_with('.') {
            out.push(rel);
        }
    }
    out.sort();
    out
}

fn walk(dir: &Path) -> Vec<std::path::PathBuf> {
    let mut out = Vec::new();
    for e in fs::read_dir(dir).unwrap() {
        let p = e.unwrap().path();
        if p.is_dir() {
            if !p.file_name().unwrap().to_string_lossy().starts_with('.') {
                out.extend(walk(&p));
            }
        } else {
            out.push(p);
        }
    }
    out
}

#[test]
fn legacy_provider_strip_is_removed_but_operator_strip_survives() {
    let mut v = project::document_to_value(&doc()).unwrap();
    let buses = v["buses"]["buses"].as_array_mut().unwrap();
    let master = buses.iter().find(|b| b["parent"].is_null()).unwrap()["id"].clone();
    buses.push(json!({"id":"legacy-strip","name":"Яндекс Музыка · ЯМ","parent":master,"orpheusProvider":"org.orpheus.yandex-music"}));
    buses.push(json!({"id":"operator-strip","name":"Яндекс Музыка","parent":"legacy-strip"}));
    let loaded = project::value_to_document(v, Path::new(".")).unwrap();
    let result = project::document_to_value(&loaded).unwrap();
    let buses = result["buses"]["buses"].as_array().unwrap();
    assert!(!buses.iter().any(|b| b["id"] == "legacy-strip"));
    let kept = buses.iter().find(|b| b["id"] == "operator-strip").unwrap();
    assert_eq!(kept["parent"], master);
    assert_eq!(kept["name"], "Яндекс Музыка");
}

#[test]
fn dat_10_2_layout_matches_spec() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join("My.sdshow");
    let mut d = doc();
    d.plugin_settings
        .insert("org.orpheus.osc-bridge".into(), json!({"port": 53000}));
    save_new(&root, &d);
    assert_eq!(
        data_files(&root),
        vec![
            "buses.json",
            "library.json",
            "mappings.json",
            "outputs.json",
            "players/main.json",
            "plugins/org.orpheus.osc-bridge.json",
            "screens/main.json",
            "sequences/main.json",
            "show.json",
        ]
    );
    assert!(root.join(".gitignore").is_file());
}

#[test]
fn dat_01_deterministic_two_space_trailing_newline() {
    let t = tempfile::tempdir().unwrap();
    let d = doc();
    let (a, b) = (t.path().join("a"), t.path().join("b"));
    save_new(&a, &d);
    save_new(&b, &d);
    for f in data_files(&a) {
        let (x, y) = (read(&a, &f), read(&b, &f));
        assert_eq!(x, y, "{f} differs between two saves");
        assert!(x.ends_with("}\n"), "{f} must end with a newline");
        assert!(x.contains("\n  \""), "{f} must use 2-space indentation");
        assert!(!x.contains('\t') && !x.contains('\r'));
    }
}

#[test]
fn dat_01_save_load_save_is_byte_identical() {
    let t = tempfile::tempdir().unwrap();
    let (a, b) = (t.path().join("a"), t.path().join("b"));
    save_new(&a, &doc());
    let mut loaded = load_project(&a, &LoadOptions::new()).unwrap();
    save_project(
        &b,
        &loaded.document,
        &mut loaded.files,
        &SaveOptions::default(),
    )
    .unwrap();
    assert_eq!(data_files(&a), data_files(&b));
    for f in data_files(&a) {
        assert_eq!(read(&a, &f), read(&b, &f), "{f}");
    }
}

#[test]
fn dat_02_backups_rotate_and_keep_five() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join("p");
    let mut d = doc();
    let mut files = save_new(&root, &d);
    assert!(
        !root.join(".bak").exists(),
        "first save has nothing to back up"
    );
    for i in 0..7 {
        Arc::make_mut(&mut d.project).name = format!("v{i}");
        let r = save_project(&root, &d, &mut files, &SaveOptions::default()).unwrap();
        assert_eq!(
            r.written,
            vec!["show.json".to_owned()],
            "only the changed file is rewritten"
        );
        assert!(r.backup.is_some());
    }
    let slots: Vec<_> = (1..=6)
        .map(|n| root.join(".bak").join(n.to_string()).is_dir())
        .collect();
    assert_eq!(slots, vec![true, true, true, true, true, false]);
    // .bak/1 is the previous state and is itself a loadable project.
    let prev = load_project(&root.join(".bak/1"), &LoadOptions::new()).unwrap();
    assert_eq!(prev.document.project.name, "v5");
    let oldest = load_project(&root.join(".bak/5"), &LoadOptions::new()).unwrap();
    assert_eq!(oldest.document.project.name, "v1");
    // Unchanged save: no writes, no backup.
    let r = save_project(&root, &d, &mut files, &SaveOptions::default()).unwrap();
    assert!(r.written.is_empty() && r.backup.is_none());
}

#[test]
fn deleted_entities_lose_their_files_and_names_are_sticky() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join("p");
    let mut d = doc();
    d.players.push(Arc::new(Player::new("Jingles", "SFX")));
    d.screens
        .push(Arc::new(Screen::new("LED wall", 1920, 1080, 50)));
    d.sequences.push(Arc::new(Sequence::new(
        "Основной сценарий",
        SequenceKind::CueList,
    )));
    let mut files = save_new(&root, &d);
    assert!(root.join("players/jingles.json").is_file());
    assert!(root.join("screens/led-wall.json").is_file());
    let cyr = d.sequences[1].id.to_string();
    assert!(
        root.join(format!("sequences/{cyr}.json")).is_file(),
        "non-latin name → id file name"
    );

    // Rename keeps the file; delete removes it.
    Arc::make_mut(&mut d.players[1]).name = "Stingers".into();
    d.screens.pop();
    let r = save_project(&root, &d, &mut files, &SaveOptions::default()).unwrap();
    assert!(root.join("players/jingles.json").is_file());
    assert!(!root.join("players/stingers.json").exists());
    assert_eq!(r.removed, vec!["screens/led-wall.json".to_owned()]);
    assert!(!root.join("screens/led-wall.json").exists());

    // Reload keeps names too.
    let mut loaded = load_project(&root, &LoadOptions::new()).unwrap();
    assert_eq!(loaded.document.players[1].name, "Stingers");
    let r = save_project(
        &root,
        &loaded.document,
        &mut loaded.files,
        &SaveOptions::default(),
    )
    .unwrap();
    assert!(r.written.is_empty() && r.removed.is_empty(), "{r:?}");
}

#[test]
fn colliding_slugs_get_unique_file_names() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join("p");
    let mut d = doc();
    d.players.push(Arc::new(Player::new("Main", "Music")));
    d.players.push(Arc::new(Player::new("con", "Music")));
    save_new(&root, &d);
    let names = data_files(&root)
        .into_iter()
        .filter(|f| f.starts_with("players/"))
        .collect::<Vec<_>>();
    assert_eq!(names.len(), 3, "{names:?}");
    assert!(
        !names.contains(&"players/con.json".to_owned()),
        "Windows reserved name avoided"
    );
    let loaded = load_project(&root, &LoadOptions::new()).unwrap();
    assert_eq!(loaded.document.players.len(), 3);
}

#[test]
fn entity_order_is_preserved() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join("p");
    let mut d = doc();
    // Names sort differently from creation order.
    for n in ["Zulu", "Alpha", "Mike"] {
        d.sequences
            .push(Arc::new(Sequence::new(n, SequenceKind::Board)));
    }
    d.sequences.swap(0, 3); // a Board first, the Cue List last
    save_new(&root, &d);
    let loaded = load_project(&root, &LoadOptions::new()).unwrap();
    let names: Vec<_> = loaded
        .document
        .sequences
        .iter()
        .map(|s| s.name.clone())
        .collect();
    assert_eq!(names, vec!["Mike", "Zulu", "Alpha", "Main"]);
    assert!(
        !loaded.document.project.extra.contains_key("order"),
        "storage key must not leak into the model"
    );
    assert_eq!(loaded.document, d);
}

#[test]
fn hand_added_file_is_loaded_after_listed_ones() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join("p");
    save_new(&root, &doc());
    let extra = Sequence::new("Extra", SequenceKind::CueList);
    fs::write(
        root.join("sequences/aaa-extra.json"),
        serde_json::to_vec(&extra).unwrap(),
    )
    .unwrap();
    let loaded = load_project(&root, &LoadOptions::new()).unwrap();
    assert_eq!(loaded.document.sequences.len(), 2);
    assert_eq!(loaded.document.sequences[1].name, "Extra");
    assert_eq!(
        loaded
            .files
            .sequences
            .get(extra.id.as_str())
            .map(String::as_str),
        Some("aaa-extra")
    );
}

#[test]
fn dat_04_unknown_fields_round_trip_everywhere() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join("p");
    save_new(&root, &doc());
    let patch = |rel: &str, f: &dyn Fn(&mut Value)| {
        let p = root.join(rel);
        let mut v: Value = serde_json::from_slice(&fs::read(&p).unwrap()).unwrap();
        f(&mut v);
        fs::write(&p, serde_json::to_vec(&v).unwrap()).unwrap();
    };
    patch("show.json", &|v| v["future_show"] = json!({"a": 1}));
    patch("buses.json", &|v| v["buses"][0]["future_bus"] = json!(true));
    patch("sequences/main.json", &|v| {
        v["children"] = json!([{"id": "c1", "kind": "dmx.scene", "params": {"universe": 2}, "future_cue": [1, 2]}]);
    });
    patch("library.json", &|v| v["future_lib"] = json!("x"));

    let mut loaded = load_project(&root, &LoadOptions::new()).unwrap();
    assert!(!loaded.read_only);
    let out = t.path().join("out");
    save_project(
        &out,
        &loaded.document,
        &mut loaded.files,
        &SaveOptions::default(),
    )
    .unwrap();
    let show: Value = serde_json::from_str(&read(&out, "show.json")).unwrap();
    assert_eq!(show["future_show"]["a"], 1);
    let buses: Value = serde_json::from_str(&read(&out, "buses.json")).unwrap();
    assert_eq!(buses["buses"][0]["future_bus"], true);
    let seq: Value = serde_json::from_str(&read(&out, "sequences/main.json")).unwrap();
    assert_eq!(seq["children"][0]["future_cue"], json!([1, 2]));
    assert_eq!(seq["children"][0]["kind"], "dmx.scene");
    assert_eq!(seq["children"][0]["params"]["universe"], 2);
    let lib: Value = serde_json::from_str(&read(&out, "library.json")).unwrap();
    assert_eq!(lib["future_lib"], "x");
}

#[test]
fn dat_04_newer_schema_opens_read_only_and_refuses_save() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join("p");
    save_new(&root, &doc());
    let p = root.join("show.json");
    let mut v: Value = serde_json::from_slice(&fs::read(&p).unwrap()).unwrap();
    v["schema_version"] = json!(SCHEMA_VERSION + 1);
    fs::write(&p, serde_json::to_vec(&v).unwrap()).unwrap();

    let mut loaded = load_project(&root, &LoadOptions::new()).unwrap();
    assert!(loaded.read_only);
    assert!(
        loaded.warnings.iter().any(|w| w.contains("read-only")),
        "{:?}",
        loaded.warnings
    );
    let err = save_project(
        &root,
        &loaded.document,
        &mut loaded.files,
        &SaveOptions::default(),
    )
    .unwrap_err();
    assert!(matches!(err, StorageError::ReadOnly { .. }));
    assert!(err.hint().contains("copy"));
}

fn v0_to_v1(mut v: Value) -> Result<Value, String> {
    let show = v["show"].as_object_mut().ok_or("no show")?;
    let title = show.remove("title").ok_or("no title")?;
    show.insert("name".into(), title);
    Ok(v)
}

#[test]
fn dat_03_old_project_is_migrated_on_load() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join("old.sdshow");
    fs::create_dir_all(&root).unwrap();
    fs::write(
        root.join("show.json"),
        r#"{"schema_version":0,"id":"p1","title":"Legacy","created":"2020-01-01T00:00:00Z","app_version":"0.0.1"}"#,
    )
    .unwrap();
    fs::write(
        root.join("buses.json"),
        r#"{"buses":[{"id":"m","name":"Master"}]}"#,
    )
    .unwrap();

    // Without the step: a clear error.
    let err = load_project(&root, &LoadOptions::new()).unwrap_err();
    assert!(
        matches!(err, StorageError::Migration { from: 0, .. }),
        "{err}"
    );

    let opts = LoadOptions {
        migrations: Migrations::builtin().with(0, v0_to_v1),
    };
    let mut loaded = load_project(&root, &opts).unwrap();
    assert_eq!(loaded.migrated_from, Some(0));
    assert_eq!(loaded.document.project.name, "Legacy");
    assert_eq!(loaded.document.project.schema_version, SCHEMA_VERSION);
    save_project(
        &root,
        &loaded.document,
        &mut loaded.files,
        &SaveOptions::default(),
    )
    .unwrap();
    let again = load_project(&root, &LoadOptions::new()).unwrap();
    assert_eq!(again.migrated_from, None);
    assert_eq!(again.document.project.name, "Legacy");
}

#[test]
fn plg_15_plugin_settings_round_trip_and_removed_on_delete() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join("p");
    let mut d = doc();
    d.plugin_settings.insert("org.a".into(), json!({"x": 1}));
    d.plugin_settings.insert("org.b".into(), json!([1, 2]));
    fs::create_dir_all(root.join("plugins/org.local")).unwrap();
    fs::write(root.join("plugins/org.local/plugin.toml"), "id='x'").unwrap();
    let mut files = save_new(&root, &d);
    let loaded = load_project(&root, &LoadOptions::new()).unwrap();
    assert_eq!(loaded.document.plugin_settings, d.plugin_settings);
    d.plugin_settings.remove("org.b");
    save_project(&root, &d, &mut files, &SaveOptions::default()).unwrap();
    assert!(!root.join("plugins/org.b.json").exists());
    assert!(
        root.join("plugins/org.local/plugin.toml").is_file(),
        "local plugin folders untouched"
    );

    d.plugin_settings.insert("../evil".into(), json!({}));
    let err = save_project(&root, &d, &mut files, &SaveOptions::default()).unwrap_err();
    assert!(matches!(err, StorageError::UnsafeName { .. }));
}

#[test]
fn not_a_project_and_bad_json_errors_have_hints() {
    let t = tempfile::tempdir().unwrap();
    let err = load_project(t.path(), &LoadOptions::new()).unwrap_err();
    assert!(matches!(err, StorageError::NotAProject { .. }));
    assert!(!err.hint().is_empty());
    fs::write(t.path().join("show.json"), "{ nope").unwrap();
    let err = load_project(t.path(), &LoadOptions::new()).unwrap_err();
    assert!(err.to_string().contains("show.json"), "{err}");
    assert!(err.hint().contains(".bak"));
}

#[test]
fn create_and_copy_project() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join("New.sdshow");
    let created = project::create_project(&root, "New").unwrap();
    assert_eq!(created.document.project.name, "New");
    assert!(matches!(
        project::create_project(&root, "x"),
        Err(StorageError::AlreadyExists { .. })
    ));
    let copy = project::copy_project(&root, &t.path().join("Copy.sdshow")).unwrap();
    assert_eq!(copy.document, created.document);
    assert_eq!(copy.fingerprint, created.fingerprint);
}

#[test]
fn nfr_07_open_500_cue_project_fast() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join("Big.sdshow");
    let mut d = doc();
    let seq = Arc::make_mut(&mut d.sequences[0]);
    for i in 0..500 {
        seq.children.push(
            Cue::new(kinds::AUDIO, &format!("Cue {i}"))
                .with_number(&(i + 1).to_string())
                .with_params(json!({"bus": "Music", "gain_db": -3.0, "fade_in_us": 500_000})),
        );
    }
    save_new(&root, &d);
    let start = Instant::now();
    let loaded = load_project(&root, &LoadOptions::new()).unwrap();
    let elapsed = start.elapsed();
    assert_eq!(loaded.document.sequences[0].children.len(), 500);
    // NFR-07: ≤ 2 s on reference hardware; debug builds on CI are much slower than release,
    // so the bound here is generous but still catches pathological regressions.
    assert!(
        elapsed.as_secs_f64() < 2.0,
        "opening 500 cues took {elapsed:?}"
    );
}

#[test]
fn tl_01_timelines_are_stored_one_per_file_and_round_trip() {
    use sd_model::TimeUs;
    use sd_model::timeline::{Clip, Keyframe, Marker, MarkerAction, Timeline, TrackKind};
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join("Tl.sdshow");
    let mut d = doc();
    // Without timelines nothing changes on disk (no folder, no order key).
    let mut files = save_new(&root, &d);
    assert!(!root.join("timelines").exists());
    assert!(!read(&root, "show.json").contains("timelines"));

    let mut tl = Timeline::with_default_tracks("Концерт Main");
    tl.tracks[3]
        .clips
        .push(Clip::new(TimeUs::from_secs(2), TimeUs::ZERO));
    tl.tracks[3].clips[0].page = Some(3);
    let mut auto = sd_model::timeline::Track::new(TrackKind::Automation, "Fade");
    auto.keyframes = vec![
        Keyframe::new(TimeUs::ZERO, -60.0),
        Keyframe::new(TimeUs::from_secs(4), 0.0),
    ];
    tl.tracks.push(auto);
    tl.markers.push(Marker::new(
        TimeUs::from_secs(5),
        "Hold",
        MarkerAction::Hold,
    ));
    let second = Timeline::new("Encore");
    d.timelines = vec![Arc::new(tl), Arc::new(second)];
    save_project(&root, &d, &mut files, &SaveOptions::default()).unwrap();
    assert!(
        root.join("timelines/main.json").is_file(),
        "slug of the name"
    );
    assert!(root.join("timelines/encore.json").is_file());
    let show: Value = serde_json::from_str(&read(&root, "show.json")).unwrap();
    assert_eq!(show["order"]["timelines"], json!(["main", "encore"]));

    let loaded = load_project(&root, &LoadOptions::new()).unwrap();
    assert_eq!(loaded.document.timelines, d.timelines);
    // Rename keeps the file (sticky stems); removal deletes it.
    let mut d2 = loaded.document.clone();
    Arc::make_mut(&mut d2.timelines[0]).name = "Renamed".into();
    d2.timelines.pop();
    let mut files = loaded.files.clone();
    let report = save_project(&root, &d2, &mut files, &SaveOptions::default()).unwrap();
    assert!(root.join("timelines/main.json").is_file());
    assert!(!root.join("timelines/encore.json").exists());
    assert!(report.removed.contains(&"timelines/encore.json".to_owned()));
}
