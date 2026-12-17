//! Stage 2 §15 (rule R7): samples of the formats stage 2 brought — identity cards of format 2 (a person with a revoked
//! device and a key change, an organisation), a login request, signature blocks on a plugin package (for a person, and in
//! an organisation's name) and on a resource package, an envelope. Written once by `write_format_2_samples` (run by hand,
//! `cargo test -p onedesk-formats --test samples_v2 -- --ignored`), then never again: they keep format 2 readable.

mod common;

use std::path::PathBuf;

use ed25519_dalek::{Signer as _, SigningKey};
use onedesk_formats::card2::{self, AnyCard, Card2, CardBody, Person};
use onedesk_formats::doc::Doc;
use onedesk_formats::identity::{self as notes, DeviceCert, Membership, PairRequest, Revocation, Rotation};
use onedesk_formats::keys::{self, hex, Signer};
use onedesk_formats::seal::Sealer;
use onedesk_formats::{envelope, package, plugin, zip, FormatError, Signing};
use serde_json::{json, Value};

fn dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/data")
}
fn data(name: &str) -> Vec<u8> {
    std::fs::read(dir().join(name)).unwrap_or_else(|e| panic!("{name}: {e}"))
}
fn expected() -> Value {
    serde_json::from_slice(&data("v2-expected.json")).unwrap()
}

struct Key(SigningKey, &'static str);
impl Key {
    fn random(name: &'static str) -> Key {
        let mut s = [0u8; 32];
        getrandom::fill(&mut s).unwrap();
        Key(SigningKey::from_bytes(&s), name)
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
        self.1.into()
    }
    fn sign(&self, m: &[u8]) -> Result<String, FormatError> {
        Ok(hex(&self.0.sign(m).to_bytes()))
    }
}

struct Dev<'a> {
    key: &'a Key,
    cert: Doc,
    card: Card2,
    member: Option<(Doc, Card2)>,
}
impl Sealer for Dev<'_> {
    fn device(&self) -> &Doc {
        &self.cert
    }
    fn card(&self) -> &Card2 {
        &self.card
    }
    fn member(&self) -> Option<(&Doc, &Card2)> {
        self.member.as_ref().map(|(a, b)| (a, b))
    }
    fn name(&self) -> String {
        "Sample".into()
    }
    fn now(&self) -> i64 {
        1_795_900_000_000
    }
    fn sign(&self, m: &[u8]) -> Result<String, FormatError> {
        self.key.sign(m)
    }
}

fn cert(root: &Key, dev: &Key, name: &str, box_key: &str) -> Doc {
    let c = DeviceCert { root: root.fp(), root_key: root.public_key(), device: dev.fp(), name: name.into(), sign_key: dev.public_key(), box_key: box_key.into(), since: 1_795_000_000_000, issued: 1_795_000_000_000, former_ids: vec![], ..Default::default() };
    Doc::make(&c, notes::DEVICE, root).unwrap()
}

fn body(kind: &str, name: &str, serial: u64, devices: Vec<Doc>, revoked: Vec<Doc>, previous: Vec<Doc>) -> CardBody {
    CardBody { kind: kind.into(), name: name.into(), org: "样本单位".into(), root_key: String::new(), fingerprint: String::new(), serial, updated_at: 1_795_000_000_000, devices, revoked, previous, member_of: vec![], ..Default::default() }
}

#[test]
#[ignore = "writes tests/data once; never run again (rule R7)"]
fn write_format_2_samples() {
    let (old_root, root, mac, laptop, org) = (Key::random("old"), Key::random("Sample Person 样本"), Key::random("mac"), Key::random("laptop"), Key::random("org"));
    let (box_private, box_public) = envelope::new_box_key();
    let mac_cert = cert(&root, &mac, "Office Mac 办公室", &hex(&box_public));
    let laptop_cert = cert(&root, &laptop, "Laptop", &"22".repeat(32));
    let rev = Revocation { root: root.fp(), root_key: root.public_key(), target: "device".into(), id: laptop.fp(), at: 1_795_500_000_000, reason: "lost".into(), issued: 1_795_500_000_000 };
    let rot = Rotation { old: old_root.fp(), old_key: old_root.public_key(), new: root.fp(), new_key: root.public_key(), at: 1_795_000_000_000, reason: "merged".into() };
    let card = card2::make(&root, &body("person", "Sample Person 样本", 3, vec![mac_cert.clone(), laptop_cert], vec![Doc::make(&rev, notes::REVOKE, &root).unwrap()], vec![Doc::make(&rot, notes::ROTATE, &old_root).unwrap()])).unwrap();
    std::fs::write(dir().join("v2-card.odid"), card2::to_bytes(&card)).unwrap();
    let org_card = card2::make(&org, &body("org", "OneDesk Sample", 1, vec![], vec![], vec![])).unwrap();
    std::fs::write(dir().join("v2-org-card.odid"), card2::to_bytes(&org_card)).unwrap();
    let m = Membership { id: "a".repeat(32), org: org.fp(), org_key: org.public_key(), org_name: "OneDesk Sample".into(), member: root.fp(), member_key: root.public_key(), member_name: "Sample Person 样本".into(), title: String::new(), may: vec!["publish".into(), "stamp".into(), "letters".into()], since: 1_795_000_000_000, until: None, issued: 1_795_000_000_000 };
    let member = Doc::make(&m, notes::MEMBER, &org).unwrap();
    let pair = PairRequest { number: "K7Q2M4XH".into(), name: "New Mac".into(), sign_key: laptop.public_key(), box_key: "33".repeat(32), at: 1_795_000_000_000, box_keys: vec![], receives: None };
    std::fs::write(dir().join("v2-pair.json"), serde_json::to_vec_pretty(&Doc::make(&pair, notes::PAIR, &laptop).unwrap()).unwrap()).unwrap();
    // Plugin packages.
    let files = |id: &str| vec![("manifest.json".to_string(), serde_json::to_vec(&json!({ "id": id, "version": "0.1.0" })).unwrap()), ("main.js".to_string(), b"export default {};\n".to_vec())];
    let person = Dev { key: &mac, cert: mac_cert.clone(), card: card.clone(), member: None };
    let pkg = |id: &str, s: &dyn Sealer| {
        let f = files(id);
        let sig = plugin::sign_files(id, "0.1.0", &f, s).unwrap();
        let mut e: Vec<zip::Entry> = f.into_iter().map(|(n, d)| zip::Entry::new(n, d)).collect();
        e.push(zip::Entry::new("signature.json", sig));
        zip::write_stored(&e)
    };
    std::fs::write(dir().join("v2-signed-plugin.odplugin"), pkg("com.example.sample", &person)).unwrap();
    let as_org = Dev { key: &mac, cert: mac_cert, card: card.clone(), member: Some((member, org_card.clone())) };
    std::fs::write(dir().join("v2-org-signed-plugin.odplugin"), pkg("org.example.sample", &as_org)).unwrap();
    // A resource package: format 1's sample student printing, written again as format 2 and signed by the device.
    let v1 = package::read(&data("v1-student.odpack")).unwrap();
    std::fs::write(dir().join("v2-student.odpack"), package::write(&v1.pkg, &v1.blobs, Some(&person)).unwrap()).unwrap();
    // An envelope to the office Mac; its receiving key is kept beside it (a test key, nothing else opens with it).
    let env = envelope::seal(&[envelope::Recipient { device: &mac.fp(), root: &root.fp(), suite: envelope::SUITE, box_key: &hex(&box_public) }], "样本信封 sample envelope".as_bytes()).unwrap();
    std::fs::write(dir().join("v2-envelope.odenv"), env).unwrap();
    let exp = json!({
        "note": "Format 2 samples (stage 2 §15), written once on 2026-11-28. The signing keys were never written down; the envelope's receiving key is a test key kept here so the sample can be opened.",
        "person": { "root": root.fp(), "oldRoot": old_root.fp(), "mac": mac.fp(), "laptop": laptop.fp(), "name": "Sample Person 样本", "serial": 3 },
        "org": { "root": org.fp(), "name": "OneDesk Sample" },
        "envelopeKey": hex(&box_private),
        "envelopeText": "样本信封 sample envelope",
    });
    std::fs::write(dir().join("v2-expected.json"), serde_json::to_vec_pretty(&exp).unwrap()).unwrap();
}

fn person() -> Person {
    match card2::read_any(&data("v2-card.odid")).unwrap() {
        AnyCard::V2(p) => p,
        AnyCard::V1(_) => panic!("format 2"),
    }
}

#[test]
fn every_format_2_sample_reads_and_verifies() {
    let e = expected();
    let p = person();
    assert_eq!((p.root.as_str(), p.name.as_str(), p.serial, p.devices.len()), (e["person"]["root"].as_str().unwrap(), "Sample Person 样本", 3, 2));
    assert!(p.revoked_at("device", e["person"]["laptop"].as_str().unwrap()).is_some());
    assert!(p.is_or_was(e["person"]["oldRoot"].as_str().unwrap()));
    let AnyCard::V2(o) = card2::read_any(&data("v2-org-card.odid")).unwrap() else { panic!() };
    assert_eq!((o.kind.as_str(), o.root.as_str()), ("org", e["org"]["root"].as_str().unwrap()));
    let pair: Doc = serde_json::from_slice(&data("v2-pair.json")).unwrap();
    assert_eq!(notes::open_pair(&pair).unwrap().device(), e["person"]["laptop"].as_str().unwrap());

    let files = |name: &str| -> Vec<(String, Vec<u8>)> { zip::read(&data(name), &zip::Limits::plugin(1 << 20)).unwrap().into_iter().map(|x| (x.name, x.data)).collect() };
    let Signing::Valid { fingerprint, by: Some(by), .. } = plugin::verify_files(&files("v2-signed-plugin.odplugin")) else { panic!("person") };
    assert_eq!((fingerprint.as_str(), by.device.as_str()), (e["person"]["root"].as_str().unwrap(), e["person"]["mac"].as_str().unwrap()));
    let Signing::Valid { fingerprint, name, by: Some(by), .. } = plugin::verify_files(&files("v2-org-signed-plugin.odplugin")) else { panic!("org") };
    assert_eq!((fingerprint.as_str(), name.as_str(), by.person_name.as_str()), (e["org"]["root"].as_str().unwrap(), "OneDesk Sample", "Sample Person 样本"));

    let r = package::read(&data("v2-student.odpack")).unwrap();
    assert_eq!(r.format, 2);
    assert!(matches!(&r.signing, Signing::Valid { fingerprint, by: Some(_), .. } if fingerprint == e["person"]["root"].as_str().unwrap()), "{:?}", r.signing);

    struct Opener(String, [u8; 32]);
    impl envelope::BoxOpener for Opener {
        fn device(&self) -> String {
            self.0.clone()
        }
        fn open(&self, suite: &str, enc: &[u8], ct: &[u8], info: &[u8], aad: &[u8]) -> Result<Vec<u8>, FormatError> {
            envelope::open_with_suite(suite, &self.1, enc, ct, info, aad)
        }
    }
    let k: [u8; 32] = keys::unhex(e["envelopeKey"].as_str().unwrap()).unwrap().try_into().unwrap();
    let text = envelope::open(&data("v2-envelope.odenv"), &Opener(e["person"]["mac"].as_str().unwrap().into(), k)).unwrap();
    assert_eq!(String::from_utf8(text).unwrap(), e["envelopeText"].as_str().unwrap());
}

/// D642: status and signer of each format 2 sample, as the shared answers say (the details below are this library's own,
/// from `v2-expected.json`).
#[test]
fn the_format_2_samples_check_as_the_shared_answers_say() {
    common::check_group("samples_v2");
}

/// R4: one byte changed anywhere in a signed sample never gives a valid signature for other content.
#[test]
fn a_byte_changed_in_a_format_2_sample_breaks_its_signature() {
    for name in ["v2-signed-plugin.odplugin", "v2-org-signed-plugin.odplugin"] {
        let base = zip::read(&data(name), &zip::Limits::plugin(1 << 20)).unwrap();
        for (i, entry) in base.iter().enumerate().filter(|(_, x)| x.name != "signature.json") {
            for at in 0..entry.data.len() {
                let mut changed = base.clone();
                changed[i].data[at] ^= 1;
                let f: Vec<(String, Vec<u8>)> = changed.into_iter().map(|x| (x.name, x.data)).collect();
                assert!(!matches!(plugin::verify_files(&f), Signing::Valid { .. }), "{name}: {} byte {at}", entry.name);
            }
        }
    }
    // A card with one byte of its signed text changed is refused.
    let mut c: Value = serde_json::from_slice(&data("v2-card.odid")).unwrap();
    c["signed"] = json!(c["signed"].as_str().unwrap().replacen("Sample", "Sampel", 1));
    assert!(card2::read_any(&serde_json::to_vec(&c).unwrap()).is_err());
}
