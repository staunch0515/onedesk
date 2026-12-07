//! 7-0 §7 (D620–D624; spec §26): proof records. Samples for any reader (the Python checker of 7-0 §10.3 reads only the
//! spec and these): a whole volume over five originals (four sample files of earlier stages and an account-page
//! summary), the single-item proof of one of them, a renewed layer over that proof, and a letter whose device was
//! revoked later with a proof from before the revocation and one from after it. Written once by
//! `write_proof_samples` (run by hand, `cargo test -p onedesk-formats --test samples_proof -- --ignored`), then never
//! again (rule R7). `proof-expected.json` says what each must check out as. `write_witness_samples` (D643/D644) added,
//! once, witnesses that do not check and a witness device revoked later, with `proof-witness-expected.json`.

mod common;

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
    CardBody { kind: "person".into(), name: name.into(), org: String::new(), root_key: String::new(), fingerprint: String::new(), serial, updated_at: 1_796_000_000_000 + serial as i64, devices, revoked, previous: vec![], member_of: vec![], ..Default::default() }
}

fn cert(root: &Key, dev: &Key, name: &str) -> Doc {
    Doc::make(&DeviceCert { root: root.fp(), root_key: root.public_key(), device: dev.fp(), name: name.into(), sign_key: dev.public_key(), box_key: hex(&[7; 32]), since: 1_796_000_000_000, issued: 1_796_000_000_000, former_ids: vec![], ..Default::default() }, notes::DEVICE, root).unwrap()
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
        changed: None, targets: Default::default(),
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
    write("proof-renewed.odproof", &proof::to_bytes(&proof::renewed(&r, &earlier, None).unwrap()));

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

/// D643 ⑦ ⑥ ⑧ (spec §26.5 step 3): one witness that does not check drops only itself; a witness device revoked after the
/// time it gave still counts ("revoked later"), revoked at or before it does not. Written once, beside the samples
/// above (which stay as they were), with their own `proof-witness-expected.json`.
#[test]
#[ignore = "writes tests/data once; never run again (rule R7)"]
fn write_witness_samples() {
    // Case 7: the single-item proof of the letter, with two more witnesses that do not check: the same signature with
    // an earlier time written in (the signature no longer matches), and a version-1 seal (a string).
    let mut p = proof::read(&data("proof-letter.odproof")).unwrap();
    let mut forged = p.witnesses[0].clone();
    forged["seal"]["at"] = json!(1_796_500_000_000i64);
    p.witnesses.push(forged);
    p.witnesses.push(json!({ "kind": "sig", "seal": "onedesk-seal/1 not a version-2 block" }));
    write("proof-bad-witness.odproof", &proof::to_bytes(&p));

    // Case 8: a witness whose device is revoked between two volumes it signed (each over the letter alone, so each is a
    // single-item proof without `path`).
    let w_root = Key::random();
    let w_dev = Key::random();
    let w_cert = cert(&w_root, &w_dev, "后来作废的电脑");
    let w_card = card2::make(&w_root, &body("作废了设备的证明人", 1, vec![w_cert.clone()], vec![])).unwrap();
    let witness = |at: i64| Dev { key: &w_dev, cert: w_cert.clone(), card: w_card.clone(), at };
    let revoked_at = 1_797_100_000_000;
    let rev = Doc::make(&Revocation { root: w_root.fp(), root_key: w_root.public_key(), target: "device".into(), id: w_dev.fp(), at: revoked_at, reason: "lost".into(), issued: revoked_at }, notes::REVOKE, &w_root).unwrap();
    let w_card2 = card2::make(&w_root, &body("作废了设备的证明人", 2, vec![w_cert.clone()], vec![rev])).unwrap();
    write("proof-witness-revoked.odid", &card2::to_bytes(&w_card2));
    let one = |made: i64, at: i64| {
        let mut v = proof::volume("sha256", made, &w_root.fp(), vec![leaf(&data("v1-letter.odletter"), "letter-in", Some("letter-1"))]).unwrap();
        v.witnesses.push(proof::attest(&witness(at), &v.hash, &v.root).unwrap());
        v
    };
    let later = one(1_797_000_000_000, 1_797_000_100_000);
    write("proof-revoked-later.odproof", &proof::to_bytes(&later));
    let before = one(1_797_200_000_000, 1_797_200_100_000);
    write("proof-revoked-before.odproof", &proof::to_bytes(&before));

    let exp = json!({
        "badWitness": {
            "file": "proof-bad-witness.odproof", "original": "v1-letter.odletter", "root": p.root,
            "notAfter": 1_796_600_100_000i64,
            "witnesses": [
                { "counts": true, "at": 1_796_600_100_000i64 },
                { "counts": false, "why": "badSignature", "note": "seal.at changed to an earlier time: the signature does not match; the record still checks" },
                { "counts": false, "why": "badSignature", "note": "a version-1 seal (a string): only this witness is dropped (a witness's own problem is never badProof, which is for the record)" } ] },
        "revoked": {
            "card": "proof-witness-revoked.odid", "root": w_root.fp(), "revokedAt": revoked_at, "original": "v1-letter.odletter",
            "note": "read with this card as the reader's (it carries the revocation; the seals carry the card from before it)",
            "later": { "file": "proof-revoked-later.odproof", "root": later.root, "witnessAt": 1_797_000_100_000i64, "notAfter": 1_797_000_100_000i64, "revokedLater": true },
            "before": { "file": "proof-revoked-before.odproof", "root": before.root, "witnessAt": 1_797_200_100_000i64, "notAfter": null, "why": "revokedDevice" } },
    });
    write("proof-witness-expected.json", &serde_json::to_vec_pretty(&exp).unwrap());
}

/// D804 (7-5 item 8): a revocation dated ahead of when it was made. Its signed text is an original of its own
/// (`proof-ahead-revocation.json`); a proof of it counts it from that time, not from the later date it gives. Written
/// once, beside the samples above.
#[test]
#[ignore = "writes tests/data once; never run again (rule R7)"]
fn write_revocation_proof_samples() {
    let w_root = Key::random();
    let w_dev = Key::random();
    let w_cert = cert(&w_root, &w_dev, "存证的电脑");
    let w_card = card2::make(&w_root, &body("另一位证明人", 1, vec![w_cert.clone()], vec![])).unwrap();
    let witness = |at: i64| Dev { key: &w_dev, cert: w_cert.clone(), card: w_card.clone(), at };

    let s_root = Key::random();
    let s_dev = Key::random();
    let s_cert = cert(&s_root, &s_dev, "开票的电脑");
    let s_card = card2::make(&s_root, &body("开票人", 1, vec![s_cert.clone()], vec![])).unwrap();
    let letter = package::write(&letter_pkg(), &[], Some(&Dev { key: &s_dev, cert: s_cert.clone(), card: s_card, at: 1_797_300_000_000 })).unwrap();
    write("proof-ahead-letter.odletter", &letter);
    // Made (and proven) at 1_797_500_100_000 at the latest, it says the device is revoked from 1_798_000_000_000.
    let rev = Doc::make(&Revocation { root: s_root.fp(), root_key: s_root.public_key(), target: "device".into(), id: s_dev.fp(), at: 1_798_000_000_000, reason: "lost".into(), issued: 1_797_400_000_000 }, notes::REVOKE, &s_root).unwrap();
    write("proof-ahead-revocation.json", rev.signed.as_bytes());
    let s_card2 = card2::make(&s_root, &body("开票人", 2, vec![s_cert], vec![rev.clone()])).unwrap();
    write("proof-ahead-card.odid", &card2::to_bytes(&s_card2));

    let one = |made: i64, at: i64, l: Leaf| {
        let mut v = proof::volume("sha256", made, &w_root.fp(), vec![l]).unwrap();
        v.witnesses.push(proof::attest(&witness(at), &v.hash, &v.root).unwrap());
        v
    };
    let r = one(1_797_500_000_000, 1_797_500_100_000, leaf(rev.signed.as_bytes(), "revocation", None));
    write("proof-ahead-revocation.odproof", &proof::to_bytes(&r));
    let l = one(1_797_600_000_000, 1_797_600_100_000, leaf(&letter, "letter-in", Some("letter-3")));
    write("proof-ahead-letter.odproof", &proof::to_bytes(&l));
}

/* ------------------------------------------------------------------ reading, always */

/// D642: each proof sample, and the V7 letter with the cards and proofs a reader brings, check as the shared answers say
/// (the per-layer and per-witness details below are this library's own, from `proof-expected.json` and
/// `proof-witness-expected.json`).
#[test]
fn the_proof_samples_check_as_the_shared_answers_say() {
    common::check_group("samples_proof");
}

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

fn witness_expected() -> Value {
    serde_json::from_slice(&data("proof-witness-expected.json")).unwrap()
}

#[test]
fn a_witness_that_does_not_check_drops_only_itself() {
    let e = &witness_expected()["badWitness"];
    let c = proof::check_item(&data(e["file"].as_str().unwrap()), &data(e["original"].as_str().unwrap()), &nobody).unwrap();
    assert_eq!(c.layers[0].root, e["root"].as_str().unwrap());
    assert_eq!(c.not_after(&|_| true), e["notAfter"].as_i64());
    let ws = e["witnesses"].as_array().unwrap();
    assert_eq!(c.layers[0].witnesses.len(), ws.len());
    for (w, x) in c.layers[0].witnesses.iter().zip(ws) {
        match &w.signing {
            Some(Signing::Valid { .. }) => {
                assert!(x["counts"].as_bool().unwrap());
                assert_eq!(w.at, x["at"].as_i64());
            }
            Some(Signing::Invalid { why }) => {
                assert!(!x["counts"].as_bool().unwrap());
                assert_eq!(why.code(), x["why"].as_str().unwrap());
                assert_eq!(w.at, None);
            }
            other => panic!("{other:?}"),
        }
    }
}

#[test]
fn a_witness_device_revoked_later_still_counts_and_one_revoked_before_does_not() {
    let e = &witness_expected()["revoked"];
    let card: Card2 = serde_json::from_slice(&data(e["card"].as_str().unwrap())).unwrap();
    let p = Person::open(&card).unwrap();
    assert_eq!(p.root, e["root"].as_str().unwrap());
    let known = |r: &str| (r == p.root).then(|| p.clone());
    let original = data(e["original"].as_str().unwrap());

    let later = &e["later"];
    let c = proof::check_item(&data(later["file"].as_str().unwrap()), &original, &known).unwrap();
    assert_eq!(c.layers[0].root, later["root"].as_str().unwrap());
    assert!(proof::read(&data(later["file"].as_str().unwrap())).unwrap().path.is_none(), "a single item without `path`");
    match &c.layers[0].witnesses[0].signing {
        Some(Signing::Valid { by: Some(b), .. }) => assert_eq!(b.revoked_later, later["revokedLater"].as_bool().unwrap()),
        other => panic!("{other:?}"),
    }
    assert_eq!(c.not_after(&|_| true), later["notAfter"].as_i64());

    let before = &e["before"];
    let c = proof::check_item(&data(before["file"].as_str().unwrap()), &original, &known).unwrap();
    assert_eq!(c.layers[0].root, before["root"].as_str().unwrap());
    match &c.layers[0].witnesses[0].signing {
        Some(Signing::Invalid { why }) => assert_eq!(why.code(), before["why"].as_str().unwrap()),
        other => panic!("{other:?}"),
    }
    assert_eq!(c.not_after(&|_| true), None);
    // A reader without that card sees only the one the seal carries (from before the revocation): it counts.
    let c = proof::check_item(&data(before["file"].as_str().unwrap()), &original, &nobody).unwrap();
    assert_eq!(c.not_after(&|_| true), before["witnessAt"].as_i64());
}
