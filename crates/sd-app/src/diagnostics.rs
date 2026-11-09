//! OBS-01 logging and OBS-03 local crash reports (no automatic upload — NFR-10).

use std::io::Write;
use std::path::{Path, PathBuf};

use tracing_subscriber::EnvFilter;

/// Initialise `tracing`: `RUST_LOG`-style filter, default `info` (+ `orpheus=debug` in debug
/// builds). Logs go to stderr and, if `log_dir` is given, to a daily file there.
pub fn init_logging(log_dir: Option<&Path>) {
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    let builder = tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_target(true);
    let file = log_dir.and_then(|d| {
        std::fs::create_dir_all(d).ok()?;
        let name = format!("orpheus-{}.log", today());
        std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(d.join(name))
            .ok()
    });
    let _ = match file {
        Some(f) => builder
            .with_ansi(false)
            .with_writer(std::sync::Mutex::new(f))
            .try_init(),
        None => builder.with_writer(std::io::stderr).try_init(),
    };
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

/// OBS-03: install a panic hook writing `crash/<time>.txt` (stack, versions, project).
pub fn install_crash_hook(crash_dir: PathBuf, project: String) {
    let prev = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let bt = std::backtrace::Backtrace::force_capture();
        let ts = now_rfc3339().replace(':', "-");
        let _ = std::fs::create_dir_all(&crash_dir);
        if let Ok(mut f) = std::fs::File::create(crash_dir.join(format!("{ts}.txt"))) {
            let thread = std::thread::current();
            let _ = writeln!(
                f,
                "Orpheus {} crash report\nos: {} {}\nproject: {}\nthread: {}\n\n{}\n\n{}",
                env!("CARGO_PKG_VERSION"),
                std::env::consts::OS,
                std::env::consts::ARCH,
                project,
                thread.name().unwrap_or("?"),
                info,
                bt
            );
        }
        prev(info);
    }));
}

#[cfg(test)]
mod tests {
    #[test]
    fn rfc3339_shape() {
        let s = super::now_rfc3339();
        assert_eq!(s.len(), 20, "{s}");
        assert!(s.ends_with('Z') && s.as_bytes()[10] == b'T');
    }
}
