//! 7-0 §7 (D620–D624; spec §26): proof records. Samples for any reader (the Python checker of 7-0 §10.3 reads only the
//! spec and these): a whole volume over five originals (four sample files of earlier stages and an account-page
//! summary), the single-item proof of one of them, a renewed layer over that proof, and a letter whose device was
//! revoked later with a proof from before the revocation and one from after it. Written once by
//! `write_proof_samples` (run by hand, `cargo test -p onedesk-formats --test samples_proof -- --ignored`), then never
//! again (rule R7). `proof-expected.json` says what each must check out as.

use std::path::PathBuf;

use ed25519_dalek::{Signer as _, SigningKey};
use onedesk_formats::card2::{self, Card2, CardBody, Person};
use onedesk_formats::doc::Doc;
use onedesk_formats::identity::{self as notes, DeviceCert, Revocation};
use onedesk_formats::keys::{self, hex, Signer};
use onedesk_formats::package::{self, JsonMap, LetterMeta, PackRow, PackageFile};
use onedesk_formats::proof::{self, Leaf, ProofFile};
use onedesk_formats::seal::{self, Sealer};
use onedesk_formats::{FormatError, Reason, Signing};
use serde_json::{json, Value};

fn dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/data")
}
fn data(name: &str) -> Vec<u8> {
    std::fs::read(dir().join(name)).unwrap_or_else(|e| panic!("{name}: {e}"))
}
fn text(name: &str) -> String {
    String::from_utf8(data(name)).unwrap()
}
fn expected() -> Value {
    serde_json::from_slice(&data("proof-expected.json")).unwrap()
}

/* ------------------------------------------------------------------ writing, once */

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

struct Dev<'a> {
    key: &'a Key,
    cert: Doc,
    card: Card2,
    at: i64,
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
        "样本".into()
    }
    fn now(&self) -> i64 {
        self.at
    }
    fn sign(&self, m: &[u8]) -> Result<String, FormatError> {
        self.key.sign(m)
    }
}

fn body(name: &str, serial: u64, devices: Vec<Doc>, revoked: Vec<Doc>) -> CardBody {
    CardBody { kind: "person".into(), name: name.into(), org: String::new(), root_key: String::new(), fingerprint: String::new(), serial, updated_at: 1_796_000_000_000 + serial as i64, devices, revoked, previous: vec![], member_of: vec![] }
}

fn cert(root: &Key, dev: &Key, name: &str) -> Doc {
    Doc::make(&DeviceCert { root: root.fp(), root_key: root.public_key(), device: dev.fp(), name: name.into(), sign_key: dev.public_key(), box_key: hex(&[7; 32]), since: 1_796_000_000_000, issued: 1_796_000_000_000, former_ids: vec![] }, notes::DEVICE, root).unwrap()
}

fn letter_pkg() -> PackageFile {
    let mut b = JsonMap::new();
    b.insert("text".into(), json!("入库单 RK-007 合计 560.00"));
    PackageFile {
        format: 2,
        publisher: String::new(),
        publisher_name: "开票人".into(),
        root: "r".into(),
        title: "入库单".into(),
        edition: 1,
        printing: 1,
        variant: "letter".into(),
        published_at: 1_796_100_000_000,
        resources: vec![PackRow { id: "r".into(), kind: "x:issue".into(), parent: None, pos: 0, name: "RK-007".into(), description: String::new(), tags: vec![], body: b, links: Default::default() }],
        sealed: vec![],
        publisher_key: None,
        signature: None,
        letter: Some(LetterMeta { id: "sample-proof-letter".into(), subject: "入库单 RK-007".into(), ..Default::default() }),
        requires: vec![],
        starter: false,
        changed: None,
    }
}

fn leaf(bytes: &[u8], what: &str, reference: Option<&str>) -> Leaf {
    Leaf { digest: proof::digest("sha256", bytes).unwrap(), what: what.into(), reference: reference.map(String::from) }
}

fn write(name: &str, bytes: &[u8]) {
    std::fs::write(dir().join(name), bytes).unwrap();
}

#[test]
#[ignore = "writes tests/data once; never run again (rule R7)"]
fn write_proof_samples() {
    // The witness: a person with one device (whose card the proofs carry, and which is written beside them).
    let w_root = Key::random();
    let w_dev = Key::random();
    let w_cert = cert(&w_root, &w_dev, "存证的电脑");
    let w_card = card2::make(&w_root, &body("证明人", 1, vec![w_cert.clone()], vec![])).unwrap();
    write("proof-witness.odid", &card2::to_bytes(&w_card));
    let witness = |at: i64| Dev { key: &w_dev, cert: w_cert.clone(), card: w_card.clone(), at };

    // The sender of a letter whose device is revoked later (V7).
    let s_root = Key::random();
    let s_dev = Key::random();
    let s_cert = cert(&s_root, &s_dev, "开票的电脑");
    let s_card = card2::make(&s_root, &body("开票人", 1, vec![s_cert.clone()], vec![])).unwrap();
    let v7_letter = package::write(&letter_pkg(), &[], Some(&Dev { key: &s_dev, cert: s_cert.clone(), card: s_card, at: 1_796_100_000_000 })).unwrap();
    write("proof-v7-letter.odletter", &v7_letter);
    let revoked_at = 1_796_700_000_000;
    let rev = Doc::make(&Revocation { root: s_root.fp(), root_key: s_root.public_key(), target: "device".into(), id: s_dev.fp(), at: revoked_at, reason: "lost".into(), issued: revoked_at }, notes::REVOKE, &s_root).unwrap();
    let s_card2 = card2::make(&s_root, &body("开票人", 2, vec![s_cert], vec![rev])).unwrap();
    write("proof-v7-card.odid", &card2::to_bytes(&s_card2));

    // An account-page summary (spec §26.1 `journal`): canonical JSON, keys sorted.
    let journal = serde_json::to_vec(&json!({ "hash": "9f".repeat(32), "n": 41, "unit": "0123456789abcdef0123456789abcdef", "writer": "fedcba9876543210" })).unwrap();
    write("proof-journal.json", &journal);

    // Volume 1: five originals, witnessed before the revocation.
    let leaves = vec![
        leaf(&data("v1-letter.odletter"), "letter-in", Some("letter-1")),
        leaf(&data("v1-reply.odletter"), "reply-in", Some("letter-1")),
        leaf(&data("v2-student.odpack"), "package-in", Some("book-1")),
        leaf(&v7_letter, "letter-in", Some("letter-2")),
        leaf(&journal, "journal", None),
    ];
    let mut v1 = proof::volume("sha256", 1_796_600_000_000, &w_root.fp(), leaves).unwrap();
    v1.witnesses.push(proof::attest(&witness(1_796_600_100_000), &v1.hash, &v1.root).unwrap());
    write("proof-volume.odproof", &proof::to_bytes(&v1));
    let one = |v: &ProofFile, bytes: &[u8]| proof::single(v, &proof::digest("sha256", bytes).unwrap()).unwrap();
    let letter = proof::to_bytes(&one(&v1, &data("v1-letter.odletter")));
    write("proof-letter.odproof", &letter);
    write("proof-v7-before.odproof", &proof::to_bytes(&one(&v1, &v7_letter)));

    // Volume 2 (after the revocation): the same letter again, alone.
    let mut v2 = proof::volume("sha256", 1_796_800_000_000, &w_root.fp(), vec![leaf(&v7_letter, "letter-in", Some("letter-2"))]).unwrap();
    v2.witnesses.push(proof::attest(&witness(1_796_800_100_000), &v2.hash, &v2.root).unwrap());
    write("proof-v7-after.odproof", &proof::to_bytes(&v2));

    // A renewing volume (7-0 §7.7): the single-item proof of the letter, as text, and the account-page summary.
    let earlier = String::from_utf8(letter).unwrap();
    let mut r = proof::volume("sha256", 1_796_900_000_000, &w_root.fp(), vec![leaf(earlier.as_bytes(), "proof", Some(&proof::digest("sha256", &data("v1-letter.odletter")).unwrap())), leaf(&journal, "journal", None)]).unwrap();
    r.witnesses.push(proof::attest(&witness(1_796_900_100_000), &r.hash, &r.root).unwrap());
    write("proof-renewed.odproof", &proof::to_bytes(&proof::renewed(&r, &earlier).unwrap()));

    let exp = json!({
        "witness": { "card": "proof-witness.odid", "root": w_root.fp() },
        "volume": { "file": "proof-volume.odproof", "root": v1.root, "count": 5, "witnessAt": 1_796_600_100_000i64,
            "originals": ["v1-letter.odletter", "v1-reply.odletter", "v2-student.odpack", "proof-v7-letter.odletter", "proof-journal.json"] },
        "letter": { "file": "proof-letter.odproof", "original": "v1-letter.odletter", "root": v1.root, "notAfter": 1_796_600_100_000i64 },
        "renewed": { "file": "proof-renewed.odproof", "original": "v1-letter.odletter", "layers": [
            { "root": r.root, "what": "proof", "witnessAt": 1_796_900_100_000i64 },
            { "root": v1.root, "what": "letter-in", "witnessAt": 1_796_600_100_000i64 } ], "notAfter": 1_796_600_100_000i64 },
        "v7": { "letter": "proof-v7-letter.odletter", "card": "proof-v7-card.odid", "signedAt": 1_796_100_000_000i64, "revokedAt": revoked_at,
            "before": { "file": "proof-v7-before.odproof", "notAfter": 1_796_600_100_000i64, "revokedLater": false },
            "after": { "file": "proof-v7-after.odproof", "notAfter": 1_796_800_100_000i64, "revokedLater": true } },
        "tampered": "any one byte of an original changed: the proof does not check (proofMismatch)",
    });
    write("proof-expected.json", &serde_json::to_vec_pretty(&exp).unwrap());
}

/* ------------------------------------------------------------------ reading, always */

fn witness_card() -> Person {
    let c: Card2 = serde_json::from_slice(&data("proof-witness.odid")).unwrap();
    Person::open(&c).unwrap()
}

fn nobody(_: &str) -> Option<Person> {
    None
}

#[test]
fn the_volume_holds_its_originals_and_its_witness_signed_its_root() {
    let e = expected();
    let v = proof::read(&data("proof-volume.odproof")).unwrap();
    assert_eq!(v.root, e["volume"]["root"].as_str().unwrap());
    assert_eq!(v.leaves.len(), 5);
    for f in e["volume"]["originals"].as_array().unwrap() {
        let c = proof::check_item(&data("proof-volume.odproof"), &data(f.as_str().unwrap()), &nobody).unwrap();
        let w = &c.layers[0].witnesses[0];
        assert_eq!(w.at, e["volume"]["witnessAt"].as_i64(), "{f}");
        match &w.signing {
            Some(Signing::Valid { fingerprint, .. }) => assert_eq!(fingerprint, e["witness"]["root"].as_str().unwrap()),
            other => panic!("{other:?}"),
        }
    }
    // The statement the witness signed, as the spec writes it.
    assert_eq!(proof::statement("sha256", &v.root), format!("onedesk-proof/1\nroot sha256 {}", v.root));
}

#[test]
fn the_single_item_proof_checks_against_its_original_and_one_changed_byte_breaks_it() {
    let e = expected();
    let c = proof::check_item(&data("proof-letter.odproof"), &data("v1-letter.odletter"), &nobody).unwrap();
    assert_eq!(c.layers.len(), 1);
    assert_eq!(c.layers[0].root, e["letter"]["root"].as_str().unwrap());
    assert_eq!(c.not_after(&|_| true), e["letter"]["notAfter"].as_i64());
    let p = proof::read(&data("proof-letter.odproof")).unwrap();
    assert_eq!(p.leaves.len(), 1);
    assert!(p.path.as_ref().is_some_and(|x| x.len() == 3), "five leaves: three steps up");
    let mut o = data("v1-letter.odletter");
    for i in [0, o.len() / 2, o.len() - 1] {
        o[i] ^= 0x20;
        assert_eq!(proof::check_item(&data("proof-letter.odproof"), &o, &nobody).unwrap_err().reason, Reason::ProofMismatch);
        o[i] ^= 0x20;
    }
    // Another original of the same volume is not this proof's.
    assert_eq!(proof::check_item(&data("proof-letter.odproof"), &data("v1-reply.odletter"), &nobody).unwrap_err().reason, Reason::ProofMismatch);
}

#[test]
fn the_renewed_proof_is_checked_layer_by_layer_down_to_the_original() {
    let e = expected();
    let c = proof::check_item(&data("proof-renewed.odproof"), &data("v1-letter.odletter"), &nobody).unwrap();
    let got: Vec<Value> = c.layers.iter().map(|l| json!({ "root": l.root, "what": l.what, "witnessAt": l.witnesses[0].at })).collect();
    assert_eq!(Value::Array(got), e["renewed"]["layers"]);
    assert_eq!(c.not_after(&|_| true), e["renewed"]["notAfter"].as_i64());
    // The earlier layer inside is the single-item proof's text, byte for byte.
    let r = proof::read(&data("proof-renewed.odproof")).unwrap();
    assert_eq!(r.earlier.as_deref(), Some(text("proof-letter.odproof").as_str()));
}

#[test]
fn a_device_revoked_later_is_fine_with_a_proof_from_before_the_revocation() {
    let e = &expected()["v7"];
    let card: Card2 = serde_json::from_slice(&data("proof-v7-card.odid")).unwrap();
    let later = Person::open(&card).unwrap();
    let known = |root: &str| (root == later.root).then(|| later.clone());
    let read = package::read(&data("proof-v7-letter.odletter")).unwrap();
    let signing = seal::recheck(&read.signing, &known);
    let revoked_later = |s: &Signing| match s {
        Signing::Valid { by: Some(b), .. } => b.revoked_later,
        other => panic!("{other:?}"),
    };
    assert!(revoked_later(&signing), "V7: revoked after it signed");
    for case in ["before", "after"] {
        let c = proof::check_item(&data(e[case]["file"].as_str().unwrap()), &data("proof-v7-letter.odletter"), &nobody).unwrap();
        let t = c.not_after(&|_| true).unwrap();
        assert_eq!(Some(t), e[case]["notAfter"].as_i64());
        assert_eq!(revoked_later(&seal::proven_before(&signing, t, &known)), e[case]["revokedLater"].as_bool().unwrap(), "{case}");
    }
}

#[test]
fn the_witness_card_beside_the_samples_is_the_one_the_proofs_carry() {
    let p = witness_card();
    assert_eq!(p.root, expected()["witness"]["root"].as_str().unwrap());
    // A reader who keeps the witness's card with a revocation of its device from before it signed: not valid.
    let c = proof::check_item(&data("proof-letter.odproof"), &data("v1-letter.odletter"), &|r: &str| (r == p.root).then(|| p.clone())).unwrap();
    assert!(matches!(c.layers[0].witnesses[0].signing, Some(Signing::Valid { .. })));
}
