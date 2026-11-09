use std::path::PathBuf;

/// Homebrew (Apple Silicon and Intel) and MacPorts.
pub fn tool_dirs() -> Vec<PathBuf> {
    ["/opt/homebrew/bin", "/usr/local/bin", "/opt/local/bin"]
        .into_iter()
        .map(PathBuf::from)
        .collect()
}
