//! Public keys, fingerprints, SHA-256 and Ed25519 signatures (spec §12.2). Private keys never come here: whoever holds
//! one implements [`Signer`] (the kernel, with the keychain).

use ed25519_dalek::{Signature, Verifier, VerifyingKey};
use sha2::{Digest, Sha256};

use crate::error::FormatError;

/// Lower-case hex.
pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Bytes of a hex string (either case); `None` when it is not hex.
pub fn unhex(s: &str) -> Option<Vec<u8>> {
    if !s.len().is_multiple_of(2) {
        return None;
    }
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(s.get(i..i + 2)?, 16).ok()).collect()
}

/// SHA-256, lower-case hex.
pub fn sha256_hex(data: &[u8]) -> String {
    hex(&Sha256::digest(data))
}

fn key_of(public_key: &str) -> Option<VerifyingKey> {
    let b: [u8; 32] = unhex(public_key)?.try_into().ok()?;
    VerifyingKey::from_bytes(&b).ok()
}

/// The drill algorithm's key (`test-dup:<base64url>`): Ed25519's mathematics under another name (D656).
fn drill_key_of(public_key: &str) -> Option<VerifyingKey> {
    let (name, content) = public_key.split_once(':')?;
    if name != DRILL_SIGN || !drill::on() {
        return None;
    }
    let b: [u8; 32] = unb64(content)?.try_into().ok()?;
    VerifyingKey::from_bytes(&b).ok()
}

/// Whether `public_key` is a public key this reader can check signatures with: Ed25519 (hex), or a later algorithm it
/// knows.
pub fn is_public_key(public_key: &str) -> bool {
    key_of(public_key).is_some() || drill_key_of(public_key).is_some()
}

fn group(h: &[u8]) -> String {
    let h = hex(&h[..16]).to_uppercase();
    h.as_bytes().chunks(4).map(|c| String::from_utf8_lossy(c).into_owned()).collect::<Vec<_>>().join(" ")
}

/// First 16 bytes of the key's SHA-256, 8 groups of 4 upper-case hex digits (spec §12.2). A key of a later algorithm
/// (`<name>:<base64url>`, 7-0 §4.3): `SHA-256("onedesk-key/1" ‖ 0 ‖ name ‖ 0 ‖ key bytes)`, written the same way — so
/// no two algorithms' keys share a fingerprint.
pub fn fingerprint(public_key_hex: &str) -> Option<String> {
    if let Some(name) = named_alg(public_key_hex) {
        let bytes = unb64(&public_key_hex[name.len() + 1..])?;
        let mut h = Sha256::new();
        h.update(b"onedesk-key/1\0");
        h.update(name.as_bytes());
        h.update([0u8]);
        h.update(&bytes);
        return Some(group(&h.finalize()));
    }
    let b = unhex(public_key_hex)?;
    if b.len() != 32 {
        return None;
    }
    Some(group(&Sha256::digest(&b)))
}

/// base64url without padding (7-0 §4.3: how a later algorithm's keys and signatures are written).
pub fn b64(bytes: &[u8]) -> String {
    const A: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::with_capacity(bytes.len() * 4 / 3 + 3);
    for c in bytes.chunks(3) {
        let n = (u32::from(c[0]) << 16) | (u32::from(*c.get(1).unwrap_or(&0)) << 8) | u32::from(*c.get(2).unwrap_or(&0));
        for i in 0..=c.len() {
            out.push(A[((n >> (18 - 6 * i)) & 63) as usize] as char);
        }
    }
    out
}

/// The bytes of base64url without padding; `None` for anything else (padding, other letters, a stray last letter).
pub fn unb64(s: &str) -> Option<Vec<u8>> {
    let val = |c: u8| -> Option<u32> {
        Some(match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'-' => 62,
            b'_' => 63,
            _ => return None,
        } as u32)
    };
    if s.len() % 4 == 1 {
        return None;
    }
    let mut out = Vec::with_capacity(s.len() * 3 / 4);
    for c in s.as_bytes().chunks(4) {
        let mut n = 0u32;
        for (i, b) in c.iter().enumerate() {
            n |= val(*b)? << (18 - 6 * i);
        }
        let bytes = [(n >> 16) as u8, (n >> 8) as u8, n as u8];
        out.extend_from_slice(&bytes[..c.len() - 1]);
    }
    // One way of writing each: the bits left over must be zero.
    (b64(&out) == s).then_some(out)
}

/// HKDF-SHA256 (RFC 5869), one block: 32 bytes of key from `ikm` for `info`, with an empty salt (7-0 §5.3, D-SA12).
pub fn hkdf32(ikm: &[u8], info: &[u8]) -> [u8; 32] {
    fn hmac(key: &[u8], parts: &[&[u8]]) -> [u8; 32] {
        let mut k = [0u8; 64];
        if key.len() > 64 {
            k[..32].copy_from_slice(&Sha256::digest(key));
        } else {
            k[..key.len()].copy_from_slice(key);
        }
        let mut inner = Sha256::new();
        inner.update(k.map(|b| b ^ 0x36));
        for p in parts {
            inner.update(p);
        }
        let mut outer = Sha256::new();
        outer.update(k.map(|b| b ^ 0x5c));
        outer.update(inner.finalize());
        outer.finalize().into()
    }
    let prk = hmac(&[0u8; 32], &[ikm]);
    hmac(&prk, &[info, &[1u8]])
}

/// D-SA12 (7-0 §5.3): the seed of a root key of the later algorithm `alg`, from the recovery card's 32-byte seed.
/// The first generation's root key is the seed itself, unchanged.
pub fn root_seed(seed: &[u8; 32], alg: &str) -> [u8; 32] {
    hkdf32(seed, format!("onedesk-root/{alg}").as_bytes())
}

/// A signer of the later algorithm `alg` from a 32-byte key seed, where this build can make one: today only the drill's,
/// while the drill is on (D656). `None`: an algorithm not known here.
pub fn later_signer(alg: &str, seed: &[u8; 32], name: &str) -> Option<Box<dyn Signer + Send + Sync>> {
    #[cfg(any(test, feature = "drill"))]
    if alg == DRILL_SIGN && drill::on() {
        return Some(Box::new(DrillSigner::new(seed, name)));
    }
    let _ = (alg, seed, name);
    None
}

/// D-SA12: a person's root key of the later algorithm `alg`, from the recovery card's seed (see [`root_seed`]).
pub fn later_root(alg: &str, recovery_seed: &[u8; 32], name: &str) -> Option<Box<dyn Signer + Send + Sync>> {
    later_signer(alg, &root_seed(recovery_seed, alg), name)
}

/// What the drill algorithm signs: its name, a zero byte, then the message — so its signatures are never Ed25519's.
fn drill_message(message: &[u8]) -> Vec<u8> {
    let mut m = Vec::with_capacity(message.len() + DRILL_SIGN.len() + 1);
    m.extend_from_slice(DRILL_SIGN.as_bytes());
    m.push(0);
    m.extend_from_slice(message);
    m
}

/// 7-0 §4.3 (D599): a key or a signature of a later algorithm is written `<name>:<content>` (the name lower-case
/// letters, digits and `-`; the content base64url); the first generation, Ed25519, only as hex, never with a name. The
/// name, when `s` is written so.
pub fn named_alg(s: &str) -> Option<&str> {
    let (name, rest) = s.split_once(':')?;
    let ok = !name.is_empty() && name.len() <= 64 && name.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
    (ok && !rest.is_empty()).then_some(name)
}

/// The later algorithms this reader knows (none yet: only Ed25519, written as hex).
pub const KNOWN_ALGS: [&str; 0] = [];

/// 7-0 §13 step 5 (D656): the drill's second signature algorithm and second digest. Known only where the drill is
/// switched on ([`drill`]); everywhere else they are later algorithms not known here (`tooNew`), as any build that is
/// not a test says.
pub const DRILL_SIGN: &str = "test-dup";
pub const DRILL_HASH: &str = "test-sha256";

/// Whether this reader knows the later algorithm `name`.
pub fn is_known(name: &str) -> bool {
    KNOWN_ALGS.contains(&name) || (drill::on() && (name == DRILL_SIGN || name == DRILL_HASH))
}

/// The algorithm a key or a signature is of: `ed25519` for the first generation (hex), else its name.
pub fn alg_of(s: &str) -> &str {
    named_alg(s).unwrap_or("ed25519")
}

/// The drill switch (D656). It exists only in tests and in builds with the `drill` feature (never a release build:
/// `pnpm lint` checks the feature is only asked for by dev-dependencies and debug tooling); off unless switched on.
pub mod drill {
    #[cfg(any(test, feature = "drill"))]
    mod imp {
        use std::cell::Cell;
        use std::sync::atomic::{AtomicBool, Ordering};
        static ALL: AtomicBool = AtomicBool::new(false);
        thread_local!(static HERE: Cell<bool> = const { Cell::new(false) });
        pub fn on() -> bool {
            ALL.load(Ordering::Relaxed) || HERE.with(Cell::get)
        }
        /// For the whole process (a worker started for the drill, an integration test of its own).
        pub fn enable() {
            ALL.store(true, Ordering::Relaxed);
        }
        /// For this thread only (a unit test beside others that expect it off).
        pub fn enable_here() {
            HERE.with(|h| h.set(true));
        }
        pub fn disable_here() {
            HERE.with(|h| h.set(false));
        }
    }
    #[cfg(any(test, feature = "drill"))]
    pub use imp::*;

    #[cfg(not(any(test, feature = "drill")))]
    pub fn on() -> bool {
        false
    }
}

/// D599: whether keys and signatures are of algorithms this reader knows. One named by an algorithm not known here:
/// `tooNew` (`alg`), so the reader is told to update rather than that the signature is bad. Ed25519 written with its
/// name is refused as a bad signature: the first generation has one way of being written.
pub fn known_algs(parts: &[&str]) -> Result<(), crate::error::FormatError> {
    for p in parts {
        if let Some(name) = named_alg(p) {
            if name == "ed25519" {
                return Err(crate::error::Reason::BadSignature.into());
            }
            if !is_known(name) {
                return Err(crate::error::Reason::TooNewAlg(name.to_string()).into());
            }
        }
    }
    Ok(())
}

/// Like [`verify`], saying why not: `tooNew` (`alg`) for an algorithm not known here, else `badSignature`.
pub fn check(public_key: &str, message: &[u8], signature: &str) -> Result<(), crate::error::FormatError> {
    known_algs(&[public_key, signature])?;
    if verify(public_key, message, signature) {
        Ok(())
    } else {
        Err(crate::error::Reason::BadSignature.into())
    }
}

/// Whether `signature_hex` is `public_key_hex`'s signature of `message`. A key and a signature of different algorithms
/// never match.
pub fn verify(public_key_hex: &str, message: &[u8], signature_hex: &str) -> bool {
    if named_alg(public_key_hex) != named_alg(signature_hex) {
        return false;
    }
    if let Some(k) = drill_key_of(public_key_hex) {
        let Some(sig) = signature_hex.split_once(':').and_then(|(_, c)| unb64(c)).and_then(|b| <[u8; 64]>::try_from(b).ok()) else {
            return false;
        };
        return k.verify(&drill_message(message), &Signature::from_bytes(&sig)).is_ok();
    }
    let (Some(k), Some(sig)) = (key_of(public_key_hex), unhex(signature_hex).and_then(|b| <[u8; 64]>::try_from(b).ok())) else {
        return false;
    };
    k.verify(message, &Signature::from_bytes(&sig)).is_ok()
}

/// The drill algorithm's signer (D656): from a 32-byte seed, as a root or device key of `test-dup`.
#[cfg(any(test, feature = "drill"))]
pub struct DrillSigner(pub ed25519_dalek::SigningKey, pub String);

#[cfg(any(test, feature = "drill"))]
impl DrillSigner {
    pub fn new(seed: &[u8; 32], name: &str) -> Self {
        DrillSigner(ed25519_dalek::SigningKey::from_bytes(seed), name.to_string())
    }
    /// The drill key a person's root has from the recovery card's seed (D-SA12).
    pub fn root_from(seed: &[u8; 32], name: &str) -> Self {
        Self::new(&root_seed(seed, DRILL_SIGN), name)
    }
}

#[cfg(any(test, feature = "drill"))]
impl Signer for DrillSigner {
    fn public_key(&self) -> String {
        format!("{DRILL_SIGN}:{}", b64(self.0.verifying_key().as_bytes()))
    }
    fn name(&self) -> String {
        self.1.clone()
    }
    fn sign(&self, message: &[u8]) -> Result<String, FormatError> {
        use ed25519_dalek::Signer as _;
        Ok(format!("{DRILL_SIGN}:{}", b64(&self.0.sign(&drill_message(message)).to_bytes())))
    }
}

/// Whoever holds a private key. The kernel implements it with the keychain; the library never sees the key.
pub trait Signer {
    /// 64 lower-case hex digits.
    fn public_key(&self) -> String;
    /// The signer's name: shown, not trusted.
    fn name(&self) -> String;
    /// 128 lower-case hex digits.
    fn sign(&self, message: &[u8]) -> Result<String, FormatError>;
}

#[cfg(test)]
pub(crate) mod test_key {
    use ed25519_dalek::Signer as _;

    /// A signer for tests: a key made from a fixed seed, in memory only.
    pub struct TestSigner(pub ed25519_dalek::SigningKey, pub &'static str);

    impl TestSigner {
        pub fn new(seed: u8) -> Self {
            TestSigner(ed25519_dalek::SigningKey::from_bytes(&[seed; 32]), "Tester")
        }
    }

    impl super::Signer for TestSigner {
        fn public_key(&self) -> String {
            super::hex(self.0.verifying_key().as_bytes())
        }
        fn name(&self) -> String {
            self.1.to_string()
        }
        fn sign(&self, message: &[u8]) -> Result<String, crate::error::FormatError> {
            Ok(super::hex(&self.0.sign(message).to_bytes()))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::test_key::TestSigner;
    use super::*;

    #[test]
    fn keys_fingerprints_and_signatures() {
        let k = TestSigner::new(7);
        let pk = k.public_key();
        let fp = fingerprint(&pk).unwrap();
        assert_eq!(fp.split(' ').count(), 8);
        assert!(fp.split(' ').all(|g| g.len() == 4 && g.chars().all(|c| c.is_ascii_hexdigit() && !c.is_ascii_lowercase())));
        let sig = k.sign(b"hello").unwrap();
        assert!(verify(&pk, b"hello", &sig));
        assert!(!verify(&pk, b"hellO", &sig));
        assert!(!verify(&pk, b"hello", "00"));
        assert!(!verify("zz", b"hello", &sig));
        assert_eq!(unhex(&hex(&[1, 2, 255])), Some(vec![1, 2, 255]));
        assert_eq!(fingerprint("abc"), None);
        assert!(is_public_key(&pk) && !is_public_key("00"));
        assert_eq!(sha256_hex(b"abc"), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    }

    #[test]
    fn base64url_one_way_of_writing() {
        for n in 0..40u8 {
            let b: Vec<u8> = (0..n).map(|i| i.wrapping_mul(37).wrapping_add(n)).collect();
            assert_eq!(unb64(&b64(&b)), Some(b));
        }
        assert_eq!(b64(b"\xfb\xff"), "-_8");
        assert_eq!(unb64("-_8"), Some(vec![0xfb, 0xff]));
        assert_eq!(unb64("-_9"), None, "bits left over");
        assert_eq!(unb64("AA=="), None);
        assert_eq!(unb64("A"), None);
        assert_eq!(unb64("A+"), None);
    }

    #[test]
    fn hkdf_is_rfc_5869() {
        // RFC 5869 A.3 (SHA-256, empty salt and info), first 32 bytes of OKM.
        let okm = hkdf32(&[0x0b; 22], b"");
        assert_eq!(hex(&okm), "8da4e775a563c18f715f802a063c5a31b8a11f5c5ee1879ec3454e5f3c738d2d");
    }

    #[test]
    fn the_drill_algorithm_only_where_switched_on() {
        drill::disable_here();
        let seed = [9u8; 32];
        let d = DrillSigner::root_from(&seed, "x");
        let pk = d.public_key();
        let sig = d.sign(b"hello").unwrap();
        assert!(pk.starts_with("test-dup:") && sig.starts_with("test-dup:"));
        // Off: a later algorithm not known here.
        assert!(!verify(&pk, b"hello", &sig));
        assert_eq!(check(&pk, b"hello", &sig).unwrap_err().reason, crate::error::Reason::TooNewAlg("test-dup".into()));
        drill::enable_here();
        assert!(verify(&pk, b"hello", &sig) && !verify(&pk, b"hellO", &sig));
        assert!(check(&pk, b"hello", &sig).is_ok());
        assert!(is_public_key(&pk));
        // Its fingerprint is not that of the same bytes as an Ed25519 key, and its signature is not Ed25519's.
        let raw = hex(d.0.verifying_key().as_bytes());
        assert_ne!(fingerprint(&pk), fingerprint(&raw));
        assert!(!verify(&raw, b"hello", &sig.replace("test-dup:", "")));
        let unb = hex(&unb64(sig.split_once(':').unwrap().1).unwrap());
        assert!(!verify(&raw, b"hello", &unb), "the drill signs another message than Ed25519 would");
        // A key and a signature of different algorithms never match.
        let ed = TestSigner::new(3);
        assert!(!verify(&ed.public_key(), b"hello", &sig));
        assert!(!verify(&pk, b"hello", &ed.sign(b"hello").unwrap()));
        // The same seed gives the same drill root key; another algorithm's name gives another.
        assert_eq!(DrillSigner::root_from(&seed, "y").public_key(), pk);
        assert_ne!(root_seed(&seed, "test-dup"), root_seed(&seed, "test-other"));
        drill::disable_here();
    }
}
