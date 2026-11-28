//! The signature of a plugin package (`.odplugin`; spec §15.4): `signature.json` beside the files, signing the id, the
//! version and every other file's SHA-256 (`onedesk-plugin/1`, unchanged since it was first written: it already
//! signed bytes as they are, rule R4).

use std::path::Path;

use crate::error::{FormatError, Reason};
use crate::keys::Signer;
use crate::sigfile::{self, Signing, SIGFILE};

pub use crate::zip::is_junk;

pub const PLUGIN_DOMAIN: &str = "onedesk-plugin/1";

/// spec §15.4: domain, id, version, then `<path> <sha256 of the file's bytes>` per file (sorted, `signature.json` left
/// out).
pub fn plugin_message(id: &str, version: &str, files: &[(&str, &[u8])]) -> String {
    sigfile::entries_message(PLUGIN_DOMAIN, &[id, version], files)
}

/// Every regular file under `dir` as (relative path with `/`, bytes), sorted by path: links refused, junk (`is_junk`)
/// skipped, `signature.json` at the top included as is. Bounded by `max_bytes`.
pub fn read_folder(dir: &Path, max_bytes: u64) -> Result<Vec<(String, Vec<u8>)>, FormatError> {
    fn walk(base: &Path, dir: &Path, prefix: &str, total: &mut u64, max: u64, out: &mut Vec<(String, Vec<u8>)>) -> Result<(), FormatError> {
        let rd = std::fs::read_dir(dir).map_err(|e| FormatError::with(Reason::Missing("manifest.json"), e.to_string()))?;
        for entry in rd {
            let entry = entry.map_err(|e| FormatError::with(Reason::Corrupt, e.to_string()))?;
            let name = entry.file_name().to_string_lossy().into_owned();
            if is_junk(&name) {
                continue;
            }
            let path = entry.path();
            let meta = std::fs::symlink_metadata(&path).map_err(|e| FormatError::with(Reason::Corrupt, e.to_string()))?;
            let rel = if prefix.is_empty() { name.clone() } else { format!("{prefix}/{name}") };
            if meta.file_type().is_symlink() {
                return Err(FormatError::with(Reason::UnsafePath, rel));
            }
            if meta.is_dir() {
                walk(base, &path, &rel, total, max, out)?;
            } else if meta.is_file() {
                *total = total.saturating_add(meta.len());
                if *total > max {
                    return Err(Reason::TooBig.into());
                }
                let data = std::fs::read(&path).map_err(|e| FormatError::with(Reason::Corrupt, e.to_string()))?;
                out.push((rel, data));
            } else {
                return Err(FormatError::with(Reason::UnsafePath, rel));
            }
        }
        let _ = base;
        Ok(())
    }
    let mut out = Vec::new();
    let mut total = 0u64;
    walk(dir, dir, "", &mut total, max_bytes, &mut out)?;
    out.sort_by(|a, b| a.0.as_bytes().cmp(b.0.as_bytes()));
    Ok(out)
}

/// The id and version `manifest.json` gives (only what the signature needs; the manifest is the kernel's to check).
fn id_version(files: &[(String, Vec<u8>)]) -> Option<(String, String)> {
    let m = files.iter().find(|(p, _)| p == "manifest.json")?;
    let v: serde_json::Value = serde_json::from_slice(&m.1).ok()?;
    Some((v.get("id")?.as_str()?.to_string(), v.get("version")?.as_str()?.to_string()))
}

/// The signing of a package's files: no `signature.json` → Unsigned; otherwise `sigfile::check` against
/// `plugin_message(manifest.id, manifest.version, every other file)`.
pub fn verify_files(files: &[(String, Vec<u8>)]) -> Signing {
    let Some(sig) = files.iter().find(|(p, _)| p == SIGFILE) else { return Signing::Unsigned };
    let Some((id, version)) = id_version(files) else { return Signing::Invalid { why: Reason::Schema("manifest") } };
    let list: Vec<(&str, &[u8])> = files.iter().map(|(p, d)| (p.as_str(), d.as_slice())).collect();
    sigfile::check(&sig.1, plugin_message(&id, &version, &list).as_bytes())
}

/// `signature.json` (a signature block, stage 2) for these files: what the program book's build and `onedesk-plugin
/// sign` write; a `signature.json` among them is left out.
pub fn sign_files(id: &str, version: &str, files: &[(String, Vec<u8>)], signer: &dyn crate::seal::Sealer) -> Result<Vec<u8>, FormatError> {
    let list: Vec<(&str, &[u8])> = files.iter().map(|(p, d)| (p.as_str(), d.as_slice())).collect();
    crate::seal::make(signer, plugin_message(id, version, &list).as_bytes())
}

/// `signature.json` of format 1 (a key signing directly): only for tests and old samples (R7).
pub fn sign_files_v1(id: &str, version: &str, files: &[(String, Vec<u8>)], signer: &dyn Signer) -> Result<Vec<u8>, FormatError> {
    let list: Vec<(&str, &[u8])> = files.iter().map(|(p, d)| (p.as_str(), d.as_slice())).collect();
    sigfile::make(signer, plugin_message(id, version, &list).as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keys::{self, test_key::TestSigner};

    fn files() -> Vec<(String, Vec<u8>)> {
        vec![
            ("main.js".into(), b"export default {};".to_vec()),
            ("manifest.json".into(), br#"{"id":"org.example.convert","version":"0.1.0"}"#.to_vec()),
            ("locales/en-US.json".into(), b"{}".to_vec()),
        ]
    }

    #[test]
    fn the_message_is_as_it_was_written_before() {
        let f = files();
        let list: Vec<(&str, &[u8])> = f.iter().map(|(p, d)| (p.as_str(), d.as_slice())).collect();
        let want = format!(
            "onedesk-plugin/1\norg.example.convert\n0.1.0\nlocales/en-US.json {}\nmain.js {}\nmanifest.json {}",
            keys::sha256_hex(b"{}"),
            keys::sha256_hex(b"export default {};"),
            keys::sha256_hex(br#"{"id":"org.example.convert","version":"0.1.0"}"#)
        );
        assert_eq!(plugin_message("org.example.convert", "0.1.0", &list), want);
    }

    #[test]
    fn valid_unsigned_and_every_change_invalid() {
        let k = TestSigner::new(6);
        let mut f = files();
        assert_eq!(verify_files(&f), Signing::Unsigned);
        // Format 1 (old packages) still checks.
        let mut old = f.clone();
        old.push((SIGFILE.into(), sign_files_v1("org.example.convert", "0.1.0", &old, &k).unwrap()));
        assert!(matches!(verify_files(&old), Signing::Valid { ref public_key, by: None, .. } if *public_key == k.public_key()));
        // Format 2: a device of person 6 signs; the publisher is the person's root.
        f.push((SIGFILE.into(), sign_files("org.example.convert", "0.1.0", &f, &crate::seal::tests::sealer(6, 7, 100)).unwrap()));
        assert!(matches!(verify_files(&f), Signing::Valid { ref public_key, by: Some(_), .. } if *public_key == k.public_key()));
        let bad = Signing::Invalid { why: Reason::BadSignature };
        let mut more = f.clone();
        more.push(("extra.js".into(), b"x".to_vec()));
        assert_eq!(verify_files(&more), bad);
        let fewer: Vec<_> = f.iter().filter(|(p, _)| p != "main.js").cloned().collect();
        assert_eq!(verify_files(&fewer), bad);
        let mut changed = f.clone();
        changed[0].1[0] = b'E';
        assert_eq!(verify_files(&changed), bad);
        let no_manifest: Vec<_> = f.iter().filter(|(p, _)| p != "manifest.json").cloned().collect();
        assert_eq!(verify_files(&no_manifest), Signing::Invalid { why: Reason::Schema("manifest") });
    }

    #[test]
    fn a_folder_reads_without_junk_and_refuses_links() {
        let tmp = tempfile::tempdir().unwrap();
        let d = tmp.path();
        std::fs::create_dir_all(d.join("lib")).unwrap();
        std::fs::write(d.join("manifest.json"), b"{}").unwrap();
        std::fs::write(d.join("lib/a.js"), b"a").unwrap();
        std::fs::write(d.join("._manifest.json"), b"junk").unwrap();
        std::fs::write(d.join(".DS_Store"), b"junk").unwrap();
        std::fs::create_dir_all(d.join("__MACOSX")).unwrap();
        std::fs::write(d.join("__MACOSX/x"), b"junk").unwrap();
        let got = read_folder(d, 1 << 20).unwrap();
        assert_eq!(got, vec![("lib/a.js".to_string(), b"a".to_vec()), ("manifest.json".to_string(), b"{}".to_vec())]);
        assert_eq!(read_folder(d, 2).unwrap_err().reason, Reason::TooBig);
        std::os::unix::fs::symlink("/etc/hosts", d.join("leak")).unwrap();
        assert_eq!(read_folder(d, 1 << 20).unwrap_err().reason, Reason::UnsafePath);
    }
}
