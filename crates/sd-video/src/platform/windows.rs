use std::path::PathBuf;

/// Common manual installs and the winget links folder.
pub fn tool_dirs() -> Vec<PathBuf> {
    let mut v = vec![PathBuf::from(r"C:\ffmpeg\bin")];
    if let Some(pf) = std::env::var_os("ProgramFiles") {
        v.push(PathBuf::from(pf).join("ffmpeg").join("bin"));
    }
    if let Some(la) = std::env::var_os("LOCALAPPDATA") {
        v.push(
            PathBuf::from(la)
                .join("Microsoft")
                .join("WinGet")
                .join("Links"),
        );
    }
    v
}
