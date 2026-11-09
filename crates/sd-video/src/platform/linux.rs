use std::path::PathBuf;

pub fn tool_dirs() -> Vec<PathBuf> {
    [
        "/usr/bin",
        "/usr/local/bin",
        "/snap/bin",
        "/var/lib/flatpak/exports/bin",
    ]
    .into_iter()
    .map(PathBuf::from)
    .collect()
}
