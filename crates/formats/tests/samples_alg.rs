//! 7-0 §4.5 (D599): what a newer OneDesk will send, signed or sealed with an algorithm this one does not know, is
//! answered with `tooNew` (`what: alg`) — "update OneDesk" — never with `badSignature`. The samples use the practice
//! algorithm `test-dup` (names starting `test-` are never real ones, 7-0 §4.2): a letter signed by a device of that
//! algorithm, an identity card whose root is of it, an envelope of an unknown suite. Written once by
//! `write_algorithm_samples` (run by hand, `cargo test -p onedesk-formats --test samples_alg -- --ignored`), then never
//! again (rule R7).

use std::path::PathBuf;

use ed25519_dalek::{Signer as _, SigningKey};
use onedesk_formats::card2::{self, Card2, CardBody, Person};
use onedesk_formats::doc::Doc;
use onedesk_formats::identity::{self as notes, DeviceCert};
use onedesk_formats::keys::{self, hex, Signer};
use onedesk_formats::package::{self, JsonMap, LetterMeta, PackRow, PackageFile};
use onedesk_formats::seal::{SealFile, Sealer};
use onedesk_formats::{envelope, zip, FormatError, Reason, Signing};
use sha2::Digest;

const ALG: &str = "test-dup";

fn dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/data")
}
fn data(name: &str) -> Vec<u8> {
    std::fs::read(dir().join(name)).unwrap_or_else(|e| panic!("{name}: {e}"))
}

struct Key(SigningKey);
impl Key {
    fn random() -> Key {
        let mut s = [0u8; 32];
        getrandom::fill(&mut s).unwrap();
        Key(SigningKey::from_bytes(&s))
    }
    fn fp(&self) -> String {
        keys::fingerprint(&self.public_key()).unwrap()
    }
}
impl Signer for Key {
    fn public_key(&self) -> String {
        hex(self.0.verifying_key().as_bytes())
    }
    fn name(&self) -> String {
        "Sample".into()
    }
    fn sign(&self, m: &[u8]) -> Result<String, FormatError> {
        Ok(hex(&self.0.sign(m).to_bytes()))
    }
}

fn b64url(b: &[u8]) -> String {
    const A: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::new();
    for c in b.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        for i in 0..=c.len() {
            out.push(A[(n >> (18 - 6 * i) & 63) as usize] as char);
        }
    }
    out
}

/// A key or signature of the practice algorithm: its name, then the bytes (here an Ed25519 one written twice).
fn later(bytes: &[u8]) -> String {
    format!("{ALG}:{}", b64url(&[bytes, bytes].concat()))
}

/// The fingerprint of a later algorithm's key (7-0 §4.3): `SHA-256("onedesk-key/1" 0 name 0 key)`, first 16 bytes.
fn later_fp(key: &[u8]) -> String {
    let mut h = sha2::Sha256::new();
    h.update(b"onedesk-key/1\0");
    h.update(ALG.as_bytes());
    h.update(b"\0");
    h.update(key);
    let x = hex(&h.finalize()[..16]).to_uppercase();
    x.as_bytes().chunks(4).map(|c| String::from_utf8_lossy(c).into_owned()).collect::<Vec<_>>().join(" ")
}

struct Dev<'a> {
    key: &'a Key,
    cert: Doc,
    card: Card2,
}
impl Sealer for Dev<'_> {
    fn device(&self) -> &Doc {
        &self.cert
    }
    fn card(&self) -> &Card2 {
        &self.card
    }
    fn member(&self) -> Option<(&Doc, &Card2)> {
        None
    }
    fn name(&self) -> String {
        "Sample".into()
    }
    fn now(&self) -> i64 {
        1_796_500_000_000
    }
    fn sign(&self, m: &[u8]) -> Result<String, FormatError> {
        self.key.sign(m)
    }
}

fn body(devices: Vec<Doc>) -> CardBody {
    CardBody { kind: "person".into(), name: "样本".into(), org: String::new(), root_key: String::new(), fingerprint: String::new(), serial: 1, updated_at: 1_796_500_000_000, devices, revoked: vec![], previous: vec![], member_of: vec![], ..Default::default() }
}

fn letter_pkg() -> PackageFile {
    let mut b = JsonMap::new();
    b.insert("text".into(), serde_json::json!("出库单 CK-001 合计 1280.00"));
    PackageFile {
        format: 2,
        publisher: String::new(),
        publisher_name: "样本".into(),
        root: "r".into(),
        title: "出库单".into(),
        edition: 1,
        printing: 1,
        variant: "letter".into(),
        published_at: 1_796_500_000_000,
        resources: vec![PackRow { id: "r".into(), kind: "x:issue".into(), parent: None, pos: 0, name: "CK-001".into(), description: String::new(), tags: vec![], body: b, links: Default::default() }],
        sealed: vec![],
        publisher_key: None,
        signature: None,
        letter: Some(LetterMeta { id: "sample-alg-letter".into(), subject: "出库单 CK-001".into(), ..Default::default() }),
        requires: vec![],
        starter: false,
        changed: None,
    }
}

#[test]
#[ignore = "writes tests/data once; never run again (rule R7)"]
fn write_algorithm_samples() {
    let root = Key::random();
    // A letter: signed in the ordinary way, then its signature block carries a device of the practice algorithm (as a
    // newer OneDesk's device would be), with a signature of it.
    let ed = Key::random();
    let ed_cert = Doc::make(&DeviceCert { root: root.fp(), root_key: root.public_key(), device: ed.fp(), name: "Mac".into(), sign_key: ed.public_key(), box_key: hex(&[7; 32]), since: 1_796_000_000_000, issued: 1_796_000_000_000, former_ids: vec![], ..Default::default() }, notes::DEVICE, &root).unwrap();
    let card = card2::make(&root, &body(vec![ed_cert.clone()])).unwrap();
    let signed = package::write(&letter_pkg(), &[], Some(&Dev { key: &ed, cert: ed_cert.clone(), card })).unwrap();
    let new_key: Vec<u8> = (0..32).map(|i| i as u8 * 3).collect();
    let new_cert = Doc::make(
        &DeviceCert { root: root.fp(), root_key: root.public_key(), device: later_fp(&new_key), name: "New Mac".into(), sign_key: later(&new_key), box_key: later(&[9; 32]), since: 1_796_000_000_000, issued: 1_796_000_000_000, former_ids: vec![], ..Default::default() },
        notes::DEVICE,
        &root,
    )
    .unwrap();
    let new_card = card2::make(&root, &body(vec![ed_cert, new_cert.clone()])).unwrap();
    let mut entries = zip::read(&signed, &package::LIMITS).unwrap();
    let sig = entries.iter_mut().find(|e| e.name == "signature.json").unwrap();
    let mut block: SealFile = serde_json::from_slice(&sig.data).unwrap();
    block.device = new_cert;
    block.card = Some(new_card);
    block.signature = later(&[5; 64]);
    sig.data = serde_json::to_vec_pretty(&block).unwrap();
    std::fs::write(dir().join("alg-letter.odletter"), zip::write_stored(&entries)).unwrap();

    // An identity card whose root is of the practice algorithm.
    let rk: Vec<u8> = (0..32).map(|i| 200 - i as u8).collect();
    let mut b = body(vec![]);
    b.root_key = later(&rk);
    b.fingerprint = later_fp(&rk);
    let c = Card2 { format: 2, signed: serde_json::to_string(&b).unwrap(), signature: later(&[6; 64]), also: vec![] };
    std::fs::write(dir().join("alg-card.odid"), card2::to_bytes(&c)).unwrap();

    // An envelope of a suite not known here.
    let h = serde_json::json!({ "format": 1, "suite": "test-dup-kem-hkdf-sha256-chacha20poly1305", "to": [{ "device": "d", "root": "r", "enc": "00", "key": "00" }] });
    let env = zip::write_stored(&[zip::Entry::new("envelope.json", serde_json::to_vec(&h).unwrap()), zip::Entry::new("data", b"x".to_vec())]);
    std::fs::write(dir().join("alg-envelope.odenv"), env).unwrap();
}

fn too_new(r: &Reason) -> &str {
    match r {
        Reason::TooNewAlg(n) => n,
        other => panic!("not tooNew (alg): {other:?}"),
    }
}

#[test]
fn a_letter_from_a_device_of_a_newer_algorithm_says_update_not_bad_signature() {
    let r = package::read(&data("alg-letter.odletter")).unwrap();
    match &r.signing {
        Signing::Invalid { why } => assert_eq!(too_new(why), ALG),
        other => panic!("{other:?}"),
    }
    assert_eq!(r.signing.clone(), Signing::Invalid { why: Reason::TooNewAlg(ALG.into()) });
    assert_eq!(Reason::TooNewAlg(ALG.into()).code(), "tooNew");
}

#[test]
fn a_card_of_a_newer_algorithm_says_update() {
    let bytes = data("alg-card.odid");
    let c: Card2 = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(too_new(&Person::open(&c).unwrap_err().reason), ALG);
}

#[test]
fn an_envelope_of_a_newer_suite_says_update() {
    let e = envelope::header(&data("alg-envelope.odenv")).unwrap_err();
    assert_eq!(too_new(&e.reason), "test-dup-kem-hkdf-sha256-chacha20poly1305");
}

#[test]
fn a_card_that_also_carries_a_device_of_a_newer_algorithm_still_opens() {
    // The letter's card has the ordinary device and the new one: the new one is passed over, the card opens.
    let entries = zip::read(&data("alg-letter.odletter"), &package::LIMITS).unwrap();
    let block: SealFile = serde_json::from_slice(&entries.iter().find(|e| e.name == "signature.json").unwrap().data).unwrap();
    let p = Person::open(block.card.as_ref().unwrap()).unwrap();
    assert_eq!(p.devices.len(), 1);
}

#[test]
fn ed25519_has_one_way_of_being_written() {
    // The first generation is hex only: the same key or signature with its name in front is refused, as bad.
    let k = Key::random();
    let sig = k.sign(b"m").unwrap();
    assert!(keys::check(&k.public_key(), b"m", &sig).is_ok());
    assert_eq!(keys::check(&format!("ed25519:{}", k.public_key()), b"m", &sig).unwrap_err().reason, Reason::BadSignature);
    assert_eq!(keys::check(&k.public_key(), b"m", &format!("ed25519:{sig}")).unwrap_err().reason, Reason::BadSignature);
    assert_eq!(keys::check(&k.public_key(), b"x", &sig).unwrap_err().reason, Reason::BadSignature);
    assert_eq!(keys::check("test-dup:AAAA", b"m", &sig).unwrap_err().reason, Reason::TooNewAlg("test-dup".into()));
    // Not a name: hex that happens to hold a colon is just bad.
    assert_eq!(keys::named_alg("ABC:"), None);
    assert_eq!(keys::named_alg(":abc"), None);
}
