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

/// Whether `public_key` (hex) is an Ed25519 public key.
pub fn is_public_key(public_key: &str) -> bool {
    key_of(public_key).is_some()
}

/// First 16 bytes of the key's SHA-256, 8 groups of 4 upper-case hex digits (spec §12.2).
pub fn fingerprint(public_key_hex: &str) -> Option<String> {
    let b = unhex(public_key_hex)?;
    if b.len() != 32 {
        return None;
    }
    let h = hex(&Sha256::digest(&b)[..16]).to_uppercase();
    Some(h.as_bytes().chunks(4).map(|c| String::from_utf8_lossy(c).into_owned()).collect::<Vec<_>>().join(" "))
}

/// Whether `signature_hex` is `public_key_hex`'s signature of `message`.
pub fn verify(public_key_hex: &str, message: &[u8], signature_hex: &str) -> bool {
    let (Some(k), Some(sig)) = (key_of(public_key_hex), unhex(signature_hex).and_then(|b| <[u8; 64]>::try_from(b).ok())) else {
        return false;
    };
    k.verify(message, &Signature::from_bytes(&sig)).is_ok()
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
}
