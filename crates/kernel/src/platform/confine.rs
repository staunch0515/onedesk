//! Stage 4.5 §7.2 (网-4): shutting a worker into its person's folder on a multi-person host. Linux's Landlock (5.13 and
//! later): once a process restricts itself, it and everything it starts can only reach the folders named here, and no
//! later code (a plugin that broke out of its sandbox included) can lift that. Other systems have no Landlock: there
//! the host program refuses to start unless the administrator turned isolation off.

use std::path::{Path, PathBuf};

/// System folders a worker reads after it is shut in (libraries, certificates, name resolution).
const SYSTEM_READ: &[&str] = &["/usr", "/lib", "/lib64", "/etc", "/proc/self", "/dev/urandom", "/dev/null"];

/// Whether this system can shut a process in.
pub fn supported() -> bool {
    imp::supported()
}

/// Shuts this process into `rw` (read and write) plus `ro` (read only) and the system folders. Returns an error when
/// it could not be done in full; the caller ends rather than run open.
pub fn confine(rw: &[PathBuf], ro: &[PathBuf]) -> Result<(), String> {
    let mut read: Vec<PathBuf> = ro.to_vec();
    read.extend(SYSTEM_READ.iter().map(PathBuf::from).filter(|p| Path::new(p).exists()));
    imp::confine(rw, &read)
}

#[cfg(target_os = "linux")]
mod imp {
    use std::path::PathBuf;

    use landlock::{Access, AccessFs, CompatLevel, Compatible, Ruleset, RulesetAttr, RulesetCreatedAttr, RulesetStatus, ABI};

    const ABI_USED: ABI = ABI::V2;

    pub fn supported() -> bool {
        Ruleset::default().set_compatibility(CompatLevel::HardRequirement).handle_access(AccessFs::from_all(ABI::V1)).and_then(|r| r.create()).is_ok()
    }

    pub fn confine(rw: &[PathBuf], ro: &[PathBuf]) -> Result<(), String> {
        let status = Ruleset::default()
            .handle_access(AccessFs::from_all(ABI_USED))
            .and_then(|r| r.create())
            .and_then(|r| r.add_rules(landlock::path_beneath_rules(rw, AccessFs::from_all(ABI_USED))))
            .and_then(|r| r.add_rules(landlock::path_beneath_rules(ro, AccessFs::from_read(ABI_USED))))
            .and_then(|r| r.restrict_self())
            .map_err(|e| format!("landlock: {e}"))?;
        match status.ruleset {
            RulesetStatus::NotEnforced => Err("landlock: not enforced".into()),
            _ => Ok(()),
        }
    }
}

#[cfg(not(target_os = "linux"))]
mod imp {
    use std::path::PathBuf;

    pub fn supported() -> bool {
        false
    }

    pub fn confine(_rw: &[PathBuf], _ro: &[PathBuf]) -> Result<(), String> {
        Err("this system has no Landlock".into())
    }
}
