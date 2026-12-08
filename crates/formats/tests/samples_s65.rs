//! Stage 6.5 step 2 (docs/blueprint/stages/6-5-matching.md §14, spec §13.13, §28): the formats of matching and push —
//! a call (`letter.call`), a release list's `letter` item, an anonymous reply (a one-time key signing directly) and a
//! ballot. Samples in `tests/data/s65/`, written once by `write_s65_samples` (run by hand,
//! `cargo test -p onedesk-formats --test samples_s65 -- --ignored`), then never again (rule R7).

use std::path::PathBuf;

use ed25519_dalek::{Signer as _, SigningKey};
use onedesk_formats::call::{self, Ballot};
use onedesk_formats::card2::{self, Card2, CardBody};
use onedesk_formats::doc::Doc;
use onedesk_formats::identity::{self as notes, DeviceCert};
use onedesk_formats::keys::{self, hex, Signer};
use onedesk_formats::package::{self, JsonMap, LetterMeta, PackRow, PackageFile};
use onedesk_formats::releases::{self, Item, LetterItem, Publisher, ReleaseList};
use onedesk_formats::seal::Sealer;
use onedesk_formats::{ballot, zip, FormatError, Signing};
use serde_json::{json, Value};

const AT: i64 = 1_796_600_000_000;

fn dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/data/s65")
}
fn data(name: &str) -> Vec<u8> {
    std::fs::read(dir().join(name)).unwrap_or_else(|e| panic!("{name}: {e}"))
}
fn expected() -> Value {
    serde_json::from_slice(&data("expected.json")).unwrap()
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
        String::new()
    }
    fn sign(&self, m: &[u8]) -> Result<String, FormatError> {
        Ok(hex(&self.0.sign(m).to_bytes()))
    }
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
        "样本".into()
    }
    fn now(&self) -> i64 {
        AT
    }
    fn sign(&self, m: &[u8]) -> Result<String, FormatError> {
        self.key.sign(m)
    }
}

fn person() -> (Key, Key, Doc, Card2) {
    let root = Key::random();
    let dev = Key::random();
    let cert = Doc::make(&DeviceCert { root: root.fp(), root_key: root.public_key(), device: dev.fp(), name: "Mac".into(), sign_key: dev.public_key(), box_key: hex(&[7; 32]), since: AT, issued: AT, former_ids: vec![], ..Default::default() }, notes::DEVICE, &root).unwrap();
    let body = CardBody { kind: "person".into(), name: "样本".into(), serial: 1, updated_at: AT, devices: vec![cert.clone()], ..Default::default() };
    let card = card2::make(&root, &body).unwrap();
    (root, dev, cert, card)
}

fn the_call(ballot_key: Option<&str>) -> Value {
    let mut c = json!({
        "for": { "text": "面向在东京工作、教中文的老师", "tags": ["中文教育", "东京"], "places": ["日本/东京"], "facts": [{ "key": "职业", "any": ["教师"] }] },
        "who": { "kind": if ballot_key.is_some() { "contacts" } else { "anyone" } },
        "answer": { "signed": true, "anonymous": if ballot_key.is_some() { "ballot" } else { "open" } },
        "due": "2026-12-31",
        "returnTo": [{ "post": "坚果云 · 单位信箱" }, { "file": "请寄到 zhang@example.com" }],
    });
    if let Some(k) = ballot_key {
        c["ballotKey"] = json!(k);
    }
    c
}

fn call_letter(call: Value, id: &str) -> PackageFile {
    let mut b = JsonMap::new();
    b.insert("title".into(), json!("居家办公情况调查"));
    PackageFile {
        format: 2,
        publisher: String::new(),
        publisher_name: "样本".into(),
        root: "r".into(),
        title: "居家办公情况调查".into(),
        edition: 1,
        printing: 1,
        variant: "letter".into(),
        published_at: AT,
        resources: vec![PackRow { id: "r".into(), kind: "x:letter".into(), parent: None, pos: 0, name: "居家办公情况调查".into(), description: String::new(), tags: vec![], body: b, links: Default::default() }],
        sealed: vec![],
        publisher_key: None,
        targets: Default::default(),
        signature: None,
        letter: Some(LetterMeta { id: id.into(), subject: "居家办公情况调查".into(), due: Some("2026-12-31".into()), call: Some(call), ..Default::default() }),
        requires: vec![],
        starter: false,
        changed: None,
    }
}

fn anonymous_reply(letter: &str, one_time: &Key, ballot: Option<Value>) -> PackageFile {
    PackageFile {
        format: 2,
        publisher: String::new(),
        publisher_name: String::new(),
        root: letter.into(),
        title: "居家办公情况调查".into(),
        edition: 1,
        printing: 1,
        variant: "reply".into(),
        published_at: AT,
        resources: vec![],
        sealed: vec![],
        publisher_key: None,
        targets: Default::default(),
        signature: None,
        letter: Some(LetterMeta {
            id: "sample-anonymous-reply".into(),
            subject: "居家办公情况调查".into(),
            in_reply_to: Some(letter.into()),
            reply: Some(json!({ "pages": [{ "page": "p", "task": "fill", "data": { "answers": [{ "q": "你每周居家办公几天？", "type": "single", "value": "1-2" }] } }], "response": null })),
            anonymous: Some(json!({ "key": one_time.public_key() })),
            ballot,
            ..Default::default()
        }),
        requires: vec![],
        starter: false,
        changed: None,
    }
}

#[test]
#[ignore = "writes tests/data/s65 once; never run again (rule R7)"]
fn write_s65_samples() {
    std::fs::create_dir_all(dir()).unwrap();
    let (root, dev, cert, card) = person();
    let s = Dev { key: &dev, cert, card };
    // A call to anyone, as it goes into a release place.
    let letter = package::write(&call_letter(the_call(None), "sample-call"), &[], Some(&s)).unwrap();
    std::fs::write(dir().join("call-letter.odletter"), &letter).unwrap();
    // The release list naming it, with the call copied (no ballot key).
    let list = ReleaseList {
        title: "样本的发行处".into(),
        description: String::new(),
        publisher: Publisher { name: "样本".into(), root: root.fp() },
        serial: 1,
        updated_at: AT,
        items: vec![Item::Letter(LetterItem { file: "call-letter.odletter".into(), bytes: letter.len() as u64, sha256: keys::sha256_hex(&letter), id: "sample-call".into(), subject: "居家办公情况调查".into(), due: Some("2026-12-31".into()), published_at: AT, call: the_call(None) })],
        withdrawn: vec![],
    };
    std::fs::write(dir().join("releases.json"), releases::write(&s, &list).unwrap()).unwrap();
    // An anonymous reply to it (open: no ballot).
    let one = Key::random();
    std::fs::write(dir().join("anonymous-reply.odletter"), package::write_anonymous(&anonymous_reply("sample-call", &one, None), &[], &one).unwrap()).unwrap();
    // A call that takes one answer each, and an anonymous answer with its ballot.
    let (pk, sk) = ballot::generate().unwrap();
    let ballot_call = package::write(&call_letter(the_call(Some(&pk)), "sample-ballot-call"), &[], Some(&s)).unwrap();
    std::fs::write(dir().join("ballot-call.odletter"), &ballot_call).unwrap();
    let one = Key::random();
    let (ask, kept) = ballot::ask(&pk, "sample-ballot-call", &one.public_key()).unwrap();
    let sig = ballot::finish(&pk, "sample-ballot-call", &one.public_key(), &kept, &ballot::issue(&sk, &ask).unwrap()).unwrap();
    let pkg = anonymous_reply("sample-ballot-call", &one, Some(Ballot::Use { key: one.public_key(), sig: sig.clone() }.json()));
    std::fs::write(dir().join("ballot-reply.odletter"), package::write_anonymous(&pkg, &[], &one).unwrap()).unwrap();
    let e = json!({
        "note": "Written once on 2026-12-08 by samples_s65.rs (write_s65_samples). Never regenerate (rule R7).",
        "publisher": root.fp(),
        "call-letter.odletter": { "status": "valid", "signer": root.fp(), "call": the_call(None) },
        "releases.json": { "status": "valid", "letter": "sample-call" },
        "anonymous-reply.odletter": { "status": "valid", "anonymous": true, "inReplyTo": "sample-call" },
        "ballot-call.odletter": { "status": "valid", "signer": root.fp(), "ballotKey": pk },
        "ballot-reply.odletter": { "status": "valid", "anonymous": true, "inReplyTo": "sample-ballot-call", "ballotMark": ballot::mark(&sig) },
    });
    std::fs::write(dir().join("expected.json"), serde_json::to_vec_pretty(&e).unwrap()).unwrap();
}

#[test]
fn the_call_sample_reads_with_its_call_inside_the_signature() {
    let e = expected();
    let r = package::read(&data("call-letter.odletter")).unwrap();
    assert!(matches!(r.signing, Signing::Valid { ref fingerprint, .. } if *fingerprint == e["publisher"]), "{:?}", r.signing);
    let c = r.pkg.letter.as_ref().unwrap().call.clone().unwrap();
    assert_eq!(c, e["call-letter.odletter"]["call"]);
    let read = call::read_call(&c).unwrap();
    assert_eq!(call::check_call(&read, true), Ok(()));
    assert_eq!(read.for_.places, vec!["日本/东京".to_string()]);
    // One character of the call changed (the zip made right again): the signature no longer holds.
    let mut entries = zip::read(&data("call-letter.odletter"), &package::LIMITS).unwrap();
    let pj = entries.iter_mut().find(|x| x.name == "package.json").unwrap();
    pj.data = String::from_utf8(pj.data.clone()).unwrap().replacen("东京", "大阪", 1).into_bytes();
    let changed = package::read(&zip::write_stored(&entries)).unwrap();
    assert!(!matches!(changed.signing, Signing::Valid { .. }));
}

#[test]
fn the_ballot_call_sample_holds_a_key_and_its_reply_a_ballot_that_checks() {
    let e = expected();
    let r = package::read(&data("ballot-call.odletter")).unwrap();
    let c = call::read_call(r.pkg.letter.as_ref().unwrap().call.as_ref().unwrap()).unwrap();
    assert_eq!(call::check_call(&c, true), Ok(()));
    let pk = c.ballot_key.clone().unwrap();
    assert_eq!(pk, e["ballot-call.odletter"]["ballotKey"]);
    let reply = package::read(&data("ballot-reply.odletter")).unwrap();
    let m = reply.pkg.letter.clone().unwrap();
    let key = call::anonymous_key(m.anonymous.as_ref().unwrap()).unwrap();
    // Signed by the one-time key directly, nothing else said of who.
    assert!(matches!(reply.signing, Signing::Valid { ref public_key, by: None, .. } if *public_key == key));
    assert_eq!(reply.pkg.publisher_name, "");
    let Some(Ballot::Use { key: bk, sig }) = call::read_ballot(m.ballot.as_ref().unwrap()) else { panic!("a ballot") };
    assert_eq!(bk, key);
    assert!(ballot::check(&pk, "sample-ballot-call", &key, &sig));
    assert_eq!(ballot::mark(&sig), e["ballot-reply.odletter"]["ballotMark"]);
    // The ballot does not fit another call or another key.
    assert!(!ballot::check(&pk, "sample-call", &key, &sig));
}

#[test]
fn an_anonymous_reply_is_signed_by_its_one_time_key_and_breaks_on_any_byte() {
    let r = package::read(&data("anonymous-reply.odletter")).unwrap();
    let m = r.pkg.letter.clone().unwrap();
    assert_eq!(m.in_reply_to.as_deref(), Some("sample-call"));
    assert!(m.ballot.is_none());
    let key = call::anonymous_key(m.anonymous.as_ref().unwrap()).unwrap();
    assert!(matches!(r.signing, Signing::Valid { ref public_key, by: None, .. } if *public_key == key));
    // Made again now: the same rules.
    let one = Key::random();
    let bytes = package::write_anonymous(&anonymous_reply("L", &one, None), &[], &one).unwrap();
    let mut entries = zip::read(&bytes, &package::LIMITS).unwrap();
    let pj = entries.iter_mut().find(|x| x.name == "package.json").unwrap();
    pj.data = String::from_utf8(pj.data.clone()).unwrap().replacen("1-2", "3-4", 1).into_bytes();
    assert!(!matches!(package::read(&zip::write_stored(&entries)).unwrap().signing, Signing::Valid { .. }));
}

#[test]
fn the_release_list_names_the_call_and_breaks_on_a_changed_call() {
    let e = expected();
    let bytes = data("releases.json");
    let none = |_: &str| None;
    let r = releases::read(&bytes, &none).unwrap();
    let Some(Item::Letter(l)) = r.list.items.first() else { panic!("a letter item") };
    assert_eq!(l.id, e["releases.json"]["letter"]);
    assert!(l.call.get("ballotKey").is_none());
    assert_eq!(l.sha256, keys::sha256_hex(&data("call-letter.odletter")));
    // One word of the call in the list changed: the list does not check.
    let text = String::from_utf8(bytes).unwrap().replacen("中文教育", "日语教育", 1);
    assert!(releases::read(text.as_bytes(), &none).is_err());
}

/// An older reader — the item types of stage 3 only — reads a list with a `letter` item as before: the other items
/// are there, the letter is skipped.
#[test]
fn an_older_reader_skips_the_letter_item() {
    #[derive(serde::Deserialize, Debug, PartialEq)]
    #[serde(tag = "type", rename_all = "camelCase")]
    enum Old {
        Copy(Value),
        Plugin(Value),
        #[serde(other)]
        Unknown,
    }
    #[derive(serde::Deserialize)]
    struct OldList {
        items: Vec<Old>,
    }
    let v: Value = serde_json::from_slice(&data("releases.json")).unwrap();
    let mut signed: Value = serde_json::from_str(v["signed"].as_str().unwrap()).unwrap();
    signed["items"].as_array_mut().unwrap().push(json!({ "type": "plugin", "file": "a.odplugin" }));
    let old: OldList = serde_json::from_value(signed).unwrap();
    assert_eq!(old.items.len(), 2);
    assert_eq!(old.items[0], Old::Unknown);
    assert!(matches!(old.items[1], Old::Plugin(_)));
}

#[test]
fn a_letter_item_must_name_an_odletter_in_the_same_place() {
    let (root, dev, cert, card) = person();
    let s = Dev { key: &dev, cert, card };
    for bad in ["../x.odletter", "x.odpack"] {
        let list = ReleaseList {
            title: "t".into(),
            description: String::new(),
            publisher: Publisher { name: "样本".into(), root: root.fp() },
            serial: 1,
            updated_at: AT,
            items: vec![Item::Letter(LetterItem { file: bad.into(), bytes: 1, sha256: "00".into(), id: "x".into(), subject: String::new(), due: None, published_at: AT, call: json!({}) })],
            withdrawn: vec![],
        };
        assert!(releases::write(&s, &list).is_err(), "{bad}");
    }
}

#[test]
fn the_ballot_algorithm_is_in_the_builtin_table_as_a_ballot_not_a_signature() {
    use onedesk_formats::algorithms::{builtin, Kind};
    let t = builtin();
    assert_eq!(t.get(ballot::ALG).map(|e| e.kind), Some(Kind::Ballot));
    assert!(!t.in_use(Kind::Sign, AT).contains(&ballot::ALG));
}
