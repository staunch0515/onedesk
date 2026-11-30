//! Installing and removing plugin packages (round 4, §2.1): only the main process copies or moves
//! plugin files; the worker reads them. Everything here is plain file work and knows no plugin.

use std::io;
use std::path::{Path, PathBuf};

/// Packages larger than this are refused before anything is copied.
pub use onedesk_kernel::util::MAX_PLUGIN_PACKAGE_BYTES as MAX_PACKAGE_BYTES;

/// Why a package folder is refused (the `reason` of an `invalid` error).
#[derive(Debug, PartialEq, Eq)]
pub enum Problem {
    NotAbsolute,
    NotFolder,
    NoManifest,
    /// Any link at all (D312): a package is plain files and folders.
    Symlink,
    TooBig,
}

impl Problem {
    pub fn reason(&self) -> &'static str {
        match self {
            Problem::NotAbsolute => "notAbsolute",
            Problem::NotFolder => "notFolder",
            Problem::NoManifest => "noManifest",
            Problem::Symlink => "symlink",
            Problem::TooBig => "tooBig",
        }
    }
}

pub fn safe_segment(s: &str) -> bool {
    !s.is_empty() && s != "." && s != ".." && !s.contains(['/', '\\', '\0']) && !s.starts_with('.')
}

/// Looks at a package folder without copying it: a real folder with a readable manifest, no
/// symbolic link anywhere inside, at most `limit` bytes.
pub fn check_package(root: &Path, limit: u64) -> Result<(), Problem> {
    if !root.is_absolute() {
        return Err(Problem::NotAbsolute);
    }
    let meta = std::fs::symlink_metadata(root).map_err(|_| Problem::NotFolder)?;
    if !meta.is_dir() {
        return Err(Problem::NotFolder);
    }
    if std::fs::read_to_string(root.join("manifest.json")).is_err() {
        return Err(Problem::NoManifest);
    }
    let mut total = 0u64;
    walk(root, limit, &mut total)
}

fn walk(dir: &Path, limit: u64, total: &mut u64) -> Result<(), Problem> {
    let entries = std::fs::read_dir(dir).map_err(|_| Problem::NotFolder)?;
    for entry in entries {
        let entry = entry.map_err(|_| Problem::NotFolder)?;
        let path = entry.path();
        let meta = std::fs::symlink_metadata(&path).map_err(|_| Problem::NotFolder)?;
        if meta.file_type().is_symlink() {
            return Err(Problem::Symlink);
        } else if meta.is_dir() {
            walk(&path, limit, total)?;
        } else {
            *total += meta.len();
        }
        if *total > limit {
            return Err(Problem::TooBig);
        }
    }
    Ok(())
}

/// Copies a package without following links: a link is refused (the check already did, this is the
/// second line of defence against a package that changed in between).
pub fn copy_package(src: &Path, dest: &Path) -> io::Result<()> {
    std::fs::create_dir_all(dest)?;
    for entry in std::fs::read_dir(src)? {
        let entry = entry?;
        if onedesk_kernel::util::is_junk_name(&entry.file_name()) {
            continue;
        }
        let from = entry.path();
        let to = dest.join(entry.file_name());
        let meta = std::fs::symlink_metadata(&from)?;
        if meta.file_type().is_symlink() {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "package contains a link"));
        } else if meta.is_dir() {
            copy_package(&from, &to)?;
        } else {
            std::fs::copy(&from, &to)?;
        }
    }
    Ok(())
}

/// `<plugins>/.tmp`: where packages are copied before the final rename and checked once more.
pub fn tmp_dir(plugin_root: &Path) -> PathBuf {
    plugin_root.join(".tmp")
}

/// The process named in a `.tmp` entry: `<id>-<version>-<pid>` (a copy being installed) or `unpacked-<pid>-<n>`
/// (a package file unpacked for one request).
fn tmp_owner(name: &str) -> Option<i32> {
    let last = || name.rsplit_once('-').and_then(|(_, pid)| pid.parse::<i32>().ok());
    let unpacked = name.strip_prefix("unpacked-").and_then(|rest| rest.split('-').next()).and_then(|pid| pid.parse::<i32>().ok());
    unpacked.or_else(last).filter(|pid| *pid > 0)
}

fn process_alive(pid: i32) -> bool {
    // SAFETY: signal 0 only checks.
    #[cfg(target_os = "macos")]
    return unsafe { libc::kill(pid, 0) == 0 || *libc::__error() == libc::EPERM };
    #[cfg(not(target_os = "macos"))]
    return unsafe { libc::kill(pid, 0) == 0 } || std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM);
}

/// Removes what a process that crashed left in `<plugins>/.tmp` (called once when the main process starts): every
/// entry there is in use only for the length of one install or one inspection, by the process named in it. An entry
/// whose process still runs (this one, another instance, `onedesk-mcp`) is left alone. Returns how many were removed.
pub fn clean_tmp(plugin_root: &Path) -> usize {
    let Ok(entries) = std::fs::read_dir(tmp_dir(plugin_root)) else { return 0 };
    let mut removed = 0;
    for entry in entries.filter_map(|e| e.ok()) {
        if tmp_owner(&entry.file_name().to_string_lossy()).is_some_and(process_alive) {
            continue;
        }
        let path = entry.path();
        // A link is removed itself, never followed.
        let gone = if entry.file_type().is_ok_and(|t| t.is_dir()) { std::fs::remove_dir_all(&path) } else { std::fs::remove_file(&path) };
        if gone.is_ok() {
            removed += 1;
        }
    }
    removed
}

/// `<plugins>/.removed`: removed versions are moved here, never deleted.
pub fn removed_dir(plugin_root: &Path) -> PathBuf {
    plugin_root.join(".removed")
}

/// Moves `<plugins>/<id>/<version>` to `.removed/<id>/<version>-<millis>`. The folder is exact, so a
/// plugin id like `x-1.2.3` cannot be mistaken for version `1.2.3` of plugin `x`.
pub fn remove_version(plugin_root: &Path, id: &str, version: &str) -> io::Result<PathBuf> {
    let src = plugin_root.join(id).join(version);
    if !src.is_dir() {
        return Err(io::Error::new(io::ErrorKind::NotFound, "not installed"));
    }
    let trash = removed_dir(plugin_root).join(id);
    std::fs::create_dir_all(&trash)?;
    let millis = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0);
    let dest = trash.join(format!("{version}-{millis}"));
    std::fs::rename(&src, &dest)?;
    Ok(dest)
}

/// Whether exactly `<id>@<version>` was removed by the user (so the next start must not put a built-in copy back).
pub fn was_removed(plugin_root: &Path, id: &str, version: &str) -> bool {
    let Ok(entries) = std::fs::read_dir(removed_dir(plugin_root).join(id)) else { return false };
    entries.filter_map(|e| e.ok()).any(|e| {
        let name = e.file_name().to_string_lossy().into_owned();
        name.rsplit_once('-').is_some_and(|(v, millis)| v == version && !millis.is_empty() && millis.bytes().all(|b| b.is_ascii_digit()))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn leftovers_in_tmp_are_removed_but_not_those_of_a_running_process() {
        let root = tempfile::tempdir().unwrap();
        let tmp = tmp_dir(root.path());
        // No `.tmp` at all: nothing to do.
        assert_eq!(clean_tmp(root.path()), 0);
        // A process that is certainly gone: one we started and waited for.
        let mut child = std::process::Command::new("/usr/bin/true").spawn().unwrap();
        let dead = child.id();
        child.wait().unwrap();
        let me = std::process::id();
        std::fs::create_dir_all(tmp.join(format!("org.x-1.0.0-{dead}/locales"))).unwrap();
        std::fs::write(tmp.join(format!("org.x-1.0.0-{dead}/main.js")), "x").unwrap();
        std::fs::create_dir_all(tmp.join(format!("unpacked-{dead}-3/pkg"))).unwrap();
        std::fs::write(tmp.join("stray"), "x").unwrap();
        std::fs::create_dir_all(tmp.join(format!("org.y-2.0.0-{me}"))).unwrap();
        std::fs::create_dir_all(tmp.join(format!("unpacked-{me}-0"))).unwrap();
        // Outside `.tmp` nothing is touched, also not through a link.
        std::fs::create_dir_all(root.path().join("org.z/1.0.0")).unwrap();
        std::fs::create_dir_all(root.path().join(".removed/org.z/0.9.0-1")).unwrap();
        std::os::unix::fs::symlink(root.path().join("org.z"), tmp.join("link")).unwrap();
        assert_eq!(clean_tmp(root.path()), 4);
        let mut left: Vec<String> = std::fs::read_dir(&tmp).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
        left.sort();
        assert_eq!(left, [format!("org.y-2.0.0-{me}"), format!("unpacked-{me}-0")]);
        assert!(root.path().join("org.z/1.0.0").is_dir());
        assert!(root.path().join(".removed/org.z/0.9.0-1").is_dir());
        assert_eq!(clean_tmp(root.path()), 0);
    }

    #[test]
    fn tmp_entries_name_their_process() {
        assert_eq!(tmp_owner("org.x-1.0.0-123"), Some(123));
        assert_eq!(tmp_owner("org.x-pre-1.0.0-rc.1-77"), Some(77));
        assert_eq!(tmp_owner("unpacked-456-2"), Some(456));
        // A plugin whose id is `unpacked`: the last part is the process.
        assert_eq!(tmp_owner("unpacked-1.0.0-9"), Some(9));
        assert_eq!(tmp_owner("stray"), None);
        assert_eq!(tmp_owner("x-0"), None);
    }

    fn package(root: &Path) {
        std::fs::create_dir_all(root).unwrap();
        std::fs::write(root.join("manifest.json"), "{}").unwrap();
        std::fs::write(root.join("main.js"), "export default {};").unwrap();
    }

    #[test]
    fn accepts_a_plain_package_and_copies_it() {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("pkg");
        package(&src);
        std::fs::create_dir_all(src.join("locales")).unwrap();
        std::fs::write(src.join("locales/en-US.json"), "{}").unwrap();
        assert_eq!(check_package(&src, MAX_PACKAGE_BYTES), Ok(()));
        let dest = tmp.path().join("out");
        copy_package(&src, &dest).unwrap();
        assert!(dest.join("locales/en-US.json").is_file() && dest.join("main.js").is_file());
    }

    #[test]
    fn copy_leaves_appledouble_and_ds_store_behind() {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("pkg");
        package(&src);
        std::fs::create_dir_all(src.join("locales")).unwrap();
        std::fs::write(src.join("locales/en-US.json"), "{}").unwrap();
        std::fs::write(src.join("._main.js"), [0xffu8, 0xfe]).unwrap();
        std::fs::write(src.join("._manifest.json"), [0xffu8]).unwrap();
        std::fs::write(src.join("locales/._en-US.json"), [0xffu8]).unwrap();
        std::fs::write(src.join(".DS_Store"), [0u8]).unwrap();
        let dest = tmp.path().join("out");
        copy_package(&src, &dest).unwrap();
        assert!(dest.join("main.js").is_file() && dest.join("locales/en-US.json").is_file());
        for junk in ["._main.js", "._manifest.json", "locales/._en-US.json", ".DS_Store"] {
            assert!(!dest.join(junk).exists(), "{junk}");
        }
    }

    #[test]
    fn refuses_what_is_not_a_package_folder() {
        let tmp = tempfile::tempdir().unwrap();
        assert_eq!(check_package(Path::new("relative/path"), MAX_PACKAGE_BYTES), Err(Problem::NotAbsolute));
        assert_eq!(check_package(&tmp.path().join("missing"), MAX_PACKAGE_BYTES), Err(Problem::NotFolder));
        let file = tmp.path().join("file.txt");
        std::fs::write(&file, "x").unwrap();
        assert_eq!(check_package(&file, MAX_PACKAGE_BYTES), Err(Problem::NotFolder));
        let empty = tmp.path().join("empty");
        std::fs::create_dir_all(&empty).unwrap();
        assert_eq!(check_package(&empty, MAX_PACKAGE_BYTES), Err(Problem::NoManifest));
    }

    #[test]
    fn refuses_any_link_inside_a_package() {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("pkg");
        package(&src);
        // Even a link that stays inside the package.
        std::os::unix::fs::symlink(src.join("main.js"), src.join("alias.js")).unwrap();
        assert_eq!(check_package(&src, MAX_PACKAGE_BYTES), Err(Problem::Symlink));
        // Pointing outside, or at a folder: the same answer.
        std::fs::remove_file(src.join("alias.js")).unwrap();
        let outside = tmp.path().join("secret.txt");
        std::fs::write(&outside, "secret").unwrap();
        std::os::unix::fs::symlink(&outside, src.join("leak.txt")).unwrap();
        assert_eq!(check_package(&src, MAX_PACKAGE_BYTES), Err(Problem::Symlink));
        std::fs::remove_file(src.join("leak.txt")).unwrap();
        std::fs::create_dir_all(src.join("dir")).unwrap();
        std::os::unix::fs::symlink(src.join("dir"), src.join("dirlink")).unwrap();
        assert_eq!(check_package(&src, MAX_PACKAGE_BYTES), Err(Problem::Symlink));
    }

    #[test]
    fn copy_never_follows_a_link_even_if_one_appears_after_the_check() {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("pkg");
        package(&src);
        assert_eq!(check_package(&src, MAX_PACKAGE_BYTES), Ok(()));
        let outside = tmp.path().join("secret.txt");
        std::fs::write(&outside, "secret").unwrap();
        std::os::unix::fs::symlink(&outside, src.join("late.txt")).unwrap();
        assert!(copy_package(&src, &tmp.path().join("out")).is_err());
    }

    #[test]
    fn refuses_oversized_packages() {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("pkg");
        package(&src);
        std::fs::write(src.join("big.bin"), vec![0u8; 5000]).unwrap();
        assert_eq!(check_package(&src, 1000), Err(Problem::TooBig));
        assert_eq!(check_package(&src, 1_000_000), Ok(()));
    }

    #[test]
    fn removal_moves_to_the_removed_folder_and_is_remembered_exactly() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        package(&root.join("org.x.alpha").join("0.1.0"));
        package(&root.join("x-1.2.3").join("0.1.0"));
        assert!(!was_removed(root, "org.x.alpha", "0.1.0"));
        let moved = remove_version(root, "org.x.alpha", "0.1.0").unwrap();
        assert!(moved.is_dir() && !root.join("org.x.alpha/0.1.0").exists());
        assert!(was_removed(root, "org.x.alpha", "0.1.0"));
        assert!(!was_removed(root, "org.x.alpha", "0.2.0"));
        assert!(remove_version(root, "org.x.alpha", "0.1.0").is_err());
        // An id that looks like another plugin's id and version does not collide.
        assert!(!was_removed(root, "x", "1.2.3"));
        remove_version(root, "x-1.2.3", "0.1.0").unwrap();
        assert!(was_removed(root, "x-1.2.3", "0.1.0"));
        assert!(!was_removed(root, "x", "1.2.3-0.1.0"));
        // A version with a dash is matched whole.
        package(&root.join("org.x.beta").join("1.0.0-beta"));
        remove_version(root, "org.x.beta", "1.0.0-beta").unwrap();
        assert!(was_removed(root, "org.x.beta", "1.0.0-beta"));
        assert!(!was_removed(root, "org.x.beta", "1.0.0"));
    }
}
