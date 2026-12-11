//! Stage 2 (第六章): the person's identity (a root key; this device's own keys; all private keys only in the keychain),
//! the card, the contacts, signed stamps, and the upgrade of a workspace's identity from before. Temporary folders and
//! an in-memory keychain only; a generic test plugin.

mod common;

use std::path::{Path, PathBuf};
use std::sync::Arc;

use common::*;
use onedesk_kernel::secrets::{MemoryStore, SecretStore, SecretStoreHandle};
use serde_json::{json, Value};

const MAIN: &str = r#"
export default {
  activate(host) {
    host.pages.handle("paper", {
      render() { return { view: [{ type: "form", id: "f", layout: "stack", fields: [{ name: "text", label: "Text", kind: "longtext", bind: "body.text" }] }] }; },
      async onEvent(ctx, event) {
        try {
          if (event === "sign") await ctx.host.resources.stamp(ctx.resource.id, { label: "Signed", signer: "Dr. A" });
          return { message: { "en-US": "ok" } };
        } catch (e) {
          return { message: { "en-US": e.code + "/" + ((e.params || {}).reason || "") } };
        }
      },
    });
  },
};
"#;

fn plugins(dir: &Path) -> PathBuf {
    let root = plugins_with(dir, &[]);
    let pkg = root.join("test.paper").join("0.1.0");
    std::fs::create_dir_all(&pkg).unwrap();
    let m = json!({ "id": "test.paper", "version": "0.1.0", "apiVersion": "2", "name": "n", "icon": "box", "main": "main.js", "requires": { "resources": true },
        "contributes": {
            "kinds": [{ "id": "paper", "label": "paper", "icon": "box", "tree": "resources", "draggable": true, "page": "paper", "accepts": [], "fields": { "text": { "type": "longtext" } } }],
            "pages": [{ "id": "paper", "actions": [{ "id": "sign", "role": "event", "label": "sign", "icon": "box" }] }]
        } });
    std::fs::write(pkg.join("manifest.json"), serde_json::to_vec_pretty(&m).unwrap()).unwrap();
    std::fs::write(pkg.join("main.js"), MAIN).unwrap();
    root
}

struct W {
    env: Env,
    c: Client,
    keys: Arc<MemoryStore>,
}

async fn world() -> W {
    let tmp = tempfile::tempdir().unwrap();
    let root = plugins(tmp.path());
    let (handle, keys): (SecretStoreHandle, Arc<MemoryStore>) = SecretStoreHandle::memory();
    let mut cfg = config_for(&root);
    cfg.secrets = handle;
    let env = open_with(tmp, &root, cfg);
    let c = Client::in_proc(env.kernel.clone());
    c.hello().await;
    W { env, c, keys }
}

fn db(w: &W) -> rusqlite::Connection {
    rusqlite::Connection::open(w.env.path().join("ws").join(onedesk_kernel::workspace::DB_FILE)).unwrap()
}

fn code(e: &onedesk_protocol::ProtocolError) -> String {
    let c = serde_json::to_value(e.code).unwrap();
    format!("{}/{}", c.as_str().unwrap(), e.params.get("reason").map(String::as_str).unwrap_or(""))
}

async fn paper(c: &Client, text: &str) -> String {
    let r = c.ok("page.save", json!({ "target": "new:test.paper:paper", "changes": { "name": "Paper", "body.text": text } })).await;
    r["page"]["resourceId"].as_str().unwrap().to_string()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_person_is_made_by_the_user_and_the_keys_stay_in_the_keychain() {
    let w = world().await;
    assert_eq!(w.c.ok("identity.get", json!({})).await["person"], Value::Null);
    assert_eq!(w.c.ok("app.identity", json!({})).await["person"], Value::Null);
    assert_eq!(code(&w.c.call("app.identityCreate", json!({ "name": "  " })).await.unwrap_err()), "invalid/name");
    let a = w.c.ok("app.identityCreate", json!({ "name": "Zhang", "org": "School", "deviceName": "Mac A" })).await;
    let p = &a["person"];
    let fp = p["fingerprint"].as_str().unwrap().to_string();
    assert_eq!(fp.split(' ').count(), 8);
    assert_eq!((p["custodian"].clone(), p["recoveryConfirmed"].clone(), p["devices"].as_array().unwrap().len()), (json!(true), json!(false), 1));
    assert_eq!(p["devices"][0]["name"], "Mac A");
    // 8-0 §8.4: the methods page's "your computers": this one, with the new lock.
    let alg = w.c.ok("app.algorithms", json!({})).await;
    assert_eq!((alg["devices"][0]["name"].as_str(), alg["devices"][0]["modern"].as_bool()), (Some("Mac A"), Some(true)), "{alg}");
    // The keys: three keychain entries no secret name can reach, none in the database or the folder.
    let accounts = w.keys.accounts();
    for acc in ["#person/root", "#device/sign", "#device/box"] {
        assert!(accounts.iter().any(|a| a == acc), "{accounts:?}");
    }
    let seed = w.keys.get("#person/root").unwrap().unwrap();
    let listed = w.c.ok("secrets.list", json!({})).await;
    assert!(!listed.to_string().contains("person"), "{listed}");
    let dbfile = std::fs::read(w.env.path().join("ws").join(onedesk_kernel::workspace::DB_FILE)).unwrap();
    assert!(!String::from_utf8_lossy(&dbfile).contains(&seed));
    for f in std::fs::read_dir(w.env.path().join("identity")).unwrap().flatten() {
        if f.path().is_file() {
            assert!(!String::from_utf8_lossy(&std::fs::read(f.path()).unwrap()).contains(&seed), "{}", f.path().display());
        }
    }
    // One person per device; the name changes, the root does not.
    assert_eq!(code(&w.c.call("app.identityCreate", json!({ "name": "Again" })).await.unwrap_err()), "invalid/exists");
    let up = w.c.ok("app.identityRename", json!({ "name": "Zhang Wei" })).await;
    assert_eq!((up["person"]["name"].as_str(), up["person"]["fingerprint"].as_str()), (Some("Zhang Wei"), Some(fp.as_str())));
    // The recovery code: 13 groups; two typed back confirm it.
    let card = w.c.ok("app.recoveryCode", json!({})).await;
    let groups: Vec<String> = serde_json::from_value(card["groups"].clone()).unwrap();
    assert_eq!(groups.len(), 13);
    assert_eq!(w.c.ok("app.recoveryConfirm", json!({ "answers": [[2, "XXXXX"], [5, groups[4]]] })).await["ok"], false);
    assert_eq!(w.c.ok("app.recoveryConfirm", json!({ "answers": [[2, groups[1].to_lowercase()], [5, groups[4]]] })).await["ok"], true);
    // The workspace's owner is recorded; writes say who and on which device (核-12).
    let i = w.c.ok("identity.get", json!({})).await;
    assert_eq!((i["owner"].as_str(), i["ownerIsMe"].clone()), (Some(fp.as_str()), json!(true)));
    let pid = paper(&w.c, "x").await;
    let hist = w.c.ok("resource.history", json!({ "id": pid })).await;
    let actor = hist[0]["actor"].as_str().unwrap();
    assert!(actor.starts_with("user:") && actor.contains('/'), "{actor}");
    // Deleted: the keys go too; a new person is another root.
    w.c.ok("app.identityDelete", json!({})).await;
    assert_eq!(w.c.ok("app.identity", json!({})).await["person"], Value::Null);
    assert!(w.keys.get("#person/root").unwrap().is_none());
    let again = w.c.ok("app.identityCreate", json!({ "name": "Zhang" })).await;
    assert_ne!(again["person"]["fingerprint"].as_str(), Some(fp.as_str()));
}

#[tokio::test(flavor = "multi_thread")]
async fn cards_go_into_the_contacts_one_per_root_and_are_checked_by_the_user() {
    let a = world().await;
    let b = world().await;
    a.c.ok("app.identityCreate", json!({ "name": "Zhang" })).await;
    b.c.ok("app.identityCreate", json!({ "name": "Li" })).await;
    let card = a.env.path().join("zhang.odid");
    a.c.ok("app.identityExportCard", json!({ "path": card.display().to_string() })).await;
    let r = b.c.ok("contact.importCard", json!({ "path": card.display().to_string() })).await;
    assert_eq!(r["created"], true);
    let id = r["id"].as_str().unwrap().to_string();
    let contact = b.c.ok("resource.get", json!({ "id": id })).await;
    assert_eq!((contact["kind"].as_str(), contact["name"].as_str(), contact["body"]["checked"].clone()), (Some("core:contact"), Some("Zhang"), json!(false)));
    let page = b.c.ok("page.resolve", json!({ "target": format!("resource:{id}") })).await;
    assert_eq!(page["page"], "contact");
    // The same card again: the same contact.
    assert_eq!(b.c.ok("contact.importCard", json!({ "path": card.display().to_string() })).await["created"], false);
    // A changed card is refused; so is one's own.
    let mut forged: Value = serde_json::from_slice(&std::fs::read(&card).unwrap()).unwrap();
    forged["signed"] = json!(forged["signed"].as_str().unwrap().replace("Zhang", "Boss"));
    let bad = a.env.path().join("forged.odid");
    std::fs::write(&bad, serde_json::to_vec(&forged).unwrap()).unwrap();
    assert_eq!(code(&b.c.call("contact.importCard", json!({ "path": bad.display().to_string() })).await.unwrap_err()), "invalid/badCard");
    assert_eq!(code(&a.c.call("contact.importCard", json!({ "path": card.display().to_string() })).await.unwrap_err()), "invalid/ownCard");
    // Checked by the user; the key never changes.
    b.c.ok("contact.setChecked", json!({ "id": id, "checked": true })).await;
    assert_eq!(b.c.ok("resource.get", json!({ "id": id })).await["body"]["checked"], true);
    // A newer card of the same person (renamed) merges into the same contact and brings the name.
    a.c.ok("app.identityRename", json!({ "name": "Zhang Wei" })).await;
    a.c.ok("app.identityExportCard", json!({ "path": card.display().to_string() })).await;
    let again = b.c.ok("contact.importCard", json!({ "path": card.display().to_string() })).await;
    assert_eq!(again["created"], false);
    let c = b.c.ok("resource.get", json!({ "id": id })).await;
    assert_eq!((c["name"].as_str(), c["body"]["checked"].clone()), (Some("Zhang Wei"), json!(true)));
    // Exporting it gives a card that opens.
    let out = b.env.path().join("again.odid");
    b.c.ok("contact.exportCard", json!({ "id": id, "path": out.display().to_string() })).await;
    assert!(onedesk_formats::card2::read_any(&std::fs::read(&out).unwrap()).is_ok());
    // A card of format 1 still goes in.
    let v1 = b.env.path().join("v1.odid");
    let k = onedesk_kernel::person::SeedSigner::new([5; 32], "Old");
    std::fs::write(&v1, onedesk_formats::card::write(&k, "Old Friend", "", 1).unwrap()).unwrap();
    assert_eq!(b.c.ok("contact.importCard", json!({ "path": v1.display().to_string() })).await["created"], true);
}

/// D781: a contact's card written by another program, its fingerprints in lower case and spaced oddly (the format
/// allows it: readers compare them spaces out, case ignored). It is the same person as the card written the canonical
/// way: it goes into the same contact, merged — a device revoked on the earlier card stays revoked — and the contact
/// keeps the fingerprint the canonical way.
#[tokio::test(flavor = "multi_thread")]
async fn a_card_whose_fingerprints_are_not_written_the_canonical_way_is_the_same_person() {
    use onedesk_formats::card2::{self, Card2, CardBody, Person};
    use onedesk_formats::doc::Doc;
    use onedesk_formats::identity::{self as notes, DeviceCert, Revocation};
    use onedesk_formats::keys::{fingerprint, hex, Signer};
    use onedesk_kernel::person::{SeedSigner, Stored};
    let b = world().await;
    b.c.ok("app.identityCreate", json!({ "name": "Li" })).await;
    let (root, dev, lost) = (SeedSigner::new([21; 32], "Wang"), SeedSigner::new([22; 32], "Mac"), SeedSigner::new([23; 32], "Old Mac"));
    let fp = fingerprint(&root.public_key()).unwrap();
    let loose = |f: &str| format!(" {} \t", f.to_lowercase().replace(' ', "  "));
    let cert = |d: &SeedSigner, how: &dyn Fn(&str) -> String| {
        let device = fingerprint(&d.public_key()).unwrap();
        Doc::make(&DeviceCert { root: how(&fp), root_key: root.public_key(), device: how(&device), name: "Mac".into(), sign_key: d.public_key(), box_key: hex(&[7; 32]), since: 1, issued: 1, former_ids: vec![], ..Default::default() }, notes::DEVICE, &root).unwrap()
    };
    let same_way = |f: &str| f.to_string();
    // The first card, written the canonical way: two devices, one of them revoked.
    let rev = Doc::make(&Revocation { root: fp.clone(), root_key: root.public_key(), target: "device".into(), id: fingerprint(&lost.public_key()).unwrap(), at: 1, reason: "lost".into(), issued: 1 }, notes::REVOKE, &root).unwrap();
    let first = CardBody { kind: "person".into(), name: "Wang".into(), serial: 1, updated_at: 1, devices: vec![cert(&dev, &same_way), cert(&lost, &same_way)], revoked: vec![rev], ..Default::default() };
    let path = b.env.path().join("wang.odid");
    std::fs::write(&path, card2::to_bytes(&card2::make(&root, &first).unwrap())).unwrap();
    let r = b.c.ok("contact.importCard", json!({ "path": path.display().to_string() })).await;
    assert_eq!(r["created"], true, "{r}");
    let id = r["id"].as_str().unwrap().to_string();
    // A later one written by the other program: the revocation is not on it.
    let later = CardBody { kind: "person".into(), name: "Wang".into(), root_key: root.public_key(), fingerprint: loose(&fp), serial: 2, updated_at: 2, devices: vec![cert(&dev, &loose)], ..Default::default() };
    let d = Doc::make(&later, card2::DOMAIN, &root).unwrap();
    std::fs::write(&path, card2::to_bytes(&Card2 { format: card2::CARD_FORMAT_2, signed: d.signed, signature: d.signature, also: d.also })).unwrap();
    let again = b.c.ok("contact.importCard", json!({ "path": path.display().to_string() })).await;
    assert_eq!((again["created"].clone(), again["id"].as_str()), (json!(false), Some(id.as_str())), "{again}");
    let row = b.c.ok("resource.get", json!({ "id": id })).await;
    assert_eq!(row["body"]["fingerprint"].as_str(), Some(fp.as_str()));
    let kept: Stored = serde_json::from_value(row["body"]["card"].clone()).unwrap();
    let p = Person::from_stored(&kept.card(), &kept.extra).unwrap();
    assert_eq!((p.serial, p.root.as_str()), (2, fp.as_str()));
    assert_eq!(p.revoked.len(), 1, "the device revoked on the earlier card is still revoked");
    let n: i64 = db(&b).query_row("SELECT count(*) FROM resources WHERE kind = 'core:contact' AND deleted_at IS NULL", [], |r| r.get(0)).unwrap();
    assert_eq!(n, 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_contact_who_changed_keys_is_asked_about_once_and_keeps_being_checked() {
    let a = world().await;
    let b = world().await;
    a.c.ok("app.identityCreate", json!({ "name": "Zhang" })).await;
    b.c.ok("app.identityCreate", json!({ "name": "Li" })).await;
    let card = a.env.path().join("zhang.odid");
    a.c.ok("app.identityExportCard", json!({ "path": card.display().to_string() })).await;
    let old = b.c.ok("contact.importCard", json!({ "path": card.display().to_string() })).await["id"].as_str().unwrap().to_string();
    b.c.ok("contact.setChecked", json!({ "id": old, "checked": true })).await;
    // A changes keys (the new recovery code copied first).
    let fresh = a.c.ok("app.identityRotatePrepare", json!({})).await;
    let g: Vec<String> = serde_json::from_value(fresh["groups"].clone()).unwrap();
    assert_eq!(code(&a.c.call("app.identityRotate", json!({ "reason": "suspected", "answers": [[1, "AAAAA"], [2, g[1]]] })).await.unwrap_err()), "invalid/recoveryNotConfirmed");
    let after = a.c.ok("app.identityRotate", json!({ "reason": "suspected", "answers": [[1, g[0]], [2, g[1]]] })).await;
    assert_eq!(after["person"]["previous"].as_array().unwrap().len(), 1);
    a.c.ok("app.identityExportCard", json!({ "path": card.display().to_string() })).await;
    let r = b.c.ok("contact.importCard", json!({ "path": card.display().to_string() })).await;
    assert_eq!(r["created"], true);
    assert_eq!(r["rotated"]["old"].as_str(), Some(old.as_str()), "{r}");
    let new = r["id"].as_str().unwrap().to_string();
    assert_eq!(b.c.ok("resource.get", json!({ "id": new })).await["body"]["checked"], false);
    b.c.ok("contact.confirmRotation", json!({ "old": old, "new": new })).await;
    assert_eq!(b.c.ok("resource.get", json!({ "id": new })).await["body"]["checked"], true);
    assert!(b.c.ok("resource.get", json!({ "id": old })).await["body"]["replacedBy"].is_string());
}

#[tokio::test(flavor = "multi_thread")]
async fn stamps_are_signed_by_this_device_and_verified_against_the_content() {
    let w = world().await;
    let event = |id: String| json!({ "target": format!("resource:{id}"), "event": "sign" });
    // Without a person: stamped, unsigned.
    let p0 = paper(&w.c, "first").await;
    w.c.ok("page.event", event(p0.clone())).await;
    let r = w.c.ok("resource.get", json!({ "id": p0 })).await;
    assert_eq!(r["stamps"][0]["verified"], "unsigned");
    // With one: signed by this device, valid, ours.
    w.c.ok("app.identityCreate", json!({ "name": "Dr. A", "deviceName": "Desk" })).await;
    let p = paper(&w.c, "the text").await;
    w.c.ok("page.event", event(p.clone())).await;
    let r = w.c.ok("resource.get", json!({ "id": p })).await;
    let s = &r["stamps"][0];
    assert_eq!(s["verified"], "valid", "{r}");
    assert_eq!((s["signedBy"]["name"].as_str(), s["signedBy"]["known"].as_str(), s["signedBy"]["deviceName"].as_str()), (Some("Dr. A"), Some("self"), Some("Desk")));
    // The content changed behind the kernel's back (someone edited the database): invalid.
    db(&w).execute("UPDATE resources SET body = json_set(body, '$.text', 'changed') WHERE id = ?1", [&p]).unwrap();
    assert_eq!(w.c.ok("resource.get", json!({ "id": p })).await["stamps"][0]["verified"], "invalid");
}

/// 身-10: a workspace's identity from before stage 2 becomes the person's root; what it signed stays ours, and the
/// fingerprint does not change.
#[tokio::test(flavor = "multi_thread")]
async fn an_identity_from_before_is_upgraded_and_keeps_its_fingerprint() {
    let w = world().await;
    let ws_id = w.c.ok("workspace.info", json!({})).await["id"].as_str().unwrap().to_string();
    // What stage 1 left: a key in the keychain and its row in the database.
    let k = onedesk_kernel::person::SeedSigner::new([9; 32], "Old me");
    let pk = onedesk_formats::keys::Signer::public_key(&k);
    w.keys.set(&format!("{ws_id}/#identity"), &onedesk_formats::keys::hex(&[9; 32])).unwrap();
    db(&w).execute("INSERT INTO identity (id, name, org, public_key, created_at) VALUES (1, 'Old me', '', ?1, 1)", [&pk]).unwrap();
    // The data dir's workspace list names it.
    let data = w.env.path();
    std::fs::create_dir_all(data.join("workspaces").join("w1")).unwrap();
    std::fs::write(data.join("workspaces").join("w1").join(".workspace.json"), serde_json::to_vec(&json!({ "id": ws_id, "name": "Home" })).unwrap()).unwrap();
    // Signing waits for the upgrade.
    let pid = paper(&w.c, "x").await;
    assert_eq!(w.c.ok("app.identity", json!({})).await["upgrade"], true);
    let plan = w.c.ok("app.identityUpgradePlan", json!({})).await;
    let fp = onedesk_formats::keys::fingerprint(&pk).unwrap();
    assert_eq!((plan["keys"][0]["fingerprint"].as_str(), plan["keys"][0]["workspaces"][0].as_str()), (Some(fp.as_str()), Some("Home")));
    let card = w.c.ok("app.identityUpgradePrepare", json!({ "root": fp })).await;
    let g: Vec<String> = serde_json::from_value(card["groups"].clone()).unwrap();
    assert_eq!(code(&w.c.call("app.identityUpgrade", json!({ "root": fp, "name": "Me", "answers": [[1, "ZZZZZ"], [3, g[2]]] })).await.unwrap_err()), "invalid/recoveryNotConfirmed");
    let up = w.c.ok("app.identityUpgrade", json!({ "root": fp, "name": "Me", "answers": [[1, g[0]], [3, g[2]]] })).await;
    assert_eq!(up["person"]["fingerprint"].as_str(), Some(fp.as_str()), "the fingerprint does not change");
    assert!(w.keys.get(&format!("{ws_id}/#identity")).unwrap().is_none(), "the old account is gone");
    assert_eq!(w.keys.get("#person/root").unwrap(), Some(onedesk_formats::keys::hex(&[9; 32])));
    // A stamp signed now is ours, by the same root.
    w.c.ok("page.event", json!({ "target": format!("resource:{pid}"), "event": "sign" })).await;
    let r = w.c.ok("resource.get", json!({ "id": pid })).await;
    assert_eq!((r["stamps"][0]["verified"].as_str(), r["stamps"][0]["signedBy"]["fingerprint"].as_str(), r["stamps"][0]["signedBy"]["known"].as_str()), (Some("valid"), Some(fp.as_str()), Some("self")));
}

/// The recovery card saved as text is the one on the screen: while changing keys, the new one (it used to be the old).
#[tokio::test(flavor = "multi_thread")]
async fn the_recovery_text_is_the_card_being_shown() {
    let a = world().await;
    let me = a.c.ok("app.identityCreate", json!({ "name": "Zhang" })).await;
    let old = me["person"]["fingerprint"].as_str().unwrap().to_string();
    let file = a.env.path().join("card.txt");
    let path = file.display().to_string();
    let fresh = a.c.ok("app.identityRotatePrepare", json!({})).await;
    let g: Vec<String> = serde_json::from_value(fresh["groups"].clone()).unwrap();
    let new = fresh["fingerprint"].as_str().unwrap().to_string();
    a.c.ok("app.recoveryExport", json!({ "path": path, "reason": "Card", "root": new })).await;
    let text = std::fs::read_to_string(&file).unwrap();
    assert!(text.contains(&new) && !text.contains(&old) && text.contains(&g[9]), "{text}");
    // Without a root: the person's own card, as it is now.
    std::fs::remove_file(&file).unwrap();
    a.c.ok("app.recoveryExport", json!({ "path": path, "reason": "Card" })).await;
    let text = std::fs::read_to_string(&file).unwrap();
    assert!(text.contains(&old) && !text.contains(&g[9]), "{text}");
}
