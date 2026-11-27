//! Small shared helpers: errors, ids, time.

use std::collections::BTreeMap;

use onedesk_protocol::{ErrorCode, ProtocolError};

pub type KResult<T> = Result<T, ProtocolError>;

pub fn err(code: ErrorCode) -> ProtocolError {
    ProtocolError { code, params: BTreeMap::new(), detail: None }
}

pub fn err_p(code: ErrorCode, params: &[(&str, &str)]) -> ProtocolError {
    ProtocolError {
        code,
        params: params.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect(),
        detail: None,
    }
}

pub fn err_d(code: ErrorCode, detail: impl Into<String>) -> ProtocolError {
    ProtocolError { code, params: BTreeMap::new(), detail: Some(detail.into()) }
}

/// Files a file system adds beside a package's own (AppleDouble `._*` from copying to exFAT/FAT or
/// a zip, Finder's `.DS_Store`): never part of a package, never read or copied.
pub fn is_junk_name(name: &std::ffi::OsStr) -> bool {
    let n = name.to_string_lossy();
    n.starts_with("._") || n == ".DS_Store"
}

/// D461: whether `path` names a plugin package file — a regular file (a link is not one) whose extension is
/// `.odplugin`, or `.zip`, in any letter case.
pub fn is_package_file(path: &std::path::Path) -> bool {
    let ext = path.extension().and_then(|e| e.to_str()).map(|e| e.to_ascii_lowercase());
    matches!(ext.as_deref(), Some(PACKAGE_EXTENSION) | Some("zip")) && std::fs::symlink_metadata(path).is_ok_and(|m| m.is_file())
}

/// The extension of a plugin package file.
pub const PACKAGE_EXTENSION: &str = "odplugin";

pub fn internal(e: impl std::fmt::Display) -> ProtocolError {
    err_d(ErrorCode::Internal, e.to_string())
}

pub fn invalid(reason: &str) -> ProtocolError {
    err_p(ErrorCode::Invalid, &[("reason", reason)])
}

pub fn invalid_params(detail: impl Into<String>) -> ProtocolError {
    err_d(ErrorCode::InvalidParams, detail)
}

pub fn not_found(what: &str) -> ProtocolError {
    err_p(ErrorCode::NotFound, &[("what", what)])
}

pub fn denied(reason: &str) -> ProtocolError {
    err_p(ErrorCode::Denied, &[("reason", reason)])
}

/// D368: `denied/outsideGrant` names the path the call gave (as given, at most 200 characters).
pub fn outside_grant(path: &str) -> ProtocolError {
    let shown: String = path.chars().take(200).collect();
    err_p(ErrorCode::Denied, &[("reason", "outsideGrant"), ("path", &shown)])
}

/// Milliseconds since the epoch.
pub fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// 128 random bits from the system's random source (`getentropy` on macOS), as 32 lowercase hex digits (K11).
pub fn new_id() -> String {
    let mut b = [0u8; 16];
    if getrandom::fill(&mut b).is_err() {
        // One retry; the system source failing twice means the system is broken: stop, never fall back.
        getrandom::fill(&mut b).expect("system random source unavailable");
    }
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// D359: the fingerprint the user confirms (install and import): SHA-256, lowercase hex.
pub fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

/// A result as the JSON a protocol method answers with.
pub(crate) fn to_value<T: serde::Serialize>(v: T) -> KResult<serde_json::Value> {
    serde_json::to_value(v).map_err(internal)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_unique_and_hex() {
        let a = new_id();
        let b = new_id();
        assert_ne!(a, b);
        assert_eq!(a.len(), 32);
        assert!(a.chars().all(|c| c.is_ascii_hexdigit()));
    }

    #[test]
    fn many_ids_are_unique_lowercase_hex() {
        let mut seen = std::collections::HashSet::new();
        for _ in 0..100_000 {
            let id = new_id();
            assert_eq!(id.len(), 32);
            assert!(id.chars().all(|c| matches!(c, '0'..='9' | 'a'..='f')), "{id}");
            assert!(seen.insert(id));
        }
    }

    /// A rough look (not a test of randomness): every hex digit about 1/16 of the time, so not a constant or a counter.
    #[test]
    fn hex_digits_are_spread_evenly() {
        let mut count = [0usize; 16];
        for _ in 0..10_000 {
            for c in new_id().chars() {
                count[c.to_digit(16).unwrap() as usize] += 1;
            }
        }
        let total: usize = count.iter().sum();
        for n in count {
            let share = n as f64 / total as f64;
            assert!((share - 1.0 / 16.0).abs() < 0.01, "{count:?}");
        }
    }

    #[test]
    fn sha256_known_vector() {
        assert_eq!(sha256_hex(b"abc"), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    }
}
