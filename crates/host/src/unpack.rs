//! Unpacking a plugin package file (`<id>-<version>.odplugin`, a zip; D456). Only the main process does
//! this, before the usual folder checks (install.rs): the result is an ordinary package folder that the
//! worker inspects and the installer copies as before. Knows no plugin.
//!
//! The archive is read by the format library's one strict zip reader (stage 1 §3.7: stored or deflate, no
//! encryption, no zip64, one part, no links, plain relative names, local headers agree, sizes and CRCs match,
//! bounded before inflating; `._*`, `.DS_Store` and `__MACOSX/` skipped). What stays here: writing it to the
//! disk, finding the package's root, checking the file's name.

use std::path::{Path, PathBuf};

use onedesk_formats::{zip, Reason};

/// The extension of a package file.
pub use onedesk_kernel::util::PACKAGE_EXTENSION as EXTENSION;
/// At most this many entries in one package.
pub const MAX_ENTRIES: usize = 10_000;

/// Why a package file is refused (the `reason` of an `invalid` error, like install::Problem).
#[derive(Debug, PartialEq, Eq)]
pub enum Problem {
    NotPackage,
    TooBig,
    UnsafePath,
    Unsupported,
    Corrupt,
    NoManifest,
    NameMismatch,
}

impl Problem {
    pub fn reason(&self) -> &'static str {
        match self {
            Problem::NotPackage => "notPackage",
            Problem::TooBig => "tooBig",
            Problem::UnsafePath => "unsafePath",
            Problem::Unsupported => "unsupported",
            Problem::Corrupt => "corrupt",
            Problem::NoManifest => "noManifest",
            Problem::NameMismatch => "nameMismatch",
        }
    }
}

/// Whether `path` names a package file (by extension; `.zip` is accepted too). The kernel's, so that what a plugin
/// may ask to install and what the main process unpacks are judged by the same rule.
pub use onedesk_kernel::util::is_package_file;

fn problem(r: &Reason) -> Problem {
    match r {
        Reason::NotZip => Problem::NotPackage,
        Reason::TooBig => Problem::TooBig,
        Reason::UnsafePath | Reason::Duplicate => Problem::UnsafePath,
        Reason::Unsupported => Problem::Unsupported,
        _ => Problem::Corrupt,
    }
}

/// Unpacks `file` into the NEW folder `dest` (must not exist) and returns the package root inside it:
/// `dest` itself when `manifest.json` is at the top, or the single top-level folder that holds it (what
/// “Compress” in Finder makes). `limit` bounds the file and the unpacked total.
pub fn unpack(file: &Path, dest: &Path, limit: u64) -> Result<PathBuf, Problem> {
    let meta = std::fs::symlink_metadata(file).map_err(|_| Problem::NotPackage)?;
    if !meta.is_file() {
        return Err(Problem::NotPackage);
    }
    if meta.len() > limit {
        return Err(Problem::TooBig);
    }
    let bytes = std::fs::read(file).map_err(|_| Problem::NotPackage)?;
    let entries = zip::read(&bytes, &zip::Limits { max_entries: MAX_ENTRIES, ..zip::Limits::plugin(limit) }).map_err(|e| problem(&e.reason))?;
    std::fs::create_dir(dest).map_err(|_| Problem::NotPackage)?;
    if let Err(p) = write_entries(&entries, dest) {
        let _ = std::fs::remove_dir_all(dest);
        return Err(p);
    }
    let root = package_root(dest).ok_or_else(|| {
        let _ = std::fs::remove_dir_all(dest);
        Problem::NoManifest
    })?;
    if let Err(p) = check_file_name(file, &root) {
        let _ = std::fs::remove_dir_all(dest);
        return Err(p);
    }
    Ok(root)
}

fn write_entries(entries: &[zip::Entry], dest: &Path) -> Result<(), Problem> {
    for e in entries {
        // The reader gave only plain relative names; they join below `dest`.
        let path = e.name.split('/').fold(dest.to_path_buf(), |p, s| p.join(s));
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|_| Problem::Corrupt)?;
        }
        std::fs::write(&path, &e.data).map_err(|_| Problem::Corrupt)?;
    }
    Ok(())
}

fn package_root(dest: &Path) -> Option<PathBuf> {
    if dest.join("manifest.json").is_file() {
        return Some(dest.to_path_buf());
    }
    let dirs: Vec<PathBuf> = std::fs::read_dir(dest).ok()?.filter_map(|e| e.ok()).map(|e| e.path()).collect();
    match dirs.as_slice() {
        [only] if only.is_dir() && only.join("manifest.json").is_file() => Some(only.clone()),
        _ => None,
    }
}

/// A file named `<id>-<version>.odplugin` must hold exactly that id and version (other names are not checked:
/// the confirmation dialog shows what is inside).
fn check_file_name(file: &Path, root: &Path) -> Result<(), Problem> {
    let Some(stem) = file.file_stem().and_then(|s| s.to_str()) else { return Ok(()) };
    let text = std::fs::read_to_string(root.join("manifest.json")).map_err(|_| Problem::NoManifest)?;
    let m: serde_json::Value = serde_json::from_str(&text).map_err(|_| Problem::NoManifest)?;
    let (Some(id), Some(version)) = (m["id"].as_str(), m["version"].as_str()) else { return Ok(()) };
    let named_like_package = stem.split_once('-').is_some_and(|(_, rest)| rest.starts_with(|c: char| c.is_ascii_digit()));
    if file.extension().and_then(|e| e.to_str()) == Some(EXTENSION) && named_like_package && stem != format!("{id}-{version}") {
        return Err(Problem::NameMismatch);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use onedesk_formats::zip::{write_stored, Entry};

    fn zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
        write_stored(&entries.iter().map(|(n, d)| Entry::new(*n, d.to_vec())).collect::<Vec<_>>())
    }

    const MANIFEST: &[u8] = br#"{"id":"org.test.pkg","version":"1.2.0"}"#;

    fn put(dir: &Path, name: &str, bytes: &[u8]) -> PathBuf {
        let p = dir.join(name);
        std::fs::write(&p, bytes).unwrap();
        p
    }

    #[test]
    fn unpacks_a_package_with_the_manifest_at_the_top_and_skips_junk() {
        let tmp = tempfile::tempdir().unwrap();
        let file = put(tmp.path(), "org.test.pkg-1.2.0.odplugin", &zip(&[("manifest.json", MANIFEST), ("main.js", b"export default {};"), ("locales/en-US.json", b"{}"), ("._main.js", b"x"), ("__MACOSX/._x", b"x")]));
        let root = unpack(&file, &tmp.path().join("out"), 1 << 20).unwrap();
        assert_eq!(root, tmp.path().join("out"));
        assert_eq!(std::fs::read(root.join("manifest.json")).unwrap(), MANIFEST);
        assert!(root.join("locales/en-US.json").is_file());
        assert!(!root.join("._main.js").exists() && !root.join("__MACOSX").exists());
    }

    #[test]
    fn a_single_top_folder_holding_the_manifest_is_the_root() {
        let tmp = tempfile::tempdir().unwrap();
        let file = put(tmp.path(), "anything.zip", &zip(&[("pkg/manifest.json", MANIFEST), ("pkg/main.js", b"x")]));
        assert_eq!(unpack(&file, &tmp.path().join("out"), 1 << 20).unwrap(), tmp.path().join("out/pkg"));
    }

    /// The archive checks themselves are the format library's (its own tests); here: that they stop the unpacking and
    /// leave nothing behind, and what only this module checks.
    #[test]
    fn refuses_unsafe_names_bad_crcs_size_and_mismatched_file_names() {
        let tmp = tempfile::tempdir().unwrap();
        let cases: Vec<(&str, Vec<u8>, Problem)> = vec![
            ("a.odplugin", zip(&[("manifest.json", MANIFEST), ("../evil.js", b"x")]), Problem::UnsafePath),
            ("b.odplugin", zip(&[("manifest.json", MANIFEST), ("/abs.js", b"x")]), Problem::UnsafePath),
            ("c.odplugin", zip(&[("manifest.json", MANIFEST), ("MANIFEST.JSON", b"x")]), Problem::UnsafePath),
            ("d.odplugin", zip(&[("main.js", b"x")]), Problem::NoManifest),
            ("org.test.pkg-9.9.9.odplugin", zip(&[("manifest.json", MANIFEST)]), Problem::NameMismatch),
            ("e.odplugin", b"not a zip at all, just some text that is long enough".to_vec(), Problem::NotPackage),
        ];
        for (i, (name, bytes, want)) in cases.into_iter().enumerate() {
            let file = put(tmp.path(), name, &bytes);
            let dest = tmp.path().join(format!("out{i}"));
            assert_eq!(unpack(&file, &dest, 1 << 20).unwrap_err(), want, "{name}");
            assert!(!dest.exists(), "{name}: nothing is left behind");
        }
        let mut bad = zip(&[("manifest.json", MANIFEST)]);
        let at = bad.windows(MANIFEST.len()).position(|w| w == MANIFEST).unwrap();
        bad[at + 2] ^= 0xFF; // data no longer matches its CRC
        let file = put(tmp.path(), "f.odplugin", &bad);
        assert_eq!(unpack(&file, &tmp.path().join("outf"), 1 << 20).unwrap_err(), Problem::Corrupt);
        let file = put(tmp.path(), "g.odplugin", &zip(&[("manifest.json", MANIFEST)]));
        assert_eq!(unpack(&file, &tmp.path().join("outg"), 10).unwrap_err(), Problem::TooBig);
    }

    #[test]
    fn recognises_package_files_by_extension() {
        let tmp = tempfile::tempdir().unwrap();
        assert!(is_package_file(&put(tmp.path(), "x-1.0.0.odplugin", b"")));
        assert!(is_package_file(&put(tmp.path(), "x.ZIP", b"")));
        assert!(!is_package_file(&put(tmp.path(), "x.json", b"")));
        assert!(!is_package_file(tmp.path()));
    }
}
