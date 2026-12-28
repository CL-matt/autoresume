use anyhow::{Context, Result};
use std::path::PathBuf;

/// Returns the local data directory (`%LOCALAPPDATA%\autoresume` on Windows,
/// overridable via `AUTORESUME_HOME` for isolated testing).
pub fn data_dir() -> Result<PathBuf> {
    if let Some(override_dir) = std::env::var_os("AUTORESUME_HOME") {
        let path = PathBuf::from(override_dir);
        if !path.as_os_str().is_empty() {
            std::fs::create_dir_all(&path)
                .with_context(|| format!("create data dir {}", path.display()))?;
            return Ok(path);
        }
    }
    #[cfg(windows)]
    let base = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .context("LOCALAPPDATA is not set")?;
    #[cfg(not(windows))]
    let base = std::env::var_os("HOME")
        .map(|h| PathBuf::from(h).join(".local").join("share"))
        .context("HOME is not set")?;

    let dir = base.join("autoresume");
    std::fs::create_dir_all(&dir).with_context(|| format!("create data dir {}", dir.display()))?;
    Ok(dir)
}

pub fn db_path() -> Result<PathBuf> {
    Ok(data_dir()?.join("state.db"))
}

pub fn log_path() -> Result<PathBuf> {
    Ok(data_dir()?.join("desktop.log"))
}
