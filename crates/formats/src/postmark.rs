//! 7-0 §8.3 (D630): the registry's postmark — “this fingerprint was shown to me at that time, and it is entry number
//! `index` of my public log”. The registry signs the slip with its own key (Ed25519) and appends it to a log that only
//! grows; once a day it signs the log's head (how many entries, and the RFC 6962 root over them). A registry that later
//! changed an entry (to back-date it) would no longer match a head a reader kept (spec §27).

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::error::{FormatError, Reason};
use crate::keys;

pub const DOMAIN: &str = "onedesk-postmark/1";
pub const LOG_DOMAIN: &str = "onedesk-log/1";
pub const FORMAT: u64 = 1;

/// A postmark.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Slip {
    pub format: u64,
    /// The registry's public key (hex).
    pub registry: String,
    pub hash: String,
    pub root: String,
    /// Milliseconds, the registry's clock.
    pub at: i64,
    /// Its place in the log, from 0.
    pub index: u64,
    pub signature: String,
}

/// A signed head of the log.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Head {
    pub format: u64,
    pub registry: String,
    /// How many entries.
    pub size: u64,
    /// RFC 6962 root over the entries' leaves (the empty log: SHA-256 of nothing).
    pub root: String,
    pub at: i64,
    pub signature: String,
}

/// The text a postmark's signature covers.
pub fn slip_text(registry: &str, hash: &str, root: &str, at: i64, index: u64) -> String {
    format!("{DOMAIN}\nregistry {registry}\nroot {hash} {root}\nat {at}\nindex {index}")
}

/// The text a head's signature covers.
pub fn head_text(registry: &str, size: u64, root: &str, at: i64) -> String {
    format!("{LOG_DOMAIN}\nregistry {registry}\nsize {size}\nroot {root}\nat {at}")
}

/// A postmark's entry in the log: the SHA-256 of its signed text (a leaf of the log's tree).
pub fn entry(s: &Slip) -> [u8; 32] {
    Sha256::digest(slip_text(&s.registry, &s.hash, &s.root, s.at, s.index).as_bytes()).into()
}

/// The root of a log of `entries` (RFC 6962; the empty log is the SHA-256 of nothing).
pub fn log_root(entries: &[[u8; 32]]) -> String {
    if entries.is_empty() {
        return keys::sha256_hex(b"");
    }
    keys::hex(&crate::proof::tree_root(entries))
}

/// Checks a postmark is the registry's signature over `hash` `root`.
pub fn check(s: &Slip, hash: &str, root: &str) -> Result<(), FormatError> {
    if s.format != FORMAT {
        return Err(Reason::TooNew { what: "postmark", format: s.format, known: FORMAT }.into());
    }
    if s.hash != hash || s.root != root {
        return Err(Reason::BadSignature.into());
    }
    keys::check(&s.registry, slip_text(&s.registry, &s.hash, &s.root, s.at, s.index).as_bytes(), &s.signature)
}

/// Checks a head is its registry's signature.
pub fn check_head(h: &Head) -> Result<(), FormatError> {
    if h.format != FORMAT {
        return Err(Reason::TooNew { what: "log", format: h.format, known: FORMAT }.into());
    }
    keys::check(&h.registry, head_text(&h.registry, h.size, &h.root, h.at).as_bytes(), &h.signature)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keys::test_key::TestSigner;
    use crate::keys::Signer;

    #[test]
    fn a_postmark_checks_and_a_changed_one_does_not() {
        let k = TestSigner::new(5);
        let registry = k.public_key();
        let text = slip_text(&registry, "sha256", "ab", 1000, 3);
        let s = Slip { format: 1, registry: registry.clone(), hash: "sha256".into(), root: "ab".into(), at: 1000, index: 3, signature: k.sign(text.as_bytes()).unwrap() };
        check(&s, "sha256", "ab").unwrap();
        assert!(check(&s, "sha256", "cd").is_err());
        let mut back = s.clone();
        back.at = 900;
        assert!(check(&back, "sha256", "ab").is_err());
        assert_ne!(entry(&s), entry(&back));
    }
}
