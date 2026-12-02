//! A host's key file (stage 4.5 §6, 网-10, 核-14): one person's secrets on a multi-person host, where there is no
//! keychain. Two files in the person's folder:
//!
//! - `secrets.odkeys`: `ODKF`, one format byte (1), a 24-byte random nonce, then XChaCha20-Poly1305 (associated data
//!   `onedesk-keyfile/1`) of a JSON object `{ account: value }`. The key is the **vault key**, 32 random bytes that
//!   exist on disk only wrapped;
//! - `secrets.keys.json`: `{ "format": 1, "wraps": [ … ] }`, the vault key wrapped once per way of opening it. A wrap is
//!   `{ id, kind, salt, nonce, key }` (hex): XChaCha20-Poly1305 of the vault key (associated data
//!   `onedesk-keyfile-wrap/1` and the wrap's id) under a key derived from what opens it:
//!   - `browser`: a browser's 32-byte random unlock code: SHA-256(`onedesk-keyfile-wrap/1`, 0, salt, code). The code is
//!     uniformly random, so a hash is all the derivation it needs;
//!   - `passphrase`: a passphrase the person chose, made slow by whoever holds it (Argon2id, parameters in `kdf`) before
//!     it comes here as 32 bytes.
//!
//! Pure bytes: reading, writing and locking the files is the caller's.

use std::collections::BTreeMap;

use chacha20poly1305::aead::{Aead, Payload};
use chacha20poly1305::{KeyInit, XChaCha20Poly1305};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::error::{FormatError, Reason};
use crate::keys::{hex, unhex};

const MAGIC: &[u8; 4] = b"ODKF";
pub const FORMAT: u8 = 1;
const DOMAIN: &[u8] = b"onedesk-keyfile/1";
const WRAP_DOMAIN: &[u8] = b"onedesk-keyfile-wrap/1";
const NONCE: usize = 24;
/// The secrets file's name in a person's folder.
pub const SECRETS_FILE: &str = "secrets.odkeys";
/// The wraps file's name.
pub const WRAPS_FILE: &str = "secrets.keys.json";

/// 32 secret bytes, zeroed when dropped.
#[derive(Clone, PartialEq, Eq)]
pub struct Key32(pub [u8; 32]);

impl Key32 {
    pub fn random() -> Key32 {
        Key32(random())
    }

    pub fn from_hex(s: &str) -> Option<Key32> {
        unhex(s.trim()).and_then(|v| <[u8; 32]>::try_from(v).ok()).map(Key32)
    }

    pub fn to_hex(&self) -> String {
        hex(&self.0)
    }
}

impl Drop for Key32 {
    fn drop(&mut self) {
        for b in self.0.iter_mut() {
            // SAFETY: a plain write to memory we own; volatile so the compiler keeps it.
            unsafe { std::ptr::write_volatile(b, 0) };
        }
    }
}

impl std::fmt::Debug for Key32 {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Key32(***)")
    }
}

fn random<const N: usize>() -> [u8; N] {
    let mut b = [0u8; N];
    getrandom::fill(&mut b).expect("random");
    b
}

fn bad() -> FormatError {
    FormatError::with(Reason::BadSignature, "the key does not open it")
}

/// The secrets, encrypted with the vault key.
pub fn seal(vault: &Key32, secrets: &BTreeMap<String, String>) -> Vec<u8> {
    let plain = serde_json::to_vec(secrets).expect("map serializes");
    let nonce: [u8; NONCE] = random();
    let cipher = XChaCha20Poly1305::new_from_slice(&vault.0).expect("32 bytes");
    let ct = cipher.encrypt(&nonce.into(), Payload { msg: &plain, aad: DOMAIN }).expect("encrypts");
    let mut out = Vec::with_capacity(5 + NONCE + ct.len());
    out.extend_from_slice(MAGIC);
    out.push(FORMAT);
    out.extend_from_slice(&nonce);
    out.extend_from_slice(&ct);
    out
}

/// The secrets in `bytes`; `badSignature` when `vault` is not the key it was sealed with or the bytes were changed.
pub fn open(vault: &Key32, bytes: &[u8]) -> Result<BTreeMap<String, String>, FormatError> {
    if bytes.len() < 5 + NONCE + 16 || &bytes[..4] != MAGIC {
        return Err(FormatError::new(Reason::Corrupt));
    }
    if bytes[4] != FORMAT {
        return Err(Reason::TooNew { what: "keyfile", format: bytes[4] as u64, known: FORMAT as u64 }.into());
    }
    let nonce: [u8; NONCE] = bytes[5..5 + NONCE].try_into().expect("length checked");
    let cipher = XChaCha20Poly1305::new_from_slice(&vault.0).expect("32 bytes");
    let plain = cipher.decrypt(&nonce.into(), Payload { msg: &bytes[5 + NONCE..], aad: DOMAIN }).map_err(|_| bad())?;
    serde_json::from_slice(&plain).map_err(|_| FormatError::new(Reason::BadJson))
}

/// One way of opening the vault key.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Wrap {
    /// A browser device's id, or `passphrase`.
    pub id: String,
    /// `browser` or `passphrase`.
    pub kind: String,
    pub salt: String,
    pub nonce: String,
    pub key: String,
    /// For a passphrase: how it was made slow (`{ "alg": "argon2id", "m": …, "t": …, "p": … }`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kdf: Option<serde_json::Value>,
    /// When it was added (ms since 1970).
    #[serde(default)]
    pub created: i64,
}

/// `secrets.keys.json`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Wraps {
    pub format: u64,
    #[serde(default)]
    pub wraps: Vec<Wrap>,
}

impl Default for Wraps {
    fn default() -> Self {
        Wraps { format: 1, wraps: Vec::new() }
    }
}

impl Wraps {
    pub fn parse(bytes: &[u8]) -> Result<Wraps, FormatError> {
        let w: Wraps = serde_json::from_slice(bytes).map_err(|_| FormatError::new(Reason::BadJson))?;
        if w.format > 1 {
            return Err(Reason::TooNew { what: "keyfile", format: w.format, known: 1 }.into());
        }
        Ok(w)
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        serde_json::to_vec_pretty(self).expect("serializes")
    }

    /// Adds (or replaces) the wrap with `id`.
    pub fn put(&mut self, wrap: Wrap) {
        self.wraps.retain(|w| w.id != wrap.id);
        self.wraps.push(wrap);
    }

    pub fn remove(&mut self, id: &str) -> bool {
        let before = self.wraps.len();
        self.wraps.retain(|w| w.id != id);
        before != self.wraps.len()
    }

    pub fn get(&self, id: &str) -> Option<&Wrap> {
        self.wraps.iter().find(|w| w.id == id)
    }
}

/// The key that wraps the vault key for a browser's unlock code.
pub fn browser_kek(code: &Key32, salt: &[u8]) -> Key32 {
    let mut h = Sha256::new();
    h.update(WRAP_DOMAIN);
    h.update([0u8]);
    h.update(salt);
    h.update(code.0);
    Key32(h.finalize().into())
}

fn wrap_aad(id: &str) -> Vec<u8> {
    let mut a = WRAP_DOMAIN.to_vec();
    a.push(0);
    a.extend_from_slice(id.as_bytes());
    a
}

/// A wrap of `vault` under `kek` (derived with `salt`, which goes into the wrap so it can be derived again).
pub fn wrap(vault: &Key32, kek: &Key32, id: &str, kind: &str, salt: &[u8], kdf: Option<serde_json::Value>, created: i64) -> Wrap {
    let nonce: [u8; NONCE] = random();
    let cipher = XChaCha20Poly1305::new_from_slice(&kek.0).expect("32 bytes");
    let aad = wrap_aad(id);
    let ct = cipher.encrypt(&nonce.into(), Payload { msg: &vault.0, aad: &aad }).expect("encrypts");
    Wrap { id: id.into(), kind: kind.into(), salt: hex(salt), nonce: hex(&nonce), key: hex(&ct), kdf, created }
}

/// A browser's wrap: a fresh salt, the key derived from its code.
pub fn wrap_for_browser(vault: &Key32, code: &Key32, device: &str, created: i64) -> Wrap {
    let salt: [u8; 16] = random();
    wrap(vault, &browser_kek(code, &salt), device, "browser", &salt, None, created)
}

/// A new random salt for a passphrase wrap.
pub fn new_salt() -> [u8; 16] {
    random()
}

/// The vault key from `w` with `kek`; `badSignature` when `kek` does not open it.
pub fn unwrap(w: &Wrap, kek: &Key32) -> Result<Key32, FormatError> {
    let nonce: [u8; NONCE] = unhex(&w.nonce).and_then(|v| v.try_into().ok()).ok_or_else(|| FormatError::new(Reason::Schema("nonce")))?;
    let ct = unhex(&w.key).ok_or_else(|| FormatError::new(Reason::Schema("key")))?;
    let cipher = XChaCha20Poly1305::new_from_slice(&kek.0).expect("32 bytes");
    let aad = wrap_aad(&w.id);
    let plain = cipher.decrypt(&nonce.into(), Payload { msg: &ct, aad: &aad }).map_err(|_| bad())?;
    <[u8; 32]>::try_from(plain.as_slice()).map(Key32).map_err(|_| bad())
}

/// A browser's wrap opened with its unlock code.
pub fn unwrap_browser(w: &Wrap, code: &Key32) -> Result<Key32, FormatError> {
    let salt = unhex(&w.salt).ok_or_else(|| FormatError::new(Reason::Schema("salt")))?;
    unwrap(w, &browser_kek(code, &salt))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seals_and_opens_only_with_its_key() {
        let k = Key32::random();
        let mut m = BTreeMap::new();
        m.insert("ws/token".to_string(), "s3cret-value".to_string());
        let b = seal(&k, &m);
        assert!(!b.windows(12).any(|w| w == b"s3cret-value"), "no plain text");
        assert_eq!(open(&k, &b).unwrap(), m);
        assert_eq!(open(&Key32::random(), &b).unwrap_err().reason, Reason::BadSignature);
        let mut changed = b.clone();
        *changed.last_mut().unwrap() ^= 1;
        assert!(open(&k, &changed).is_err());
        let mut newer = b.clone();
        newer[4] = 2;
        assert!(matches!(open(&k, &newer).unwrap_err().reason, Reason::TooNew { .. }));
        // Two seals of the same content differ (fresh nonce).
        assert_ne!(seal(&k, &m), b);
    }

    #[test]
    fn a_browser_code_opens_its_own_wrap_only() {
        let vault = Key32::random();
        let (a, b) = (Key32::random(), Key32::random());
        let mut ws = Wraps::default();
        ws.put(wrap_for_browser(&vault, &a, "dev-a", 1));
        ws.put(wrap_for_browser(&vault, &b, "dev-b", 2));
        let back = Wraps::parse(&ws.to_bytes()).unwrap();
        assert_eq!(unwrap_browser(back.get("dev-a").unwrap(), &a).unwrap(), vault);
        assert_eq!(unwrap_browser(back.get("dev-b").unwrap(), &b).unwrap(), vault);
        assert!(unwrap_browser(back.get("dev-a").unwrap(), &b).is_err(), "another browser's code");
        // A wrap moved to another id does not open (the id is bound in).
        let mut moved = back.get("dev-a").unwrap().clone();
        moved.id = "dev-b".into();
        assert!(unwrap_browser(&moved, &a).is_err());
        let mut ws = back;
        assert!(ws.remove("dev-a"));
        assert!(ws.get("dev-a").is_none());
        assert!(!String::from_utf8(ws.to_bytes()).unwrap().contains(&vault.to_hex()), "the vault key never plain");
    }
}
