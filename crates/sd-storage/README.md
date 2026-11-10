# sd-storage

Persistence for Orpheus (ТЗ §10). Library crate; errors via `thiserror` (`StorageError`, every
variant has `hint()` — "what happened → what to do").

## Responsibility

| Area | Module | Requirements |
|---|---|---|
| `<Name>.sdshow/` folder: load/save/create/copy, sticky file names, entity order, `.bak` rotation | `project` | §10.2, DAT-01, DAT-02, DAT-04, PLG-15, DAT-11 (copy) |
| Deterministic JSON (struct field order, sorted maps, 2 spaces, trailing `\n`) | `json` | DAT-01 |
| Atomic writes (temp in same dir → fsync → rename → dir fsync), streaming SHA-256, RFC 3339 | `fsutil` | DAT-02, DAT-06 |
| Schema migrations `v → v+1` on the combined project value | `migrate` | DAT-03 |
| Media paths: project-relative / `{MEDIA}/…` / external, forward slashes | `media` | DAT-05 |
| Bulk relink: stored path → abs hint → (name,size) → SHA-256 | `relink` | DAT-06 |
| Autosave snapshots, command journal (`EditObserver`), crash recovery | `autosave` | DAT-07, NFR-06 |
| Collect / Package into a self-contained folder | `package` | DAT-08 |
| Content-addressed cache with LRU size limit | `cache` | DAT-09 |
| `settings.toml` in the OS config dir | `settings` | DAT-10 |
| `.lock` file | `lock` | DAT-11 |

## Public API (short)

```rust
// project
load_project(root, &LoadOptions) -> Result<LoadedProject>   // { document, read_only, warnings, migrated_from, files, fingerprint }
save_project(root, &Document, &mut FileMap, &SaveOptions) -> Result<SaveReport>
create_project(root, name) / copy_project(src, dst)
project::document_to_value / value_to_document / fingerprint
// migrations
Migrations::builtin().with(from, fn(Value) -> Result<Value, String>).migrate(value, from, to); migrate(value, from)
// media & relink
MediaRoots, media::{to_stored, resolve, media_ref_for, stored_kind}
relink(&doc, &RelinkContext) -> RelinkReport { entries }  .commands() -> Option<CommandPayload::Batch> / .apply(&mut doc)
fsutil::{write_atomic, sha256_file, sha256_bytes, now_rfc3339}
// autosave / journal / recovery
JournalWriter::start(root, fingerprint)  // Clone; impl EditObserver; reset(fp) after save; group_begin/group_end
autosave::{begin_undo_group, end_undo_group}(core, journal, ..)
Autosaver::new(root).tick(&Arc<Document>, dirty)
detect_recovery(root) -> RecoveryInfo;  recover(root, &LoadOptions) -> Recovered { project, source, warnings }
autosave::discard_recovery(root)
// package, cache, settings, lock
package::collect(&doc, src_root, &MediaRoots, dest) -> PackageReport
cache::{ContentCache, CacheKey}  get/put/evict/clear
AppSettings::{default_path, load, load_or_default, save, media_roots}
lock::ProjectLock::{acquire, acquire_force, read}
```

### App integration (expected flow)

1. `detect_recovery(root)` → if `needed()`, ask the user; `recover()` or `discard_recovery()`.
2. `load_project` → `Core::new(doc)`; `core.set_read_only(loaded.read_only)`.
3. `let j = JournalWriter::start(root, &loaded.fingerprint)`; `core.set_observer(Box::new(j.clone()))`.
   Undo groups are journaled automatically (`EditObserver::group_begun/ended`).
4. Every ~1 s: `autosaver.tick(core.document(), core.is_dirty())`.
5. Save: `let r = save_project(...)`; `j.reset(&r.fingerprint)`; `core.mark_saved()`.

## Format decisions (for the ADR)

* **Key order**: known fields in sd-model declaration order, unknown fields/free-form objects
  sorted (serde_json `Map` = `BTreeMap`; `preserve_order` must stay off — a unit test trips if
  it gets enabled by feature unification).
* **File names** `players|screens|sequences/<stem>.json`: `slug(name)`, or the id for names
  without latin letters, made unique with the UUID's random tail; Windows reserved names are
  avoided. Names are **sticky** (tracked by id in `FileMap`), so renames don't move files.
* **Order** of those entities is stored in a storage-owned `"order"` key in `show.json`
  (stripped on load; never reaches `Project::extra`).
* **Backups (DAT-02)**: before a save that changes anything, the previous data files are copied
  to `.bak/1/` (older ones shift to `.bak/2..5`, the 6th is dropped). Each slot is a complete,
  loadable project. Only changed files are rewritten. Saves are atomic per file, not across files.
* **Autosave**: `.autosave/autosave-<ms>.json` (combined value), last 10 kept, removed by a full
  save. **Journal**: `.journal.ndjson`, header with the saved-files fingerprint, then one
  `Command` per line (plus undo-group marker lines); flushed per line, `fsync` optional.
* A project-local `.gitignore` is created on first save if missing.

## What must NOT be here

* No UI, no Qt, no dialogs (return data; the UI asks the user).
* No business logic of edits — documents change only through `sd_core::Core` commands
  (recovery replays commands; relink returns commands).
* No media decoding/probing (sd-audio / sd-video / sd-docs), no plugin loading (sd-plugin-host).
* No real-time code; nothing here may be called from the audio callback.
* No dependency on engine crates (§8.8): only `sd-model` and `sd-core`.

## REP-02

Pure Rust, no system libraries; builds offline from the vendored/locked crates with
`cargo build -p sd-storage`. Tests: `cargo test -p sd-storage` (golden files in
`tests/golden/v{N}/`; regenerate current-version files with `ORPHEUS_UPDATE_GOLDEN=1` after an
intentional, migrated format change).

## TODO

* ZIP output for Collect/Package (needs an archive crate + ADR); folder output works.
* Lock: owner-pid liveness check (platform code under `platform/*`).

## Timelines (M6)

`timelines/<stem>.json` — по файлу на таймлайн, имена «липкие», порядок — `show.json →
order.timelines` (ключ пишется только при наличии таймлайнов, так что старые проекты
сохраняются байт-в-байт). Схема не менялась. Золотой проект: `tests/golden/v1/concert.sdshow`.
