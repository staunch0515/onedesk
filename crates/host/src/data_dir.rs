//! Where the data lives (D264) and where the worker executable is.

use std::path::{Path, PathBuf};

/// `ONEDESK_DATA_DIR` wins; otherwise `~/Library/Application Support/onedesk/` (macOS) or
/// `$XDG_DATA_HOME/onedesk/`, else `~/.local/share/onedesk/` (other platforms) for release builds, and
/// `…/onedesk-dev/` for debug builds. A first-version `onedesk.db` in it is never touched or moved (D403).
pub fn default_data_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("ONEDESK_DATA_DIR").filter(|d| !d.is_empty()) {
        return PathBuf::from(dir);
    }
    let name = if cfg!(debug_assertions) { "onedesk-dev" } else { "onedesk" };
    app_data_root().join(name)
}

/// The folder that holds applications' data folders.
#[cfg(target_os = "macos")]
fn app_data_root() -> PathBuf {
    home().join("Library").join("Application Support")
}

/// The XDG base directory specification: `$XDG_DATA_HOME` when it is an absolute path, else `~/.local/share`.
#[cfg(not(target_os = "macos"))]
fn app_data_root() -> PathBuf {
    match std::env::var_os("XDG_DATA_HOME").map(PathBuf::from) {
        Some(d) if d.is_absolute() => d,
        _ => home().join(".local").join("share"),
    }
}

fn home() -> PathBuf {
    std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("/tmp"))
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
