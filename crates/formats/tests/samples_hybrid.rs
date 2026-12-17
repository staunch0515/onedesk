//! 8-0 §12.2 (D873, spec §32.6): samples of the hybrid lock `xwing-hkdf-sha256-chacha20poly1305`. A person with two
//! devices — "Old Mac" with only the first generation's receiving key, "New Mac" with an X-Wing one besides (`boxKeys`)
//! — and envelopes to them: one to both (mixed), one only new, a sealed letter, a sync box key file, a later-box
//! request and four changed ones. Their receiving keys are public sample keys (`hy-keys.json`), there so the samples
//! can be opened. Written once by `write_hybrid_samples` (`cargo test -p onedesk-formats --test samples_hybrid --
//! --ignored`), then never again (rule R7). Each is read twice: from the outside (`verify-expected.json`, as any reader
//! of the spec) and opened with the sample keys (its `open` list); how a reader before 8-0 reads them is
//! `hy-expected.json`'s `before80`.

mod common;

use std::path::PathBuf;

use onedesk_formats::boxfile::{self, UnitKey};
use onedesk_formats::card2::{self, AnyCard, Card2, CardBody, Person};
use onedesk_formats::doc::Doc;
use onedesk_formats::envelope::{self, BoxOpener, Recipient, SUITE, XWING};
use onedesk_formats::identity::{self as notes, DeviceCert, LaterBoxRequest};
use onedesk_formats::keys::{self, hex, unhex, Signer};
use onedesk_formats::package::{self, JsonMap, LetterMeta, PackRow, PackageFile};
use onedesk_formats::seal::Sealer;
use onedesk_formats::{zip, FormatError, Reason, Signing};
use serde_json::{json, Value};

fn dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/data")
}
fn data(name: &str) -> Vec<u8> {
    std::fs::read(dir().join(name)).unwrap_or_else(|e| panic!("{name}: {e}"))
}
fn expected() -> Value {
    serde_json::from_slice(&data("hy-expected.json")).unwrap()
}

const AT: i64 = 1_797_500_000_000;
const TEXT: &str = "混合加密样本 hybrid sample";
const UNIT: &str = "hy-unit";

/* ------------------------------------------------------------------ writing, once */

struct Ed(ed25519_dalek::SigningKey);
impl Ed {
    fn random() -> Ed {
        let mut s = [0u8; 32];
        getrandom::fill(&mut s).unwrap();
        Ed(ed25519_dalek::SigningKey::from_bytes(&s))
    }
    fn fp(&self) -> String {
        keys::fingerprint(&self.public_key()).unwrap()
    }
}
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

struct Dev<'a> {
    key: &'a Ed,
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
        "样本".into()
    }
    fn now(&self) -> i64 {
        AT
    }
    fn sign(&self, m: &[u8]) -> Result<String, FormatError> {
        self.key.sign(m)
    }
}

fn letter_pkg() -> PackageFile {
    let mut b = JsonMap::new();
    b.insert("text".into(), json!("出库单 CK-080 合计 8000.00"));
    PackageFile {
        format: 2,
        publisher: String::new(),
        publisher_name: "样本".into(),
        root: "r".into(),
        title: "出库单".into(),
        edition: 1,
        printing: 1,
        variant: "letter".into(),
        published_at: AT,
        resources: vec![PackRow { id: "r".into(), kind: "x:issue".into(), parent: None, pos: 0, name: "CK-080".into(), description: String::new(), tags: vec![], body: b, links: Default::default() }],
        sealed: vec![],
        publisher_key: None,
        signature: None,
        letter: Some(LetterMeta { id: "sample-hybrid-letter".into(), subject: "出库单 CK-080".into(), ..Default::default() }),
        requires: vec![],
        starter: false,
        changed: None,
        targets: Default::default(),
    }
}

/// The envelope with its header changed by `f`.
fn rewrite(b: &[u8], f: impl FnOnce(&mut Value)) -> Vec<u8> {
    let mut e = zip::read(b, &zip::Limits { max_bytes: 1 << 24, max_entries: 8, allow_deflate: false, allow_descriptor: false }).unwrap();
    let hj = e.iter_mut().find(|x| x.name == "envelope.json").unwrap();
    let mut v: Value = serde_json::from_slice(&hj.data).unwrap();
    f(&mut v);
    hj.data = serde_json::to_vec(&v).unwrap();
    zip::write_stored(&e)
}

#[test]
#[ignore = "writes tests/data once; never run again (rule R7)"]
fn write_hybrid_samples() {
    let (root, old, new) = (Ed::random(), Ed::random(), Ed::random());
    // Public sample receiving keys: fixed, so anyone can open the samples.
    let old_box: [u8; 32] = core::array::from_fn(|i| 0x10 + i as u8);
    let new_box1: [u8; 32] = core::array::from_fn(|i| 0x30 + i as u8);
    let new_xw: [u8; 32] = core::array::from_fn(|i| 0x50 + i as u8);
    let old_pub = envelope::box_public_of(SUITE, &old_box).unwrap();
    let new_pub1 = envelope::box_public_of(SUITE, &new_box1).unwrap();
    let new_xpub = envelope::box_public_of(XWING, &new_xw).unwrap();
    let cert = |d: &Ed, name: &str, box_key: &str, later: &[String]| {
        let mut c = DeviceCert { root: root.fp(), root_key: root.public_key(), device: d.fp(), name: name.into(), sign_key: d.public_key(), box_key: box_key.into(), since: AT, issued: AT, former_ids: vec![], ..Default::default() };
        c.set_box_keys(later);
        Doc::make(&c, notes::DEVICE, &root).unwrap()
    };
    let old_cert = cert(&old, "Old Mac", &old_pub, &[]);
    let new_cert = cert(&new, "New Mac", &new_pub1, std::slice::from_ref(&new_xpub));
    let body = CardBody { kind: "person".into(), name: "样本".into(), org: String::new(), root_key: String::new(), fingerprint: String::new(), serial: 2, updated_at: AT, devices: vec![old_cert.clone(), new_cert.clone()], revoked: vec![], previous: vec![], member_of: vec![], ..Default::default() };
    let card = card2::make(&root, &body).unwrap();
    std::fs::write(dir().join("hy-card.odid"), card2::to_bytes(&card)).unwrap();

    let (of, nf, rf) = (old.fp(), new.fp(), root.fp());
    let to_old = Recipient { device: &of, root: &rf, suite: SUITE, box_key: &old_pub };
    let to_new = Recipient { device: &nf, root: &rf, suite: XWING, box_key: &new_xpub };
    let mixed = envelope::seal(&[to_old, Recipient { ..to_new }], TEXT.as_bytes()).unwrap();
    std::fs::write(dir().join("hy-mixed.odenv"), &mixed).unwrap();
    let to_new = || Recipient { device: &nf, root: &rf, suite: XWING, box_key: &new_xpub };
    let all_new = envelope::seal(&[to_new()], TEXT.as_bytes()).unwrap();
    std::fs::write(dir().join("hy-new.odenv"), &all_new).unwrap();
    // A letter signed by New Mac, sealed to it with the new lock only.
    let signed = package::write(&letter_pkg(), &[], Some(&Dev { key: &new, cert: new_cert.clone(), card: card.clone() })).unwrap();
    std::fs::write(dir().join("hy-letter.odletter"), envelope::seal(&[to_new()], &signed).unwrap()).unwrap();
    // A sync box key file: issued by Old Mac, for New Mac, the new lock.
    let unit_key = UnitKey { epoch: 2, key: core::array::from_fn(|i| 0x70 + i as u8), names: core::array::from_fn(|i| 0x90 + i as u8) };
    let kf = boxfile::key_file(&Dev { key: &old, cert: old_cert.clone(), card: card.clone() }, UNIT, &unit_key, &to_new()).unwrap();
    std::fs::write(dir().join("hy-keyfile.odenv"), kf).unwrap();
    // New Mac asking for its X-Wing key to go into its certificate.
    let req = Doc::make(&LaterBoxRequest { device: nf.clone(), key: new_xpub.clone(), at: AT }, notes::LATER_BOX, &new).unwrap();
    std::fs::write(dir().join("hy-later-box.json"), serde_json::to_vec_pretty(&req).unwrap()).unwrap();
    // Changed: a byte of New Mac's `enc`; the two items' devices swapped; both items for Old Mac; the new item's suite
    // written as one nobody knows.
    std::fs::write(
        dir().join("hy-bad-enc.odenv"),
        rewrite(&mixed, |v| {
            let mut e = keys::unb64(v["to"][1]["enc"].as_str().unwrap()).unwrap();
            e[100] ^= 1;
            v["to"][1]["enc"] = keys::b64(&e).into();
        }),
    )
    .unwrap();
    std::fs::write(
        dir().join("hy-bad-swap.odenv"),
        rewrite(&mixed, |v| {
            let a = v["to"][0]["device"].clone();
            v["to"][0]["device"] = v["to"][1]["device"].clone();
            v["to"][1]["device"] = a;
        }),
    )
    .unwrap();
    std::fs::write(dir().join("hy-bad-twice.odenv"), rewrite(&mixed, |v| v["to"][1]["device"] = v["to"][0]["device"].clone())).unwrap();
    std::fs::write(dir().join("hy-bad-suite.odenv"), rewrite(&all_new, |v| v["to"][0]["suite"] = "test-kem".into())).unwrap();

    let keys = json!({
        "note": "Public sample receiving keys of the hy-* samples (8-0 §12.2, spec §32.6), written once on 2026-12-11. Only for these samples: anyone can read them, nothing else opens with them. Each is the private key as spec §32.1 says (32 bytes, hex; for X-Wing the seed).",
        "person": rf,
        "devices": {
            of.clone(): { "name": "Old Mac", "keys": { SUITE: hex(&old_box) } },
            nf.clone(): { "name": "New Mac", "keys": { SUITE: hex(&new_box1), XWING: hex(&new_xw) } },
        },
    });
    std::fs::write(dir().join("hy-keys.json"), serde_json::to_vec_pretty(&keys).unwrap()).unwrap();
    let exp = json!({
        "note": "What each hy-* sample must check as (8-0 §12.2). `after80`: a reader that knows xwing-hkdf-sha256-chacha20poly1305, opening with hy-keys.json. `before80`: a reader before 8-0 (OneDesk 9636e1e), which knows only the first generation, from the outside and, where it has an item it can open, opened. `vector`: spec §32.1's vector is tests/data/hy/hy-vector.json.",
        "person": rf, "old": of, "new": nf, "text": TEXT, "unit": UNIT, "epoch": 2, "unitKey": hex(&unit_key.key), "namingKey": hex(&unit_key.names),
    });
    std::fs::write(dir().join("hy-expected.json"), serde_json::to_vec_pretty(&exp).unwrap()).unwrap();
}

/// D920 (spec §32.3): a person with a computer and a browser of the web version, whose certificate says it opens
/// nothing (`receives: false`). Written once on 2026-12-17 by `write_browser_sample` (`cargo test -p onedesk-formats
/// --test samples_hybrid -- --ignored write_browser_sample`), then never again (rule R7).
#[test]
#[ignore = "writes tests/data/hy-browser-card.odid once; never run again (rule R7)"]
fn write_browser_sample() {
    let (root, mac, browser) = (Ed::random(), Ed::random(), Ed::random());
    let mac_box = envelope::box_public_of(SUITE, &core::array::from_fn(|i| 0xa0 + i as u8)).unwrap();
    let mac_xw = envelope::box_public_of(XWING, &core::array::from_fn(|i| 0xc0 + i as u8)).unwrap();
    let browser_box = envelope::box_public_of(SUITE, &core::array::from_fn(|i| 0xe0 + i as u8)).unwrap();
    let cert = |d: &Ed, name: &str, box_key: &str, later: &[String], receives: bool| {
        let mut c = DeviceCert { root: root.fp(), root_key: root.public_key(), device: d.fp(), name: name.into(), sign_key: d.public_key(), box_key: box_key.into(), since: AT, issued: AT, former_ids: vec![], ..Default::default() };
        c.set_box_keys(later);
        c.set_receives(receives);
        Doc::make(&c, notes::DEVICE, &root).unwrap()
    };
    let body = CardBody {
        kind: "person".into(),
        name: "样本".into(),
        serial: 3,
        updated_at: AT,
        devices: vec![cert(&mac, "Mac", &mac_box, std::slice::from_ref(&mac_xw), true), cert(&browser, "Chrome · macOS", &browser_box, &[], false)],
        ..Default::default()
    };
    std::fs::write(dir().join("hy-browser-card.odid"), card2::to_bytes(&card2::make(&root, &body).unwrap())).unwrap();
}

/// D920: the browser's certificate says it opens nothing; the computer's does not.
#[test]
fn a_browser_on_the_card_opens_nothing() {
    let p = match card2::read_any(&data("hy-browser-card.odid")).unwrap() {
        AnyCard::V2(p) => p,
        AnyCard::V1(_) => panic!("format 2"),
    };
    let mut by_name: Vec<(String, bool)> = p.devices.values().map(|(c, _)| (c.name.clone(), c.receives())).collect();
    by_name.sort();
    assert_eq!(by_name, vec![("Chrome · macOS".to_string(), false), ("Mac".to_string(), true)]);
}

/* ------------------------------------------------------------------ reading */

struct Opener(String, Vec<(String, [u8; 32])>);
impl BoxOpener for Opener {
    fn device(&self) -> String {
        self.0.clone()
    }
    fn open(&self, suite: &str, enc: &[u8], ct: &[u8], info: &[u8], aad: &[u8]) -> Result<Vec<u8>, FormatError> {
        self.1.iter().filter(|(s, _)| s == suite).find_map(|(s, k)| envelope::open_with_suite(s, k, enc, ct, info, aad).ok()).ok_or(Reason::BadSignature.into())
    }
}

fn opener(device: &str) -> Opener {
    let k: Value = serde_json::from_slice(&data("hy-keys.json")).unwrap();
    let keys = k["devices"][device]["keys"].as_object().unwrap().iter().map(|(s, h)| (s.clone(), unhex(h.as_str().unwrap()).unwrap().try_into().unwrap())).collect();
    Opener(device.into(), keys)
}

fn person() -> Person {
    match card2::read_any(&data("hy-card.odid")).unwrap() {
        AnyCard::V2(p) => p,
        AnyCard::V1(_) => panic!("format 2"),
    }
}

/// What a sample says opened by `device` (spec §32.2): the suite its item was of, and what was inside as far as this
/// test can tell (a signed letter, a key file, text).
fn opened(name: &str, device: &str) -> Value {
    let bytes = data(name);
    let (plain, suite) = match envelope::open_saying(&bytes, &opener(device)) {
        Ok(x) => x,
        Err(e) if e.reason == Reason::BadSignature => return json!({ "status": "notForYou" }),
        Err(FormatError { reason: Reason::TooNewAlg(n), .. }) => return json!({ "status": "tooNew", "what": "alg", "name": n }),
        Err(e) => return json!({ "status": "invalid", "reason": e.reason.code() }),
    };
    if let Ok(r) = package::read(&plain) {
        let known = |root: &str| Some(person()).filter(|p| notes::same(&p.root, root));
        let s = onedesk_formats::seal::recheck(&r.signing, &known);
        let signer = match s {
            Signing::Valid { fingerprint, .. } => json!(fingerprint),
            _ => Value::Null,
        };
        return json!({ "status": "opened", "suite": suite, "letter": r.pkg.letter.map(|l| l.id), "signer": signer });
    }
    if let Ok((k, _, signing)) = boxfile::open_key_file(&bytes, UNIT, &opener(device), &|root: &str| Some(person()).filter(|p| notes::same(&p.root, root))) {
        return json!({ "status": "opened", "suite": suite, "unit": UNIT, "epoch": k.epoch, "key": hex(&k.key), "signed": matches!(signing, Signing::Valid { .. }) });
    }
    json!({ "status": "opened", "suite": suite, "text": String::from_utf8_lossy(&plain) })
}

#[test]
fn the_hybrid_samples_check_as_the_shared_answers_say() {
    common::check_group("samples_hybrid");
}

/// Opened with the sample keys, each as `hy-expected.json`'s `after80` says.
#[test]
fn the_hybrid_samples_open_as_expected() {
    let e = expected();
    let mut bad = vec![];
    for case in e["after80"].as_array().unwrap() {
        let (file, device) = (case["file"].as_str().unwrap(), case["device"].as_str().unwrap());
        let got = opened(file, device);
        if got != case["expect"] {
            bad.push(format!("{file} by {device}: expected {}, got {got}", case["expect"]));
        }
    }
    assert!(!e["after80"].as_array().unwrap().is_empty());
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

#[test]
fn the_card_lists_the_new_lock_and_the_request_matches_it() {
    let p = person();
    let e = expected();
    let (_, new_cert) = p.devices.values().map(|(c, d)| (d, c)).find(|(_, c)| notes::same(&c.device, e["new"].as_str().unwrap())).unwrap();
    assert_eq!(new_cert.receiving_keys().iter().map(|(s, _)| *s).collect::<Vec<_>>(), vec![SUITE, XWING]);
    let req: Doc = serde_json::from_slice(&data("hy-later-box.json")).unwrap();
    let r = notes::open_later_box(&req, new_cert).unwrap();
    assert_eq!(r.key, new_cert.box_keys().unwrap()[0]);
    // Against Old Mac's certificate it is not its request.
    let (old_cert, _) = p.devices.values().find(|(c, _)| notes::same(&c.device, e["old"].as_str().unwrap())).unwrap();
    assert!(notes::open_later_box(&req, old_cert).is_err());
}
