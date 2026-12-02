//! The key store of a multi-person host (stage 4.5 §6, 网-10, 核-14): one person's secrets in an encrypted file
//! (`onedesk_formats::keyfile`), opened with the vault key the host hands over for the time the person is logged in.
//!
//! Several processes of the same person use the file at once (the host itself and one worker per open workspace), so
//! every operation locks `secrets.odkeys.lock`, reads the file fresh, and a change rewrites the whole file (temporary
//! file with mode 0600, `fsync`, rename, `fsync` of the folder).

use std::collections::BTreeMap;
use std::fs::{File, OpenOptions};
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

pub use onedesk_formats::keyfile::Key32;
use onedesk_formats::keyfile;

use crate::secrets::SecretStore;

pub struct FileStore {
    path: PathBuf,
    vault: Key32,
}

impl FileStore {
    /// `folder`: the person's folder (holds `secrets.odkeys`). The file is made on the first write.
    pub fn new(folder: &Path, vault: Key32) -> FileStore {
        FileStore { path: folder.join(keyfile::SECRETS_FILE), vault }
    }

    fn lock(&self, exclusive: bool) -> Result<File, String> {
        let f = OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .mode(0o600)
            .open(self.path.with_extension("odkeys.lock"))
            .map_err(|e| format!("keyfile lock: {e}"))?;
        if exclusive { f.lock() } else { f.lock_shared() }.map_err(|e| format!("keyfile lock: {e}"))?;
        Ok(f)
    }

    fn read(&self) -> Result<BTreeMap<String, String>, String> {
        match std::fs::read(&self.path) {
            Ok(bytes) => keyfile::open(&self.vault, &bytes).map_err(|e| format!("keyfile: {}", e.reason.code())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(BTreeMap::new()),
            Err(e) => Err(format!("keyfile: {e}")),
        }
    }

    fn write(&self, map: &BTreeMap<String, String>) -> Result<(), String> {
        let bytes = keyfile::seal(&self.vault, map);
        let tmp = self.path.with_extension("odkeys.tmp");
        let io = |e: std::io::Error| format!("keyfile write: {e}");
        {
            let mut f = OpenOptions::new().create(true).truncate(true).write(true).mode(0o600).open(&tmp).map_err(io)?;
            f.write_all(&bytes).map_err(io)?;
            f.sync_all().map_err(io)?;
        }
        std::fs::rename(&tmp, &self.path).map_err(io)?;
        if let Some(dir) = self.path.parent() {
            if let Ok(d) = File::open(dir) {
                let _ = d.sync_all();
            }
        }
        Ok(())
    }

    fn change(&self, f: impl FnOnce(&mut BTreeMap<String, String>) -> usize) -> Result<usize, String> {
        let _lock = self.lock(true)?;
        let mut map = self.read()?;
        let n = f(&mut map);
        if n > 0 {
            self.write(&map)?;
        }
        Ok(n)
    }
}

impl SecretStore for FileStore {
    fn get(&self, account: &str) -> Result<Option<String>, String> {
        let _lock = self.lock(false)?;
        Ok(self.read()?.remove(account))
    }

    fn set(&self, account: &str, value: &str) -> Result<(), String> {
        self.change(|m| {
            if m.get(account).map(String::as_str) == Some(value) {
                return 0;
            }
            m.insert(account.to_string(), value.to_string());
            1
        })
        .map(|_| ())
    }

    fn delete(&self, account: &str) -> Result<(), String> {
        self.change(|m| usize::from(m.remove(account).is_some())).map(|_| ())
    }

    fn delete_prefix(&self, prefix: &str) -> Result<usize, String> {
        self.change(|m| {
            let before = m.len();
            m.retain(|k, _| !k.starts_with(prefix));
            before - m.len()
        })
    }

    fn list(&self, prefix: &str) -> Result<Vec<String>, String> {
        let _lock = self.lock(false)?;
        Ok(self.read()?.into_keys().filter(|k| k.starts_with(prefix)).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn keeps_values_encrypted_and_shares_the_file_between_stores() {
        let dir = tempfile::tempdir().unwrap();
        let vault = Key32::random();
        let a = FileStore::new(dir.path(), vault.clone());
        let b = FileStore::new(dir.path(), vault.clone());
        assert_eq!(a.get("w/x").unwrap(), None);
        a.set("w/x", "plain-secret-1").unwrap();
        b.set("w/y", "plain-secret-2").unwrap();
        b.set("v/z", "plain-secret-3").unwrap();
        assert_eq!(b.get("w/x").unwrap().as_deref(), Some("plain-secret-1"));
        assert_eq!(a.list("w/").unwrap(), vec!["w/x".to_string(), "w/y".to_string()]);
        assert_eq!(a.delete_prefix("w/").unwrap(), 2);
        assert_eq!(b.list("").unwrap(), vec!["v/z".to_string()]);
        a.delete("v/z").unwrap();
        assert_eq!(b.get("v/z").unwrap(), None);
        a.set("w/x", "plain-secret-1").unwrap();
        // Nothing in the folder holds a value or the vault key in plain text; the file is the owner's only.
        for e in std::fs::read_dir(dir.path()).unwrap() {
            let p = e.unwrap().path();
            let bytes = std::fs::read(&p).unwrap();
            let text = String::from_utf8_lossy(&bytes);
            assert!(!text.contains("plain-secret") && !text.contains(&vault.to_hex()), "{}", p.display());
            assert_eq!(std::fs::metadata(&p).unwrap().permissions().mode() & 0o777, 0o600, "{}", p.display());
        }
        // Another key cannot read it.
        let wrong = FileStore::new(dir.path(), Key32::random());
        assert!(wrong.get("w/x").is_err());
        assert!(wrong.set("w/q", "v").is_err(), "a wrong key never overwrites the file");
        assert_eq!(a.get("w/x").unwrap().as_deref(), Some("plain-secret-1"));
    }

    #[test]
    fn many_writers_at_once_lose_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let vault = Key32::random();
        let threads: Vec<_> = (0..8)
            .map(|t| {
                let (p, v) = (dir.path().to_path_buf(), vault.clone());
                std::thread::spawn(move || {
                    let s = FileStore::new(&p, v);
                    for i in 0..20 {
                        s.set(&format!("t{t}/{i}"), "v").unwrap();
                    }
                })
            })
            .collect();
        for t in threads {
            t.join().unwrap();
        }
        assert_eq!(FileStore::new(dir.path(), vault).list("").unwrap().len(), 160);
    }
}
