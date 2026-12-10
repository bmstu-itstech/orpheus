//! DAT-07 / NFR-06: autosave snapshots, command journal and crash recovery.
//!
//! * **Journal** `.journal.ndjson` — every successful Edit/Undo/Redo command, one JSON
//!   [`Command`] per line, written and flushed by [`JournalWriter`] (an
//!   [`EditObserver`] installed in the [`Core`]). The first line is a header with the
//!   fingerprint of the saved files the journal applies to. Truncated on every full save
//!   ([`JournalWriter::reset`]). Undo-group boundaries (`Core::begin_undo_group`) are not
//!   commands, so the app records them with [`JournalWriter::group_begin`]/`group_end` to make
//!   replayed undo identical.
//! * **Autosave** `.autosave/autosave-<unix ms>.json` — a full snapshot (combined project value)
//!   written by [`Autosaver`] at most every 10 s when the document changed; the last N are kept.
//!   A full save removes them (they are superseded; `.bak/` keeps previous saved states).
//! * **Recovery** — [`detect_recovery`] tells whether the journal or an autosave is newer than
//!   the saved state; [`recover`] loads the saved project and replays the journal through a
//!   fresh `Core` (falling back to the newest autosave when the journal does not apply).
//!
//! By default the journal is flushed to the OS after every line (survives `kill -9`/app crash)
//! but not `fsync`ed, because the journal is written on the core thread and an fsync can take
//! tens of ms on slow disks; enable [`JournalWriter::set_fsync`] for power-loss durability.

use std::fs::{self, File, OpenOptions};
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, Instant, SystemTime};

use sd_core::core::EditObserver;
use sd_core::{Core, EventBus};
use sd_model::{Command, Document};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::{Result, StorageError};
use crate::fsutil::{self, unix_millis, write_atomic};
use crate::project::{self, LoadOptions, LoadedProject, SHOW_FILE};

pub const JOURNAL_FILE: &str = ".journal.ndjson";
pub const AUTOSAVE_DIR: &str = ".autosave";
/// DAT-07 default interval.
pub const AUTOSAVE_INTERVAL: Duration = Duration::from_secs(10);
/// Default number of autosave snapshots kept.
pub const AUTOSAVE_KEEP: usize = 10;
const JOURNAL_FORMAT: u32 = 1;
const AUTOSAVE_FORMAT: u32 = 1;

#[derive(Debug, Clone, Serialize, Deserialize)]
struct JournalHeader {
    orpheus_journal: u32,
    /// Fingerprint of the saved files this journal applies to.
    base: String,
    created: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum GroupMark {
    Begin,
    End,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct MarkerLine {
    marker: GroupMark,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    label: Option<String>,
}

/// One journal line after the header.
#[derive(Debug, Clone)]
enum JournalLine {
    Command(Box<Command>),
    Marker(MarkerLine),
}

fn parse_line(line: &str) -> std::result::Result<JournalLine, serde_json::Error> {
    let v: Value = serde_json::from_str(line)?;
    if v.get("marker").is_some() {
        Ok(JournalLine::Marker(serde_json::from_value(v)?))
    } else {
        Ok(JournalLine::Command(Box::new(serde_json::from_value(v)?)))
    }
}

// ───────────────────────────── journal writer ─────────────────────────────

#[derive(Debug)]
struct JournalInner {
    path: PathBuf,
    file: Option<File>,
    fsync: bool,
    lines: usize,
    last_error: Option<String>,
}

impl JournalInner {
    fn append(&mut self, line: &str) {
        let res = (|| -> std::io::Result<()> {
            let f = match self.file.as_mut() {
                Some(f) => f,
                None => return Err(std::io::Error::other("journal is closed")),
            };
            let mut buf = Vec::with_capacity(line.len() + 1);
            buf.extend_from_slice(line.as_bytes());
            buf.push(b'\n');
            f.write_all(&buf)?; // one write per line: a crash can only truncate the last line
            f.flush()?;
            if self.fsync {
                f.sync_data()?;
            }
            Ok(())
        })();
        match res {
            Ok(()) => self.lines += 1,
            Err(e) => {
                tracing::error!(path = %self.path.display(), error = %e, "journal write failed");
                self.last_error = Some(e.to_string());
            }
        }
    }
}

/// Command journal writer. Cheap to clone: install one clone in the core
/// (`core.set_observer(Box::new(journal.clone()))`) and keep another to call
/// [`reset`](Self::reset) after saves and to record undo groups.
#[derive(Debug, Clone)]
pub struct JournalWriter {
    inner: Arc<Mutex<JournalInner>>,
}

impl JournalWriter {
    /// Starts a fresh journal for the project saved at `root` whose data files have the given
    /// fingerprint ([`LoadedProject::fingerprint`] / [`project::SaveReport::fingerprint`]).
    /// Any previous journal is truncated — call [`detect_recovery`] first.
    pub fn start(root: &Path, base_fingerprint: &str) -> Result<Self> {
        let path = root.join(JOURNAL_FILE);
        let inner = JournalInner {
            path,
            file: None,
            fsync: false,
            lines: 0,
            last_error: None,
        };
        let w = Self {
            inner: Arc::new(Mutex::new(inner)),
        };
        w.reset(base_fingerprint)?;
        Ok(w)
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, JournalInner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Truncates the journal after a full save.
    pub fn reset(&self, base_fingerprint: &str) -> Result<()> {
        self.rebase(base_fingerprint, None)
    }

    /// Capture together with the document on the core thread.
    pub fn checkpoint(&self) -> Result<u64> {
        let g = self.lock();
        fs::metadata(&g.path)
            .map(|m| m.len())
            .map_err(|e| StorageError::io(&g.path, e))
    }

    /// Keep edits appended while save_project was writing its immutable snapshot.
    pub fn rebase(&self, base_fingerprint: &str, checkpoint: Option<u64>) -> Result<()> {
        let mut g = self.lock();
        let header = JournalHeader {
            orpheus_journal: JOURNAL_FORMAT,
            base: base_fingerprint.to_owned(),
            created: fsutil::now_rfc3339(),
        };
        let mut line = serde_json::to_vec(&header).map_err(|e| StorageError::json(&g.path, e))?;
        line.push(b'\n');
        if let Some(offset) = checkpoint {
            let mut reader = File::open(&g.path).map_err(|e| StorageError::io(&g.path, e))?;
            reader
                .seek(SeekFrom::Start(offset))
                .and_then(|_| reader.read_to_end(&mut line))
                .map_err(|e| StorageError::io(&g.path, e))?;
        }
        write_atomic(&g.path, &line)?;
        let f = OpenOptions::new()
            .append(true)
            .open(&g.path)
            .map_err(|e| StorageError::io(&g.path, e))?;
        g.file = Some(f);
        g.lines = line
            .iter()
            .filter(|&&b| b == b'\n')
            .count()
            .saturating_sub(1);
        g.last_error = None;
        Ok(())
    }

    /// `fsync` after every line (power-loss durability at the cost of latency).
    pub fn set_fsync(&self, on: bool) {
        self.lock().fsync = on;
    }

    /// Mirrors `Core::begin_undo_group` so replay groups edits the same way.
    pub fn group_begin(&self, label: &str) {
        let m = MarkerLine {
            marker: GroupMark::Begin,
            label: Some(label.to_owned()),
        };
        self.append_json(&m);
    }

    /// Mirrors `Core::end_undo_group`.
    pub fn group_end(&self) {
        self.append_json(&MarkerLine {
            marker: GroupMark::End,
            label: None,
        });
    }

    /// Number of lines (commands + markers) written since the last reset.
    pub fn len(&self) -> usize {
        self.lock().lines
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Last write error (writes from `edit_applied` cannot return errors).
    pub fn last_error(&self) -> Option<String> {
        self.lock().last_error.clone()
    }

    fn append_json<T: Serialize>(&self, v: &T) {
        let mut g = self.lock();
        match serde_json::to_string(v) {
            Ok(s) => g.append(&s),
            Err(e) => g.last_error = Some(e.to_string()),
        }
    }
}

impl EditObserver for JournalWriter {
    fn edit_applied(&mut self, cmd: &Command) {
        self.append_json(cmd);
    }
    fn group_begun(&mut self, label: &str) {
        self.group_begin(label);
    }
    fn group_ended(&mut self) {
        self.group_end();
    }
}

/// Kept for compatibility: `Core` now notifies the journal about undo groups itself, so
/// calling the `Core` methods directly is enough.
pub fn begin_undo_group(core: &mut Core, _journal: &JournalWriter, label: &str) {
    core.begin_undo_group(label);
}

/// See [`begin_undo_group`].
pub fn end_undo_group(core: &mut Core, _journal: &JournalWriter) {
    core.end_undo_group();
}

// ───────────────────────────── autosave ─────────────────────────────

#[derive(Debug, Serialize, Deserialize)]
struct AutosaveFile {
    orpheus_autosave: u32,
    created: String,
    created_unix_ms: u64,
    /// Fingerprint of the saved files at the time of the snapshot.
    base: Option<String>,
    project: Value,
}

/// Periodic snapshots into `.autosave/` (DAT-07). Driven by the app: call [`tick`](Self::tick)
/// regularly (e.g. once a second) with the current snapshot and the core's dirty flag.
#[derive(Debug)]
pub struct Autosaver {
    dir: PathBuf,
    interval: Duration,
    keep: usize,
    last_write: Option<Instant>,
    last_doc: Weak<Document>,
    base: Option<String>,
}

impl Autosaver {
    pub fn new(project_root: &Path) -> Self {
        Self {
            dir: project_root.join(AUTOSAVE_DIR),
            interval: AUTOSAVE_INTERVAL,
            keep: AUTOSAVE_KEEP,
            last_write: None,
            last_doc: Weak::new(),
            base: None,
        }
    }
    pub fn with_interval(mut self, interval: Duration) -> Self {
        self.interval = interval;
        self
    }
    pub fn with_keep(mut self, keep: usize) -> Self {
        self.keep = keep.max(1);
        self
    }
    /// Fingerprint of the saved state (recorded in snapshots for diagnostics).
    pub fn set_base(&mut self, fingerprint: &str) {
        self.base = Some(fingerprint.to_owned());
    }

    /// Writes a snapshot if `dirty`, the document changed since the last snapshot and the
    /// interval elapsed. Returns the written file.
    pub fn tick(&mut self, doc: &Arc<Document>, dirty: bool) -> Result<Option<PathBuf>> {
        self.tick_at(doc, dirty, Instant::now())
    }

    /// [`tick`](Self::tick) with an explicit clock (tests).
    pub fn tick_at(
        &mut self,
        doc: &Arc<Document>,
        dirty: bool,
        now: Instant,
    ) -> Result<Option<PathBuf>> {
        if !dirty {
            return Ok(None);
        }
        if self
            .last_doc
            .upgrade()
            .is_some_and(|d| Arc::ptr_eq(&d, doc))
        {
            return Ok(None);
        }
        if self
            .last_write
            .is_some_and(|t| now.duration_since(t) < self.interval)
        {
            return Ok(None);
        }
        let p = self.write_now(doc)?;
        self.last_write = Some(now);
        self.last_doc = Arc::downgrade(doc);
        Ok(Some(p))
    }

    /// Writes a snapshot unconditionally.
    pub fn write_now(&mut self, doc: &Document) -> Result<PathBuf> {
        let now = SystemTime::now();
        let mut ms = unix_millis(now);
        let mut path = self.dir.join(format!("autosave-{ms:013}.json"));
        while path.exists() {
            ms += 1;
            path = self.dir.join(format!("autosave-{ms:013}.json"));
        }
        let file = AutosaveFile {
            orpheus_autosave: AUTOSAVE_FORMAT,
            created: fsutil::rfc3339(now),
            created_unix_ms: ms,
            base: self.base.clone(),
            project: project::document_to_value(doc)?,
        };
        let bytes = serde_json::to_vec(&file).map_err(|e| StorageError::json(&path, e))?;
        write_atomic(&path, &bytes)?;
        self.prune()?;
        Ok(path)
    }

    fn prune(&self) -> Result<()> {
        let mut files = list_autosaves(&self.dir)?;
        while files.len() > self.keep {
            let (_, oldest) = files.remove(0);
            fs::remove_file(&oldest).map_err(|e| StorageError::io(&oldest, e))?;
        }
        Ok(())
    }
}

/// Autosave files sorted oldest → newest, with their timestamp (ms).
fn list_autosaves(dir: &Path) -> Result<Vec<(u64, PathBuf)>> {
    let mut out: Vec<(u64, PathBuf)> = fsutil::list_files(dir, "json")?
        .into_iter()
        .filter_map(|p| {
            let stem = p
                .file_stem()?
                .to_str()?
                .strip_prefix("autosave-")?
                .parse::<u64>()
                .ok()?;
            Some((stem, p))
        })
        .collect();
    out.sort();
    Ok(out)
}

/// Reads an autosave snapshot into a document.
pub fn load_autosave(path: &Path) -> Result<Document> {
    let bytes = fs::read(path).map_err(|e| StorageError::io(path, e))?;
    let f: AutosaveFile = crate::json::from_bytes(&bytes, path)?;
    project::value_to_document(f.project, path)
}

// ───────────────────────────── recovery ─────────────────────────────

/// What [`detect_recovery`] found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecoveryInfo {
    /// Edit lines in the journal (0 = none).
    pub journal_commands: usize,
    /// Newest autosave written after the last full save.
    pub newer_autosave: Option<PathBuf>,
}

impl RecoveryInfo {
    pub fn needed(&self) -> bool {
        self.journal_commands > 0 || self.newer_autosave.is_some()
    }
}

/// Reads journal lines (header + entries). A torn last line (crash mid-write) is ignored.
fn read_journal(path: &Path) -> Result<Option<(JournalHeader, Vec<JournalLine>, usize)>> {
    let f = match File::open(path) {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(StorageError::io(path, e)),
    };
    let mut lines = BufReader::new(f).lines();
    let header: JournalHeader = match lines.next() {
        Some(Ok(l)) => match serde_json::from_str(&l) {
            Ok(h) => h,
            Err(_) => return Ok(None),
        },
        _ => return Ok(None),
    };
    let mut out = Vec::new();
    let mut bad = 0;
    for l in lines {
        let l = l.map_err(|e| StorageError::io(path, e))?;
        if l.trim().is_empty() {
            continue;
        }
        match parse_line(&l) {
            Ok(j) => out.push(j),
            Err(e) => {
                tracing::warn!(error = %e, "skipping unreadable journal line");
                bad += 1;
            }
        }
    }
    Ok(Some((header, out, bad)))
}

/// Checks for unsaved work left by a crash (DAT-07: "if a newer autosave/journal is found →
/// recovery dialog"). Cheap: reads the journal and file times only.
pub fn detect_recovery(root: &Path) -> Result<RecoveryInfo> {
    let mut journal_commands = 0;
    if let Some((header, lines, _)) = read_journal(&root.join(JOURNAL_FILE))? {
        let n = lines
            .iter()
            .filter(|l| matches!(l, JournalLine::Command(_)))
            .count();
        // A journal left over from before the last save (crash between save and reset) is stale.
        if n > 0 && header.base == project::fingerprint(root)? {
            journal_commands = n;
        }
    }
    let saved_ms = fs::metadata(root.join(SHOW_FILE))
        .and_then(|m| m.modified())
        .map(unix_millis)
        .unwrap_or(0);
    let newer_autosave = list_autosaves(&root.join(AUTOSAVE_DIR))?
        .into_iter()
        .rev()
        .find(|(ms, _)| *ms > saved_ms)
        .map(|(_, p)| p);
    Ok(RecoveryInfo {
        journal_commands,
        newer_autosave,
    })
}

/// Where the recovered document came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RecoverySource {
    /// Saved project + `applied` journal commands (`failed` commands were rejected and skipped).
    Journal {
        applied: usize,
        failed: usize,
    },
    Autosave(PathBuf),
    /// Nothing newer than the saved project.
    Saved,
}

#[derive(Debug, Clone)]
pub struct Recovered {
    pub project: LoadedProject,
    pub source: RecoverySource,
    pub warnings: Vec<String>,
}

/// Recovers unsaved work: loads the saved project and replays the journal (edits, undo, redo,
/// undo groups) through a fresh [`Core`]. If the journal is missing or belongs to another
/// saved state (fingerprint mismatch) the newest newer autosave is used instead.
///
/// The returned document is **not** saved; the caller shows it as dirty and decides.
pub fn recover(root: &Path, opts: &LoadOptions) -> Result<Recovered> {
    let mut loaded = project::load_project(root, opts)?;
    let mut warnings = Vec::new();
    let info = detect_recovery(root)?;

    if let Some((header, lines, bad)) = read_journal(&root.join(JOURNAL_FILE))? {
        let has_commands = lines.iter().any(|l| matches!(l, JournalLine::Command(_)));
        if has_commands && header.base == loaded.fingerprint {
            if bad > 0 {
                warnings.push(format!("{bad} unreadable journal line(s) skipped"));
            }
            let mut core = Core::new(loaded.document.clone(), EventBus::new());
            let (mut applied, mut failed) = (0, 0);
            for line in lines {
                match line {
                    JournalLine::Marker(MarkerLine {
                        marker: GroupMark::Begin,
                        label,
                    }) => {
                        core.begin_undo_group(label.as_deref().unwrap_or(""));
                    }
                    JournalLine::Marker(MarkerLine {
                        marker: GroupMark::End,
                        ..
                    }) => core.end_undo_group(),
                    JournalLine::Command(cmd) => match core.execute(*cmd) {
                        Ok(_) => applied += 1,
                        Err(e) => {
                            failed += 1;
                            warnings.push(format!(
                                "journal command rejected: {} ({})",
                                e.message, e.hint
                            ));
                        }
                    },
                }
            }
            loaded.document = (**core.document()).clone();
            return Ok(Recovered {
                project: loaded,
                source: RecoverySource::Journal { applied, failed },
                warnings,
            });
        }
        if has_commands {
            warnings.push("the journal belongs to a different saved state and was ignored".into());
        }
    }

    if let Some(p) = info.newer_autosave {
        loaded.document = load_autosave(&p)?;
        return Ok(Recovered {
            project: loaded,
            source: RecoverySource::Autosave(p),
            warnings,
        });
    }
    Ok(Recovered {
        project: loaded,
        source: RecoverySource::Saved,
        warnings,
    })
}

/// Discards recovery data (user chose "don't recover"): removes the journal and autosaves.
pub fn discard_recovery(root: &Path) -> Result<()> {
    let j = root.join(JOURNAL_FILE);
    if j.exists() {
        fs::remove_file(&j).map_err(|e| StorageError::io(&j, e))?;
    }
    let a = root.join(AUTOSAVE_DIR);
    if a.exists() {
        fs::remove_dir_all(&a).map_err(|e| StorageError::io(&a, e))?;
    }
    Ok(())
}
