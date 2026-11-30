//! macOS (stage 4 §16.3).

use std::ffi::CStr;
use std::path::{Path, PathBuf};

use crate::secrets::SecretStore;
use crate::util::KResult;

/// Renames `from` (in folder `fd`) to `to` (in folder `td`) unless something is there: 0 or -1 with `errno`.
pub fn rename_noreplace(fd: libc::c_int, from: &CStr, td: libc::c_int, to: &CStr) -> libc::c_int {
    // SAFETY: valid descriptors and C strings.
    unsafe { libc::renameatx_np(fd, from.as_ptr(), td, to.as_ptr(), libc::RENAME_EXCL) }
}

/// The start time of a process (`None`: no such process), as the system reports it (`proc_pidinfo(PROC_PIDTBSDINFO)`).
pub fn start_time(pid: i32) -> Option<(i64, i64)> {
    let mut info: libc::proc_bsdinfo = unsafe { std::mem::zeroed() };
    let size = std::mem::size_of::<libc::proc_bsdinfo>() as i32;
    // SAFETY: the buffer is a properly sized, zeroed `proc_bsdinfo`.
    let n = unsafe { libc::proc_pidinfo(pid, libc::PROC_PIDTBSDINFO, 0, &mut info as *mut _ as *mut libc::c_void, size) };
    (n == size).then_some((info.pbi_start_tvsec as i64, info.pbi_start_tvusec as i64))
}

/// `NSFileManager trashItemAtURL:resultingItemURL:error:` — the way Finder does it ("Put Back" works), and it needs no
/// access to `~/.Trash` itself (a process without Full Disk Access gets `EPERM` there, round 17 coordinator report).
pub fn trash(src: &Path) -> KResult<PathBuf> {
    use objc2_foundation::{NSFileManager, NSString, NSURL};
    objc2::rc::autoreleasepool(|_| {
        let url = NSURL::fileURLWithPath(&NSString::from_str(&src.display().to_string()));
        let mut out: Option<objc2::rc::Retained<NSURL>> = None;
        match NSFileManager::defaultManager().trashItemAtURL_resultingItemURL_error(&url, Some(&mut out)) {
            Ok(()) => Ok(out.and_then(|u| u.path()).map(|p| PathBuf::from(p.to_string())).unwrap_or_default()),
            Err(e) => Err(crate::files::trash_error(e.code() as i64, e.localizedDescription().to_string())),
        }
    })
}

/// `/usr/bin/open <path>` or `/usr/bin/open -R <path>` (the path is absolute: never an option).
pub fn open_path(path: &Path, reveal: bool) -> Result<(), String> {
    let mut c = std::process::Command::new("/usr/bin/open");
    if reveal {
        c.arg("-R");
    }
    c.arg(path).env_clear().stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
    let mut child = c.spawn().map_err(|e| e.to_string())?;
    // Reaped in the background; `open` returns at once.
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

/// The system's keychain under `service` (generic passwords).
pub fn keychain(service: &str) -> Option<std::sync::Arc<dyn SecretStore>> {
    Some(std::sync::Arc::new(KeychainStore { service: service.to_string() }))
}

/// The macOS keychain (generic passwords of one service).
pub struct KeychainStore {
    pub service: String,
}

impl SecretStore for KeychainStore {
    fn get(&self, account: &str) -> Result<Option<String>, String> {
        let e = keyring::Entry::new(&self.service, account).map_err(|e| e.to_string())?;
        match e.get_password() {
            Ok(v) => Ok(Some(v)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(e) => Err(e.to_string()),
        }
    }
    fn set(&self, account: &str, value: &str) -> Result<(), String> {
        keyring::Entry::new(&self.service, account).and_then(|e| e.set_password(value)).map_err(|e| e.to_string())
    }
    fn delete(&self, account: &str) -> Result<(), String> {
        let e = keyring::Entry::new(&self.service, account).map_err(|e| e.to_string())?;
        match e.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(e) => Err(e.to_string()),
        }
    }
    fn delete_prefix(&self, prefix: &str) -> Result<usize, String> {
        let accounts = self.accounts_with_prefix(prefix)?;
        for a in &accounts {
            self.delete(a)?;
        }
        Ok(accounts.len())
    }
    fn list(&self, prefix: &str) -> Result<Vec<String>, String> {
        self.accounts_with_prefix(prefix)
    }
}

impl KeychainStore {
    /// The accounts of this service that start with `prefix` (attributes only: no secret value is read, so no prompt).
    fn accounts_with_prefix(&self, prefix: &str) -> Result<Vec<String>, String> {
        use security_framework::item::{ItemClass, ItemSearchOptions, Limit};
        /// errSecItemNotFound: nothing stored under this service.
        const NOT_FOUND: i32 = -25300;
        let found = ItemSearchOptions::new().class(ItemClass::generic_password()).service(&self.service).load_attributes(true).limit(Limit::All).search();
        let results = match found {
            Ok(r) => r,
            Err(e) if e.code() == NOT_FOUND => return Ok(Vec::new()),
            Err(e) => return Err(e.to_string()),
        };
        Ok(results.iter().filter_map(|r| r.simplify_dict()).filter_map(|d| d.get("acct").cloned()).filter(|a| a.starts_with(prefix)).collect())
    }
}

/// Whether a symbolic link's own mode bits mean nothing (Linux: always 0777, never consulted).
pub const LINK_MODE_IGNORED: bool = false;
