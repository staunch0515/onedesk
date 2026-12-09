//! One person on the host (stage 4.5 §6, §7): their folder, their key file and the `Host` that runs their workers.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use onedesk_formats::keyfile::{self, Key32, Wraps};

use crate::{Host, HostConfig, WorkerExtras};

use super::config::{ServerConfig, PEOPLE};

/// `<host data>/people/<number>/`.
pub fn person_dir(data: &Path, number: &str) -> PathBuf {
    data.join(PEOPLE).join(number)
}

/// The person's “files” folder: the only folder their plugins may use on a host (§7.3).
pub const FILES: &str = "files";
/// Where “move to the Trash” puts things on a host (§7.3).
pub const DELETED: &str = ".deleted";
/// The worker's temporary files.
pub const TMP: &str = ".tmp";

/// A running person: their `Host` and, while they are logged in, the vault key.
pub struct PersonHost {
    pub number: String,
    pub host: Arc<Host>,
    pub vault: Key32,
    pub last_used: Mutex<Instant>,
}

impl PersonHost {
    pub fn touch(&self) {
        *self.last_used.lock().unwrap() = Instant::now();
    }
}

/// Makes the person's folder (0700) and their files folder.
pub fn prepare(dir: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::DirBuilderExt;
    for d in [dir.to_path_buf(), dir.join(FILES), dir.join(FILES).join(DELETED), dir.join(TMP)] {
        if !d.exists() {
            std::fs::DirBuilder::new().recursive(true).mode(0o700).create(&d)?;
        }
    }
    Ok(())
}

pub fn read_wraps(dir: &Path) -> Result<Wraps, String> {
    match std::fs::read(dir.join(keyfile::WRAPS_FILE)) {
        Ok(b) => Wraps::parse(&b).map_err(|e| e.reason.code().to_string()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Wraps::default()),
        Err(e) => Err(e.to_string()),
    }
}

pub fn write_wraps(dir: &Path, w: &Wraps) -> std::io::Result<()> {
    super::write_private(&dir.join(keyfile::WRAPS_FILE), &w.to_bytes())
}

/// The passphrase made slow (Argon2id; only when someone set one, §6.2).
pub fn passphrase_kek(passphrase: &str, salt: &[u8], kdf: &serde_json::Value) -> Result<Key32, String> {
    use argon2::{Algorithm, Argon2, Params, Version};
    let m = kdf["m"].as_u64().unwrap_or(PASS_M as u64) as u32;
    let t = kdf["t"].as_u64().unwrap_or(PASS_T as u64) as u32;
    let p = kdf["p"].as_u64().unwrap_or(1) as u32;
    let params = Params::new(m, t, p, Some(32)).map_err(|e| e.to_string())?;
    let mut out = [0u8; 32];
    Argon2::new(Algorithm::Argon2id, Version::V0x13, params).hash_password_into(passphrase.as_bytes(), salt, &mut out).map_err(|e| e.to_string())?;
    Ok(Key32(out))
}

/// Argon2id: 64 MiB, 3 passes (OWASP's first recommendation).
const PASS_M: u32 = 64 * 1024;
const PASS_T: u32 = 3;
pub const PASSPHRASE: &str = "passphrase";

/// A passphrase wrap of `vault`.
pub fn passphrase_wrap(vault: &Key32, passphrase: &str, now: i64) -> Result<keyfile::Wrap, String> {
    let salt = keyfile::new_salt();
    let kdf = serde_json::json!({ "alg": "argon2id", "m": PASS_M, "t": PASS_T, "p": 1 });
    let kek = passphrase_kek(passphrase, &salt, &kdf)?;
    Ok(keyfile::wrap(vault, &kek, PASSPHRASE, PASSPHRASE, &salt, Some(kdf), now))
}

pub fn open_with_passphrase(w: &keyfile::Wrap, passphrase: &str) -> Result<Key32, String> {
    let salt = onedesk_formats::keys::unhex(&w.salt).ok_or("salt")?;
    let kek = passphrase_kek(passphrase, &salt, w.kdf.as_ref().unwrap_or(&serde_json::Value::Null))?;
    keyfile::unwrap(w, &kek).map_err(|_| "wrongPassphrase".to_string())
}

/// What the person's workers are started with on this host (§7.2, §7.3).
pub fn worker_extras(cfg: &ServerConfig, dir: &Path, vault: Key32) -> WorkerExtras {
    let mut args = Vec::new();
    if !cfg.allow_process {
        args.push("--no-process".to_string());
    }
    if !cfg.allow_folders {
        args.push("--files-only".to_string());
        args.push(dir.join(FILES).display().to_string());
    }
    args.push("--trash-into".to_string());
    args.push(dir.join(FILES).join(DELETED).display().to_string());
    if cfg.isolation == "landlock" {
        args.push("--confine".to_string());
        args.push(dir.display().to_string());
    }
    // Stage 4.5 §10.2: an external system's sign-in page sends the browser back here.
    args.push("--oauth-callback".to_string());
    args.push(format!("{}/oauth/callback", cfg.origin()));
    // Temporary files stay in the person's folder (the only place a shut-in worker may write).
    let env = vec![("TMPDIR".to_string(), dir.join(TMP).display().to_string())];
    // The root never comes onto a host (§8.4): the host only ever holds a device key the person's computer approved.
    use onedesk_protocol::method_id as id;
    let refuse = [id::CREATE, id::UPGRADE, id::RECOVERY_JOIN, id::RECOVERY_CODE, id::RECOVERY_EXPORT, id::CUSTODIAN_JOIN, id::ROTATE_PREPARE, id::ROTATE, id::ORG_CREATE, id::ORG_MEMBER_ISSUE, id::ORG_MEMBER_REVOKE, id::DEVICE_REVOKE, id::LOGIN_APPROVE]
        .iter()
        .map(|m| m.to_string())
        .collect();
    WorkerExtras { vault: Some((dir.to_path_buf(), vault)), args, env, refuse }
}

/// Starts the person's `Host` in their folder.
pub async fn start(cfg: &ServerConfig, data: &Path, number: &str, vault: Key32) -> Result<Arc<PersonHost>, String> {
    let dir = person_dir(data, number);
    prepare(&dir).map_err(|e| e.to_string())?;
    let program_dir = std::env::current_exe().ok().and_then(|p| p.parent().map(Path::to_path_buf));
    let next_to = |name: &str| program_dir.as_ref().map(|d| d.join(name));
    let worker_bin = if cfg.worker.is_empty() { crate::resolve_worker_bin() } else { PathBuf::from(&cfg.worker) };
    let builtin = if cfg.plugins.is_empty() { next_to("plugins").filter(|p| p.is_dir()) } else { Some(PathBuf::from(&cfg.plugins)) };
    let host_cfg = HostConfig {
        data_dir: dir.clone(),
        worker_bin,
        builtin_plugins: builtin,
        secrets: None,
        official: None,
        // The person's Host reaches the registry only for this host's own device key (§8.4: asking the person's
        // computer to approve it, taking in their card); browser logins are the host program's.
        registry: if cfg.registry.is_empty() { Some("off".into()) } else { Some(cfg.registry.clone()) },
    };
    let host = Host::start_with(host_cfg, worker_extras(cfg, &dir, vault.clone())).await.map_err(|e| e.0)?;
    Ok(Arc::new(PersonHost { number: number.to_string(), host, vault, last_used: Mutex::new(Instant::now()) }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_passphrase_opens_the_vault_and_a_wrong_one_does_not() {
        let vault = Key32::random();
        // Light parameters for the test (the real ones take a fraction of a second).
        let salt = keyfile::new_salt();
        let kdf = serde_json::json!({ "alg": "argon2id", "m": 256, "t": 1, "p": 1 });
        let w = keyfile::wrap(&vault, &passphrase_kek("correct horse", &salt, &kdf).unwrap(), PASSPHRASE, PASSPHRASE, &salt, Some(kdf), 0);
        assert_eq!(open_with_passphrase(&w, "correct horse").unwrap(), vault);
        assert_eq!(open_with_passphrase(&w, "wrong").unwrap_err(), "wrongPassphrase");
    }

    #[test]
    fn workers_get_the_host_policy() {
        let cfg = ServerConfig::default();
        let e = worker_extras(&cfg, Path::new("/srv/od/people/ABCD2345"), Key32::random());
        assert!(e.args.contains(&"--no-process".to_string()));
        assert!(e.args.windows(2).any(|w| w[0] == "--files-only" && w[1] == "/srv/od/people/ABCD2345/files"));
        assert!(e.args.windows(2).any(|w| w[0] == "--confine" && w[1] == "/srv/od/people/ABCD2345"));
        // §8.4: nothing that brings the root key onto the host; logging in as a device (the host device key) is fine.
        for m in [onedesk_protocol::method_id::CREATE, onedesk_protocol::method_id::RECOVERY_JOIN, onedesk_protocol::method_id::ROTATE, onedesk_protocol::method_id::LOGIN_APPROVE] {
            assert!(e.refuse.iter().any(|r| r == m), "{m}");
        }
        for m in [onedesk_protocol::method_id::LOGIN_START, onedesk_protocol::method_id::LOGIN_POLL] {
            assert!(!e.refuse.iter().any(|r| r == m), "{m}");
        }
        let open = ServerConfig { allow_process: true, allow_folders: true, isolation: "none".into(), ..ServerConfig::default() };
        let e = worker_extras(&open, Path::new("/p"), Key32::random());
        assert!(!e.args.iter().any(|a| a == "--no-process" || a == "--files-only" || a == "--confine"));
    }
}
