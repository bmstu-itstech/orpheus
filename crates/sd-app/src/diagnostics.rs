//! OBS-01 logging and OBS-03 local crash reports (no automatic upload — NFR-10).

use std::io::Write;
use std::path::{Path, PathBuf};

use tracing_subscriber::EnvFilter;

/// How many daily log files are kept (OBS-01 rotation).
pub const KEEP_LOG_FILES: usize = 14;

/// Initialise `tracing`: `RUST_LOG`-style filter, default `info`. Logs go to stderr and, if
/// `log_dir` is given, also to a daily file `orpheus-YYYY-MM-DD.log` there; older files beyond
/// [`KEEP_LOG_FILES`] are deleted (OBS-01). Returns the log file path, if any.
pub fn init_logging(log_dir: Option<&Path>) -> Option<PathBuf> {
    use tracing_subscriber::fmt::writer::MakeWriterExt;
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    let builder = tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_target(true);
    let file = log_dir.and_then(|d| {
        std::fs::create_dir_all(d).ok()?;
        prune_logs(d, KEEP_LOG_FILES);
        let path = d.join(format!("orpheus-{}.log", today()));
        let f = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
            .ok()?;
        Some((path, f))
    });
    match file {
        Some((path, f)) => {
            let _ = builder
                .with_ansi(false)
                .with_writer(std::sync::Mutex::new(f).and(std::io::stderr))
                .try_init();
            Some(path)
        }
        None => {
            let _ = builder.with_writer(std::io::stderr).try_init();
            None
        }
    }
}

/// Delete the oldest `orpheus-*.log` files so that at most `keep - 1` remain (today's file is
/// about to be opened). Names sort by date.
pub fn prune_logs(dir: &Path, keep: usize) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    let mut logs: Vec<PathBuf> = rd
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with("orpheus-") && n.ends_with(".log"))
        })
        .collect();
    logs.sort();
    let today = dir.join(format!("orpheus-{}.log", today()));
    logs.retain(|p| *p != today);
    let excess = logs.len().saturating_sub(keep.saturating_sub(1));
    for p in logs.into_iter().take(excess) {
        if let Err(e) = std::fs::remove_file(&p) {
            eprintln!("cannot remove old log {}: {e}", p.display());
        }
    }
}

fn today() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let days = secs / 86_400;
    // Civil date from days since epoch (Howard Hinnant's algorithm).
    let z = days as i64 + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02}")
}

/// RFC 3339 UTC timestamp (seconds precision) without external crates.
pub fn now_rfc3339() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let tod = secs % 86_400;
    format!(
        "{}T{:02}:{:02}:{:02}Z",
        today(),
        tod / 3600,
        (tod / 60) % 60,
        tod % 60
    )
}

/// OBS-03: write one crash report `crash/<time>.txt` (stack, versions, project, thread).
pub fn write_crash_report(
    crash_dir: &Path,
    project: &str,
    thread: &str,
    message: &str,
    backtrace: &str,
) -> std::io::Result<PathBuf> {
    let ts = now_rfc3339().replace(':', "-");
    std::fs::create_dir_all(crash_dir)?;
    let mut path = crash_dir.join(format!("{ts}.txt"));
    let mut n = 1;
    while path.exists() {
        path = crash_dir.join(format!("{ts}-{n}.txt"));
        n += 1;
    }
    let mut f = std::fs::File::create(&path)?;
    writeln!(
        f,
        "Orpheus {} crash report\nos: {} {}\nproject: {}\nthread: {}\n\n{}\n\n{}\n\n\
         No data was sent anywhere (NFR-10). Unsaved changes are restored from the autosave /\
         command journal on the next start (NFR-06).",
        env!("CARGO_PKG_VERSION"),
        std::env::consts::OS,
        std::env::consts::ARCH,
        project,
        thread,
        message,
        backtrace
    )?;
    Ok(path)
}

/// OBS-03: install a panic hook writing `crash/<time>.txt` (stack, versions, project).
pub fn install_crash_hook(crash_dir: PathBuf, project: String) {
    let prev = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let bt = std::backtrace::Backtrace::force_capture();
        let thread = std::thread::current();
        match write_crash_report(
            &crash_dir,
            &project,
            thread.name().unwrap_or("?"),
            &info.to_string(),
            &bt.to_string(),
        ) {
            Ok(p) => eprintln!("crash report: {}", p.display()),
            Err(e) => eprintln!("cannot write the crash report: {e}"),
        }
        prev(info);
    }));
}

#[cfg(test)]
mod tests {
    #[test]
    fn obs_03_crash_report_has_versions_project_thread_and_stack() {
        let dir = tempfile::tempdir().unwrap();
        let crash = dir.path().join("crash");
        let a =
            super::write_crash_report(&crash, "Show.sdshow", "orpheus-core", "boom", "bt").unwrap();
        let b = super::write_crash_report(&crash, "Show.sdshow", "main", "boom", "bt").unwrap();
        assert_ne!(a, b, "two crashes in one second keep both reports");
        let text = std::fs::read_to_string(&a).unwrap();
        for part in [
            env!("CARGO_PKG_VERSION"),
            "Show.sdshow",
            "orpheus-core",
            "boom",
            "bt",
        ] {
            assert!(text.contains(part), "{part} missing in {text}");
        }
        assert!(text.contains(std::env::consts::OS));
    }

    #[test]
    fn obs_01_old_daily_logs_are_pruned() {
        let dir = tempfile::tempdir().unwrap();
        for d in 1..=20 {
            std::fs::write(dir.path().join(format!("orpheus-2020-01-{d:02}.log")), "x").unwrap();
        }
        std::fs::write(dir.path().join("other.txt"), "keep").unwrap();
        super::prune_logs(dir.path(), 14);
        let mut left: Vec<String> = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        left.sort();
        assert_eq!(left.len(), 14, "13 old logs + other.txt: {left:?}");
        assert_eq!(left[0], "orpheus-2020-01-08.log", "oldest removed first");
        assert!(left.contains(&"other.txt".to_owned()));
    }

    #[test]
    fn rfc3339_shape() {
        let s = super::now_rfc3339();
        assert_eq!(s.len(), 20, "{s}");
        assert!(s.ends_with('Z') && s.as_bytes()[10] == b'T');
    }
}
