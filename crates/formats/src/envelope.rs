//! Envelopes: something encrypted to a person's devices (身-25, stage 2 §11). Stage 2 only builds the ability; stage 5
//! (book keys) and stage 6 (letters) use it.
//!
//! HPKE (RFC 9180) base mode with HKDF-SHA256 and ChaCha20-Poly1305 — nothing invented here. A one-time content key
//! encrypts the content (ChaCha20-Poly1305; the key is used once, so the nonce is all zero); the content key is
//! encrypted to each device's receiving key with HPKE (`info` = `onedesk-envelope/1`, `aad` = the device id). A zip
//! (stored) of `envelope.json` and `data`. Not signed: who sent it is said by a signature outside it.
//!
//! Two locks (suites, spec §12.11, §32): the first generation `x25519-hkdf-sha256-chacha20poly1305` (DHKEM(X25519,
//! HKDF-SHA256)) and, from stage 8-0 (D860), the hybrid `xwing-hkdf-sha256-chacha20poly1305` (X-Wing, ML-KEM-768 with
//! X25519, KEM id `0x647a`, as draft-connolly-cfrg-xwing-kem-10 and draft-ietf-hpke-pq-03 define it). D861: each item
//! of `to` may name its own `suite`; one that does not is of the outer `suite`, which a writer sets to the oldest suite
//! the envelope uses — so a reader before 8-0 still finds its first-generation item, and one with no such item says
//! `tooNew` rather than "not for you".

use chacha20poly1305::aead::{Aead, Payload};
use chacha20poly1305::{ChaCha20Poly1305, KeyInit};
use hpke::aead::ChaCha20Poly1305 as HpkeChaCha;
use hpke::kdf::HkdfSha256;
use hpke::kem::{X25519HkdfSha256, XWing};
use hpke::{Deserializable, Kem as _, OpModeR, OpModeS, Serializable};
use serde::{Deserialize, Serialize};

use crate::error::{FormatError, Reason};
use crate::identity::compact;
use crate::keys::{b64, hex, named_alg, unb64, unhex};
use crate::zip::{self, Entry, Limits};

pub const ENVELOPE_FORMAT: u64 = 1;
/// The first generation's suite.
pub const SUITE: &str = "x25519-hkdf-sha256-chacha20poly1305";
/// D860: the hybrid suite, X-Wing (ML-KEM-768 + X25519). Its name is bound to the definition in spec §32.1: a change
/// to the algorithm is another suite with another name.
pub const XWING: &str = "xwing-hkdf-sha256-chacha20poly1305";
/// Every suite this reader knows, oldest first (D861, D862: "oldest" and "newest" are this order).
pub const SUITES: [&str; 2] = [SUITE, XWING];
pub const INFO: &[u8] = b"onedesk-envelope/1";
const CONTENT_AAD: &[u8] = b"onedesk-envelope/1 data";
/// Largest envelope read.
pub const MAX_ENVELOPE_BYTES: u64 = 200 * 1024 * 1024;
/// Bytes of an X-Wing public key and of its encapsulated key (spec §32.1).
pub const XWING_PUBLIC: usize = 1216;
pub const XWING_ENC: usize = 1120;

type Kem = X25519HkdfSha256;

/// Whether this reader knows the suite `name`.
pub fn is_known_suite(name: &str) -> bool {
    SUITES.contains(&name)
}

/// Where `name` stands among the known suites (older first); `None` for one not known here.
pub fn suite_rank(name: &str) -> Option<usize> {
    SUITES.iter().position(|s| *s == name)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct To {
    pub device: String,
    pub root: String,
    /// D861: this item's suite, when not the envelope's outer one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suite: Option<String>,
    /// The encapsulated key: hex for the first generation, base64url (no `=`) for a later suite.
    pub enc: String,
    /// The content key encrypted to the device, written as `enc` is.
    pub key: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Header {
    pub format: u64,
    pub suite: String,
    pub to: Vec<To>,
}

impl Header {
    /// The suite of an item: its own, else the envelope's.
    pub fn suite_of<'a>(&'a self, t: &'a To) -> &'a str {
        t.suite.as_deref().unwrap_or(&self.suite)
    }
    /// The item for `device`, if there is one.
    pub fn item_for(&self, device: &str) -> Option<&To> {
        let me = compact(device);
        self.to.iter().find(|t| compact(&t.device) == me)
    }
}

/// One device to encrypt to: its id, its person's root, the suite and its receiving key of that suite as its device
/// certificate writes it (the first generation's as hex, a later suite's as `<suite>:<base64url>`, spec §28.1).
/// D867: made only where the kernel picks the lock for a device (`pnpm lint`).
pub struct Recipient<'a> {
    pub device: &'a str,
    pub root: &'a str,
    pub suite: &'a str,
    pub box_key: &'a str,
}

/// Whoever holds a device's receiving keys: opens what was encrypted to it. The keys never come here.
pub trait BoxOpener {
    fn device(&self) -> String;
    /// HPKE single-shot open with this device's private key of `suite` (D866: any it still keeps of that suite). One it
    /// holds no key of, or none that opens it: `badSignature`.
    fn open(&self, suite: &str, enc: &[u8], ciphertext: &[u8], info: &[u8], aad: &[u8]) -> Result<Vec<u8>, FormatError>;
}

fn bad() -> FormatError {
    Reason::BadSignature.into()
}

/// The suite a receiving key is of, as a device certificate writes it: 64 hex digits are the first generation's;
/// `<name>:<base64url>` is `name`'s (known here or not).
pub fn suite_of_key(key: &str) -> Option<&str> {
    match named_alg(key) {
        Some(n) => Some(n),
        None => unhex(key).filter(|b| b.len() == 32).map(|_| SUITE),
    }
}

/// The public key bytes of `key` (as a device certificate writes it) for `suite`, checked for that suite's length and
/// shape; `None` when it is not one.
pub fn public_bytes(suite: &str, key: &str) -> Option<Vec<u8>> {
    match suite {
        SUITE => unhex(key).filter(|b| b.len() == 32),
        XWING => {
            let (n, rest) = key.split_once(':')?;
            let b = (n == XWING).then(|| unb64(rest)).flatten()?;
            <XWing as hpke::Kem>::PublicKey::from_bytes(&b).ok()?;
            Some(b)
        }
        _ => None,
    }
}

/// Whether `key` is a receiving key of a suite known here, written right and of the right length.
pub fn is_box_key_known(key: &str) -> bool {
    suite_of_key(key).is_some_and(|s| is_known_suite(s) && public_bytes(s, key).is_some())
}

/// A new first-generation receiving key pair: (private, public), 32 bytes each.
pub fn new_box_key() -> ([u8; 32], [u8; 32]) {
    let (sk, pk) = Kem::gen_keypair();
    let s: [u8; 32] = sk.to_bytes().as_slice().try_into().expect("32 bytes");
    let p: [u8; 32] = pk.to_bytes().as_slice().try_into().expect("32 bytes");
    (s, p)
}

/// D865: a new receiving key of `suite`: the private key (32 bytes; for X-Wing the seed both halves come from) and the
/// public key as a device certificate writes it. `None`: a suite not known here.
pub fn new_box_key_of(suite: &str) -> Option<([u8; 32], String)> {
    match suite {
        SUITE => {
            let (s, p) = new_box_key();
            Some((s, hex(&p)))
        }
        XWING => {
            let mut seed = [0u8; 32];
            getrandom::fill(&mut seed).ok()?;
            let p = box_public_of(XWING, &seed)?;
            Some((seed, p))
        }
        _ => None,
    }
}

/// The public half of a first-generation receiving key.
pub fn box_public(private: &[u8; 32]) -> Option<[u8; 32]> {
    let sk = <Kem as hpke::Kem>::PrivateKey::from_bytes(private).ok()?;
    <[u8; 32]>::try_from(Kem::sk_to_pk(&sk).to_bytes().as_slice()).ok()
}

/// The public half of a receiving key of `suite`, written as a device certificate writes it.
pub fn box_public_of(suite: &str, private: &[u8; 32]) -> Option<String> {
    match suite {
        SUITE => box_public(private).map(|p| hex(&p)),
        XWING => {
            let sk = <XWing as hpke::Kem>::PrivateKey::from_bytes(private).ok()?;
            Some(format!("{XWING}:{}", b64(&XWing::sk_to_pk(&sk).to_bytes())))
        }
        _ => None,
    }
}

/// HPKE single-shot open with a private first-generation receiving key.
pub fn open_with(private: &[u8; 32], enc: &[u8], ciphertext: &[u8], info: &[u8], aad: &[u8]) -> Result<Vec<u8>, FormatError> {
    open_with_suite(SUITE, private, enc, ciphertext, info, aad)
}

/// HPKE single-shot open with a private receiving key of `suite` (what a [`BoxOpener`] does).
pub fn open_with_suite(suite: &str, private: &[u8; 32], enc: &[u8], ciphertext: &[u8], info: &[u8], aad: &[u8]) -> Result<Vec<u8>, FormatError> {
    fn go<K: hpke::Kem>(private: &[u8], enc: &[u8], ct: &[u8], info: &[u8], aad: &[u8]) -> Result<Vec<u8>, FormatError> {
        let sk = K::PrivateKey::from_bytes(private).map_err(|_| bad())?;
        let enc = K::EncappedKey::from_bytes(enc).map_err(|_| bad())?;
        hpke::single_shot_open::<HpkeChaCha, HkdfSha256, K>(&OpModeR::Base, &sk, &enc, info, ct, aad).map_err(|_| bad())
    }
    match suite {
        SUITE => go::<Kem>(private, enc, ciphertext, info, aad),
        XWING => go::<XWing>(private, enc, ciphertext, info, aad),
        _ => Err(Reason::TooNewAlg(suite.to_string()).into()),
    }
}

/// `content_key` sealed to one public key of `suite`: (enc, ciphertext).
fn seal_one(suite: &str, public: &[u8], aad: &[u8], content_key: &[u8]) -> Result<(Vec<u8>, Vec<u8>), FormatError> {
    fn go<K: hpke::Kem>(public: &[u8], aad: &[u8], pt: &[u8]) -> Result<(Vec<u8>, Vec<u8>), FormatError> {
        let pk = K::PublicKey::from_bytes(public).map_err(|_| FormatError::from(Reason::Schema("boxKey")))?;
        let (enc, ct) = hpke::single_shot_seal::<HpkeChaCha, HkdfSha256, K>(&OpModeS::Base, &pk, INFO, pt, aad).map_err(|_| bad())?;
        Ok((enc.to_bytes().to_vec(), ct))
    }
    match suite {
        SUITE => go::<Kem>(public, aad, content_key),
        XWING => go::<XWing>(public, aad, content_key),
        _ => Err(Reason::Schema("suite").into()),
    }
}

/// How the bytes of an item of `suite` are written (D861): hex for the first generation, base64url after.
fn encode(suite: &str, b: &[u8]) -> String {
    if suite == SUITE { hex(b) } else { b64(b) }
}

fn decode(suite: &str, s: &str) -> Option<Vec<u8>> {
    if suite == SUITE { unhex(s) } else { unb64(s) }
}

/// `plaintext` sealed to every recipient, each with its own suite (D861): the outer `suite` is the oldest one used,
/// and only items of another say theirs. Two items for one device: `schema`.
pub fn seal(recipients: &[Recipient], plaintext: &[u8]) -> Result<Vec<u8>, FormatError> {
    if recipients.is_empty() {
        return Err(Reason::Schema("to").into());
    }
    let mut seen = std::collections::HashSet::new();
    for r in recipients {
        if !seen.insert(compact(r.device)) {
            return Err(Reason::Schema("to").into());
        }
        if !is_known_suite(r.suite) || suite_of_key(r.box_key) != Some(r.suite) {
            return Err(Reason::Schema("suite").into());
        }
    }
    let outer = recipients.iter().filter_map(|r| suite_rank(r.suite)).min().map(|i| SUITES[i]).expect("known suites");
    let mut content_key = [0u8; 32];
    getrandom::fill(&mut content_key).map_err(|e| FormatError::with(Reason::Corrupt, e.to_string()))?;
    let cipher = ChaCha20Poly1305::new_from_slice(&content_key).map_err(|_| bad())?;
    let data = cipher.encrypt(&Default::default(), Payload { msg: plaintext, aad: CONTENT_AAD }).map_err(|_| bad())?;
    let mut to = Vec::new();
    for r in recipients {
        let pk = public_bytes(r.suite, r.box_key).ok_or_else(|| FormatError::from(Reason::Schema("boxKey")))?;
        let (enc, key) = seal_one(r.suite, &pk, r.device.as_bytes(), &content_key)?;
        let suite = (r.suite != outer).then(|| r.suite.to_string());
        to.push(To { device: r.device.to_string(), root: r.root.to_string(), suite, enc: encode(r.suite, &enc), key: encode(r.suite, &key) });
    }
    let header = Header { format: ENVELOPE_FORMAT, suite: outer.into(), to };
    let entries = vec![Entry::new("envelope.json", serde_json::to_vec(&header).map_err(|e| FormatError::with(Reason::BadJson, e.to_string()))?), Entry::new("data", data)];
    Ok(zip::write_stored(&entries))
}

/// The header of an envelope (who it is for, with which suites), checked for shape: two items for one device are
/// `schema`; when no item is of a suite known here, `tooNew` (`alg`, D599) — a newer OneDesk's, not a broken file.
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
    if h.to.is_empty() {
        return Err(Reason::Schema("to").into());
    }
    let mut seen = std::collections::HashSet::new();
    if !h.to.iter().all(|t| seen.insert(compact(&t.device))) {
        return Err(Reason::Schema("to").into());
    }
    if !h.to.iter().any(|t| is_known_suite(h.suite_of(t))) {
        let unknown = h.to.iter().map(|t| h.suite_of(t)).find(|s| !is_known_suite(s)).unwrap_or(&h.suite).to_string();
        return Err(Reason::TooNewAlg(unknown).into());
    }
    Ok((h, get("data")?))
}

/// What was sealed, opened by the device `opener` holds (D861 §6.2). Not for it, or changed: `badSignature` (the
/// kernel says `notForYou`); its item of a suite not known here: `tooNew` (`alg`).
pub fn open(bytes: &[u8], opener: &dyn BoxOpener) -> Result<Vec<u8>, FormatError> {
    open_saying(bytes, opener).map(|(b, _)| b)
}

/// Like [`open`], saying also which suite this device's item was of.
pub fn open_saying(bytes: &[u8], opener: &dyn BoxOpener) -> Result<(Vec<u8>, String), FormatError> {
    let (h, data) = header(bytes)?;
    let t = h.item_for(&opener.device()).ok_or_else(bad)?;
    let suite = h.suite_of(t).to_string();
    if !is_known_suite(&suite) {
        return Err(Reason::TooNewAlg(suite).into());
    }
    let enc = decode(&suite, &t.enc).ok_or_else(bad)?;
    let key = decode(&suite, &t.key).ok_or_else(bad)?;
    let content_key = opener.open(&suite, &enc, &key, INFO, t.device.as_bytes())?;
    let cipher = ChaCha20Poly1305::new_from_slice(&content_key).map_err(|_| bad())?;
    let plain = cipher.decrypt(&Default::default(), Payload { msg: &data, aad: CONTENT_AAD }).map_err(|_| bad())?;
    Ok((plain, suite))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A device's receiving keys: (suite, private key) each.
    pub(crate) struct Opener(pub String, pub Vec<(&'static str, [u8; 32])>);
    impl BoxOpener for Opener {
        fn device(&self) -> String {
            self.0.clone()
        }
        fn open(&self, suite: &str, enc: &[u8], ct: &[u8], info: &[u8], aad: &[u8]) -> Result<Vec<u8>, FormatError> {
            self.1.iter().filter(|(s, _)| *s == suite).find_map(|(s, k)| open_with_suite(s, k, enc, ct, info, aad).ok()).ok_or_else(bad)
        }
    }

    /// An RNG that hands out fixed bytes: a vector's ephemeral key material.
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

    fn entries(b: &[u8]) -> Vec<Entry> {
        zip::read(b, &Limits { max_bytes: 1 << 24, max_entries: 8, allow_deflate: false, allow_descriptor: false }).unwrap()
    }

    /// The envelope with its header changed by `f`.
    pub(crate) fn rewrite(b: &[u8], f: impl FnOnce(&mut serde_json::Value)) -> Vec<u8> {
        let mut e = entries(b);
        let hj = e.iter_mut().find(|x| x.name == "envelope.json").unwrap();
        let mut v: serde_json::Value = serde_json::from_slice(&hj.data).unwrap();
        f(&mut v);
        hj.data = serde_json::to_vec(&v).unwrap();
        zip::write_stored(&e)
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

    /// draft-connolly-cfrg-xwing-kem-10's own vectors (`tests/data/hy/xwing-draft10-vectors.json`): the key from the
    /// seed, the encapsulation from `eseed`, the shared secret both ways.
    #[test]
    fn xwing_draft_10_vectors() {
        let v: Vec<serde_json::Value> = serde_json::from_str(include_str!("../tests/data/hy/xwing-draft10-vectors.json")).unwrap();
        assert_eq!(v.len(), 3);
        for t in v {
            let g = |k: &str| h(t[k].as_str().unwrap());
            let seed: [u8; 32] = g("seed").try_into().unwrap();
            assert_eq!(g("sk"), seed, "the private key is the seed");
            let sk = <XWing as hpke::Kem>::PrivateKey::from_bytes(&seed).unwrap();
            let pk = XWing::sk_to_pk(&sk);
            assert_eq!(pk.to_bytes().to_vec(), g("pk"));
            assert_eq!(box_public_of(XWING, &seed).unwrap(), format!("{XWING}:{}", b64(&g("pk"))));
            let (ss, enc) = XWing::encap_with_rng(&pk, None, &mut Fixed(g("eseed"))).unwrap();
            assert_eq!(enc.to_bytes().to_vec(), g("ct"));
            assert_eq!(ss.0.to_vec(), g("ss"));
            assert_eq!(XWing::decap(&sk, None, &enc).unwrap().0.to_vec(), g("ss"));
        }
    }

    /// D860 (spec §32.1): the suite's own vector — fixed key seed, fixed encapsulation randomness, fixed content key,
    /// `info` = `onedesk-envelope/1`, `aad` = a device id.
    #[test]
    fn xwing_suite_vector() {
        let seed: [u8; 32] = core::array::from_fn(|i| i as u8);
        let eseed: Vec<u8> = (0..64).map(|i| (0x40 + i) as u8).collect();
        let content_key = [0x11u8; 32];
        let aad = b"0123 4567 89AB CDEF 0123 4567 89AB CDEF";
        let sk = <XWing as hpke::Kem>::PrivateKey::from_bytes(&seed).unwrap();
        let pk = XWing::sk_to_pk(&sk);
        let (enc, ct) = hpke::single_shot_seal_with_rng::<HpkeChaCha, HkdfSha256, XWing>(&OpModeS::Base, &pk, INFO, &content_key, aad, &mut Fixed(eseed)).unwrap();
        let v = vector();
        assert_eq!(hex(&pk.to_bytes()), v["pk"].as_str().unwrap());
        assert_eq!(hex(&enc.to_bytes()), v["enc"].as_str().unwrap());
        assert_eq!(hex(&ct), v["ct"].as_str().unwrap());
        assert_eq!(open_with_suite(XWING, &seed, &enc.to_bytes(), &ct, INFO, aad).unwrap(), content_key);
    }

    fn vector() -> serde_json::Value {
        let v: serde_json::Value = serde_json::from_str(include_str!("../tests/data/hy/hy-vector.json")).unwrap();
        v
    }

    fn x(seed: u8) -> ([u8; 32], String) {
        let s = [seed; 32];
        (s, box_public_of(XWING, &s).unwrap())
    }

    #[test]
    fn old_new_and_both_each_open_their_own_item() {
        let (o_sk, o_pk) = new_box_key();
        let (n_sk, n_pk) = x(2);
        let (b_old, _) = new_box_key();
        let (b_sk, b_pk) = x(3);
        let o_pk = hex(&o_pk);
        let to = [
            Recipient { device: "AAAA 0001", root: "R", suite: SUITE, box_key: &o_pk },
            Recipient { device: "AAAA 0002", root: "R", suite: XWING, box_key: &n_pk },
            Recipient { device: "AAAA 0003", root: "R", suite: XWING, box_key: &b_pk },
        ];
        let sealed = seal(&to, b"secret text").unwrap();
        let (hd, _) = header(&sealed).unwrap();
        assert_eq!(hd.suite, SUITE, "the oldest one used");
        assert_eq!(hd.to[0].suite, None);
        assert_eq!(hd.to[1].suite.as_deref(), Some(XWING));
        assert!(hd.to[1].enc.len() > 1400 && unb64(&hd.to[1].enc).unwrap().len() == XWING_ENC);
        assert_eq!(open_saying(&sealed, &Opener("AAAA 0001".into(), vec![(SUITE, o_sk)])).unwrap(), (b"secret text".to_vec(), SUITE.to_string()));
        assert_eq!(open_saying(&sealed, &Opener("AAAA 0002".into(), vec![(XWING, n_sk)])).unwrap().1, XWING);
        assert_eq!(open_saying(&sealed, &Opener("aaaa0003".into(), vec![(SUITE, b_old), (XWING, b_sk)])).unwrap().1, XWING);
        // Not for it.
        assert_eq!(open(&sealed, &Opener("AAAA 0004".into(), vec![(SUITE, o_sk)])).unwrap_err().reason, Reason::BadSignature);
        // Two items for one device: refused writing and reading.
        let dup = [Recipient { device: "AAAA 0001", root: "R", suite: SUITE, box_key: &o_pk }, Recipient { device: "aaaa0001", root: "R", suite: XWING, box_key: &n_pk }];
        assert_eq!(seal(&dup, b"x").unwrap_err().reason, Reason::Schema("to"));
        let twice = rewrite(&sealed, |v| v["to"][1]["device"] = "AAAA 0001".into());
        assert_eq!(header(&twice).unwrap_err().reason, Reason::Schema("to"));
        // A key that is not of the suite said.
        assert!(seal(&[Recipient { device: "A", root: "R", suite: XWING, box_key: &o_pk }], b"x").is_err());
    }

    #[test]
    fn all_new_says_so_outside_and_changes_do_not_open() {
        let (a_sk, a_pk) = x(4);
        let (b_sk, b_pk) = x(5);
        let to = [Recipient { device: "AAAA 0001", root: "R", suite: XWING, box_key: &a_pk }, Recipient { device: "AAAA 0002", root: "R", suite: XWING, box_key: &b_pk }];
        let sealed = seal(&to, b"secret").unwrap();
        let (hd, _) = header(&sealed).unwrap();
        assert_eq!(hd.suite, XWING);
        assert!(hd.to.iter().all(|t| t.suite.is_none()));
        let a = || Opener("AAAA 0001".into(), vec![(XWING, a_sk)]);
        assert_eq!(open(&sealed, &a()).unwrap(), b"secret");
        // A byte of `enc` changed.
        let changed = rewrite(&sealed, |v| {
            let mut e = unb64(v["to"][0]["enc"].as_str().unwrap()).unwrap();
            e[7] ^= 1;
            v["to"][0]["enc"] = b64(&e).into();
        });
        assert_eq!(open(&changed, &a()).unwrap_err().reason, Reason::BadSignature);
        // The two items' devices swapped.
        let swapped = rewrite(&sealed, |v| {
            v["to"][0]["device"] = "AAAA 0002".into();
            v["to"][1]["device"] = "AAAA 0001".into();
        });
        assert_eq!(open(&swapped, &a()).unwrap_err().reason, Reason::BadSignature);
        assert_eq!(open(&swapped, &Opener("AAAA 0002".into(), vec![(XWING, b_sk)])).unwrap_err().reason, Reason::BadSignature);
        // An item said to be of the other known suite.
        let other = rewrite(&sealed, |v| v["to"][0]["suite"] = SUITE.into());
        assert_eq!(open(&other, &Opener("AAAA 0001".into(), vec![(SUITE, a_sk), (XWING, a_sk)])).unwrap_err().reason, Reason::BadSignature);
        // An item of a suite not known here: too new; all of them so: too new from the header.
        let unknown = rewrite(&sealed, |v| v["to"][0]["suite"] = "test-kem".into());
        assert_eq!(open(&unknown, &a()).unwrap_err().reason, Reason::TooNewAlg("test-kem".into()));
        assert!(open(&unknown, &Opener("AAAA 0002".into(), vec![(XWING, b_sk)])).is_ok(), "the other item still opens");
        let all = rewrite(&sealed, |v| v["suite"] = "test-kem".into());
        assert_eq!(header(&all).unwrap_err().reason, Reason::TooNewAlg("test-kem".into()));
        // The outer suite not known, but this device's item names one that is: opens (§6.2 step 5).
        let ahead = rewrite(&sealed, |v| {
            v["suite"] = "test-kem".into();
            v["to"][0]["suite"] = XWING.into();
        });
        assert_eq!(open(&ahead, &a()).unwrap(), b"secret");
    }

    #[test]
    fn first_generation_alone_is_written_as_before() {
        let keys: Vec<([u8; 32], [u8; 32])> = (0..4).map(|_| new_box_key()).collect();
        let ids = ["AAAA 0001", "AAAA 0002", "AAAA 0003", "AAAA 0004"];
        let pubs: Vec<String> = keys.iter().map(|(_, p)| hex(p)).collect();
        let to: Vec<Recipient> = (0..3).map(|i| Recipient { device: ids[i], root: "R", suite: SUITE, box_key: &pubs[i] }).collect();
        let sealed = seal(&to, b"secret text").unwrap();
        let json = String::from_utf8(entries(&sealed).into_iter().find(|e| e.name == "envelope.json").unwrap().data).unwrap();
        assert!(!json.contains("\"suite\":\"x25519-hkdf-sha256-chacha20poly1305\",\"enc\""), "no item says its suite: {json}");
        let op = |i: usize, k: usize| Opener(ids[i].into(), vec![(SUITE, keys[k].0)]);
        for i in 0..3 {
            assert_eq!(open(&sealed, &op(i, i)).unwrap(), b"secret text");
        }
        assert!(open(&sealed, &op(3, 3)).is_err());
        assert!(open(&sealed, &op(0, 1)).is_err());
        let mut e = entries(&sealed);
        e.iter_mut().find(|x| x.name == "data").unwrap().data[0] ^= 1;
        assert!(open(&zip::write_stored(&e), &op(0, 0)).is_err());
        let moved = rewrite(&sealed, |v| v["to"][0]["device"] = "AAAA 0009".into());
        assert!(open(&moved, &Opener("AAAA 0009".into(), vec![(SUITE, keys[0].0)])).is_err());
        assert_eq!(box_public(&keys[0].0), Some(keys[0].1));
        assert!(is_box_key_known(&pubs[0]) && is_box_key_known(&x(1).1) && !is_box_key_known("test-kem:AAAA"));
        assert_eq!(new_box_key_of(XWING).map(|(s, p)| box_public_of(XWING, &s) == Some(p)), Some(true));
    }
}
