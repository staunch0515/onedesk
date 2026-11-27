//! Where a Unix socket file goes so that its path fits the system's limit. The one place that knows the
//! limit and the fallback: the worker sockets of the main process and of `onedesk-mcp`, and the MCP socket.

use std::path::{Path, PathBuf};

/// macOS limits socket paths to 103 bytes.
pub const MAX_PATH: usize = 100;

/// `<the per-user temporary folder>/<name>`, or `/tmp/<name>` when that is too long for a socket path.
pub fn short_path(name: &str) -> PathBuf {
    short_path_in(&std::env::temp_dir(), name)
}

pub fn short_path_in(tmp: &Path, name: &str) -> PathBuf {
    let path = tmp.join(name);
    if path.as_os_str().len() < MAX_PATH {
        path
    } else {
        PathBuf::from("/tmp").join(name)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_temporary_folder_falls_back_to_tmp() {
        assert_eq!(short_path_in(Path::new("/var/folders/ab/T"), "od-1-0.sock"), PathBuf::from("/var/folders/ab/T/od-1-0.sock"));
        let long = PathBuf::from(format!("/{}", "x".repeat(MAX_PATH)));
        assert_eq!(short_path_in(&long, "od-1-0.sock"), PathBuf::from("/tmp/od-1-0.sock"));
    }
}
