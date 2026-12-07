#![cfg(feature = "letters")]
//! 7-0 §7 (D620–D625): proof records. Letters taken, stamps put on and a book printed are kept as originals; a volume
//! over them is made and this device witnesses it (`host.evidence.*`); one item's proof, written out, checks against
//! its original with the format library alone; a device revoked after the proven time is no reason to doubt what it
//! signed (V7). Temporary folders and an in-memory keychain only; a generic test plugin.

mod common;

use std::path::{Path, PathBuf};

use common::*;
use ed25519_dalek::{Signer as _, SigningKey};
use onedesk_formats::card2::{self, Card2, CardBody};
use onedesk_formats::doc::Doc;
use onedesk_formats::identity::{self as notes, DeviceCert, Revocation};
use onedesk_formats::keys::{self, hex, Signer};
use onedesk_formats::package::{self, JsonMap, LetterMeta, PackRow, PackageFile};
use onedesk_formats::seal::Sealer;
use onedesk_formats::{proof, FormatError};
use serde_json::{json, Value};

const MAIN: &str = r#"
async function probe(ctx, context) {
  const a = (context && context.args) || {};
  const [cap, op] = String(a.method).split(".");
  try {
    const r = await ctx.host[cap][op](...(a.args || []));
    return [{ type: "copy", text: JSON.stringify({ ok: r === undefined ? null : r }) }];
  } catch (e) {
    return [{ type: "copy", text: JSON.stringify({ error: e.code || String(e), params: e.params || {} }) }];
  }
}
export default {
  activate(host) {
    host.commands.handle("probe", probe);
    host.events.on("letter.received", async (ctx) => {
      try { await ctx.host.evidence.attest("x"); } catch (e) {
        await ctx.host.storage.set("fromEvent", (e.params && e.params.reason) || String(e));
      }
    });
  },
};
"#;

fn plugins(dir: &Path, evidence: bool) -> PathBuf {
    let root = plugins_with(dir, &[]);
    let pkg = root.join("test.mail").join("0.1.0");
    std::fs::create_dir_all(&pkg).unwrap();
    let k = |id: &str, extra: Value| {
        let mut v = json!({ "id": id, "label": id, "icon": "box", "tree": "resources", "draggable": true, "accepts": ["*"] });
        v.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        v
    };
    let m = json!({ "id": "test.mail", "version": "0.1.0", "apiVersion": "2", "name": "n", "icon": "box", "main": "main.js",
        "requires": { "resources": true, "files": true, "evidence": evidence },
        "contributes": {
            "kinds": [k("box", json!({ "letters": true })), k("sent", json!({})), k("page", json!({ "fields": { "text": { "type": "longtext" } } }))],
            "events": ["letter.received"],
            "commands": [{ "id": "probe", "label": "probe", "icon": "box" }]
        } });
    std::fs::write(pkg.join("manifest.json"), serde_json::to_vec_pretty(&m).unwrap()).unwrap();
    std::fs::write(pkg.join("main.js"), MAIN).unwrap();
    root
}

struct W {
    env: Env,
    c: Client,
    out: PathBuf,
}

async fn side(root: &Path, name: &str) -> W {
    let env = open_with(tempfile::tempdir().unwrap(), root, config_for(root));
    let c = Client::in_proc(env.kernel.clone());
    c.hello().await;
    let out = env.path().join("out");
    std::fs::create_dir_all(&out).unwrap();
    c.ok("plugin.grantFolder", json!({ "plugin": "test.mail", "path": out.display().to_string() })).await;
    c.ok("app.identityCreate", json!({ "name": name })).await;
    W { env, c, out }
}

async fn make(c: &Client, kind: &str, parent: Option<&str>, name: &str, body: Value) -> String {
    let target = match parent {
        Some(p) => format!("new:test.mail:{kind}?parent={p}"),
        None => format!("new:test.mail:{kind}"),
    };
    let mut changes = json!({ "name": name });
    for (k, v) in body.as_object().unwrap() {
        changes[format!("body.{k}")] = v.clone();
    }
    c.ok("page.save", json!({ "target": target, "changes": changes })).await["page"]["resourceId"].as_str().unwrap().to_string()
}

async fn know(a: &W, b: &W) -> String {
    let card = b.out.join("card.odid");
    b.c.ok("app.identityExportCard", json!({ "path": card.display().to_string() })).await;
    a.c.ok("contact.importCard", json!({ "path": card.display().to_string() })).await["id"].as_str().unwrap().to_string()
}

/// A checked colleague signs volume `id`'s root and `a` adds the signature: a witness besides `a` themself, whose time
/// counts (7-0 §8.3, D771: `a`'s own devices prove no time to anyone else).
async fn colleague_signs(a: &W, colleague: &W, id: &Value) {
    let contact = know(a, colleague).await;
    a.c.ok("contact.setChecked", json!({ "id": contact, "checked": true })).await;
    let info = ok(a.c.probe("test.mail", "evidence.status", json!([{ "volume": id }])).await);
    let w = ok(colleague.c.probe("test.mail", "evidence.attestFor", json!([{ "hash": info["hash"], "root": info["root"] }])).await);
    ok(a.c.probe("test.mail", "evidence.witness", json!([id, w])).await);
}

fn ok(v: Value) -> Value {
    assert!(v.get("error").is_none(), "{v}");
    v["ok"].clone()
}

fn reason(v: &Value) -> String {
    format!("{}/{}", v["error"].as_str().unwrap_or_default(), v["params"]["reason"].as_str().unwrap_or_default())
}

fn whats(v: &Value) -> Vec<String> {
    let mut w: Vec<String> = v.as_array().unwrap().iter().map(|o| o["what"].as_str().unwrap().to_string()).collect();
    w.sort();
    w
}

/// §7.10 item 1 (the kernel's part): three letters taken, two stamps put on, a book printed — six originals; a volume
/// over them and the account-page summary; this device witnesses it; one item's proof, written out, checks with the
/// format library alone, and not once a byte of the original is changed.
#[tokio::test(flavor = "multi_thread")]
async fn a_volume_over_letters_stamps_and_a_printing_is_witnessed_and_one_item_checks_alone() {
    let ptmp = tempfile::tempdir().unwrap();
    let root = plugins(ptmp.path(), true);
    let a = side(&root, "Clerk").await;
    let b = side(&root, "Supplier").await;
    let to_a = know(&b, &a).await;
    make(&a.c, "box", None, "Inbox", json!({})).await;
    for i in 0..3 {
        let page = make(&b.c, "page", None, &format!("Invoice {i}"), json!({ "text": format!("amount {i}") })).await;
        let sent = make(&b.c, "sent", None, &format!("Sent {i}"), json!({})).await;
        let path = b.out.join(format!("l{i}.odletter")).display().to_string();
        ok(b.c.probe("test.mail", "letters.write", json!([sent, { "pages": [page], "to": [to_a], "subject": format!("Invoice {i}"), "path": path }])).await);
        a.c.ok("letter.receive", json!({ "path": path })).await;
    }
    for i in 0..2 {
        let p = make(&a.c, "page", None, &format!("Receipt {i}"), json!({ "text": "paid" })).await;
        ok(a.c.probe("test.mail", "resources.stamp", json!([p, { "label": "Checked", "signer": "Clerk" }])).await);
    }
    let book = make(&a.c, "page", None, "Handbook", json!({ "text": "rules" })).await;
    let printed = a.out.join("book.odpack").display().to_string();
    ok(a.c.probe("test.mail", "packages.publish", json!([book, { "edition": 1, "printing": 1, "variant": "teacher", "path": printed }])).await);

    let list = ok(a.c.probe("test.mail", "evidence.originals", json!([{ "unproven": true }])).await);
    // D830: the sender's card (from knowing them, and as the letters carried it) is an original too, once.
    let all = whats(&list);
    assert_eq!(all.iter().filter(|w| *w == "card").count(), 1, "{list}");
    assert_eq!(all.into_iter().filter(|w| w != "card").collect::<Vec<_>>(), ["letter-in", "letter-in", "letter-in", "package-out", "stamp", "stamp"], "{list}");
    let digests: Vec<Value> = list.as_array().unwrap().iter().map(|o| o["digest"].clone()).collect();
    let vol = ok(a.c.probe("test.mail", "evidence.volume", json!([{ "digests": digests, "journal": true }])).await);
    let id = vol["id"].as_str().unwrap().to_string();
    assert!(vol["count"].as_u64().unwrap() >= 8, "six originals, a card and at least one account page: {vol}");
    // No witness yet; then this device's.
    let v0 = ok(a.c.probe("test.mail", "evidence.status", json!([{ "volume": id }])).await);
    assert_eq!(v0["witnesses"], json!([]));
    let v1 = ok(a.c.probe("test.mail", "evidence.attest", json!([id])).await);
    let w = &v1["witnesses"][0];
    assert_eq!((w["kind"].as_str(), w["valid"].as_bool(), w["taken"].as_bool(), w["self"].as_bool()), (Some("sig"), Some(true), Some(true), Some(true)), "{v1}");
    assert_eq!(whats(&v1["leaves"]).iter().filter(|w| *w == "journal").count() as u64, vol["count"].as_u64().unwrap() - 7, "six originals, a card");
    // Nothing is left to prove; the originals say they are in a volume.
    assert_eq!(ok(a.c.probe("test.mail", "evidence.originals", json!([{ "unproven": true }])).await), json!([]));
    // The status of one original: in a volume, but this device's signature proves no time to anyone else (D771).
    let one = digests[0].as_str().unwrap();
    let st = ok(a.c.probe("test.mail", "evidence.status", json!([one])).await);
    assert_eq!(st["volumes"].as_array().unwrap().len(), 1);
    assert!(st["proof"].is_null(), "{st}");
    assert!(a.c.ok("original.check", json!({ "digest": one })).await["signing"]["proof"].is_null());
    // A colleague's signature does: its time is the proof's.
    colleague_signs(&a, &b, &json!(id)).await;
    let st = ok(a.c.probe("test.mail", "evidence.status", json!([one])).await);
    assert!(st["proof"]["notAfter"].as_i64().unwrap() > 0, "{st}");
    assert_eq!(st["proof"]["by"], json!(["Supplier"]), "{st}");
    // Shown with the signature: “there no later than …”.
    let check = a.c.ok("original.check", json!({ "digest": one })).await;
    assert_eq!(check["signing"]["status"], "valid");
    assert_eq!(check["signing"]["proof"]["notAfter"], st["proof"]["notAfter"]);
    // Written out: the original and its proof; checked with the format library alone.
    let stem = a.out.join("invoice").display().to_string();
    let ex = ok(a.c.probe("test.mail", "evidence.export", json!([one, stem])).await);
    let original = std::fs::read(ex["original"].as_str().unwrap()).unwrap();
    let proof_bytes = std::fs::read(ex["proofs"][0].as_str().unwrap()).unwrap();
    assert!(ex["original"].as_str().unwrap().ends_with("invoice.odletter"), "{ex}");
    let c = proof::check_item(&proof_bytes, &original, &|_: &str| None).unwrap();
    assert!(matches!(c.layers[0].witnesses[0].signing, Some(onedesk_formats::Signing::Valid { .. })));
    let mut changed = original.clone();
    let n = changed.len() / 2;
    changed[n] ^= 1;
    assert_eq!(proof::check_item(&proof_bytes, &changed, &|_: &str| None).unwrap_err().reason, onedesk_formats::Reason::ProofMismatch);
    // The stamp's base checks as the stamp did.
    let stamp = list.as_array().unwrap().iter().find(|o| o["what"] == "stamp").unwrap()["digest"].as_str().unwrap().to_string();
    let sc = a.c.ok("original.check", json!({ "digest": stamp })).await;
    assert_eq!((sc["signing"]["status"].as_str(), sc["signing"]["name"].as_str()), (Some("valid"), Some("Clerk")), "{sc}");
    let pk = list.as_array().unwrap().iter().find(|o| o["what"] == "package-out").unwrap()["digest"].as_str().unwrap().to_string();
    assert_eq!(a.c.ok("original.check", json!({ "digest": pk })).await["signing"]["status"], "valid");
    // An event handler (a letter came in) may not have this device witness anything.
    let mut said = Value::Null;
    for _ in 0..100 {
        said = ok(a.c.probe("test.mail", "storage.get", json!(["fromEvent"])).await);
        if !said.is_null() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    assert_eq!(said, "notInRun");
    let _ = &b.env;
}

/// A witness that does not check out, or of a kind not known here, is refused; nothing without `requires.evidence`.
/// (Not from an event handler: the first test; an AI's run never gets past `ai_allows`, which lets only reads through.)
#[tokio::test(flavor = "multi_thread")]
async fn bad_witnesses_are_refused_and_nothing_goes_without_the_permission() {
    let ptmp = tempfile::tempdir().unwrap();
    let a = side(&plugins(ptmp.path(), true), "Clerk").await;
    let p = make(&a.c, "page", None, "Receipt", json!({ "text": "paid" })).await;
    ok(a.c.probe("test.mail", "resources.stamp", json!([p, { "label": "Checked", "signer": "Clerk" }])).await);
    let list = ok(a.c.probe("test.mail", "evidence.originals", json!([{}])).await);
    let vol = ok(a.c.probe("test.mail", "evidence.volume", json!([{ "digests": [list[0]["digest"]] }])).await);
    let id = vol["id"].as_str().unwrap();
    // A witness over another root, and one of a kind not known here.
    let e = a.c.probe("test.mail", "evidence.witness", json!([id, { "kind": "sig", "seal": {} }])).await;
    assert_eq!(reason(&e), "invalid/badWitness");
    let e = a.c.probe("test.mail", "evidence.witness", json!([id, { "kind": "notary", "seal": {} }])).await;
    assert_eq!(reason(&e), "invalid/unknownWitness");
    // A time-stamp token that is not one (step 4 knows the kind).
    let e = a.c.probe("test.mail", "evidence.witness", json!([id, { "kind": "rfc3161", "token": "AA" }])).await;
    assert_eq!(reason(&e), "invalid/badWitness");
    // Reading is fine for anyone with the permission; nothing without it.
    let ptmp2 = tempfile::tempdir().unwrap();
    let z = side(&plugins(ptmp2.path(), false), "Other").await;
    assert_eq!(reason(&z.c.probe("test.mail", "evidence.originals", json!([{}])).await), "denied/notRequested");
}

/* ------------------------------------------------------------------ V7 */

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
        "Other".into()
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
        "Supplier".into()
    }
    fn now(&self) -> i64 {
        1_700_000_000_000
    }
    fn sign(&self, m: &[u8]) -> Result<String, FormatError> {
        self.key.sign(m)
    }
}

fn body(serial: u64, devices: Vec<Doc>, revoked: Vec<Doc>) -> CardBody {
    CardBody { kind: "person".into(), name: "Supplier".into(), org: String::new(), root_key: String::new(), fingerprint: String::new(), serial, updated_at: 1_700_000_000_000 + serial as i64, devices, revoked, previous: vec![], member_of: vec![], ..Default::default() }
}

fn letter(name: &str) -> PackageFile {
    let mut b = JsonMap::new();
    b.insert("text".into(), json!("amount 10"));
    PackageFile {
        format: 2,
        publisher: String::new(),
        publisher_name: "Supplier".into(),
        root: format!("r-{name}"),
        title: name.into(),
        edition: 1,
        printing: 1,
        variant: "letter".into(),
        published_at: 1_700_000_000_000,
        resources: vec![PackRow { id: format!("r-{name}"), kind: "test.mail:page".into(), parent: None, pos: 0, name: name.into(), description: String::new(), tags: vec![], body: b, links: Default::default() }],
        sealed: vec![],
        publisher_key: None,
        signature: None,
        letter: Some(LetterMeta { id: format!("letter-{name}"), subject: name.into(), ..Default::default() }),
        requires: vec![],
        starter: false,
        changed: None, targets: Default::default(),
    }
}

/// §7.10 item 3: a letter signed long ago by a device its owner revokes later. Proven to have been here before the
/// revocation: no “when it signed cannot be proven”. Proven only after it: the note stays. Not proven: the note stays.
#[tokio::test(flavor = "multi_thread")]
async fn a_device_revoked_after_the_proof_leaves_no_doubt_and_one_revoked_before_it_does() {
    let ptmp = tempfile::tempdir().unwrap();
    let root = plugins(ptmp.path(), true);
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis() as i64;
    let colleague = side(&root, "Colleague").await;
    for (case, revoked_at, proven, mark) in [("before", now + 86_400_000, true, None), ("after", now - 3_600_000, true, Some("revokedLater")), ("none", now + 86_400_000, false, Some("revokedLater"))] {
        let a = side(&root, "Clerk").await;
        make(&a.c, "box", None, "Inbox", json!({})).await;
        let (r, d) = (Key::random(), Key::random());
        let cert = Doc::make(&DeviceCert { root: r.fp(), root_key: r.public_key(), device: d.fp(), name: "Old Mac".into(), sign_key: d.public_key(), box_key: hex(&[7; 32]), since: 1_600_000_000_000, issued: 1_600_000_000_000, former_ids: vec![], ..Default::default() }, notes::DEVICE, &r).unwrap();
        let card = card2::make(&r, &body(1, vec![cert.clone()], vec![])).unwrap();
        let bytes = package::write(&letter(case), &[], Some(&Dev { key: &d, cert: cert.clone(), card })).unwrap();
        let path = a.out.join(format!("{case}.odletter"));
        std::fs::write(&path, &bytes).unwrap();
        a.c.ok("letter.receive", json!({ "path": path.display().to_string() })).await;
        let digest = onedesk_formats::keys::sha256_hex(&bytes);
        if proven && case == "before" {
            let v = ok(a.c.probe("test.mail", "evidence.volume", json!([{ "digests": [digest] }])).await);
            ok(a.c.probe("test.mail", "evidence.attest", json!([v["id"]])).await);
            colleague_signs(&a, &colleague, &v["id"]).await;
        }
        // The owner revokes the device (its card with the revocation reaches the clerk).
        let rev = Doc::make(&Revocation { root: r.fp(), root_key: r.public_key(), target: "device".into(), id: d.fp(), at: revoked_at, reason: "lost".into(), issued: now }, notes::REVOKE, &r).unwrap();
        let later = card2::make(&r, &body(2, vec![cert], vec![rev])).unwrap();
        let cp = a.out.join(format!("{case}.odid"));
        std::fs::write(&cp, card2::to_bytes(&later)).unwrap();
        a.c.ok("contact.importCard", json!({ "path": cp.display().to_string() })).await;
        if proven && case == "after" {
            let v = ok(a.c.probe("test.mail", "evidence.volume", json!([{ "digests": [digest] }])).await);
            ok(a.c.probe("test.mail", "evidence.attest", json!([v["id"]])).await);
            colleague_signs(&a, &colleague, &v["id"]).await;
        }
        let s = a.c.ok("original.check", json!({ "digest": digest })).await["signing"].clone();
        assert_eq!(s["status"], "valid", "{case}: {s}");
        assert_eq!(s["mark"].as_str(), mark, "{case}: {s}");
        assert_eq!(s["proof"].is_object(), proven, "{case}: {s}");
    }
}

/// D804 (7-5 item 8): a revocation is kept as an original when its card comes in; once a volume proves it, it counts from
/// the earlier of its own date and that time. A revocation dated a day ahead, proven before the letter's proof, still
/// marks the letter: the date it gives cannot clear what came between.
#[tokio::test(flavor = "multi_thread")]
async fn a_revocation_dated_ahead_counts_from_when_it_was_proven() {
    let ptmp = tempfile::tempdir().unwrap();
    let root = plugins(ptmp.path(), true);
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis() as i64;
    let colleague = side(&root, "Colleague").await;
    let a = side(&root, "Clerk").await;
    make(&a.c, "box", None, "Inbox", json!({})).await;
    let (r, d) = (Key::random(), Key::random());
    let cert = Doc::make(&DeviceCert { root: r.fp(), root_key: r.public_key(), device: d.fp(), name: "Old Mac".into(), sign_key: d.public_key(), box_key: hex(&[7; 32]), since: 1_600_000_000_000, issued: 1_600_000_000_000, former_ids: vec![], ..Default::default() }, notes::DEVICE, &r).unwrap();
    let card = card2::make(&r, &body(1, vec![cert.clone()], vec![])).unwrap();
    let mut digests = vec![];
    for name in ["early", "late"] {
        let bytes = package::write(&letter(name), &[], Some(&Dev { key: &d, cert: cert.clone(), card: card.clone() })).unwrap();
        let path = a.out.join(format!("{name}.odletter"));
        std::fs::write(&path, &bytes).unwrap();
        a.c.ok("letter.receive", json!({ "path": path.display().to_string() })).await;
        digests.push(onedesk_formats::keys::sha256_hex(&bytes));
    }
    let rev = Doc::make(&Revocation { root: r.fp(), root_key: r.public_key(), target: "device".into(), id: d.fp(), at: now + 86_400_000, reason: "lost".into(), issued: now }, notes::REVOKE, &r).unwrap();
    let rev_digest = onedesk_formats::keys::sha256_hex(rev.signed.as_bytes());
    let later = card2::make(&r, &body(2, vec![cert], vec![rev])).unwrap();
    let cp = a.out.join("ahead.odid");
    std::fs::write(&cp, card2::to_bytes(&later)).unwrap();
    a.c.ok("contact.importCard", json!({ "path": cp.display().to_string() })).await;
    // The revocation is kept as an original of its own.
    let kept = a.c.ok("original.list", json!({})).await;
    assert!(kept.as_array().unwrap().iter().any(|o| o["digest"] == rev_digest && o["what"] == "revocation"), "{kept}");
    // D834: kept without its signature, it is not checked as an original (the card it came on is), not "invalid".
    let rc = a.c.ok("original.check", json!({ "digest": rev_digest })).await;
    assert_eq!(rc["signing"]["status"], "unsigned", "{rc}");
    // Proven in turn: the early letter, then the revocation, then the late letter.
    for ds in [vec![digests[0].clone()], vec![rev_digest], vec![digests[1].clone()]] {
        let v = ok(a.c.probe("test.mail", "evidence.volume", json!([{ "digests": ds }])).await);
        ok(a.c.probe("test.mail", "evidence.attest", json!([v["id"]])).await);
        colleague_signs(&a, &colleague, &v["id"]).await;
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    let mark = |d: &str| {
        let (a, d) = (&a, d.to_string());
        async move { a.c.ok("original.check", json!({ "digest": d })).await["signing"].clone() }
    };
    let s = mark(&digests[0]).await;
    assert_eq!((s["status"].as_str(), s["mark"].as_str()), (Some("valid"), None), "early: {s}");
    // By its date (tomorrow) the late letter's proof is before the revocation; by when it was proven, it is after.
    let s = mark(&digests[1]).await;
    assert_eq!((s["status"].as_str(), s["mark"].as_str()), (Some("valid"), Some("revokedLater")), "late: {s}");
}

/// Someone who signs with the later lock only (7-5 §9.1 second step): a person whose card lists a `test-dup` root key,
/// and a device whose certificate lists a `test-dup` key and signs with it alone.
struct LaterOnly {
    key: keys::DrillSigner,
    cert: Doc,
    card: Card2,
}
impl LaterOnly {
    fn new() -> LaterOnly {
        let (root, first) = (Key::random(), Key::random());
        let mut seed = [0u8; 32];
        getrandom::fill(&mut seed).unwrap();
        let later_root = keys::DrillSigner::root_from(&seed, "Notary");
        getrandom::fill(&mut seed).unwrap();
        let key = keys::DrillSigner::new(&seed, "Notary");
        let mut c = DeviceCert { root: root.fp(), root_key: root.public_key(), device: first.fp(), name: "Notary Mac".into(), sign_key: first.public_key(), box_key: hex(&[7; 32]), since: 1_600_000_000_000, issued: 1_600_000_000_000, former_ids: vec![], ..Default::default() };
        c.set_sign_keys(&[key.public_key()]);
        let cert = Doc::make_also(&c, notes::DEVICE, &root, &[&later_root]).unwrap();
        let mut b = body(1, vec![cert.clone()], vec![]);
        b.name = "Notary".into();
        b.set_root_keys(&[card2::RootKey { key: later_root.public_key(), since: 1 }]);
        let card = card2::make_also(&root, &[&later_root], &b).unwrap();
        LaterOnly { key, cert, card }
    }
}
impl Sealer for LaterOnly {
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
        "Notary".into()
    }
    fn now(&self) -> i64 {
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis() as i64
    }
    fn sign(&self, m: &[u8]) -> Result<String, FormatError> {
        self.key.sign(m)
    }
}

/// 7-5 §9.2 (D661): once the first generation is retired (here the user stops it early, from now), a signature made with
/// it counts only with a proof from before that day; without one, `unproven`. Item 4 (7-0 §7.6, D800): a witness who
/// signed with the retired lock too proves nothing by itself any more — only when a newer layer that renewed its volume
/// is witnessed, before that day, with a lock still standing.
#[tokio::test(flavor = "multi_thread")]
async fn after_its_lock_is_retired_a_signature_counts_only_with_an_earlier_proof() {
    keys::drill::enable();
    let ptmp = tempfile::tempdir().unwrap();
    let root = plugins(ptmp.path(), true);
    let colleague = side(&root, "Colleague").await;
    let notary = LaterOnly::new();
    // case: (the colleague witnesses the first volume, how the volume is renewed: none / by the colleague / by the notary, status after)
    for (case, first, renewed_by, after) in [
        ("none", false, None, "unproven"),
        ("colleague", true, None, "unproven"),
        ("renewed by the colleague", true, Some("colleague"), "unproven"),
        ("renewed by the notary", true, Some("notary"), "valid"),
    ] {
        let a = side(&root, "Clerk").await;
        make(&a.c, "box", None, "Inbox", json!({})).await;
        let (r, d) = (Key::random(), Key::random());
        let cert = Doc::make(&DeviceCert { root: r.fp(), root_key: r.public_key(), device: d.fp(), name: "Mac".into(), sign_key: d.public_key(), box_key: hex(&[7; 32]), since: 1_600_000_000_000, issued: 1_600_000_000_000, former_ids: vec![], ..Default::default() }, notes::DEVICE, &r).unwrap();
        let card = card2::make(&r, &body(1, vec![cert.clone()], vec![])).unwrap();
        let bytes = package::write(&letter("old"), &[], Some(&Dev { key: &d, cert, card })).unwrap();
        let path = a.out.join("old.odletter");
        std::fs::write(&path, &bytes).unwrap();
        a.c.ok("letter.receive", json!({ "path": path.display().to_string() })).await;
        let digest = onedesk_formats::keys::sha256_hex(&bytes);
        // Only this computer's own signature proves nothing here (D771): it would be `unproven` too.
        let v = ok(a.c.probe("test.mail", "evidence.volume", json!([{ "digests": [digest] }])).await);
        ok(a.c.probe("test.mail", "evidence.attest", json!([v["id"]])).await);
        if first {
            colleague_signs(&a, &colleague, &v["id"]).await;
        }
        if let Some(who) = renewed_by {
            let v2 = ok(a.c.probe("test.mail", "evidence.volume", json!([{ "renew": [v["id"]] }])).await);
            if who == "colleague" {
                let info = ok(a.c.probe("test.mail", "evidence.status", json!([{ "volume": v2["id"] }])).await);
                let w = ok(colleague.c.probe("test.mail", "evidence.attestFor", json!([{ "hash": info["hash"], "root": info["root"] }])).await);
                ok(a.c.probe("test.mail", "evidence.witness", json!([v2["id"], w])).await);
            } else {
                let id = a.c.ok("contact.addCard", json!({ "card": String::from_utf8(card2::to_bytes(&notary.card)).unwrap() })).await["id"].as_str().unwrap().to_string();
                a.c.ok("contact.setChecked", json!({ "id": id, "checked": true })).await;
                let info = ok(a.c.probe("test.mail", "evidence.status", json!([{ "volume": v2["id"] }])).await);
                let w = proof::attest(&notary, info["hash"].as_str().unwrap(), info["root"].as_str().unwrap()).unwrap();
                ok(a.c.probe("test.mail", "evidence.witness", json!([v2["id"], w])).await);
            }
        }
        let before = a.c.ok("original.check", json!({ "digest": digest })).await["signing"].clone();
        assert_eq!(before["status"], "valid", "{case}: {before}");
        assert_eq!(before["proof"].is_object(), first, "{case}: {before}");
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        a.c.ok("app.algorithmsTighten", json!({ "name": "ed25519", "status": "retired" })).await;
        let s = a.c.ok("original.check", json!({ "digest": digest })).await["signing"].clone();
        assert_eq!(s["status"], after, "{case}: {s}");
        assert!(s["retired"].as_i64().is_some(), "{case}: {s}");
        assert_eq!(s["proof"].is_object(), after == "valid", "{case}: a witness on a retired lock proves no time: {s}");
    }
}

/// 7-5 §9.4 (7-0 §7.10 fourth item, D661): with the drill switch on, a volume renewed with the drill digest
/// `test-sha256`: the exported single-item proof checks with the format library from the new layer down to the original,
/// and the time it proves is still the oldest layer's. The table the register reads says what is in force.
#[tokio::test(flavor = "multi_thread")]
async fn a_volume_renewed_with_the_drill_digest_checks_down_to_the_original() {
    onedesk_formats::keys::drill::enable();
    let ptmp = tempfile::tempdir().unwrap();
    let root = plugins(ptmp.path(), true);
    let a = side(&root, "Clerk").await;
    make(&a.c, "box", None, "Inbox", json!({})).await;
    let path = a.out.join("one.odletter");
    let (r, d) = (Key::random(), Key::random());
    let cert = Doc::make(&DeviceCert { root: r.fp(), root_key: r.public_key(), device: d.fp(), name: "Mac".into(), sign_key: d.public_key(), box_key: hex(&[7; 32]), since: 1_600_000_000_000, issued: 1_600_000_000_000, former_ids: vec![], ..Default::default() }, notes::DEVICE, &r).unwrap();
    let card = card2::make(&r, &body(1, vec![cert.clone()], vec![])).unwrap();
    let bytes = package::write(&letter("one"), &[], Some(&Dev { key: &d, cert, card })).unwrap();
    std::fs::write(&path, &bytes).unwrap();
    a.c.ok("letter.receive", json!({ "path": path.display().to_string() })).await;
    let digest = onedesk_formats::keys::sha256_hex(&bytes);
    let v1 = ok(a.c.probe("test.mail", "evidence.volume", json!([{ "digests": [digest] }])).await);
    ok(a.c.probe("test.mail", "evidence.attest", json!([v1["id"]])).await);
    tokio::time::sleep(std::time::Duration::from_millis(5)).await;

    let t = ok(a.c.probe("test.mail", "evidence.status", json!([{ "algorithms": true }])).await);
    assert!(t["items"].as_array().unwrap().iter().any(|e| e["name"] == "sha256" && e["kind"] == "hash"), "{t}");
    let v2 = ok(a.c.probe("test.mail", "evidence.volume", json!([{ "renew": [v1["id"]], "hash": "test-sha256" }])).await);
    assert_eq!(v2["count"], 1, "{v2}");
    ok(a.c.probe("test.mail", "evidence.attest", json!([v2["id"]])).await);
    let left = ok(a.c.probe("test.mail", "evidence.originals", json!([{ "unproven": true }])).await);
    // D830: only the cards that came in (not in these volumes) are left; the kept earlier proof is not.
    assert!(left.as_array().unwrap().iter().all(|o| o["what"] == "card"), "the kept earlier proof is not left to prove: {left}");

    let stem = a.out.join("renewed").display().to_string();
    let ex = ok(a.c.probe("test.mail", "evidence.export", json!([digest, stem])).await);
    let proofs = ex["proofs"].as_array().unwrap();
    assert_eq!(proofs.len(), 2, "the first layer, and the renewed one: {ex}");
    let outer = std::fs::read(proofs[1].as_str().unwrap()).unwrap();
    let c = proof::check_item(&outer, &bytes, &|_: &str| None).unwrap();
    assert_eq!(c.layers.iter().map(|l| l.hash.as_str()).collect::<Vec<_>>(), ["test-sha256", "sha256"]);
    assert_eq!(c.layers[0].what, "proof");
    assert!(c.layers[0].covers_original, "D803: the new digest covers the original too");
    // D803: only renewals take another digest; a first layer is SHA-256's.
    let e = a.c.probe("test.mail", "evidence.volume", json!([{ "digests": [digest], "hash": "test-sha256" }])).await;
    assert_eq!(reason(&e), "invalid/renewOnly", "{e}");
    let inner = proof::check_item(&std::fs::read(proofs[0].as_str().unwrap()).unwrap(), &bytes, &|_: &str| None).unwrap();
    let all = |_: &proof::WitnessCheck| true;
    assert_eq!(c.not_after(&all), inner.not_after(&all), "the oldest layer's time");
    assert!(c.layers[0].witnesses[0].at.unwrap() > c.not_after(&all).unwrap());
}

async fn stamp(c: &Client, p: &str) {
    ok(c.probe("test.mail", "resources.stamp", json!([p, { "label": "Checked", "signer": "Clerk" }])).await);
}

async fn verified(c: &Client, id: &str) -> String {
    c.ok("resource.get", json!({ "id": id })).await["stamps"][0]["verified"].as_str().unwrap_or_default().to_string()
}

/// 7-5 §9.2 (D801): a stamp's "valid" looks at the locks too. Once the first generation is retired, a stamp counts only
/// when what it is kept as is proven from before that day — its base for a stamp put on here, the letter it came in for
/// one a letter carried; otherwise `unproven`.
#[tokio::test(flavor = "multi_thread")]
async fn a_stamp_counts_after_its_lock_retires_only_with_an_earlier_proof() {
    keys::drill::enable();
    let ptmp = tempfile::tempdir().unwrap();
    let root = plugins(ptmp.path(), true);
    let a = side(&root, "Clerk").await;
    let shop = side(&root, "Shop").await;
    let to_a = know(&shop, &a).await;
    make(&a.c, "box", None, "Inbox", json!({})).await;
    // Two pages stamped here, two letters each carrying a stamped page.
    let (mine_proven, mine_not) = (make(&a.c, "page", None, "Receipt 1", json!({ "text": "paid" })).await, make(&a.c, "page", None, "Receipt 2", json!({ "text": "paid" })).await);
    stamp(&a.c, &mine_proven).await;
    stamp(&a.c, &mine_not).await;
    let mut copies = vec![];
    for i in 0..2 {
        let slip = make(&shop.c, "page", None, &format!("Slip {i}"), json!({ "text": "Paper" })).await;
        stamp(&shop.c, &slip).await;
        let sent = make(&shop.c, "sent", None, "Slip", json!({})).await;
        let path = shop.out.join(format!("slip{i}.odletter")).display().to_string();
        ok(shop.c.probe("test.mail", "letters.write", json!([sent, { "pages": [slip], "to": [to_a], "subject": "Slip", "path": path }])).await);
        let letter = a.c.ok("letter.receive", json!({ "path": path })).await["resource"].as_str().unwrap().to_string();
        copies.push(a.c.ok("tree.children", json!({ "tree": "resources", "parent": letter })).await["nodes"][0]["key"].as_str().unwrap().to_string());
    }
    for id in [&mine_proven, &mine_not, &copies[0], &copies[1]] {
        assert_eq!(verified(&a.c, id).await, "valid");
    }
    // A notary (signing with the later lock, so its own time stands) witnesses a volume over the first of each.
    let list = ok(a.c.probe("test.mail", "evidence.originals", json!([{}])).await);
    let digest_of = |what: &str, r: &str| list.as_array().unwrap().iter().find(|o| o["what"] == what && o["ref"] == r).unwrap_or_else(|| panic!("{what} {r}: {list}"))["digest"].clone();
    let letter_of = a.c.ok("resource.get", json!({ "id": copies[0] })).await["parentId"].as_str().unwrap().to_string();
    let v = ok(a.c.probe("test.mail", "evidence.volume", json!([{ "digests": [digest_of("stamp", &mine_proven), digest_of("letter-in", &letter_of)] }])).await);
    let notary = LaterOnly::new();
    let id = a.c.ok("contact.addCard", json!({ "card": String::from_utf8(card2::to_bytes(&notary.card)).unwrap() })).await["id"].as_str().unwrap().to_string();
    a.c.ok("contact.setChecked", json!({ "id": id, "checked": true })).await;
    let info = ok(a.c.probe("test.mail", "evidence.status", json!([{ "volume": v["id"] }])).await);
    let w = proof::attest(&notary, info["hash"].as_str().unwrap(), info["root"].as_str().unwrap()).unwrap();
    ok(a.c.probe("test.mail", "evidence.witness", json!([v["id"], w])).await);

    tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    a.c.ok("app.algorithmsTighten", json!({ "name": "ed25519", "status": "retired" })).await;
    assert_eq!(verified(&a.c, &mine_proven).await, "valid", "its base proven before the day");
    assert_eq!(verified(&a.c, &mine_not).await, "unproven");
    assert_eq!(verified(&a.c, &copies[0]).await, "valid", "the letter it came in proven before the day");
    assert_eq!(verified(&a.c, &copies[1]).await, "unproven");
}

/// D830 (7-0 §6.2): a card that comes in is kept as an original (`card`, in its single-file form) under its contact; the
/// same card again — from a file or as text — is not kept twice; a newer version is kept beside it; each checks out as
/// signed by its root, and a volume takes it like any other original.
#[tokio::test(flavor = "multi_thread")]
async fn a_card_that_comes_in_is_kept_once_per_version() {
    let ptmp = tempfile::tempdir().unwrap();
    let root = plugins(ptmp.path(), true);
    let a = side(&root, "Clerk").await;
    let r = Key::random();
    let first = card2::make(&r, &body(1, vec![], vec![])).unwrap();
    let cp = a.out.join("supplier.odid");
    std::fs::write(&cp, card2::to_bytes(&first)).unwrap();
    let id = a.c.ok("contact.importCard", json!({ "path": cp.display().to_string() })).await["id"].as_str().unwrap().to_string();
    let cards = |v: &Value| v.as_array().unwrap().iter().filter(|o| o["what"] == "card").cloned().collect::<Vec<_>>();
    let kept = cards(&a.c.ok("original.list", json!({})).await);
    assert_eq!(kept.len(), 1, "{kept:?}");
    assert_eq!(kept[0]["resource"], id.as_str());
    let d1 = onedesk_formats::keys::sha256_hex(&card2::to_bytes(&first));
    assert_eq!(kept[0]["digest"], d1.as_str());
    // The same card again, by file and as text: nothing new.
    a.c.ok("contact.importCard", json!({ "path": cp.display().to_string() })).await;
    a.c.ok("contact.addCard", json!({ "card": String::from_utf8(card2::to_bytes(&first)).unwrap() })).await;
    assert_eq!(cards(&a.c.ok("original.list", json!({})).await).len(), 1);
    // A newer version (it replaces the contact's card): kept beside the first.
    let second = card2::make(&r, &body(2, vec![], vec![])).unwrap();
    std::fs::write(&cp, card2::to_bytes(&second)).unwrap();
    a.c.ok("contact.importCard", json!({ "path": cp.display().to_string() })).await;
    let kept = cards(&a.c.ok("original.list", json!({ "resource": id })).await);
    assert_eq!(kept.len(), 2, "{kept:?}");
    let d2 = onedesk_formats::keys::sha256_hex(&card2::to_bytes(&second));
    assert!(kept.iter().any(|o| o["digest"] == d2.as_str()));
    let s = a.c.ok("original.check", json!({ "digest": d2 })).await["signing"].clone();
    assert_eq!(s["status"], "valid", "{s}");
    // The evidence register can put it in a volume like any other.
    let v = ok(a.c.probe("test.mail", "evidence.volume", json!([{ "digests": [d1, d2] }])).await);
    assert_eq!(v["count"], 2, "{v}");
}

fn workspace_db(d: &Path) -> Option<PathBuf> {
    for e in std::fs::read_dir(d).ok()?.flatten() {
        let p = e.path();
        if p.file_name().is_some_and(|n| n == "workspace.db") {
            return Some(p);
        }
        if p.is_dir() {
            if let Some(f) = workspace_db(&p) {
                return Some(f);
            }
        }
    }
    None
}

/// D832 (7-0 §6.2): a stamp put on before originals were kept (here: its base taken away again) gets its base now — the
/// very bytes it would have been kept as, marked as backed and dated the day it is kept, never the stamp's own time.
/// The stamp's own time is unchanged; a second run adds nothing; a stamp whose content is no longer what it signed is
/// counted and left alone. A volume takes the backing like any other original.
#[tokio::test(flavor = "multi_thread")]
async fn an_old_stamp_gets_a_backing_dated_the_day_it_is_added() {
    let ptmp = tempfile::tempdir().unwrap();
    let root = plugins(ptmp.path(), true);
    let a = side(&root, "Clerk").await;
    let (old, changed) = (make(&a.c, "page", None, "Receipt 1", json!({ "text": "paid" })).await, make(&a.c, "page", None, "Receipt 2", json!({ "text": "paid" })).await);
    stamp(&a.c, &old).await;
    stamp(&a.c, &changed).await;
    let stamped_at = a.c.ok("resource.get", json!({ "id": old })).await["stamps"][0]["at"].as_i64().unwrap();
    let base_of = |list: &Value, r: &str| list.as_array().unwrap().iter().find(|o| o["what"] == "stamp" && o["resource"] == r).cloned();
    let list = a.c.ok("original.list", json!({})).await;
    let digest = base_of(&list, &old).unwrap()["digest"].as_str().unwrap().to_string();
    // As before originals: no base kept; the second stamp's content no longer what it signed.
    let conn = rusqlite::Connection::open(workspace_db(&a.env.path()).expect("workspace.db")).unwrap();
    conn.execute("DELETE FROM originals WHERE what = 'stamp'", []).unwrap();
    conn.execute("UPDATE stamps SET content_hash = '00' WHERE resource_id = ?1", [&changed]).unwrap();
    drop(conn);
    tokio::time::sleep(std::time::Duration::from_millis(30)).await;
    let before = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis() as i64;
    let b = a.env.kernel.back_old_stamps_for_test().await.unwrap();
    assert_eq!((b.backed, b.skipped), (1, 1));
    let list = a.c.ok("original.list", json!({})).await;
    let kept = base_of(&list, &old).expect("backed");
    assert_eq!(kept["digest"], digest.as_str(), "the same bytes as a base kept at the time");
    assert_eq!(kept["backed"], true);
    let at = kept["at"].as_i64().unwrap();
    assert!(at >= before && at > stamped_at, "dated the day it is added: {at} vs stamp {stamped_at}");
    assert!(base_of(&list, &changed).is_none(), "nothing added to a stamp that cannot be backed");
    assert_eq!(a.c.ok("resource.get", json!({ "id": old })).await["stamps"][0]["at"].as_i64(), Some(stamped_at));
    assert_eq!(a.c.ok("original.check", json!({ "digest": digest })).await["signing"]["status"], "valid");
    // Once is enough.
    let again = a.env.kernel.back_old_stamps_for_test().await.unwrap();
    assert_eq!((again.backed, again.skipped), (0, 1));
    assert_eq!(a.c.ok("original.list", json!({})).await.as_array().unwrap().iter().filter(|o| o["what"] == "stamp").count(), 1);
    // A base kept when the stamp went on is not marked.
    let fresh = make(&a.c, "page", None, "Receipt 3", json!({ "text": "paid" })).await;
    stamp(&a.c, &fresh).await;
    assert!(base_of(&a.c.ok("original.list", json!({})).await, &fresh).unwrap().get("backed").is_none());
    let v = ok(a.c.probe("test.mail", "evidence.volume", json!([{ "digests": [digest] }])).await);
    assert_eq!(v["count"], 1, "{v}");
}
