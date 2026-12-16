//! The files of a sync box (stage 5 §6, 同-27, 同-28, 同-30): book keys, and everything else signed by the device that
//! wrote it and encrypted with the unit's book key.
//!
//! **A content file** (segment, snapshot, blob, `seen`, `tips`, plugin package) is, from the outside in:
//!
//! 1. `ODBX`, the format (1 byte), the book key's epoch (4 bytes, big-endian), a random 16-byte prefix: 25 bytes in
//!    the clear;
//! 2. the rest in chunks of [`CHUNK`] plain bytes, each XChaCha20-Poly1305 with the nonce `prefix ‖ chunk number (7
//!    bytes) ‖ 1 on the last chunk, else 0` and the associated data `onedesk-box/1`, the 25 header bytes and the file's
//!    path in the box — the STREAM construction: chunks cannot be dropped, reordered or cut off, and a file moved to
//!    another name or unit, or written with another epoch, does not open;
//! 3. inside: the length of the signature block (4 bytes, big-endian), the block (`onedesk-sig/2`, stage 2 §10.1) and
//!    the payload deflated. The block signs `onedesk-box/1`, the path and the SHA-256 of the deflated payload.
//!
//! **A key file** (`<unit>/keys/<epoch>-<issuer>-<device>`) is an envelope (身-25) to one device holding the unit's
//! book key and naming key; who issued it is said by the signature inside it.
//!
//! Names of blobs and plugin packages: SHA-256 of `onedesk-box-name/1`, the unit's naming key and the content's own
//! hash, so whoever keeps the box cannot tell a known file by its hash.

use std::io::{Read, Write};

use chacha20poly1305::aead::{Aead, Payload};
use chacha20poly1305::{KeyInit, XChaCha20Poly1305};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::envelope::{self, BoxOpener, Recipient};
use crate::error::{FormatError, Reason};
use crate::keys::{hex, unhex};
use crate::seal::{self, Known, SealFile, Sealer};
use crate::sigfile::Signing;

pub const BOX_FORMAT: u8 = 1;
const MAGIC: &[u8; 4] = b"ODBX";
const HEADER: usize = 4 + 1 + 4 + 16;
/// Plain bytes per chunk.
pub const CHUNK: usize = 64 * 1024;
const TAG: usize = 16;
const DOMAIN: &str = "onedesk-box/1";
/// Largest content file opened (a snapshot of a very large book included).
pub const MAX_FILE_BYTES: usize = 1024 * 1024 * 1024;
/// The action a signature in a box is checked for (only a person's own devices sign here).
pub const ACTION: &str = "sync";

fn bad() -> FormatError {
    Reason::BadSignature.into()
}

fn random<const N: usize>() -> [u8; N] {
    let mut b = [0u8; N];
    getrandom::fill(&mut b).expect("random");
    b
}

/// A unit's book key of one epoch, and its naming key (the same in every epoch).
#[derive(Clone, PartialEq, Eq)]
pub struct UnitKey {
    pub epoch: u32,
    pub key: [u8; 32],
    pub names: [u8; 32],
}

impl std::fmt::Debug for UnitKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "UnitKey(epoch {})", self.epoch)
    }
}

impl UnitKey {
    /// A new unit's first key.
    pub fn new() -> UnitKey {
        UnitKey { epoch: 1, key: random(), names: random() }
    }

    /// The next epoch's key (after a device is revoked, 同-27); the naming key stays.
    pub fn next(&self) -> UnitKey {
        UnitKey { epoch: self.epoch + 1, key: random(), names: self.names }
    }

    /// The bytes kept sealed in the workspace: epoch, key, naming key.
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut v = self.epoch.to_be_bytes().to_vec();
        v.extend_from_slice(&self.key);
        v.extend_from_slice(&self.names);
        v
    }

    pub fn from_bytes(b: &[u8]) -> Option<UnitKey> {
        if b.len() != 68 {
            return None;
        }
        Some(UnitKey { epoch: u32::from_be_bytes(b[..4].try_into().ok()?), key: b[4..36].try_into().ok()?, names: b[36..].try_into().ok()? })
    }

    /// The name of a blob or plugin package in the box: from its content's SHA-256 (hex).
    pub fn name_of(&self, content_hash: &str) -> String {
        let mut h = Sha256::new();
        h.update(b"onedesk-box-name/1\0");
        h.update(self.names);
        h.update(content_hash.as_bytes());
        hex(&h.finalize())
    }
}

impl Default for UnitKey {
    fn default() -> Self {
        UnitKey::new()
    }
}

fn nonce(prefix: &[u8], n: u64, last: bool) -> [u8; 24] {
    let mut out = [0u8; 24];
    out[..16].copy_from_slice(prefix);
    out[16..23].copy_from_slice(&n.to_be_bytes()[1..]);
    out[23] = u8::from(last);
    out
}

fn aad(header: &[u8], path: &str) -> Vec<u8> {
    let mut a = DOMAIN.as_bytes().to_vec();
    a.push(0);
    a.extend_from_slice(header);
    a.extend_from_slice(path.as_bytes());
    a
}

/// `plain` encrypted for `path` with `key` (the outer layer).
pub fn encrypt(key: &UnitKey, path: &str, plain: &[u8]) -> Vec<u8> {
    let mut header = MAGIC.to_vec();
    header.push(BOX_FORMAT);
    header.extend_from_slice(&key.epoch.to_be_bytes());
    let prefix: [u8; 16] = random();
    header.extend_from_slice(&prefix);
    let cipher = XChaCha20Poly1305::new_from_slice(&key.key).expect("32 bytes");
    let a = aad(&header, path);
    let mut out = header;
    let chunks: Vec<&[u8]> = if plain.is_empty() { vec![&[][..]] } else { plain.chunks(CHUNK).collect() };
    let last = chunks.len() - 1;
    for (i, c) in chunks.into_iter().enumerate() {
        let ct = cipher.encrypt(&nonce(&prefix, i as u64, i == last).into(), Payload { msg: c, aad: &a }).expect("encrypts");
        out.extend_from_slice(&ct);
    }
    out
}

/// The epoch of the book key a content file was written with (read from its header).
pub fn epoch_of(bytes: &[u8]) -> Result<u32, FormatError> {
    if bytes.len() < HEADER || &bytes[..4] != MAGIC {
        return Err(Reason::Schema("box").into());
    }
    if bytes[4] != BOX_FORMAT {
        return Err(Reason::TooNew { what: "box", format: bytes[4] as u64, known: BOX_FORMAT as u64 }.into());
    }
    Ok(u32::from_be_bytes(bytes[5..9].try_into().expect("4 bytes")))
}

/// The outer layer opened: the plain bytes, when `bytes` was written for `path` with `key`.
pub fn decrypt(key: &UnitKey, path: &str, bytes: &[u8]) -> Result<Vec<u8>, FormatError> {
    if epoch_of(bytes)? != key.epoch {
        return Err(bad());
    }
    if bytes.len() > MAX_FILE_BYTES {
        return Err(Reason::TooBig.into());
    }
    let (header, body) = bytes.split_at(HEADER);
    let prefix = &header[9..25];
    let cipher = XChaCha20Poly1305::new_from_slice(&key.key).expect("32 bytes");
    let a = aad(header, path);
    let pieces: Vec<&[u8]> = body.chunks(CHUNK + TAG).collect();
    if pieces.is_empty() {
        return Err(bad());
    }
    let last = pieces.len() - 1;
    let mut out = Vec::with_capacity(body.len());
    for (i, p) in pieces.into_iter().enumerate() {
        let plain = cipher.decrypt(&nonce(prefix, i as u64, i == last).into(), Payload { msg: p, aad: &a }).map_err(|_| bad())?;
        out.extend_from_slice(&plain);
    }
    Ok(out)
}

fn deflate(b: &[u8]) -> Vec<u8> {
    let mut e = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::default());
    e.write_all(b).expect("writes to memory");
    e.finish().expect("writes to memory")
}

fn inflate(b: &[u8]) -> Result<Vec<u8>, FormatError> {
    let mut out = Vec::new();
    flate2::read::DeflateDecoder::new(b).take(MAX_FILE_BYTES as u64 + 1).read_to_end(&mut out).map_err(|_| FormatError::from(Reason::Corrupt))?;
    if out.len() > MAX_FILE_BYTES {
        return Err(Reason::TooBig.into());
    }
    Ok(out)
}

/// What the signature in a box file covers.
fn signed_message(path: &str, packed: &[u8]) -> Vec<u8> {
    format!("{DOMAIN}\npath {path}\nsha256 {}\n", crate::keys::sha256_hex(packed)).into_bytes()
}

/// A content file: `payload` deflated, signed by `sealer`'s device for `path`, encrypted with `key`.
pub fn seal_file(sealer: &dyn Sealer, key: &UnitKey, path: &str, payload: &[u8]) -> Result<Vec<u8>, FormatError> {
    let packed = deflate(payload);
    let block = seal::make_block(sealer, &signed_message(path, &packed), true)?;
    let block = serde_json::to_vec(&block).map_err(|e| FormatError::with(Reason::BadJson, e.to_string()))?;
    let mut plain = (block.len() as u32).to_be_bytes().to_vec();
    plain.extend_from_slice(&block);
    plain.extend_from_slice(&packed);
    Ok(encrypt(key, path, &plain))
}

/// A content file opened: who signed it (checked against `known` and the cards it carries) and its payload.
/// Anything wrong — another key, another path, a changed byte, a bad signature — is an error.
pub fn open_file(key: &UnitKey, path: &str, bytes: &[u8], known: Known) -> Result<(SealFile, Signing, Vec<u8>), FormatError> {
    let plain = decrypt(key, path, bytes)?;
    if plain.len() < 4 {
        return Err(bad());
    }
    let n = u32::from_be_bytes(plain[..4].try_into().expect("4 bytes")) as usize;
    if plain.len() < 4 + n {
        return Err(bad());
    }
    let block: SealFile = serde_json::from_slice(&plain[4..4 + n]).map_err(|_| FormatError::from(Reason::Schema("signature")))?;
    let packed = &plain[4 + n..];
    let signing = seal::verify_block(&block, &signed_message(path, packed), ACTION, known);
    if let Signing::Invalid { why } = &signing {
        return Err(why.clone().into());
    }
    Ok((block, signing, inflate(packed)?))
}

/* ------------------------------------------------------------------ key files */

#[derive(Serialize, Deserialize)]
struct KeyDoc {
    format: u64,
    unit: String,
    epoch: u32,
    key: String,
    names: String,
}

/// A key file: the unit's key encrypted to one device, signed by the issuing device.
pub fn key_file(sealer: &dyn Sealer, unit: &str, key: &UnitKey, to: &Recipient) -> Result<Vec<u8>, FormatError> {
    let doc = KeyDoc { format: 1, unit: unit.into(), epoch: key.epoch, key: hex(&key.key), names: hex(&key.names) };
    let doc = serde_json::to_vec(&doc).map_err(|e| FormatError::with(Reason::BadJson, e.to_string()))?;
    let block = seal::make_block(sealer, &key_message(unit, &doc), true)?;
    let block = serde_json::to_vec(&block).map_err(|e| FormatError::with(Reason::BadJson, e.to_string()))?;
    let mut plain = (block.len() as u32).to_be_bytes().to_vec();
    plain.extend_from_slice(&block);
    plain.extend_from_slice(&doc);
    envelope::seal(std::slice::from_ref(to), &plain)
}

fn key_message(unit: &str, doc: &[u8]) -> Vec<u8> {
    format!("{DOMAIN}\nkey {unit}\nsha256 {}\n", crate::keys::sha256_hex(doc)).into_bytes()
}

/// A key file opened by the device it is for: the key, and who issued it.
pub fn open_key_file(bytes: &[u8], unit: &str, opener: &dyn BoxOpener, known: Known) -> Result<(UnitKey, SealFile, Signing), FormatError> {
    let plain = envelope::open(bytes, opener)?;
    if plain.len() < 4 {
        return Err(bad());
    }
    let n = u32::from_be_bytes(plain[..4].try_into().expect("4 bytes")) as usize;
    if plain.len() < 4 + n {
        return Err(bad());
    }
    let block: SealFile = serde_json::from_slice(&plain[4..4 + n]).map_err(|_| FormatError::from(Reason::Schema("signature")))?;
    let doc_bytes = &plain[4 + n..];
    let signing = seal::verify_block(&block, &key_message(unit, doc_bytes), ACTION, known);
    if let Signing::Invalid { why } = &signing {
        return Err(why.clone().into());
    }
    let doc: KeyDoc = serde_json::from_slice(doc_bytes).map_err(|_| FormatError::from(Reason::Schema("key")))?;
    if doc.format != 1 || doc.unit != unit {
        return Err(bad());
    }
    let key: [u8; 32] = unhex(&doc.key).and_then(|v| v.try_into().ok()).ok_or_else(bad)?;
    let names: [u8; 32] = unhex(&doc.names).and_then(|v| v.try_into().ok()).ok_or_else(bad)?;
    Ok((UnitKey { epoch: doc.epoch, key, names }, block, signing))
}

/* ------------------------------------------------------------------ what is inside */

/// `box.json`, the only file in the clear: which workspace the box is for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BoxInfo {
    pub format: u64,
    pub workspace: String,
    /// The id of the resource that stands for the box in the workspace.
    #[serde(rename = "box")]
    pub box_id: String,
    pub created: String,
}

/// A segment: one writer's entries `from..=to` of one unit, oldest first.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Segment {
    pub f: u64,
    pub unit: String,
    pub w: String,
    pub from: i64,
    pub to: i64,
    pub entries: Vec<Value>,
}

/// `tips/<writer>`: how far this writer has written each unit into the box, and the hand-overs it took.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct Tips {
    pub f: u64,
    pub w: String,
    pub device: String,
    pub at: String,
    pub wrote: std::collections::BTreeMap<String, i64>,
    #[serde(default)]
    pub acks: Vec<String>,
    /// Set when this workspace moved to another box: what the new one is (stage 5 §7.4).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub moved: Option<Value>,
}

/// `<unit>/seen/<writer>`: how far this writer has taken every writer of the unit, and the self-check (同-43).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct Seen {
    pub f: u64,
    pub w: String,
    pub at: String,
    pub seen: std::collections::BTreeMap<String, i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub check: Option<Check>,
    /// The newest snapshot of the unit this writer knows of, and how far it goes (copies clean by it, stage 5 §10).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub snap: Option<SnapRef>,
    /// D891 (stage 5 §28): this writer waits for a whole set of snapshots written after this point (`<ts>-<writer>`
    /// or `<ts>-~`, compared as text with a set's name); another copy writes one at its next maintenance.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub want: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SnapRef {
    pub name: String,
    pub vector: std::collections::BTreeMap<String, i64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Check {
    /// The SHA-256 of the progress vector the digest was taken at ([`vector_hash`]).
    pub vector: String,
    pub digest: String,
}

/// The hash of a progress vector: every writer and number, in order.
pub fn vector_hash(v: &std::collections::BTreeMap<String, i64>) -> String {
    let mut h = Sha256::new();
    for (w, n) in v {
        h.update(format!("{w} {n}\n").as_bytes());
    }
    hex(&h.finalize())
}

/// `ckpt/<time>-<writer>` (stage 5 §5-1, D906): a checkpoint — the whole set of snapshots one copy wrote at one
/// moment (`<unit>/snap/<time>-<writer>`, the same name), written after them. A copy joining or starting over loads
/// one checkpoint whole, never snapshots of different moments.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct Checkpoint {
    pub f: u64,
    /// `<time>-<writer>`, the same as the name.
    pub id: String,
    pub w: String,
    pub at: String,
    /// Every unit of the set: the key epoch its file is sealed with, the SHA-256 of the file as written (hex), and how
    /// far it has every writer of the unit.
    pub units: std::collections::BTreeMap<String, CheckpointUnit>,
    /// Units the writer knew of and wrote no file for, and why: `purged` (deleted for good), `empty` (nothing written
    /// in it yet; its rows, if any, are in the file of the unit above it).
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub absent: std::collections::BTreeMap<String, String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct CheckpointUnit {
    pub epoch: u32,
    pub hash: String,
    pub vector: std::collections::BTreeMap<String, i64>,
}

/// The name of a checkpoint (D906).
pub fn checkpoint_path(ts: &str, writer: &str) -> String {
    format!("ckpt/{ts}-{writer}")
}

/// The name of a segment file: `<unit>/log/<writer>/<from>-<to>`, numbers ten digits wide so names sort by number.
pub fn segment_path(unit: &str, writer: &str, from: i64, to: i64) -> String {
    format!("{unit}/log/{writer}/{from:010}-{to:010}")
}

/// `(from, to)` of a segment's file name (its last part).
pub fn segment_range(name: &str) -> Option<(i64, i64)> {
    let last = name.rsplit('/').next()?;
    let (a, b) = last.split_once('-')?;
    if a.len() != 10 || b.len() != 10 {
        return None;
    }
    Some((a.parse().ok()?, b.parse().ok()?))
}

/// Whether a name in a box is one OneDesk wrote (not a cloud drive's conflict copy, a `._` file, a half-written
/// `.tmp-` file or an iCloud placeholder).
pub fn is_ours(name: &str) -> bool {
    !name.split('/').any(|p| p.is_empty() || p.starts_with('.') || p.contains(' ') || p.contains('(') || p.ends_with(".icloud"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::seal::tests::sealer;

    fn no_cards(_: &str) -> Option<crate::card2::Person> {
        None
    }

    #[test]
    fn a_file_opens_only_with_its_key_path_and_epoch() {
        let k = UnitKey::new();
        for size in [0usize, 10, CHUNK, CHUNK + 1, 3 * CHUNK + 7] {
            let plain: Vec<u8> = (0..size).map(|i| (i % 251) as u8).collect();
            let b = encrypt(&k, "u/log/w/1-2", &plain);
            assert_eq!(decrypt(&k, "u/log/w/1-2", &b).unwrap(), plain, "{size}");
            assert!(decrypt(&k, "u/log/w/1-3", &b).is_err(), "another path");
            assert!(decrypt(&UnitKey::new(), "u/log/w/1-2", &b).is_err(), "another key");
            assert!(decrypt(&k.next(), "u/log/w/1-2", &b).is_err(), "another epoch");
            let mut changed = b.clone();
            let i = changed.len() - 1;
            changed[i] ^= 1;
            assert!(decrypt(&k, "u/log/w/1-2", &changed).is_err(), "a changed byte");
            if size > CHUNK {
                // Cut after the first chunk: the first is not marked last, so it does not open.
                let cut = &b[..HEADER + CHUNK + TAG];
                assert!(decrypt(&k, "u/log/w/1-2", cut).is_err(), "cut off");
            }
        }
        assert_eq!(epoch_of(&encrypt(&k.next(), "x", b"y")).unwrap(), 2);
    }

    #[test]
    fn a_content_file_is_signed_by_its_device_and_says_nothing_in_the_clear() {
        let s = sealer(1, 2, 100);
        let k = UnitKey::new();
        let payload = "第一页的正文，不该在箱子里看到".repeat(50);
        let b = seal_file(&s, &k, "u/snap/x", payload.as_bytes()).unwrap();
        assert!(!b.windows(6).any(|w| payload.as_bytes().starts_with(w)), "no plain text");
        let (block, signing, back) = open_file(&k, "u/snap/x", &b, &no_cards).unwrap();
        assert_eq!(back, payload.as_bytes());
        assert!(matches!(signing, Signing::Valid { .. }));
        assert_eq!(block.as_root, crate::seal::parts(&block).unwrap().0.root);
        assert!(open_file(&k, "u/snap/y", &b, &no_cards).is_err());
    }

    #[test]
    fn a_key_file_opens_only_for_its_device_and_unit() {
        let s = sealer(1, 2, 100);
        let (sk, pk) = envelope::new_box_key();
        struct Me([u8; 32]);
        impl BoxOpener for Me {
            fn device(&self) -> String {
                "dev-b".into()
            }
            fn open(&self, suite: &str, enc: &[u8], ct: &[u8], info: &[u8], aad: &[u8]) -> Result<Vec<u8>, FormatError> {
                envelope::open_with_suite(suite, &self.0, enc, ct, info, aad)
            }
        }
        let k = UnitKey::new();
        let pkh = hex(&pk);
        let f = key_file(&s, "unit-1", &k, &Recipient { device: "dev-b", root: "r", suite: envelope::SUITE, box_key: &pkh }).unwrap();
        let (back, _, signing) = open_key_file(&f, "unit-1", &Me(sk), &no_cards).unwrap();
        assert_eq!(back, k);
        assert!(matches!(signing, Signing::Valid { .. }));
        assert!(open_key_file(&f, "unit-2", &Me(sk), &no_cards).is_err(), "said to be another unit's");
        assert!(open_key_file(&f, "unit-1", &Me(envelope::new_box_key().0), &no_cards).is_err(), "another device");
        assert_eq!(UnitKey::from_bytes(&k.to_bytes()).unwrap(), k);
    }

    #[test]
    fn names_hide_the_content_hash_and_odd_files_are_not_ours() {
        let k = UnitKey::new();
        let h = crate::keys::sha256_hex(b"a known file");
        let n = k.name_of(&h);
        assert_ne!(n, h);
        assert_eq!(n, k.name_of(&h));
        assert_ne!(n, UnitKey::new().name_of(&h));
        assert_eq!(k.next().name_of(&h), n, "the naming key stays across epochs");
        assert_eq!(segment_path("u", "w", 58, 71), "u/log/w/0000000058-0000000071");
        assert_eq!(segment_range("u/log/w/0000000058-0000000071"), Some((58, 71)));
        assert_eq!(segment_range("u/log/w/58-71"), None);
        assert!(is_ours("u/log/w/0000000058-0000000071"));
        for odd in ["u/log/w/x (1)", "._x", "u/.tmp-123", "u/.snap.icloud", "u//x"] {
            assert!(!is_ours(odd), "{odd}");
        }
        let mut v = std::collections::BTreeMap::new();
        v.insert("w1".to_string(), 3);
        let a = vector_hash(&v);
        v.insert("w2".to_string(), 1);
        assert_ne!(a, vector_hash(&v));
    }
}
