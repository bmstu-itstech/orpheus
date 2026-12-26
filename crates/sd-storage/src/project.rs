//! The `<Name>.sdshow/` project folder (§10.2): load, save, create.
//!
//! ```text
//! MyShow.sdshow/
//! ├── show.json            Project (+ storage-owned key "order", see below)
//! ├── library.json         Library
//! ├── buses.json           Buses
//! ├── outputs.json         Outputs
//! ├── mappings.json        Mappings
//! ├── players/<stem>.json  one Player per file
//! ├── screens/<stem>.json  one Screen per file
//! ├── sequences/<stem>.json one Sequence per file
//! ├── timelines/<stem>.json one Timeline per file (TL-01; folder only when there are any)
//! ├── plugins/<id>.json    plugin settings (PLG-15); sub-folders = local plugins (untouched)
//! ├── .bak/1 … .bak/5      previous saved states (DAT-02), 1 = newest
//! ├── .autosave/  .journal.ndjson  .cache/  .lock   (see autosave/cache/lock modules)
//! ```
//!
//! **File names** (`<stem>`) are sticky: an entity keeps the file it was loaded from (tracked
//! by id in [`FileMap`]), so renaming a player doesn't rename its file and git diffs stay
//! small. New entities get `slug(name)` (or their id if the name has no latin letters), made
//! unique with a short id suffix. Files of deleted entities are removed on save.
//!
//! **Order** of players/screens/sequences is significant (UI order; the first Cue List is
//! the GO target) but directories are unordered, so `show.json` carries a storage-owned
//! `"order": {"players": [stems], "screens": [...], "sequences": [...], "timelines": [...]}`
//! key (`timelines` only when the project has timelines, so older files stay byte-stable). It is stripped on
//! load and never reaches `Project::extra`. Files not listed there (hand-added) are appended
//! in file-name order.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use sd_model::Document;
use sd_model::cue::Sequence;
use sd_model::entities::{Buses, Library, Mappings, Outputs, Player, Project, Screen, slug};
use sd_model::timeline::Timeline;
use serde_json::{Map, Value};

use crate::error::{Result, StorageError};
use crate::fsutil::{self, list_files, read_optional, write_atomic};
use crate::json::{from_bytes, from_value, to_canonical_bytes};
use crate::migrate::Migrations;

pub const SHOW_FILE: &str = "show.json";
pub const LIBRARY_FILE: &str = "library.json";
pub const BUSES_FILE: &str = "buses.json";
pub const OUTPUTS_FILE: &str = "outputs.json";
pub const MAPPINGS_FILE: &str = "mappings.json";
pub const PLAYERS_DIR: &str = "players";
pub const SCREENS_DIR: &str = "screens";
pub const SEQUENCES_DIR: &str = "sequences";
pub const TIMELINES_DIR: &str = "timelines";
pub const PLUGINS_DIR: &str = "plugins";
pub const MEDIA_DIR: &str = "media";
pub const BACKUP_DIR: &str = ".bak";
/// Primary folder extension of an Orpheus project package.
pub const PROJECT_EXTENSION: &str = "orpheus";
/// Legacy folder extension for backward compatibility with previous versions.
pub const LEGACY_PROJECT_EXTENSION: &str = "sdshow";
/// Storage-owned key in show.json (see module docs).
const ORDER_KEY: &str = "order";

const GITIGNORE: &str = "# Orpheus: machine-local files (DAT-07, DAT-09, DAT-11)\n.autosave/\n.cache/\n.bak/\n.journal.ndjson\n.lock\n.runtime.json\n";

/// The per-entity collections.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Coll {
    Players,
    Screens,
    Sequences,
    Timelines,
}

impl Coll {
    const ALL: [Coll; 4] = [
        Coll::Players,
        Coll::Screens,
        Coll::Sequences,
        Coll::Timelines,
    ];
    fn dir(self) -> &'static str {
        match self {
            Coll::Players => PLAYERS_DIR,
            Coll::Screens => SCREENS_DIR,
            Coll::Sequences => SEQUENCES_DIR,
            Coll::Timelines => TIMELINES_DIR,
        }
    }
}

/// Which file (stem, without `.json`) each player/screen/sequence/timeline id lives in.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FileMap {
    pub players: BTreeMap<String, String>,
    pub screens: BTreeMap<String, String>,
    pub sequences: BTreeMap<String, String>,
    pub timelines: BTreeMap<String, String>,
}

impl FileMap {
    fn get_mut(&mut self, c: Coll) -> &mut BTreeMap<String, String> {
        match c {
            Coll::Players => &mut self.players,
            Coll::Screens => &mut self.screens,
            Coll::Sequences => &mut self.sequences,
            Coll::Timelines => &mut self.timelines,
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct LoadOptions {
    pub migrations: Migrations,
}

impl LoadOptions {
    pub fn new() -> Self {
        Self {
            migrations: Migrations::builtin(),
        }
    }
}

/// Result of [`load_project`].
#[derive(Debug, Clone)]
pub struct LoadedProject {
    pub document: Document,
    /// DAT-04: the project was written by a newer schema; edits/saves must be blocked
    /// (`Core::set_read_only(true)`).
    pub read_only: bool,
    /// Human-readable, non-fatal problems (newer schema, missing listed files, …).
    pub warnings: Vec<String>,
    /// `Some(v)` when the project was upgraded from schema `v` in memory (not yet saved).
    pub migrated_from: Option<u32>,
    /// File names to reuse on save.
    pub files: FileMap,
    /// Fingerprint of the data files as read (see [`fingerprint`]); used by the journal.
    pub fingerprint: String,
}

#[derive(Debug, Clone)]
pub struct SaveOptions {
    /// DAT-02: number of previous saved states kept in `.bak/1..=N` (0 = off).
    pub backups: usize,
    /// Create a project-local `.gitignore` for machine-local files if none exists.
    pub write_gitignore: bool,
}

impl Default for SaveOptions {
    fn default() -> Self {
        Self {
            backups: 5,
            write_gitignore: true,
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct SaveReport {
    /// Files whose content changed (relative paths, forward slashes).
    pub written: Vec<String>,
    /// Files removed because their entity was deleted.
    pub removed: Vec<String>,
    /// Files that already had identical content and were not touched.
    pub unchanged: usize,
    /// The backup folder created for the previous state, if any.
    pub backup: Option<PathBuf>,
    /// Fingerprint of the saved data files.
    pub fingerprint: String,
}

// ───────────────────────────── reading ─────────────────────────────

/// Raw project read from disk: combined value (see [`crate::migrate`]) plus file names.
struct RawProject {
    value: Value,
    /// Per collection: `(stem, id)` in final order.
    stems: Vec<(Coll, String, String)>,
    fingerprint: String,
    warnings: Vec<String>,
}

fn rel(c: Coll, stem: &str) -> String {
    format!("{}/{stem}.json", c.dir())
}

fn read_raw(root: &Path) -> Result<RawProject> {
    let show_path = root.join(SHOW_FILE);
    let show_bytes = read_optional(&show_path)?.ok_or_else(|| StorageError::NotAProject {
        path: root.to_path_buf(),
    })?;
    let mut files: Vec<(String, Vec<u8>)> = Vec::new();
    let mut warnings = Vec::new();

    let mut show: Value = from_bytes(&show_bytes, &show_path)?;
    let order = show
        .as_object_mut()
        .and_then(|o| o.remove(ORDER_KEY))
        .unwrap_or(Value::Null);
    if !show.is_object() {
        return Err(StorageError::invalid(
            show_path,
            "show.json must contain a JSON object",
        ));
    }
    files.push((SHOW_FILE.to_owned(), show_bytes));

    let mut combined = Map::new();
    combined.insert("show".into(), show);
    for (key, name) in [
        ("library", LIBRARY_FILE),
        ("buses", BUSES_FILE),
        ("outputs", OUTPUTS_FILE),
        ("mappings", MAPPINGS_FILE),
    ] {
        let p = root.join(name);
        if let Some(bytes) = read_optional(&p)? {
            combined.insert(key.into(), from_bytes(&bytes, &p)?);
            files.push((name.to_owned(), bytes));
        }
    }

    let mut stems = Vec::new();
    for c in Coll::ALL {
        let dir = root.join(c.dir());
        let mut entries: Vec<(String, Value)> = Vec::new();
        for p in list_files(&dir, "json")? {
            let stem = p
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default();
            let bytes = fs::read(&p).map_err(|e| StorageError::io(&p, e))?;
            let v: Value = from_bytes(&bytes, &p)?;
            files.push((rel(c, &stem), bytes));
            entries.push((stem, v));
        }
        // Apply the stored order; unlisted files keep file-name order at the end.
        let listed: Vec<String> = order
            .get(c.dir())
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(|s| s.as_str().map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default();
        let mut ordered = Vec::with_capacity(entries.len());
        for s in &listed {
            match entries.iter().position(|(stem, _)| stem == s) {
                Some(i) => ordered.push(entries.remove(i)),
                None => warnings.push(format!("{} is listed in show.json but missing", rel(c, s))),
            }
        }
        ordered.extend(entries);
        let mut arr = Vec::with_capacity(ordered.len());
        for (stem, v) in ordered {
            let id = v
                .get("id")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned();
            stems.push((c, stem, id));
            arr.push(v);
        }
        combined.insert(c.dir().into(), Value::Array(arr));
    }

    let mut plugins = Map::new();
    for p in list_files(&root.join(PLUGINS_DIR), "json")? {
        let id = p
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        let bytes = fs::read(&p).map_err(|e| StorageError::io(&p, e))?;
        plugins.insert(id.clone(), from_bytes(&bytes, &p)?);
        files.push((format!("{PLUGINS_DIR}/{id}.json"), bytes));
    }
    combined.insert(PLUGINS_DIR.into(), Value::Object(plugins));

    Ok(RawProject {
        value: Value::Object(combined),
        stems,
        fingerprint: fingerprint_of(&mut files),
        warnings,
    })
}

/// Loads a project folder (DAT-03 migration, DAT-04 read-only for newer schemas).
pub fn load_project(root: &Path, opts: &LoadOptions) -> Result<LoadedProject> {
    let raw = read_raw(root)?;
    let mut warnings = raw.warnings;
    let version = schema_version_of(&raw.value).ok_or_else(|| {
        StorageError::invalid(root.join(SHOW_FILE), "missing integer `schema_version`")
    })?;
    let current = sd_model::SCHEMA_VERSION;
    let mut read_only = false;
    let mut migrated_from = None;
    let value = if version < current {
        migrated_from = Some(version);
        warnings.push(format!(
            "project upgraded from schema v{version} to v{current}; save to keep the upgrade"
        ));
        opts.migrations.migrate(raw.value, version, current)?
    } else {
        if version > current {
            read_only = true;
            warnings.push(
                StorageError::ReadOnly {
                    found: version,
                    supported: current,
                }
                .to_string(),
            );
        }
        raw.value
    };
    let document = value_to_document(value, root)?;

    let mut files = FileMap::default();
    for (c, stem, id) in raw.stems {
        if !id.is_empty() {
            files.get_mut(c).entry(id).or_insert(stem);
        }
    }
    Ok(LoadedProject {
        document,
        read_only,
        warnings,
        migrated_from,
        files,
        fingerprint: raw.fingerprint,
    })
}

fn schema_version_of(v: &Value) -> Option<u32> {
    v.get("show")?
        .get("schema_version")?
        .as_u64()
        .and_then(|n| u32::try_from(n).ok())
}

/// Builds a [`Document`] from the combined value (see [`crate::migrate`]). `root` is only
/// used to attribute errors to files.
pub fn value_to_document(mut value: Value, root: &Path) -> Result<Document> {
    // Older versions automatically created a provider bus. Only migrate the
    // marked strip (never a user bus which happens to have the same name).
    if let Some(buses) = value["buses"]["buses"].as_array_mut() {
        let master = buses
            .iter()
            .find(|b| b["parent"].is_null())
            .and_then(|b| b["id"].as_str())
            .map(str::to_owned);
        let music = buses
            .iter()
            .find(|b| b["name"] == "Music")
            .and_then(|b| b["id"].as_str())
            .map(str::to_owned);
        let mut old = Vec::new();
        if let Some(master) = master {
            buses.retain(|b| {
                if b["orpheusProvider"] == Buses::YM_PLUGIN && !b["parent"].is_null() {
                    old.extend(
                        [b["id"].as_str(), b["name"].as_str()]
                            .into_iter()
                            .flatten()
                            .map(str::to_owned),
                    );
                    false
                } else {
                    true
                }
            });
            if !old.is_empty() {
                let music = music.as_deref().unwrap_or(&master);
                for b in buses {
                    if b["parent"]
                        .as_str()
                        .is_some_and(|id| old.iter().any(|o| o == id))
                    {
                        b["parent"] = master.clone().into()
                    }
                    if b["ducking"]["source"]
                        .as_str()
                        .is_some_and(|id| old.iter().any(|o| o == id))
                    {
                        b["ducking"]["source"] = music.into()
                    }
                }
                fn reroute(v: &mut Value, old: &[String], music: &str) {
                    match v {
                        Value::Array(a) => a.iter_mut().for_each(|v| reroute(v, old, music)),
                        Value::Object(m) => {
                            let bus_cmd = m
                                .get("kind")
                                .and_then(Value::as_str)
                                .is_some_and(|s| s.starts_with("bus."));
                            for (k, v) in m {
                                if (k == "bus" || (bus_cmd && k == "target"))
                                    && v.as_str().is_some_and(|s| old.iter().any(|o| o == s))
                                {
                                    *v = music.into()
                                } else {
                                    reroute(v, old, music)
                                }
                            }
                        }
                        _ => {}
                    }
                }
                for k in [
                    PLAYERS_DIR,
                    SEQUENCES_DIR,
                    TIMELINES_DIR,
                    "mappings",
                    SCREENS_DIR,
                ] {
                    if let Some(v) = value.get_mut(k) {
                        reroute(v, &old, music)
                    }
                }
            }
        }
    }
    let mut take = |k: &str| value.get_mut(k).map(Value::take).unwrap_or(Value::Null);
    let or_default = |v: Value| {
        if v.is_null() {
            Value::Object(Map::new())
        } else {
            v
        }
    };
    let project: Project = from_value(take("show"), &root.join(SHOW_FILE))?;
    let library: Library = from_value(or_default(take("library")), &root.join(LIBRARY_FILE))?;
    let mut buses: Buses = from_value(or_default(take("buses")), &root.join(BUSES_FILE))?;
    buses.ensure_presentation();
    let outputs: Outputs = from_value(or_default(take("outputs")), &root.join(OUTPUTS_FILE))?;
    let mappings: Mappings = from_value(or_default(take("mappings")), &root.join(MAPPINGS_FILE))?;
    let players: Vec<Player> = parse_array(take(PLAYERS_DIR), root, PLAYERS_DIR)?;
    let screens: Vec<Screen> = parse_array(take(SCREENS_DIR), root, SCREENS_DIR)?;
    let sequences: Vec<Sequence> = parse_array(take(SEQUENCES_DIR), root, SEQUENCES_DIR)?;
    let timelines: Vec<Timeline> = parse_array(take(TIMELINES_DIR), root, TIMELINES_DIR)?;
    let plugin_settings: BTreeMap<String, Value> = match take(PLUGINS_DIR) {
        Value::Object(m) => m.into_iter().collect(),
        _ => BTreeMap::new(),
    };
    Ok(Document {
        project: Arc::new(project),
        library: Arc::new(library),
        buses: Arc::new(buses),
        players: players.into_iter().map(Arc::new).collect(),
        outputs: Arc::new(outputs),
        screens: screens.into_iter().map(Arc::new).collect(),
        sequences: sequences.into_iter().map(Arc::new).collect(),
        timelines: timelines.into_iter().map(Arc::new).collect(),
        mappings: Arc::new(mappings),
        plugin_settings,
    })
}

fn parse_array<T: serde::de::DeserializeOwned>(v: Value, root: &Path, dir: &str) -> Result<Vec<T>> {
    let items = match v {
        Value::Array(a) => a,
        Value::Null => Vec::new(),
        _ => return Err(StorageError::invalid(root.join(dir), "expected a list")),
    };
    items
        .into_iter()
        .map(|item| {
            let label = item
                .get("id")
                .and_then(Value::as_str)
                .unwrap_or("?")
                .to_owned();
            from_value(item, &root.join(dir).join(format!("<id {label}>")))
        })
        .collect()
}

/// Combined JSON value of a document (autosave snapshots, migrations, fingerprints).
pub fn document_to_value(doc: &Document) -> Result<Value> {
    let p = Path::new("<memory>");
    let to = |v: Result<Value, serde_json::Error>| v.map_err(|e| StorageError::json(p, e));
    let mut m = Map::new();
    m.insert("show".into(), to(serde_json::to_value(&*doc.project))?);
    m.insert("library".into(), to(serde_json::to_value(&*doc.library))?);
    m.insert("buses".into(), to(serde_json::to_value(&*doc.buses))?);
    m.insert("outputs".into(), to(serde_json::to_value(&*doc.outputs))?);
    m.insert("mappings".into(), to(serde_json::to_value(&*doc.mappings))?);
    m.insert(PLAYERS_DIR.into(), to(serde_json::to_value(&doc.players))?);
    m.insert(SCREENS_DIR.into(), to(serde_json::to_value(&doc.screens))?);
    m.insert(
        SEQUENCES_DIR.into(),
        to(serde_json::to_value(&doc.sequences))?,
    );
    m.insert(
        TIMELINES_DIR.into(),
        to(serde_json::to_value(&doc.timelines))?,
    );
    m.insert(
        PLUGINS_DIR.into(),
        to(serde_json::to_value(&doc.plugin_settings))?,
    );
    Ok(Value::Object(m))
}

// ───────────────────────────── fingerprint ─────────────────────────────

/// Hash over `(relative path, bytes)` of every data file, sorted by path. Two folders have the
/// same fingerprint iff their data files are byte-identical.
fn fingerprint_of(files: &mut [(String, Vec<u8>)]) -> String {
    files.sort_by(|a, b| a.0.cmp(&b.0));
    let mut buf = Vec::new();
    for (name, bytes) in files.iter() {
        buf.extend_from_slice(name.as_bytes());
        buf.push(0);
        buf.extend_from_slice(&(bytes.len() as u64).to_le_bytes());
        buf.extend_from_slice(bytes);
    }
    fsutil::sha256_bytes(&buf)
}

/// Fingerprint of the data files currently on disk.
pub fn fingerprint(root: &Path) -> Result<String> {
    Ok(read_raw(root)?.fingerprint)
}

// ───────────────────────────── writing ─────────────────────────────

/// Checks that a plugin id can be used as a file name (`plugins/<id>.json`).
pub fn check_file_name(name: &str) -> Result<()> {
    let ok = !name.is_empty()
        && !name.starts_with('.')
        && name.len() <= 200
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'));
    if ok {
        Ok(())
    } else {
        Err(StorageError::UnsafeName {
            name: name.to_owned(),
        })
    }
}

const WINDOWS_RESERVED: &[&str] = &[
    "con", "prn", "aux", "nul", "com1", "com2", "com3", "com4", "com5", "com6", "com7", "com8",
    "com9", "lpt1", "lpt2", "lpt3", "lpt4", "lpt5", "lpt6", "lpt7", "lpt8", "lpt9",
];

/// File stem for an entity: the sticky one from `map`, else `slug(name)`, else the id.
fn assign_stem(
    map: &BTreeMap<String, String>,
    used: &mut BTreeSet<String>,
    id: &str,
    name: &str,
) -> String {
    if let Some(s) = map.get(id) {
        if check_file_name(s).is_ok() && used.insert(s.clone()) {
            return s.clone();
        }
    }
    let id_part: String = id
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-')
        .collect();
    let id_part = if id_part.is_empty() {
        "entity".to_owned()
    } else {
        id_part
    };
    let mut base = slug(name);
    if base.is_empty() || WINDOWS_RESERVED.contains(&base.as_str()) {
        base = if base.is_empty() {
            id_part.clone()
        } else {
            format!("{base}-{id_part}")
        };
    }
    if used.insert(base.clone()) {
        return base;
    }
    // Collision: add the random tail of the UUIDv7 (the head is a timestamp).
    let tail: String = id_part
        .chars()
        .rev()
        .take(8)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    let mut candidate = format!("{base}-{tail}");
    let mut n = 2;
    while !used.insert(candidate.clone()) {
        candidate = format!("{base}-{tail}-{n}");
        n += 1;
    }
    candidate
}

/// Serializes a document into `(relative path, bytes)` pairs and updates `files`.
fn render(doc: &Document, files: &mut FileMap) -> Result<Vec<(String, Vec<u8>)>> {
    let mut out: Vec<(String, Vec<u8>)> = Vec::new();
    let mut new_map = FileMap::default();
    let mut order = Map::new();

    macro_rules! coll {
        ($c:expr, $items:expr) => {{
            let c: Coll = $c;
            let old = files.get_mut(c).clone();
            let mut used = BTreeSet::new();
            let mut stems = Vec::new();
            for item in $items {
                let stem = assign_stem(&old, &mut used, item.id.as_str(), &item.name);
                let rel_path = rel(c, &stem);
                out.push((
                    rel_path.clone(),
                    to_canonical_bytes(&**item, Path::new(&rel_path))?,
                ));
                new_map
                    .get_mut(c)
                    .insert(item.id.as_str().to_owned(), stem.clone());
                stems.push(Value::String(stem));
            }
            order.insert(c.dir().to_owned(), Value::Array(stems));
        }};
    }
    coll!(Coll::Players, &doc.players);
    coll!(Coll::Screens, &doc.screens);
    coll!(Coll::Sequences, &doc.sequences);
    coll!(Coll::Timelines, &doc.timelines);
    if doc.timelines.is_empty() {
        // Projects without timelines keep the pre-M6 `show.json` byte for byte.
        order.remove(TIMELINES_DIR);
    }

    let mut project = (*doc.project).clone();
    project.extra.insert(ORDER_KEY.into(), Value::Object(order));
    out.push((
        SHOW_FILE.into(),
        to_canonical_bytes(&project, Path::new(SHOW_FILE))?,
    ));
    out.push((
        LIBRARY_FILE.into(),
        to_canonical_bytes(&*doc.library, Path::new(LIBRARY_FILE))?,
    ));
    out.push((
        BUSES_FILE.into(),
        to_canonical_bytes(&*doc.buses, Path::new(BUSES_FILE))?,
    ));
    out.push((
        OUTPUTS_FILE.into(),
        to_canonical_bytes(&*doc.outputs, Path::new(OUTPUTS_FILE))?,
    ));
    out.push((
        MAPPINGS_FILE.into(),
        to_canonical_bytes(&*doc.mappings, Path::new(MAPPINGS_FILE))?,
    ));
    for (id, v) in &doc.plugin_settings {
        check_file_name(id)?;
        let rel_path = format!("{PLUGINS_DIR}/{id}.json");
        out.push((
            rel_path.clone(),
            to_canonical_bytes(v, Path::new(&rel_path))?,
        ));
    }
    *files = new_map;
    Ok(out)
}

fn rel_to_path(root: &Path, rel_path: &str) -> PathBuf {
    rel_path
        .split('/')
        .fold(root.to_path_buf(), |p, seg| p.join(seg))
}

/// Existing data files on disk that are managed by save (relative paths).
fn existing_data_files(root: &Path) -> Result<Vec<String>> {
    let mut out = Vec::new();
    for name in [
        SHOW_FILE,
        LIBRARY_FILE,
        BUSES_FILE,
        OUTPUTS_FILE,
        MAPPINGS_FILE,
    ] {
        if root.join(name).is_file() {
            out.push(name.to_owned());
        }
    }
    for dir in [
        PLAYERS_DIR,
        SCREENS_DIR,
        SEQUENCES_DIR,
        TIMELINES_DIR,
        PLUGINS_DIR,
    ] {
        for p in list_files(&root.join(dir), "json")? {
            if let Some(n) = p.file_name() {
                out.push(format!("{dir}/{}", n.to_string_lossy()));
            }
        }
    }
    Ok(out)
}

/// Saves `doc` into `root` (created if needed). Only changed files are rewritten, each one
/// atomically (DAT-02); before the first change the previous state is copied to `.bak/1`.
///
/// A save is not atomic **across** files: a crash in the middle leaves some files new and some
/// old. `.bak/1` and the autosave/journal cover that case.
pub fn save_project(
    root: &Path,
    doc: &Document,
    files: &mut FileMap,
    opts: &SaveOptions,
) -> Result<SaveReport> {
    if doc.project.schema_version > sd_model::SCHEMA_VERSION {
        return Err(StorageError::ReadOnly {
            found: doc.project.schema_version,
            supported: sd_model::SCHEMA_VERSION,
        });
    }
    fs::create_dir_all(root).map_err(|e| StorageError::io(root, e))?;
    let mut rendered = render(doc, files)?;
    let wanted: BTreeSet<&str> = rendered.iter().map(|(r, _)| r.as_str()).collect();
    let existing = existing_data_files(root)?;
    let to_remove: Vec<String> = existing
        .iter()
        .filter(|r| !wanted.contains(r.as_str()))
        .cloned()
        .collect();

    let mut changed = Vec::new();
    let mut unchanged = 0;
    for (r, bytes) in &rendered {
        let path = rel_to_path(root, r);
        if read_optional(&path)?.as_deref() == Some(bytes.as_slice()) {
            unchanged += 1;
        } else {
            changed.push(r.clone());
        }
    }

    let mut report = SaveReport::default();
    if (!changed.is_empty() || !to_remove.is_empty())
        && root.join(SHOW_FILE).is_file()
        && opts.backups > 0
    {
        report.backup = Some(rotate_backups(root, &existing, opts.backups)?);
    }
    for (r, bytes) in &rendered {
        if changed.contains(r) {
            write_atomic(&rel_to_path(root, r), bytes)?;
        }
    }
    for r in &to_remove {
        let p = rel_to_path(root, r);
        fs::remove_file(&p).map_err(|e| StorageError::io(&p, e))?;
    }
    if opts.write_gitignore {
        let gi = root.join(".gitignore");
        if !gi.exists() {
            write_atomic(&gi, GITIGNORE.as_bytes())?;
        }
    }
    // Autosaves are "work since the last save" (DAT-07); after a save they are superseded.
    let autosaves = root.join(crate::autosave::AUTOSAVE_DIR);
    if autosaves.is_dir() {
        if let Err(e) = fs::remove_dir_all(&autosaves) {
            tracing::warn!(path = %autosaves.display(), error = %e, "could not clear old autosaves");
        }
    }
    report.written = changed;
    report.removed = to_remove;
    report.unchanged = unchanged;
    report.fingerprint = fingerprint_of(&mut rendered);
    Ok(report)
}

/// DAT-02 backup rotation: `.bak/N` is dropped, `k → k+1`, and the current data files are
/// copied into `.bak/1`. A backup is a complete, consistent previous saved state that can be
/// opened as a project (`load_project(".bak/1")`).
fn rotate_backups(root: &Path, existing: &[String], keep: usize) -> Result<PathBuf> {
    let bak = root.join(BACKUP_DIR);
    let slot = |n: usize| bak.join(n.to_string());
    let oldest = slot(keep);
    if oldest.exists() {
        fs::remove_dir_all(&oldest).map_err(|e| StorageError::io(&oldest, e))?;
    }
    for n in (1..keep).rev() {
        let from = slot(n);
        if from.exists() {
            let to = slot(n + 1);
            fs::rename(&from, &to).map_err(|e| StorageError::io(&from, e))?;
        }
    }
    let newest = slot(1);
    for r in existing {
        let from = rel_to_path(root, r);
        let to = rel_to_path(&newest, r);
        if let Some(parent) = to.parent() {
            fs::create_dir_all(parent).map_err(|e| StorageError::io(parent, e))?;
        }
        fs::copy(&from, &to).map_err(|e| StorageError::io(&from, e))?;
    }
    Ok(newest)
}

/// Creates a new project folder with [`Document::new_default`]. Fails if `root` exists and is
/// not empty.
pub fn create_project(root: &Path, name: &str) -> Result<LoadedProject> {
    if root.exists()
        && fs::read_dir(root)
            .map_err(|e| StorageError::io(root, e))?
            .next()
            .is_some()
    {
        return Err(StorageError::AlreadyExists {
            path: root.to_path_buf(),
        });
    }
    let document = Document::new_default(name, &fsutil::now_rfc3339(), env!("CARGO_PKG_VERSION"));
    let mut files = FileMap::default();
    let report = save_project(root, &document, &mut files, &SaveOptions::default())?;
    Ok(LoadedProject {
        document,
        read_only: false,
        warnings: Vec::new(),
        migrated_from: None,
        files,
        fingerprint: report.fingerprint,
    })
}

/// DAT-11 "open as copy": writes the project at `src` into a new folder `dst` (without
/// backups, autosaves, journal, cache or lock) and loads the copy.
pub fn copy_project(src: &Path, dst: &Path) -> Result<LoadedProject> {
    if dst.exists() {
        return Err(StorageError::AlreadyExists {
            path: dst.to_path_buf(),
        });
    }
    let mut loaded = load_project(src, &LoadOptions::new())?;
    if loaded.read_only {
        return Err(StorageError::ReadOnly {
            found: loaded.document.project.schema_version,
            supported: sd_model::SCHEMA_VERSION,
        });
    }
    let local_plugins = src.join(PLUGINS_DIR);
    if local_plugins.is_dir() {
        copy_local_plugins(&local_plugins, &dst.join(PLUGINS_DIR))?;
    }
    let report = save_project(
        dst,
        &loaded.document,
        &mut loaded.files,
        &SaveOptions::default(),
    )?;
    loaded.fingerprint = report.fingerprint;
    Ok(loaded)
}

/// Copies sub-folders of `plugins/` (local plugin packages); settings files are re-written by
/// save.
pub(crate) fn copy_local_plugins(src: &Path, dst: &Path) -> Result<u64> {
    let mut bytes = 0;
    for entry in fs::read_dir(src).map_err(|e| StorageError::io(src, e))? {
        let entry = entry.map_err(|e| StorageError::io(src, e))?;
        if entry.file_type().map(|t| t.is_dir()).unwrap_or(false) {
            bytes += fsutil::copy_dir_all(&entry.path(), &dst.join(entry.file_name()))?;
        }
    }
    Ok(bytes)
}
