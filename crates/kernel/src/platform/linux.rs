//! Linux (stage 4 §16.3): the web version's host (stage 4.5) and servers.

use std::ffi::CStr;
use std::path::{Path, PathBuf};

use crate::secrets::SecretStore;
use crate::util::{invalid, KResult};

/// Renames `from` (in folder `fd`) to `to` (in folder `td`) unless something is there (`renameat2` with
/// `RENAME_NOREPLACE`; `EINVAL` where the file system cannot).
pub fn rename_noreplace(fd: libc::c_int, from: &CStr, td: libc::c_int, to: &CStr) -> libc::c_int {
    // SAFETY: valid descriptors and C strings.
    unsafe { libc::renameat2(fd, from.as_ptr(), td, to.as_ptr(), libc::RENAME_NOREPLACE) }
}

/// The start time in clock ticks after boot (`/proc/<pid>/stat`, field 22), as `(ticks, 0)`. Only ever compared with a
/// value recorded on the same system, so the unit does not matter.
pub fn start_time(pid: i32) -> Option<(i64, i64)> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    // The command name (field 2) is in parentheses and may hold spaces: count from the last `)`.
    let rest = &stat[stat.rfind(')')? + 1..];
    let ticks = rest.split_whitespace().nth(19)?.parse().ok()?;
    Some((ticks, 0))
}

/// No system Trash the kernel knows how to use here.
pub fn trash(_src: &Path) -> KResult<PathBuf> {
    Err(invalid("trashUnavailable"))
}

/// `xdg-open <path>`; showing a file in its folder opens the folder.
pub fn open_path(path: &Path, reveal: bool) -> Result<(), String> {
    let target = if reveal { path.parent().unwrap_or(path) } else { path };
    let mut child = std::process::Command::new("xdg-open")
        .arg(target)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map_err(|e| e.to_string())?;
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

/// No keychain yet: the values stay in memory (the host of stage 7 brings its own store, D526).
pub fn keychain(_service: &str) -> Option<std::sync::Arc<dyn SecretStore>> {
    None
}

/// Whether a symbolic link's own mode bits mean nothing (Linux: always 0777, never consulted).
pub const LINK_MODE_IGNORED: bool = true;
