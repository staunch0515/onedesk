//! iOS (stage 4 §16.3; the phone comes in stage 9, which fills these in).

use std::ffi::CStr;
use std::path::{Path, PathBuf};

use crate::secrets::SecretStore;
use crate::util::{invalid, KResult};

/// Renames `from` (in folder `fd`) to `to` (in folder `td`) unless something is there.
pub fn rename_noreplace(fd: libc::c_int, from: &CStr, td: libc::c_int, to: &CStr) -> libc::c_int {
    // SAFETY: valid descriptors and C strings.
    unsafe { libc::renameatx_np(fd, from.as_ptr(), td, to.as_ptr(), libc::RENAME_EXCL) }
}

/// No programs run on the phone.
pub fn start_time(_pid: i32) -> Option<(i64, i64)> {
    None
}

pub fn trash(_src: &Path) -> KResult<PathBuf> {
    Err(invalid("trashUnavailable"))
}

/// The shell opens files and links on the phone.
pub fn open_path(_path: &Path, _reveal: bool) -> Result<(), String> {
    Err("unsupported".into())
}

pub fn keychain(_service: &str) -> Option<std::sync::Arc<dyn SecretStore>> {
    None
}

/// Whether a symbolic link's own mode bits mean nothing (Linux: always 0777, never consulted).
pub const LINK_MODE_IGNORED: bool = false;
