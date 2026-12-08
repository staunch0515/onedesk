//! 7-0 §5 / 7-5 §11.2 (D657, D658; spec §28): samples of a person who has added a second lock, the drill algorithm
//! `test-dup`. An identity card with `rootKeys`; a letter of the first step (both sign), of the second (only the new
//! key) and the first step's with the new signature stripped off; and the key derivation's vectors. Each is read twice:
//! as a reader that knows only the first generation (today's release builds) and with the drill on.
//! Written once by `write_rotation_samples` (`cargo test -p onedesk-formats --test samples_rotation -- --ignored`),
//! then never again (rule R7). `rot-expected.json` says what each must check out as.

mod common;

use std::path::PathBuf;

use onedesk_formats::card2::{self, Card2, CardBody, Person, RootKey};
use onedesk_formats::doc::{self, Also, Doc};
use onedesk_formats::identity::{self as notes, DeviceCert};
use onedesk_formats::keys::{self, drill, hex, DrillSigner, Signer};
use onedesk_formats::package::{self, JsonMap, LetterMeta, PackRow, PackageFile};
use onedesk_formats::seal::Sealer;
use onedesk_formats::{FormatError, Signing};
use serde_json::{json, Value};

fn dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/data")
}
fn data(name: &str) -> Vec<u8> {
    std::fs::read(dir().join(name)).unwrap_or_else(|e| panic!("{name}: {e}"))
}
fn expected() -> Value {
    serde_json::from_slice(&data("rot-expected.json")).unwrap()
}

/* ------------------------------------------------------------------ writing, once */

/// A first-generation key from a seed (as the kernel's: the seed is the Ed25519 private key).
struct Ed(ed25519_dalek::SigningKey);
impl Signer for Ed {
    fn public_key(&self) -> String {
        hex(self.0.verifying_key().as_bytes())
    }
    fn name(&self) -> String {
        "样本".into()
    }
    fn sign(&self, m: &[u8]) -> Result<String, FormatError> {
        use ed25519_dalek::Signer as _;
        Ok(hex(&self.0.sign(m).to_bytes()))
    }
}

fn random() -> [u8; 32] {
    let mut s = [0u8; 32];
    getrandom::fill(&mut s).unwrap();
    s
}

struct Dev<'a> {
    dev: &'a Ed,
    dev2: &'a DrillSigner,
    cert: Doc,
    card: Card2,
    step: u8,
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
        1_797_000_000_000
    }
    fn sign(&self, m: &[u8]) -> Result<String, FormatError> {
        if self.step == 2 {
            self.dev2.sign(m)
        } else {
            self.dev.sign(m)
        }
    }
    /// Step 1: both sign; step 0: the first step with the new signature left off (stripped).
    fn sign_also(&self, m: &[u8]) -> Result<Vec<Also>, FormatError> {
        if self.step == 1 {
            doc::sign_also(m, &[self.dev2])
        } else {
            Ok(vec![])
        }
    }
}

fn letter_pkg(id: &str) -> PackageFile {
    let mut b = JsonMap::new();
    b.insert("text".into(), json!("出库单 CK-028 合计 990.00"));
    PackageFile {
        format: 2,
        publisher: String::new(),
        publisher_name: "样本".into(),
        root: "r".into(),
        title: "出库单".into(),
        edition: 1,
        printing: 1,
        variant: "letter".into(),
        published_at: 1_797_000_000_000,
        resources: vec![PackRow { id: "r".into(), kind: "x:issue".into(), parent: None, pos: 0, name: "CK-028".into(), description: String::new(), tags: vec![], body: b, links: Default::default() }],
        sealed: vec![],
        publisher_key: None,
        signature: None,
        letter: Some(LetterMeta { id: id.into(), subject: "出库单 CK-028".into(), ..Default::default() }),
        requires: vec![],
        starter: false,
        changed: None, targets: Default::default(),
    }
}

#[test]
#[ignore = "writes tests/data once; never run again (rule R7)"]
fn write_rotation_samples() {
    drill::enable();
    let seed = random();
    let root = Ed(ed25519_dalek::SigningKey::from_bytes(&seed));
    let root2 = DrillSigner::root_from(&seed, "样本");
    let dev = Ed(ed25519_dalek::SigningKey::from_bytes(&random()));
    let dev2 = DrillSigner::new(&random(), "样本的电脑");
    let fp = |k: &dyn Signer| keys::fingerprint(&k.public_key()).unwrap();
    let mut c = DeviceCert { root: fp(&root), root_key: root.public_key(), device: fp(&dev), name: "样本的电脑".into(), sign_key: dev.public_key(), box_key: hex(&[7; 32]), since: 1_796_900_000_000, issued: 1_796_900_000_000, ..Default::default() };
    c.set_sign_keys(&[dev2.public_key()]);
    let cert = Doc::make_also(&c, notes::DEVICE, &root, &[&root2]).unwrap();
    let mut b = CardBody { kind: "person".into(), name: "换了新锁的样本".into(), serial: 2, updated_at: 1_796_900_000_000, devices: vec![cert.clone()], ..Default::default() };
    b.set_root_keys(&[RootKey { key: root2.public_key(), since: 1_796_900_000_000 }]);
    let card = card2::make_also(&root, &[&root2], &b).unwrap();
    std::fs::write(dir().join("rot-card.odid"), card2::to_bytes(&card)).unwrap();
    let sealer = |step: u8| Dev { dev: &dev, dev2: &dev2, cert: cert.clone(), card: card.clone(), step };
    for (name, step) in [("rot-letter-both.odletter", 1u8), ("rot-letter-new.odletter", 2), ("rot-letter-stripped.odletter", 0)] {
        let bytes = package::write(&letter_pkg(&format!("sample-{name}")), &[], Some(&sealer(step))).unwrap();
        std::fs::write(dir().join(name), bytes).unwrap();
    }

    // Spec §28.3: the derivation, from a fixed seed (bytes 0, 1, …, 31).
    let fixed: [u8; 32] = std::array::from_fn(|i| i as u8);
    let f1 = Ed(ed25519_dalek::SigningKey::from_bytes(&fixed));
    let f2 = DrillSigner::root_from(&fixed, "x");
    let exp = json!({
        "note": "Read as a reader that knows only the first generation (`firstOnly`: today's release builds) and with the drill algorithm test-dup known (`drill`). test-dup is Ed25519's mathematics under another name: keys and signatures written `test-dup:<base64url>`, signing `test-dup` 0x00 <message>. The step-1 samples alg-* use test-dup content that is not a key (they only need to be unknown) and are read with the drill off.",
        "person": { "root": fp(&root), "rootKey2": root2.public_key(), "rootKey2Fingerprint": fp(&root2), "device": fp(&dev), "deviceKey2": dev2.public_key() },
        "card": { "file": "rot-card.odid",
            "firstOnly": { "status": "valid", "algs": ["ed25519"], "alsoUnknown": true },
            "drill": { "status": "valid", "algs": ["ed25519", "test-dup"], "alsoUnknown": false } },
        "letters": [
            { "file": "rot-letter-both.odletter", "step": 1,
              "firstOnly": { "status": "valid", "algs": ["ed25519"], "alsoUnknown": true },
              "drill": { "status": "valid", "algs": ["ed25519", "test-dup"], "alsoUnknown": false } },
            { "file": "rot-letter-new.odletter", "step": 2,
              "firstOnly": { "status": "invalid", "reason": "tooNew", "what": "alg", "name": "test-dup" },
              "drill": { "status": "valid", "algs": ["test-dup"], "alsoUnknown": false } },
            { "file": "rot-letter-stripped.odletter", "step": 1, "note": "the first step's letter with `also` left off",
              "firstOnly": { "status": "valid", "algs": ["ed25519"], "alsoUnknown": true, "note": "a reader that does not know the new lock cannot see it was stripped: why everyone should update before the second step" },
              "drill": { "status": "invalid", "reason": "badSignature" } } ],
        "derive": { "seed": hex(&fixed), "info": "onedesk-root/test-dup", "rootSeed": hex(&keys::root_seed(&fixed, "test-dup")),
            "ed25519": { "key": f1.public_key(), "fingerprint": fp(&f1) },
            "test-dup": { "key": f2.public_key(), "fingerprint": fp(&f2) } },
    });
    std::fs::write(dir().join("rot-expected.json"), serde_json::to_vec_pretty(&exp).unwrap()).unwrap();
}

/// D803 (spec §26.2, §26.3, §28.5): a renewal with the drill digest `test-sha256` written the way renewals are written
/// from now on: its tree made with that digest, its leaf `test-sha256(earlier ‖ 0x00 ‖ original)` over
/// `proof-letter.odproof` and its original `v1-letter.odletter`, witnessed by a person who signs with the later lock
/// only. Written once (`-- --ignored`), never again (R7).
#[test]
#[ignore = "writes tests/data once; never run again (rule R7)"]
fn write_rotation_proof_sample() {
    use onedesk_formats::proof::{self, Leaf};
    drill::enable();
    let seed = random();
    let root = Ed(ed25519_dalek::SigningKey::from_bytes(&seed));
    let root2 = DrillSigner::root_from(&seed, "样本");
    let dev = Ed(ed25519_dalek::SigningKey::from_bytes(&random()));
    let dev2 = DrillSigner::new(&random(), "公证处的电脑");
    let fp = |k: &dyn Signer| keys::fingerprint(&k.public_key()).unwrap();
    let mut c = DeviceCert { root: fp(&root), root_key: root.public_key(), device: fp(&dev), name: "公证处的电脑".into(), sign_key: dev.public_key(), box_key: hex(&[7; 32]), since: 1_796_900_000_000, issued: 1_796_900_000_000, ..Default::default() };
    c.set_sign_keys(&[dev2.public_key()]);
    let cert = Doc::make_also(&c, notes::DEVICE, &root, &[&root2]).unwrap();
    let mut b = CardBody { kind: "person".into(), name: "只用新锁的公证处".into(), serial: 1, updated_at: 1_796_900_000_000, devices: vec![cert.clone()], ..Default::default() };
    b.set_root_keys(&[RootKey { key: root2.public_key(), since: 1_796_900_000_000 }]);
    let card = card2::make_also(&root, &[&root2], &b).unwrap();
    struct At<'a>(Dev<'a>);
    impl Sealer for At<'_> {
        fn device(&self) -> &Doc {
            self.0.device()
        }
        fn card(&self) -> &Card2 {
            self.0.card()
        }
        fn member(&self) -> Option<(&Doc, &Card2)> {
            None
        }
        fn name(&self) -> String {
            "只用新锁的公证处".into()
        }
        fn now(&self) -> i64 {
            1_797_000_100_000
        }
        fn sign(&self, m: &[u8]) -> Result<String, FormatError> {
            self.0.sign(m)
        }
    }
    let sealer = At(Dev { dev: &dev, dev2: &dev2, cert, card, step: 2 });
    let earlier = String::from_utf8(data("proof-letter.odproof")).unwrap();
    let original = data("v1-letter.odletter");
    let leaf = Leaf { digest: proof::renewal_digest(proof::TEST_SHA256, &earlier, &original).unwrap(), what: "proof".into(), reference: Some(proof::digest("sha256", &original).unwrap()) };
    let mut r = proof::volume(proof::TEST_SHA256, 1_797_000_000_000, &fp(&root), vec![leaf]).unwrap();
    r.witnesses.push(proof::attest(&sealer, &r.hash, &r.root).unwrap());
    std::fs::write(dir().join("rot-proof-renewed.odproof"), proof::to_bytes(&proof::renewed(&r, &earlier, Some(&original)).unwrap())).unwrap();
}

/// D805 (7-5 item 6, spec §28.2): an organisation with a later root key (`test-dup`, from 1_797_100_000_000) and three
/// letters signed in its name by a member whose device signs with the first generation only: the membership issued
/// before that day, without `also` (`rot-org-early`); one issued after it, without `also` — what someone holding only the
/// first generation's key could make (`rot-org-forged`); and one issued after it with the whole `also` (`rot-org-full`).
/// Written once (`-- --ignored`), never again (R7).
#[test]
#[ignore = "writes tests/data once; never run again (rule R7)"]
fn write_org_rotation_samples() {
    use onedesk_formats::identity::Membership;
    drill::enable();
    let fp = |k: &dyn Signer| keys::fingerprint(&k.public_key()).unwrap();
    let seed = random();
    let org = Ed(ed25519_dalek::SigningKey::from_bytes(&seed));
    let org2 = DrillSigner::root_from(&seed, "样本单位");
    let since = 1_797_100_000_000;
    let mut ob = CardBody { kind: "org".into(), name: "换了新锁的样本单位".into(), serial: 2, updated_at: since, ..Default::default() };
    ob.set_root_keys(&[RootKey { key: org2.public_key(), since }]);
    let org_card = card2::make_also(&org, &[&org2], &ob).unwrap();
    std::fs::write(dir().join("rot-org-card.odid"), card2::to_bytes(&org_card)).unwrap();

    let root = Ed(ed25519_dalek::SigningKey::from_bytes(&random()));
    let dev = Ed(ed25519_dalek::SigningKey::from_bytes(&random()));
    let c = DeviceCert { root: fp(&root), root_key: root.public_key(), device: fp(&dev), name: "出纳的电脑".into(), sign_key: dev.public_key(), box_key: hex(&[7; 32]), since: 1_796_000_000_000, issued: 1_796_000_000_000, ..Default::default() };
    let cert = Doc::make(&c, notes::DEVICE, &root).unwrap();
    let card = card2::make(&root, &CardBody { kind: "person".into(), name: "出纳".into(), serial: 1, updated_at: 1_796_000_000_000, devices: vec![cert.clone()], ..Default::default() }).unwrap();
    let m = |issued: i64| Membership { id: hex(&random()[..16]), org: fp(&org), org_key: org.public_key(), org_name: "换了新锁的样本单位".into(), member: fp(&root), member_key: root.public_key(), member_name: "出纳".into(), title: String::new(), may: vec!["letters".into()], since: 1_796_000_000_000, until: None, issued };

    struct InOrg<'a> {
        dev: &'a Ed,
        cert: Doc,
        card: Card2,
        member: (Doc, Card2),
    }
    impl Sealer for InOrg<'_> {
        fn device(&self) -> &Doc {
            &self.cert
        }
        fn card(&self) -> &Card2 {
            &self.card
        }
        fn member(&self) -> Option<(&Doc, &Card2)> {
            Some((&self.member.0, &self.member.1))
        }
        fn name(&self) -> String {
            "出纳".into()
        }
        fn now(&self) -> i64 {
            1_797_200_000_000
        }
        fn sign(&self, m: &[u8]) -> Result<String, FormatError> {
            self.dev.sign(m)
        }
    }
    for (name, member) in [
        ("rot-org-early.odletter", Doc::make(&m(1_797_000_000_000), notes::MEMBER, &org).unwrap()),
        ("rot-org-forged.odletter", Doc::make(&m(1_797_150_000_000), notes::MEMBER, &org).unwrap()),
        ("rot-org-full.odletter", Doc::make_also(&m(1_797_150_000_000), notes::MEMBER, &org, &[&org2]).unwrap()),
    ] {
        let s = InOrg { dev: &dev, cert: cert.clone(), card: card.clone(), member: (member, org_card.clone()) };
        let bytes = package::write(&letter_pkg(&format!("sample-{name}")), &[], Some(&s)).unwrap();
        std::fs::write(dir().join(name), bytes).unwrap();
    }
}

/* ------------------------------------------------------------------ reading, always */

fn status(s: &Signing) -> Value {
    match s {
        Signing::Valid { by: Some(b), .. } => json!({ "status": "valid", "algs": b.algs, "alsoUnknown": b.also_unknown }),
        Signing::Valid { .. } => json!({ "status": "valid" }),
        Signing::Invalid { why: onedesk_formats::Reason::TooNewAlg(n) } => json!({ "status": "invalid", "reason": "tooNew", "what": "alg", "name": n }),
        Signing::Invalid { why } => json!({ "status": "invalid", "reason": why.code() }),
        Signing::Unsigned => json!({ "status": "unsigned" }),
    }
}

fn without_notes(v: &Value) -> Value {
    let mut v = v.clone();
    if let Some(o) = v.as_object_mut() {
        o.remove("note");
    }
    v
}

/// Each runs in a thread of its own: the drill switch is per thread here.
fn read_as(drill_on: bool, f: impl FnOnce() + Send + 'static) {
    std::thread::spawn(move || {
        if drill_on {
            drill::enable_here();
        }
        f()
    })
    .join()
    .unwrap();
}

#[test]
fn the_card_with_a_later_root_key() {
    for (mode, on) in [("firstOnly", false), ("drill", true)] {
        read_as(on, move || {
            let e = expected();
            let c: Card2 = serde_json::from_slice(&data(e["card"]["file"].as_str().unwrap())).unwrap();
            let p = Person::open(&c).unwrap();
            let want = &e["card"][mode];
            assert_eq!(p.also_unknown, want["alsoUnknown"].as_bool().unwrap(), "{mode}");
            if let Some(a) = want.get("algs") {
                assert_eq!(json!(p.algs), *a, "{mode}");
            }
            assert_eq!(p.root, e["person"]["root"].as_str().unwrap());
            assert_eq!(p.root_keys[0].key, e["person"]["rootKey2"].as_str().unwrap());
        });
    }
}

#[test]
fn the_letters_of_each_step() {
    for (mode, on) in [("firstOnly", false), ("drill", true)] {
        read_as(on, move || {
            for l in expected()["letters"].as_array().unwrap() {
                let read = package::read(&data(l["file"].as_str().unwrap())).unwrap();
                assert_eq!(status(&read.signing), without_notes(&l[mode]), "{} {mode}", l["file"]);
            }
        });
    }
}

/// D642: the rot-* samples as `verify-expected.json` says (today's reading, the drill off), the answers the independent
/// checker is held to as well.
#[test]
fn the_rotation_samples_check_as_the_shared_answers_say() {
    common::check_group("samples_rotation");
}

/// D790: and with the drill on, as the file's `drill` says (the independent checker reads them the same way).
#[test]
fn the_rotation_samples_with_the_drill_on_check_as_the_shared_answers_say() {
    common::check_drill_group("samples_rotation");
}

#[test]
fn the_derivation_vectors() {
    let e = expected();
    let d = &e["derive"];
    let seed: [u8; 32] = keys::unhex(d["seed"].as_str().unwrap()).unwrap().try_into().unwrap();
    assert_eq!(hex(&keys::root_seed(&seed, "test-dup")), d["rootSeed"].as_str().unwrap());
    let ed = Ed(ed25519_dalek::SigningKey::from_bytes(&seed));
    assert_eq!(ed.public_key(), d["ed25519"]["key"].as_str().unwrap());
    let t = DrillSigner::root_from(&seed, "x");
    assert_eq!(t.public_key(), d["test-dup"]["key"].as_str().unwrap());
    assert_eq!(keys::fingerprint(&t.public_key()).unwrap(), d["test-dup"]["fingerprint"].as_str().unwrap());
}

#[test]
fn the_earlier_samples_still_read_the_same_with_the_drill_off() {
    // The step-1 samples (alg-*) name test-dup with content that is no key: today's reading, `tooNew`.
    let read = package::read(&data("alg-letter.odletter")).unwrap();
    assert!(matches!(read.signing, Signing::Invalid { why: onedesk_formats::Reason::TooNewAlg(_) }));
}

/* ------------------------------------------------------------------ spec §28.4: a table (D660) */

// Written into a folder of its own (`algorithms/`) while the Python checker did not read tables; moved to the top once
// it did (D790), where `verify-expected.json` has its line. Today's reading: valid, signed in the name of a sample
// publisher (no official one), its items as written.

#[test]
#[ignore = "wrote tests/data/rot-algorithms.json once; never run again (rule R7)"]
fn write_algorithms_sample() {
    use onedesk_formats::algorithms::{self as alg, Entry, Kind, Status, Table};
    // Signed by a publisher of its own (a sample's; no official one signs it), at a fixed time.
    let seed = random();
    let root = Ed(ed25519_dalek::SigningKey::from_bytes(&seed));
    let dev = Ed(ed25519_dalek::SigningKey::from_bytes(&random()));
    let dev2 = DrillSigner::new(&random(), "样本的发行处");
    let fp = |k: &dyn Signer| keys::fingerprint(&k.public_key()).unwrap();
    let c = DeviceCert { root: fp(&root), root_key: root.public_key(), device: fp(&dev), name: "样本的发行处".into(), sign_key: dev.public_key(), box_key: hex(&[7; 32]), since: 1_796_900_000_000, issued: 1_796_900_000_000, ..Default::default() };
    let cert = Doc::make(&c, notes::DEVICE, &root).unwrap();
    let b = CardBody { kind: "person".into(), name: "样本的发行处".into(), serial: 1, updated_at: 1_796_900_000_000, devices: vec![cert.clone()], ..Default::default() };
    let pcard = card2::make(&root, &b).unwrap();
    let t = Table {
        issued: 1_797_000_000_000,
        items: vec![
            Entry { name: "ed25519".into(), kind: Kind::Sign, status: Status::VerifyOnly, since: 1_797_100_000_000 },
            Entry { name: "test-dup".into(), kind: Kind::Sign, status: Status::InUse, since: 1_797_000_000_000 },
            Entry { name: "sha256".into(), kind: Kind::Hash, status: Status::Retired, since: 1_800_000_000_000 },
            Entry { name: "test-sha256".into(), kind: Kind::Hash, status: Status::InUse, since: 1_797_000_000_000 },
        ],
    };
    let bytes = alg::write(&Dev { dev: &dev, dev2: &dev2, cert, card: pcard, step: 0 }, &t).unwrap();
    std::fs::write(dir().join("rot-algorithms.json"), bytes).unwrap();
}

#[test]
fn the_algorithms_sample() {
    use onedesk_formats::algorithms::{self as alg, Status};
    let r = alg::read(&data("rot-algorithms.json"), &|_| None).unwrap();
    assert!(matches!(r.signing, Signing::Valid { .. }), "{:?}", r.signing);
    assert_eq!(r.table.issued, 1_797_000_000_000);
    assert_eq!(r.table.status_at("ed25519", 1_797_100_000_000), Some(Status::VerifyOnly));
    assert_eq!(r.table.retired_from("sha256"), Some(1_800_000_000_000));
}
