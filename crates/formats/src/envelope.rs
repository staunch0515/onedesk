//! Envelopes: something encrypted to a person's devices (身-25, stage 2 §11). Stage 2 only builds the ability; stage 5
//! (book keys) and stage 6 (letters) use it.
//!
//! HPKE (RFC 9180) base mode, DHKEM(X25519, HKDF-SHA256), HKDF-SHA256, ChaCha20-Poly1305 — nothing invented here. A
//! one-time content key encrypts the content (ChaCha20-Poly1305; the key is used once, so the nonce is all zero); the
//! content key is encrypted to each device's receiving key with HPKE (`info` = `onedesk-envelope/1`, `aad` = the device
//! id). A zip (stored) of `envelope.json` and `data`. Not signed: who sent it is said by a signature outside it.

use chacha20poly1305::aead::{Aead, Payload};
use chacha20poly1305::{ChaCha20Poly1305, KeyInit};
use hpke::aead::ChaCha20Poly1305 as HpkeChaCha;
use hpke::kdf::HkdfSha256;
use hpke::kem::X25519HkdfSha256;
use hpke::{Deserializable, Kem as _, OpModeR, OpModeS, Serializable};
use serde::{Deserialize, Serialize};

use crate::error::{FormatError, Reason};
use crate::keys::{hex, unhex};
use crate::zip::{self, Entry, Limits};

pub const ENVELOPE_FORMAT: u64 = 1;
pub const SUITE: &str = "x25519-hkdf-sha256-chacha20poly1305";
pub const INFO: &[u8] = b"onedesk-envelope/1";
const CONTENT_AAD: &[u8] = b"onedesk-envelope/1 data";
/// Largest envelope read.
pub const MAX_ENVELOPE_BYTES: u64 = 200 * 1024 * 1024;

type Kem = X25519HkdfSha256;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct To {
    pub device: String,
    pub root: String,
    /// The encapsulated key, 64 hex digits.
    pub enc: String,
    /// The content key encrypted to the device, 96 hex digits.
    pub key: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Header {
    pub format: u64,
    pub suite: String,
    pub to: Vec<To>,
}

/// One device to encrypt to: its id, its person's root, its receiving key (hex).
pub struct Recipient<'a> {
    pub device: &'a str,
    pub root: &'a str,
    pub box_key: &'a str,
}

/// Whoever holds a device's receiving key: opens what was encrypted to it. The key never comes here.
pub trait BoxOpener {
    fn device(&self) -> String;
    /// HPKE single-shot open with this device's private key.
    fn open(&self, enc: &[u8], ciphertext: &[u8], info: &[u8], aad: &[u8]) -> Result<Vec<u8>, FormatError>;
}

fn bad() -> FormatError {
    Reason::BadSignature.into()
}

/// A new receiving key pair: (private, public), 32 bytes each.
pub fn new_box_key() -> ([u8; 32], [u8; 32]) {
    let (sk, pk) = Kem::gen_keypair();
    let s: [u8; 32] = sk.to_bytes().as_slice().try_into().expect("32 bytes");
    let p: [u8; 32] = pk.to_bytes().as_slice().try_into().expect("32 bytes");
    (s, p)
}

/// The public half of a receiving key.
pub fn box_public(private: &[u8; 32]) -> Option<[u8; 32]> {
    let sk = <Kem as hpke::Kem>::PrivateKey::from_bytes(private).ok()?;
    <[u8; 32]>::try_from(Kem::sk_to_pk(&sk).to_bytes().as_slice()).ok()
}

/// HPKE single-shot open with a private receiving key (what a [`BoxOpener`] does).
pub fn open_with(private: &[u8; 32], enc: &[u8], ciphertext: &[u8], info: &[u8], aad: &[u8]) -> Result<Vec<u8>, FormatError> {
    let sk = <Kem as hpke::Kem>::PrivateKey::from_bytes(private).map_err(|_| bad())?;
    let enc = <Kem as hpke::Kem>::EncappedKey::from_bytes(enc).map_err(|_| bad())?;
    hpke::single_shot_open::<HpkeChaCha, HkdfSha256, Kem>(&OpModeR::Base, &sk, &enc, info, ciphertext, aad).map_err(|_| bad())
}

/// `plaintext` sealed to every recipient.
pub fn seal(recipients: &[Recipient], plaintext: &[u8]) -> Result<Vec<u8>, FormatError> {
    if recipients.is_empty() {
        return Err(Reason::Schema("to").into());
    }
    let mut content_key = [0u8; 32];
    getrandom::fill(&mut content_key).map_err(|e| FormatError::with(Reason::Corrupt, e.to_string()))?;
    let cipher = ChaCha20Poly1305::new_from_slice(&content_key).map_err(|_| bad())?;
    let data = cipher.encrypt(&Default::default(), Payload { msg: plaintext, aad: CONTENT_AAD }).map_err(|_| bad())?;
    let mut to = Vec::new();
    for r in recipients {
        let pk_bytes = unhex(r.box_key).ok_or_else(|| FormatError::from(Reason::Schema("boxKey")))?;
        let pk = <Kem as hpke::Kem>::PublicKey::from_bytes(&pk_bytes).map_err(|_| FormatError::from(Reason::Schema("boxKey")))?;
        let (enc, key) = hpke::single_shot_seal::<HpkeChaCha, HkdfSha256, Kem>(&OpModeS::Base, &pk, INFO, &content_key, r.device.as_bytes()).map_err(|_| bad())?;
        to.push(To { device: r.device.to_string(), root: r.root.to_string(), enc: hex(&enc.to_bytes()), key: hex(&key) });
    }
    let header = Header { format: ENVELOPE_FORMAT, suite: SUITE.into(), to };
    let entries = vec![Entry::new("envelope.json", serde_json::to_vec(&header).map_err(|e| FormatError::with(Reason::BadJson, e.to_string()))?), Entry::new("data", data)];
    Ok(zip::write_stored(&entries))
}

/// The header of an envelope (who it is for), checked for shape only.
pub fn header(bytes: &[u8]) -> Result<(Header, Vec<u8>), FormatError> {
    let entries = zip::read(bytes, &Limits { max_bytes: MAX_ENVELOPE_BYTES, max_entries: 8, allow_deflate: false, allow_descriptor: false })?;
    let get = |n: &'static str| entries.iter().find(|e| e.name == n).map(|e| e.data.clone()).ok_or(FormatError::from(Reason::Missing(n)));
    let v: serde_json::Value = serde_json::from_slice(&get("envelope.json")?).map_err(|_| Reason::BadJson)?;
    match v.get("format").and_then(serde_json::Value::as_u64) {
        Some(ENVELOPE_FORMAT) => {}
        Some(f) if f > ENVELOPE_FORMAT => return Err(Reason::TooNew { what: "envelope", format: f, known: ENVELOPE_FORMAT }.into()),
        _ => return Err(Reason::Schema("format").into()),
    }
    let h: Header = serde_json::from_value(v).map_err(|_| Reason::Schema("envelope"))?;
    if h.suite != SUITE {
        // D599: a suite not known here is a newer OneDesk's, not a broken file.
        return Err(Reason::TooNewAlg(h.suite.clone()).into());
    }
    Ok((h, get("data")?))
}

/// What was sealed, opened by the device `opener` holds. Not for it, or changed: `badSignature`.
pub fn open(bytes: &[u8], opener: &dyn BoxOpener) -> Result<Vec<u8>, FormatError> {
    let (h, data) = header(bytes)?;
    let me = opener.device();
    let t = h.to.iter().find(|t| crate::identity::compact(&t.device) == crate::identity::compact(&me)).ok_or_else(bad)?;
    let enc = unhex(&t.enc).ok_or_else(bad)?;
    let key = unhex(&t.key).ok_or_else(bad)?;
    let content_key = opener.open(&enc, &key, INFO, t.device.as_bytes())?;
    let cipher = ChaCha20Poly1305::new_from_slice(&content_key).map_err(|_| bad())?;
    cipher.decrypt(&Default::default(), Payload { msg: &data, aad: CONTENT_AAD }).map_err(|_| bad())
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Opener(String, [u8; 32]);
    impl BoxOpener for Opener {
        fn device(&self) -> String {
            self.0.clone()
        }
        fn open(&self, enc: &[u8], ct: &[u8], info: &[u8], aad: &[u8]) -> Result<Vec<u8>, FormatError> {
            open_with(&self.1, enc, ct, info, aad)
        }
    }

    /// An RNG that hands out fixed bytes: the RFC's ephemeral key material.
    struct Fixed(Vec<u8>);
    impl hpke::rand_core::TryRng for Fixed {
        type Error = core::convert::Infallible;
        fn try_next_u32(&mut self) -> Result<u32, Self::Error> {
            unreachable!()
        }
        fn try_next_u64(&mut self) -> Result<u64, Self::Error> {
            unreachable!()
        }
        fn try_fill_bytes(&mut self, dst: &mut [u8]) -> Result<(), Self::Error> {
            let n = dst.len();
            dst.copy_from_slice(&self.0[..n]);
            self.0.drain(..n);
            Ok(())
        }
    }
    impl hpke::rand_core::TryCryptoRng for Fixed {}

    fn h(s: &str) -> Vec<u8> {
        unhex(s).unwrap()
    }

    /// RFC 9180 appendix A.2.1 (DHKEM(X25519, HKDF-SHA256), HKDF-SHA256, ChaCha20Poly1305, base mode), sequence 0.
    #[test]
    fn rfc_9180_a_2_1() {
        let info = h("4f6465206f6e2061204772656369616e2055726e");
        let (sk_r, pk_r) = Kem::derive_keypair(&h("1ac01f181fdf9f352797655161c58b75c656a6cc2716dcb66372da835542e1df"));
        assert_eq!(hex(&pk_r.to_bytes()), "4310ee97d88cc1f088a5576c77ab0cf5c3ac797f3d95139c6c84b5429c59662a");
        // skRm: the library keeps the clamped form of the same scalar (top bit cleared), so it is not compared byte for byte.
        let pt = h("4265617574792069732074727574682c20747275746820626561757479");
        let aad = h("436f756e742d30");
        let mut rng = Fixed(h("909a9b35d3dc4713a5e72a4da274b55d3d3821a37e5d099e74a647db583a904b"));
        let (enc, ct) = hpke::single_shot_seal_with_rng::<HpkeChaCha, HkdfSha256, Kem>(&OpModeS::Base, &pk_r, &info, &pt, &aad, &mut rng).unwrap();
        assert_eq!(hex(&enc.to_bytes()), "1afa08d3dec047a643885163f1180476fa7ddb54c6a8029ea33f95796bf2ac4a");
        assert_eq!(hex(&ct), "1c5250d8034ec2b784ba2cfd69dbdb8af406cfe3ff938e131f0def8c8b60b4db21993c62ce81883d2dd1b51a28");
        let sk: [u8; 32] = sk_r.to_bytes().as_slice().try_into().unwrap();
        assert_eq!(open_with(&sk, &enc.to_bytes(), &ct, &info, &aad).unwrap(), pt);
    }

    #[test]
    fn three_devices_open_a_fourth_does_not() {
        let keys: Vec<([u8; 32], [u8; 32])> = (0..4).map(|_| new_box_key()).collect();
        let ids = ["AAAA 0001", "AAAA 0002", "AAAA 0003", "AAAA 0004"];
        let pubs: Vec<String> = keys.iter().map(|(_, p)| hex(p)).collect();
        let to: Vec<Recipient> = (0..3).map(|i| Recipient { device: ids[i], root: "R", box_key: &pubs[i] }).collect();
        let sealed = seal(&to, b"secret text").unwrap();
        for i in 0..3 {
            assert_eq!(open(&sealed, &Opener(ids[i].into(), keys[i].0)).unwrap(), b"secret text");
        }
        assert!(open(&sealed, &Opener(ids[3].into(), keys[3].0)).is_err());
        // Device 1's share opened with device 2's key (the id swapped): refused.
        assert!(open(&sealed, &Opener(ids[0].into(), keys[1].0)).is_err());
        // A byte of the content changed.
        let mut e = zip::read(&sealed, &Limits { max_bytes: 1 << 20, max_entries: 8, allow_deflate: false, allow_descriptor: false }).unwrap();
        let last = e.iter_mut().find(|x| x.name == "data").unwrap();
        last.data[0] ^= 1;
        let changed = zip::write_stored(&e);
        assert!(open(&changed, &Opener(ids[0].into(), keys[0].0)).is_err());
        // The device id inside the header changed: the share's aad no longer matches.
        let mut e = zip::read(&sealed, &Limits { max_bytes: 1 << 20, max_entries: 8, allow_deflate: false, allow_descriptor: false }).unwrap();
        let hj = e.iter_mut().find(|x| x.name == "envelope.json").unwrap();
        hj.data = String::from_utf8(hj.data.clone()).unwrap().replace("AAAA 0001", "AAAA 0009").into_bytes();
        assert!(open(&zip::write_stored(&e), &Opener("AAAA 0009".into(), keys[0].0)).is_err());
        assert_eq!(box_public(&keys[0].0), Some(keys[0].1));
    }
}
