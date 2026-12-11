//! 7-5 (7-0 §5): changing locks, with the drill algorithm `test-dup` switched on for this whole test program (D656).
//! §7: the contacts pin a person's later root keys; a card without one is refused (7-0 §5.8 second item). Temporary
//! folders and an in-memory keychain only.

mod common;

use common::*;
use onedesk_formats::card2::{self, CardBody, RootKey};
use onedesk_formats::doc::Doc;
use onedesk_formats::identity::{self, Rotation};
use onedesk_formats::keys::{self, drill, DrillSigner, Signer};
use onedesk_kernel::person::SeedSigner;
use serde_json::{json, Value};

async fn world() -> (Env, Client) {
    drill::enable();
    let tmp = tempfile::tempdir().unwrap();
    let root = plugins_with(tmp.path(), &[]);
    let env = open_with(tmp, &root, config_for(&root));
    let c = Client::in_proc(env.kernel.clone());
    c.hello().await;
    c.ok("app.identityCreate", json!({ "name": "Li" })).await;
    (env, c)
}

fn code(e: &onedesk_protocol::ProtocolError) -> String {
    let c = serde_json::to_value(e.code).unwrap();
    format!("{}/{}", c.as_str().unwrap(), e.params.get("reason").map(String::as_str).unwrap_or(""))
}

const SEED: [u8; 32] = [21; 32];

/// Zhang's card, signed by the first-generation root and, when `later` is given, listing it and signed by it too.
fn card(name: &str, serial: u64, later: Option<&DrillSigner>) -> String {
    let root = SeedSigner::new(SEED, "Zhang");
    let mut b = CardBody { kind: "person".into(), name: name.into(), serial, updated_at: serial as i64, ..Default::default() };
    let also: Vec<&dyn Signer> = later.iter().map(|l| *l as &dyn Signer).collect();
    if let Some(l) = later {
        b.set_root_keys(&[RootKey { key: l.public_key(), since: 1 }]);
    }
    String::from_utf8(card2::to_bytes(&card2::make_also(&root, &also, &b).unwrap())).unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_pinned_later_root_key_keeps_out_a_card_signed_with_the_first_generation_only() {
    let (_env, li) = world().await;
    let genuine = DrillSigner::root_from(&SEED, "Zhang");
    let r = li.ok("contact.addCard", json!({ "card": card("Zhang", 1, Some(&genuine)) })).await;
    let id = r["id"].as_str().unwrap().to_string();
    let pinned = li.ok("resource.get", json!({ "id": id })).await["body"]["rootKeys"].clone();
    assert_eq!(pinned, json!([genuine.public_key()]), "pinned without asking");

    // A forger who broke the first generation: a newer card without the later key, or with one of their own.
    let e = li.call("contact.addCard", json!({ "card": card("Boss", 9, None) })).await.unwrap_err();
    assert_eq!(code(&e), "invalid/rootKeyMissing");
    let theirs = DrillSigner::new(&[99; 32], "Zhang");
    let e = li.call("contact.addCard", json!({ "card": card("Boss", 9, Some(&theirs)) })).await.unwrap_err();
    assert_eq!(code(&e), "invalid/rootKeyMissing");
    let c = li.ok("resource.get", json!({ "id": id })).await;
    assert_eq!(c["name"], "Zhang", "nothing of theirs got in");

    // Zhang's own newer card goes in as always.
    li.ok("contact.addCard", json!({ "card": card("Zhang Wei", 2, Some(&genuine)) })).await;
    assert_eq!(li.ok("resource.get", json!({ "id": id })).await["name"], "Zhang Wei");

    // Only the user forgets them; then a card without the key goes in again (and pins nothing).
    li.ok("contact.clearRootKeys", json!({ "id": id })).await;
    assert_eq!(li.ok("resource.get", json!({ "id": id })).await["body"]["rootKeys"], Value::Null);
    li.ok("contact.addCard", json!({ "card": card("Zhang Wei", 3, None) })).await;
    assert_eq!(li.ok("resource.get", json!({ "id": id })).await["body"]["rootKeys"], Value::Null);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_contact_without_a_later_key_takes_one_when_it_comes() {
    let (_env, li) = world().await;
    let r = li.ok("contact.addCard", json!({ "card": card("Zhang", 1, None) })).await;
    let id = r["id"].as_str().unwrap().to_string();
    assert_eq!(li.ok("resource.get", json!({ "id": id })).await["body"]["rootKeys"], Value::Null);
    let genuine = DrillSigner::root_from(&SEED, "Zhang");
    li.ok("contact.addCard", json!({ "card": card("Zhang", 2, Some(&genuine)) })).await;
    assert_eq!(li.ok("resource.get", json!({ "id": id })).await["body"]["rootKeys"], json!([genuine.public_key()]));
    assert!(keys::fingerprint(&genuine.public_key()).is_some());
}

/// 7-5 §7: once the first generation is retired, a later root key seen for the first time is not pinned by itself (the
/// person checks it); one pinned before stays pinned.
#[tokio::test(flavor = "multi_thread")]
async fn after_the_first_generation_retires_a_new_key_is_not_pinned_by_itself() {
    let (_env, li) = world().await;
    let id = li.ok("contact.addCard", json!({ "card": card("Zhang", 1, None) })).await["id"].as_str().unwrap().to_string();
    li.ok("app.algorithmsTighten", json!({ "name": "ed25519", "status": "retired" })).await;
    let genuine = DrillSigner::root_from(&SEED, "Zhang");
    li.ok("contact.addCard", json!({ "card": card("Zhang", 2, Some(&genuine)) })).await;
    let body = li.ok("resource.get", json!({ "id": id })).await["body"].clone();
    assert_eq!(body["rootKeys"], Value::Null);
    // D808: it waits on the contact, its fingerprint to read aloud; a card with it again adds nothing.
    let fp = keys::fingerprint(&genuine.public_key()).unwrap();
    assert_eq!(body["rootKeysPending"], json!([{ "key": genuine.public_key(), "fingerprint": fp }]));
    li.ok("contact.addCard", json!({ "card": card("Zhang", 3, Some(&genuine)) })).await;
    assert_eq!(li.ok("resource.get", json!({ "id": id })).await["body"]["rootKeysPending"].as_array().unwrap().len(), 1);
    // Checked with Zhang, the user accepts it: pinned, no longer waiting; a card without it is refused from now on.
    li.ok("contact.acceptRootKeys", json!({ "id": id })).await;
    let body = li.ok("resource.get", json!({ "id": id })).await["body"].clone();
    assert_eq!((body["rootKeys"].clone(), body["rootKeysPending"].clone()), (json!([genuine.public_key()]), Value::Null));
    let e = li.call("contact.addCard", json!({ "card": card("Boss", 9, None) })).await.unwrap_err();
    assert_eq!(code(&e), "invalid/rootKeyMissing");
}

/// D810 (todo: 身-13 dropped the later keys): Li pinned Zhang's later root key; Zhang changes root. The new card
/// carries a later root key of the new root, its devices keep their later keys, and the old later key signed the key
/// change. Li takes it: a new contact (another root), asked about once (身-14), the new later key pinned at once.
#[tokio::test(flavor = "multi_thread")]
async fn after_a_root_change_the_pins_line_up_again() {
    let (_env, li) = world().await;
    let dir = tempfile::tempdir().unwrap();
    let zhang = Store::new(dir.path().join("identity"), SecretStoreHandle::memory().0);
    zhang.create("Zhang", "", "Mac A", Some(SEED), &[]).unwrap();
    let before = zhang.follow_table(&[keys::DRILL_SIGN]).unwrap().unwrap();
    let old_later = before.root_keys[0].key.clone();
    let bytes = |p: &card2::Person| String::from_utf8(card2::to_bytes(&p.card)).unwrap();
    let old_id = li.ok("contact.addCard", json!({ "card": bytes(&before) })).await["id"].as_str().unwrap().to_string();
    assert_eq!(li.ok("resource.get", json!({ "id": old_id })).await["body"]["rootKeys"], json!([old_later]));

    let after = zhang.rotate("suspected", None, [22; 32]).unwrap();
    let new_later = after.root_keys[0].key.clone();
    assert_eq!(new_later, DrillSigner::root_from(&[22; 32], "Zhang").public_key());
    let r = li.ok("contact.addCard", json!({ "card": bytes(&after) })).await;
    let new_id = r["id"].as_str().unwrap().to_string();
    assert_ne!(new_id, old_id);
    assert_eq!(r["created"], true);
    assert_eq!(r["rotated"]["old"], old_id.as_str(), "asked once whether it is the same Zhang");
    assert_eq!(li.ok("resource.get", json!({ "id": new_id })).await["body"]["rootKeys"], json!([new_later]), "pinned at once");
    li.ok("contact.confirmRotation", json!({ "old": old_id, "new": new_id })).await;

    // From now on a card of the new root without its later key is refused, as for any pinned contact.
    let forged = {
        let root = SeedSigner::new([22; 32], "Zhang");
        let b = CardBody { kind: "person".into(), name: "Boss".into(), serial: 9, updated_at: 9, ..Default::default() };
        String::from_utf8(card2::to_bytes(&card2::make(&root, &b).unwrap())).unwrap()
    };
    let e = li.call("contact.addCard", json!({ "card": forged })).await.unwrap_err();
    assert_eq!(code(&e), "invalid/rootKeyMissing");
    // A later card of the new root, with its later key: taken as always.
    let renamed = zhang.rename(Some("Zhang Wei"), None).unwrap();
    li.ok("contact.addCard", json!({ "card": bytes(&renamed) })).await;
    assert_eq!(li.ok("resource.get", json!({ "id": new_id })).await["name"], "Zhang Wei");
}

/// A card of a root of the forger's, with a key change to it from Zhang's old root signed by the old first generation
/// and, when `later` is given, by that key in `also`.
fn forged_change(later: Option<&DrillSigner>) -> String {
    let old = SeedSigner::new(SEED, "Zhang");
    let theirs = SeedSigner::new([66; 32], "Zhang");
    let r = Rotation { old: old.fingerprint(), old_key: old.public_key(), new: theirs.fingerprint(), new_key: theirs.public_key(), at: 5, reason: "suspected".into() };
    let also: Vec<&dyn Signer> = later.iter().map(|l| *l as &dyn Signer).collect();
    let rot = Doc::make_also(&r, identity::ROTATE, &old, &also).unwrap();
    let b = CardBody { kind: "person".into(), name: "Zhang".into(), serial: 1, updated_at: 5, previous: vec![rot], ..Default::default() };
    String::from_utf8(card2::to_bytes(&card2::make(&theirs, &b).unwrap())).unwrap()
}

/// D811 (spec §28.2): Li pinned Zhang's later root key. A forger who broke only Zhang's first generation signs a key
/// change to a root of their own: without the pinned key's signature (or with a key of their own in its place) the
/// card is refused; nothing of theirs gets in and no question is asked.
#[tokio::test(flavor = "multi_thread")]
async fn a_key_change_without_the_pinned_later_keys_is_refused() {
    let (_env, li) = world().await;
    let genuine = DrillSigner::root_from(&SEED, "Zhang");
    let old_id = li.ok("contact.addCard", json!({ "card": card("Zhang", 1, Some(&genuine)) })).await["id"].as_str().unwrap().to_string();
    for later in [None, Some(DrillSigner::new(&[99; 32], "Zhang"))] {
        let e = li.call("contact.addCard", json!({ "card": forged_change(later.as_ref()) })).await.unwrap_err();
        assert_eq!(code(&e), "invalid/rootKeyMissing");
    }
    assert_eq!(li.ok("resource.get", json!({ "id": old_id })).await["body"]["replacedBy"], Value::Null);
    // The same change signed by the pinned key besides (only Zhang could): the question is asked.
    let r = li.ok("contact.addCard", json!({ "card": forged_change(Some(&genuine)) })).await;
    assert_eq!(r["created"], true, "the refused cards made no contact");
    assert_eq!(r["rotated"]["old"], old_id.as_str());
}

/// D811: once the first generation is retired (Li's table), a key change signed only with it proves nothing: the card
/// is taken as someone new, with no question, and the contact says why (`rotationUnproven`).
#[tokio::test(flavor = "multi_thread")]
async fn a_key_change_signed_only_with_retired_locks_asks_nothing() {
    let (_env, li) = world().await;
    let old_id = li.ok("contact.addCard", json!({ "card": card("Zhang", 1, None) })).await["id"].as_str().unwrap().to_string();
    li.ok("app.algorithmsTighten", json!({ "name": "ed25519", "status": "retired" })).await;
    let r = li.ok("contact.addCard", json!({ "card": forged_change(None) })).await;
    assert_eq!(r["created"], true);
    assert!(r["rotated"].is_null(), "no question");
    let new_id = r["id"].as_str().unwrap().to_string();
    let old_fp = li.ok("resource.get", json!({ "id": old_id })).await["body"]["fingerprint"].clone();
    assert_eq!(li.ok("resource.get", json!({ "id": new_id })).await["body"]["rotationUnproven"], old_fp);
    assert_eq!(li.ok("resource.get", json!({ "id": old_id })).await["body"]["replacedBy"], Value::Null);
}

/* ------------------------------------------------------------------ 7-5 §8: the algorithm status table */

use onedesk_formats::algorithms::{self as alg, Entry, Kind, Status, Table};
use onedesk_kernel::person::Store;
use onedesk_kernel::secrets::SecretStoreHandle;

/// The official publisher of a test, and a table it signs.
struct Official {
    _dir: tempfile::TempDir,
    store: Store,
}

impl Official {
    fn new() -> Official {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path().join("identity"), SecretStoreHandle::memory().0);
        store.create("OneDesk", "", "Release Mac", None, &[]).unwrap();
        Official { _dir: dir, store }
    }
    fn root(&self) -> String {
        self.store.me().unwrap().root
    }
    fn table(&self, at: &std::path::Path, issued: i64, items: &[(&str, Status, i64)]) -> String {
        let t = Table { issued, items: items.iter().map(|(n, s, since)| Entry { name: n.to_string(), kind: Kind::Sign, status: *s, since: *since }).collect() };
        let bytes = alg::write(&self.store.sealer(None, "publish").unwrap(), &t).unwrap();
        let p = at.join(format!("algorithms-{issued}.json"));
        std::fs::write(&p, bytes).unwrap();
        p.display().to_string()
    }
}

async fn world_with(official: Option<String>) -> (Env, Client) {
    drill::enable();
    let tmp = tempfile::tempdir().unwrap();
    let root = plugins_with(tmp.path(), &[]);
    let mut cfg = config_for(&root);
    cfg.official = official;
    let env = open_with(tmp, &root, cfg);
    let c = Client::in_proc(env.kernel.clone());
    c.hello().await;
    c.ok("app.identityCreate", json!({ "name": "Li" })).await;
    (env, c)
}

fn row<'a>(v: &'a Value, name: &str) -> &'a Value {
    v["items"].as_array().unwrap().iter().find(|r| r["name"] == name).unwrap_or_else(|| panic!("{name}: {v}"))
}

#[tokio::test(flavor = "multi_thread")]
async fn the_table_only_tightens_by_itself_and_a_loosening_waits_for_the_user() {
    let o = Official::new();
    let (env, li) = world_with(Some(o.root())).await;
    let v = li.ok("app.algorithms", json!({})).await;
    assert_eq!(row(&v, "ed25519")["status"], "inUse");
    assert_eq!(v["rootKeys"], json!(["ed25519"]));
    assert_eq!(v["items"].as_array().unwrap().len(), 6, "the program's own: six, all in use (with 6.5's ballot stamp and 8-0's hybrid envelope, D860)");
    assert_eq!((row(&v, "rsabssa-sha384")["kind"].as_str(), row(&v, "rsabssa-sha384")["status"].as_str()), (Some("ballot"), Some("inUse")));

    // The official table: test-dup in use, ed25519 only verified. Stricter: taken at once.
    let t1 = o.table(&env.path(), 1, &[("test-dup", Status::InUse, 10), ("ed25519", Status::VerifyOnly, 10)]);
    let v = li.ok("app.algorithmsOffer", json!({ "path": t1 })).await;
    assert_eq!((row(&v, "ed25519")["status"].as_str(), row(&v, "test-dup")["status"].as_str()), (Some("verifyOnly"), Some("inUse")));
    assert_eq!(v["log"].as_array().unwrap().len(), 2);
    assert_eq!(v["rootKeys"], json!(["ed25519", "test-dup"]), "7-5 §9.1: the person follows the table");
    // The same again: nothing.
    li.ok("app.algorithmsOffer", json!({ "path": t1 })).await;
    assert_eq!(li.ok("app.algorithms", json!({})).await["log"].as_array().unwrap().len(), 2);

    // A newer one putting ed25519 back in use: waits; nothing loosens until the user accepts.
    let t2 = o.table(&env.path(), 2, &[("test-dup", Status::InUse, 10), ("ed25519", Status::InUse, 0)]);
    let v = li.ok("app.algorithmsOffer", json!({ "path": t2 })).await;
    assert_eq!(v["loosened"], json!(["ed25519"]));
    assert_eq!(row(&v, "ed25519")["status"], "verifyOnly");
    let v = li.ok("app.algorithmsAccept", json!({})).await;
    assert_eq!(row(&v, "ed25519")["status"], "inUse");
    assert_eq!(v["loosened"], json!([]));

    // The user stops sha256 early; never back.
    let e = li.call("app.algorithmsTighten", json!({ "name": "sha256", "status": "inUse" })).await.unwrap_err();
    assert_eq!(code(&e), "invalid/notStricter");
    let v = li.ok("app.algorithmsTighten", json!({ "name": "sha256", "status": "verifyOnly" })).await;
    assert_eq!((row(&v, "sha256")["status"].as_str(), row(&v, "sha256")["mine"].as_bool()), (Some("verifyOnly"), Some(true)));
    let e = li.call("app.algorithmsTighten", json!({ "name": "sha256", "status": "verifyOnly", "since": 1 })).await;
    assert!(e.is_ok(), "an earlier day is stricter");

    // Someone else's table counts for nothing.
    let other = Official::new();
    let t3 = other.table(&env.path(), 3, &[("ed25519", Status::Retired, 1)]);
    assert_eq!(code(&li.call("app.algorithmsOffer", json!({ "path": t3 })).await.unwrap_err()), "invalid/notOfficial");
}

#[tokio::test(flavor = "multi_thread")]
async fn without_an_official_publisher_no_table_is_taken() {
    let o = Official::new();
    let (env, li) = world_with(None).await;
    let t = o.table(&env.path(), 1, &[("ed25519", Status::Retired, 1)]);
    assert_eq!(code(&li.call("app.algorithmsOffer", json!({ "path": t })).await.unwrap_err()), "invalid/notOfficial");
    assert_eq!(row(&li.ok("app.algorithms", json!({})).await, "ed25519")["status"], "inUse");
}

/// A plugin that calls `host.<method>(...args)` in a run (the user acting).
#[cfg(feature = "listing")]
const ACT: &str = r#"
export default { activate(host) {
  host.actions.handle("act", async (ctx, input) => {
    const [cap, op] = String(input.method).split(".");
    let out;
    try { const r = await ctx.host[cap][op](...(input.args || [])); out = { ok: r === undefined ? null : r }; }
    catch (e) { out = { error: e.code || String(e), params: e.params || {} }; }
    return { output: { type: "text", text: JSON.stringify(out) } };
  });
} };
"#;

#[cfg(feature = "listing")]
async fn act(c: &Client, method: &str, args: Value) -> Value {
    let run = c.ok("run.start", json!({ "action": "test.place:act", "target": "core:none", "tabId": "t", "input": { "method": method, "args": args } })).await;
    for _ in 0..500 {
        let r = c.ok("run.get", json!({ "id": run })).await;
        if r["status"] != "running" {
            return serde_json::from_str(r["output"]["text"].as_str().unwrap_or_else(|| panic!("{r}"))).unwrap();
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    panic!("run did not end");
}

/// 7-5 §8.2: the official release place lists its table; a reader's release-place plugin brings it and the kernel takes
/// it with the list (here the reader is the official publisher itself, the simplest place to sign both).
#[cfg(feature = "listing")]
#[tokio::test(flavor = "multi_thread")]
async fn the_release_place_s_table_comes_with_its_list() {
    drill::enable();
    let tmp = tempfile::tempdir().unwrap();
    let root = plugins_with(tmp.path(), &[]);
    let pkg = root.join("test.place").join("0.1.0");
    std::fs::create_dir_all(&pkg).unwrap();
    let m = json!({ "id": "test.place", "version": "0.1.0", "apiVersion": "2", "name": "n", "icon": "box", "main": "main.js",
        "requires": { "files": true, "packages": { "listing": true } },
        "contributes": { "actions": [{ "id": "act", "label": "act", "output": "text" }] } });
    std::fs::write(pkg.join("manifest.json"), serde_json::to_vec_pretty(&m).unwrap()).unwrap();
    std::fs::write(pkg.join("main.js"), ACT).unwrap();
    // The person is made before the kernel opens, so the kernel can be told it is the official publisher.
    let mut cfg = config_for(&root);
    let dir = tmp.path().join("identity");
    let store = Store::new(&dir, cfg.secrets.clone());
    let me = store.create("OneDesk", "", "Release Mac", None, &[]).unwrap();
    cfg.identity_dir = Some(dir);
    cfg.official = Some(me.root.clone());
    let env = open_with(tmp, &root, cfg);
    let c = Client::in_proc(env.kernel.clone());
    c.hello().await;
    let out = env.path().join("place");
    std::fs::create_dir_all(&out).unwrap();
    c.ok("plugin.grantFolder", json!({ "plugin": "test.place", "path": out.display().to_string() })).await;

    let t = Table { issued: 7, items: vec![Entry { name: "test-dup".into(), kind: Kind::Sign, status: Status::InUse, since: 1 }] };
    std::fs::write(out.join("algorithms.json"), alg::write(&store.sealer(None, "publish").unwrap(), &t).unwrap()).unwrap();
    let w = act(&c, "listing.write", json!([{ "folder": out.display().to_string(), "title": "OneDesk" }])).await;
    assert_eq!(w["ok"]["items"], 1, "{w}");
    let list = out.join("releases.json").display().to_string();
    let r = act(&c, "listing.read", json!([{ "path": list }])).await;
    assert_eq!(r["ok"]["list"]["items"][0]["type"], "algorithms", "{r}");
    assert!(r["ok"].get("algorithms").is_none(), "nothing offered unless asked");

    // Another file in its place: not the one the list names.
    let wrong = out.join("other.json");
    std::fs::write(&wrong, b"{}").unwrap();
    let r = act(&c, "listing.read", json!([{ "path": list, "algorithms": wrong.display().to_string() }])).await;
    assert_eq!(r["ok"]["algorithms"], "mismatch", "{r}");
    // The one it names: taken.
    let r = act(&c, "listing.read", json!([{ "path": list, "algorithms": out.join("algorithms.json").display().to_string() }])).await;
    assert_eq!(r["ok"]["algorithms"], "taken", "{r}");
    assert_eq!(row(&c.ok("app.algorithms", json!({})).await, "test-dup")["status"], "inUse");
    let r = act(&c, "listing.read", json!([{ "path": list, "algorithms": out.join("algorithms.json").display().to_string() }])).await;
    assert_eq!(r["ok"]["algorithms"], "stale", "{r}");
}

/* ------------------------------------------------------------------ 7-5 §9.1: the three steps on one device */

use onedesk_formats::seal;
use onedesk_formats::Signing;

fn signed_by(sealer: &dyn seal::Sealer) -> Vec<String> {
    let block = seal::make_block(sealer, b"content", true).unwrap();
    match seal::verify_block(&block, b"content", "publish", &|_| None) {
        Signing::Valid { by: Some(by), .. } => by.algs,
        other => panic!("{other:?}"),
    }
}

/// First step: the table has test-dup in use; the custodian gets its root key and this device its own key, and signs
/// with both. Second step: ed25519 only verified; only the later key signs. The device's later key stays in the
/// keychain account of its algorithm, and a second follow changes nothing.
#[test]
fn following_the_table_the_device_signs_with_both_locks_then_only_the_new_one() {
    drill::enable();
    let dir = tempfile::tempdir().unwrap();
    let secrets = SecretStoreHandle::memory().0;
    let store = Store::new(dir.path().join("identity"), secrets.clone());
    store.create("Li", "", "Li's Mac", None, &[]).unwrap();
    assert_eq!(signed_by(&store.sealer(None, "publish").unwrap()), vec!["ed25519".to_string()]);
    assert!(store.follow_table(&["ed25519"]).unwrap().is_none(), "nothing new");

    let p = store.follow_table(&["ed25519", "test-dup"]).unwrap().expect("a new key");
    assert_eq!(p.root_keys.iter().map(|k| keys::alg_of(&k.key)).collect::<Vec<_>>(), vec!["test-dup"]);
    assert!(secrets.0.list(&onedesk_kernel::person::later_account("test-dup")).unwrap().iter().any(|a| a.ends_with("/test-dup")));
    assert_eq!(signed_by(&store.sealer(None, "publish").unwrap()), vec!["ed25519".to_string(), "test-dup".to_string()]);
    assert!(store.follow_table(&["ed25519", "test-dup"]).unwrap().is_none(), "already there");

    // Second step.
    assert_eq!(signed_by(&store.sealer_as(None, "publish", false).unwrap()), vec!["test-dup".to_string()]);
    // The signature itself is of the later algorithm.
    let block = seal::make_block(&store.sealer_as(None, "publish", false).unwrap(), b"content", true).unwrap();
    assert_eq!(keys::alg_of(&block.signature), "test-dup");
    assert!(block.also.is_empty());
}

/// A device that is not the custodian asks for its later key; the custodian admits it into the certificate.
#[test]
fn a_second_device_s_later_key_comes_in_by_request() {
    drill::enable();
    let dir = tempfile::tempdir().unwrap();
    let a = Store::new(dir.path().join("a"), SecretStoreHandle::memory().0);
    a.create("Li", "", "Li's Mac", None, &[]).unwrap();
    a.follow_table(&["ed25519", "test-dup"]).unwrap();
    let b = Store::new(dir.path().join("b"), SecretStoreHandle::memory().0);
    let (req, check) = b.pair_request("123456", "Li's iPad").unwrap();
    let admitted = a.admit(&req, &check).unwrap();
    b.join_with_card(&admitted).unwrap();
    assert!(b.follow_table(&["ed25519", "test-dup"]).unwrap().is_none(), "not the custodian");
    assert_eq!(signed_by(&b.sealer(None, "publish").unwrap()), vec!["ed25519".to_string()]);

    let ask = b.later_key_request("test-dup").unwrap();
    let p = a.admit_later_key(&ask).unwrap();
    b.merge_own(&p).unwrap();
    assert_eq!(signed_by(&b.sealer(None, "publish").unwrap()), vec!["ed25519".to_string(), "test-dup".to_string()]);
    assert_eq!(signed_by(&b.sealer_as(None, "publish", false).unwrap()), vec!["test-dup".to_string()]);
}
