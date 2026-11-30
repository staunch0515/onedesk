//! Where the data lives (D264) and where the worker executable is.

use std::path::{Path, PathBuf};

/// `ONEDESK_DATA_DIR` wins; otherwise `~/Library/Application Support/onedesk/` (macOS; see `system_data_dir`) for release
/// builds and `…/onedesk-dev/` for debug builds. A first-version `onedesk.db` in it is never touched or moved (D403).
pub fn default_data_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("ONEDESK_DATA_DIR").filter(|d| !d.is_empty()) {
        return PathBuf::from(dir);
    }
    system_data_dir(if cfg!(debug_assertions) { "onedesk-dev" } else { "onedesk" })
}

/// The system's folder for an application's data, `name` under it: `~/Library/Application Support/` on macOS,
/// `$XDG_DATA_HOME` (else `~/.local/share/`) elsewhere (Linux).
pub fn system_data_dir(name: &str) -> PathBuf {
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("/tmp"));
    if cfg!(target_os = "macos") {
        return home.join("Library").join("Application Support").join(name);
    }
    let base = std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).filter(|d| d.is_absolute()).unwrap_or_else(|| home.join(".local").join("share"));
    base.join(name)
}

/// The folder every installation starts with (and where the first-version database is moved to).
pub fn workspace_dir(data_dir: &Path) -> PathBuf {
    workspace_path(data_dir, "default")
}

/// `<data dir>/workspaces/<folder>`.
pub fn workspace_path(data_dir: &Path, folder: &str) -> PathBuf {
    data_dir.join("workspaces").join(folder)
}

/// `ONEDESK_WORKER_BIN`, else `onedesk-worker` next to the running executable.
pub fn resolve_worker_bin() -> PathBuf {
    if let Some(p) = std::env::var_os("ONEDESK_WORKER_BIN").filter(|p| !p.is_empty()) {
        return PathBuf::from(p);
    }
    let exe = std::env::current_exe().unwrap_or_default();
    exe.parent().unwrap_or_else(|| Path::new(".")).join("onedesk-worker")
}
