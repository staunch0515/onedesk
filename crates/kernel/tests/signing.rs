//! Stage 1 (D-5, design §4): a plugin package's signature as the worker reads it — what the install confirmation
//! shows (`plugin.inspect`: who signed, how it stands to the publisher on record, the rule table), and which versions
//! found in the plugins folder are loaded. Temporary folders and in-memory keys only; generic test plugins.

mod common;
#[path = "common/sample_db.rs"]
mod sample_db;

use std::path::{Path, PathBuf};

use common::*;
use serde_json::{json, Value};

struct Key(ed25519_dalek::SigningKey);

impl Key {
    fn new(seed: u8) -> Key {
        Key(ed25519_dalek::SigningKey::from_bytes(&[seed; 32]))
    }
    fn public(&self) -> String {
        onedesk_formats::keys::hex(self.0.verifying_key().as_bytes())
    }
    fn fingerprint(&self) -> String {
        onedesk_formats::keys::fingerprint(&self.public()).unwrap()
    }
}

impl onedesk_formats::keys::Signer for Key {
    fn public_key(&self) -> String {
        self.public()
    }
    fn name(&self) -> String {
        "Package Says".into()
    }
    fn sign(&self, message: &[u8]) -> Result<String, onedesk_formats::FormatError> {
        use ed25519_dalek::Signer;
        Ok(onedesk_formats::keys::hex(&self.0.sign(message).to_bytes()))
    }
}

fn package(dir: &Path, id: &str, version: &str, key: Option<&Key>) {
    std::fs::create_dir_all(dir).unwrap();
    let m = json!({ "id": id, "version": version, "apiVersion": "2", "name": "n", "icon": "box", "main": "main.js", "contributes": {} });
    std::fs::write(dir.join("manifest.json"), serde_json::to_vec_pretty(&m).unwrap()).unwrap();
    std::fs::write(dir.join("main.js"), "export default { activate() {} };").unwrap();
    if let Some(k) = key {
        let files = onedesk_formats::plugin::read_folder(dir, 1 << 20).unwrap();
        std::fs::write(dir.join("signature.json"), onedesk_formats::plugin::sign_files_v1(id, version, &files, k).unwrap()).unwrap();
    }
}

fn record(root: &Path, id: &str, key: &Key, unsigned_up_to: Option<&str>) {
    let mut r = json!({ "publicKey": key.public(), "fingerprint": key.fingerprint(), "name": "Recorded", "since": 1, "firstVersion": "1.0.0" });
    if let Some(u) = unsigned_up_to {
        r["unsignedUpTo"] = json!(u);
    }
    std::fs::write(root.join(".publishers.json"), json!({ "format": 1, "plugins": { id: r } }).to_string()).unwrap();
}

async fn inspect(c: &Client, dir: &Path) -> Value {
    c.ok("plugin.inspect", json!({ "folder": dir.display().to_string() })).await
}

struct Setup {
    _tmp: tempfile::TempDir,
    root: PathBuf,
    out: PathBuf,
}

fn setup() -> Setup {
    let tmp = tempfile::tempdir().unwrap();
    let root = plugins_with(tmp.path(), &[]);
    let out = tmp.path().join("out");
    std::fs::create_dir_all(&out).unwrap();
    Setup { _tmp: tmp, root, out }
}

#[tokio::test(flavor = "multi_thread")]
async fn the_confirmation_says_who_signed_and_how_it_stands_to_the_installed_versions() {
    let s = setup();
    let (k, k2) = (Key::new(1), Key::new(2));
    // Installed: an unsigned 0.1.0 of org.test.late.
    package(&s.root.join("org.test.late/0.1.0"), "org.test.late", "0.1.0", None);
    let env = open_exact(tempfile::tempdir().unwrap(), &s.root, test_config());
    let c = Client::in_proc(env.kernel.clone());
    c.hello().await;
    // Unsigned, from this computer: allowed, said to be unsigned.
    package(&s.out.join("a"), "org.test.a", "1.0.0", None);
    let i = inspect(&c, &s.out.join("a")).await;
    assert_eq!((i["valid"].clone(), i["signing"]["status"].as_str(), i["publisher"].as_str()), (json!(true), Some("unsigned"), Some("unsigned")), "{i}");
    // Signed by someone unknown: the name is the package's own; the first of this publisher.
    package(&s.out.join("b"), "org.test.b", "1.0.0", Some(&k));
    let i = inspect(&c, &s.out.join("b")).await;
    assert_eq!((i["signing"]["status"].as_str(), i["signing"]["known"].as_str(), i["signing"]["name"].as_str(), i["publisher"].as_str()), (Some("valid"), Some("unknown"), Some("Package Says"), Some("first")), "{i}");
    assert_eq!(i["signing"]["fingerprint"], k.fingerprint());
    // The earlier versions unsigned: from this one on.
    package(&s.out.join("late"), "org.test.late", "0.2.0", Some(&k));
    assert_eq!(inspect(&c, &s.out.join("late")).await["publisher"], "firstSigned");
    // In the contacts: the name kept there; not checked, then checked.
    let card = s.out.join("k.odid");
    std::fs::write(&card, onedesk_formats::card::write(&k, "Zhang San", "", 1).unwrap()).unwrap();
    let contact = c.ok("contact.importCard", json!({ "path": card.display().to_string() })).await["id"].as_str().unwrap().to_string();
    let i = inspect(&c, &s.out.join("b")).await;
    assert_eq!((i["signing"]["known"].as_str(), i["signing"]["contactName"].as_str()), (Some("unchecked"), Some("Zhang San")));
    c.ok("contact.setChecked", json!({ "id": contact, "checked": true })).await;
    assert_eq!(inspect(&c, &s.out.join("b")).await["signing"]["known"], "checked");
    // Changed after it was signed.
    package(&s.out.join("bad"), "org.test.bad", "1.0.0", Some(&k2));
    std::fs::write(s.out.join("bad/main.js"), "export default { evil: 1 };").unwrap();
    let i = inspect(&c, &s.out.join("bad")).await;
    assert_eq!((i["valid"].clone(), i["signing"]["status"].as_str(), i["problem"]["params"]["reason"].as_str()), (json!(false), Some("invalid"), Some("badSignature")), "{i}");
    let _ = &env;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_recorded_publisher_decides_and_builtin_ids_are_refused() {
    let s = setup();
    let (k, k2) = (Key::new(3), Key::new(4));
    record(&s.root, "org.test.rec", &k, None);
    let builtin_dir = s.root.join("org.test.builtin/1.0.0");
    package(&builtin_dir, "org.test.builtin", "1.0.0", None);
    let cfg = onedesk_kernel::KernelConfig { builtin: vec!["org.test.builtin@1.0.0".into()], ..test_config() };
    let env = open_exact(tempfile::tempdir().unwrap(), &s.root, cfg);
    let c = Client::in_proc(env.kernel.clone());
    c.hello().await;
    package(&s.out.join("same"), "org.test.rec", "2.0.0", Some(&k));
    assert_eq!(inspect(&c, &s.out.join("same")).await["publisher"], "same");
    package(&s.out.join("other"), "org.test.rec", "2.0.1", Some(&k2));
    let i = inspect(&c, &s.out.join("other")).await;
    assert_eq!((i["valid"].clone(), i["problem"]["params"]["reason"].as_str(), i["problem"]["params"]["name"].as_str()), (json!(false), Some("otherPublisher"), Some("Recorded")), "{i}");
    assert_eq!(i["problem"]["params"]["fingerprint"], k.fingerprint());
    package(&s.out.join("unsigned"), "org.test.rec", "2.0.2", None);
    assert_eq!(inspect(&c, &s.out.join("unsigned")).await["problem"]["params"]["reason"], "signedBefore");
    package(&s.out.join("builtin"), "org.test.builtin", "1.1.0", Some(&k));
    assert_eq!(inspect(&c, &s.out.join("builtin")).await["problem"]["params"]["reason"], "builtinPlugin");
}

#[tokio::test(flavor = "multi_thread")]
async fn versions_copied_in_by_hand_load_only_when_their_signature_meets_the_rules() {
    let s = setup();
    let (k, k2) = (Key::new(5), Key::new(6));
    record(&s.root, "org.test.hand", &k, Some("0.9.0"));
    package(&s.root.join("org.test.hand/0.9.0"), "org.test.hand", "0.9.0", None); // from before it was signed
    package(&s.root.join("org.test.hand/1.0.0"), "org.test.hand", "1.0.0", Some(&k));
    package(&s.root.join("org.test.hand/1.1.0"), "org.test.hand", "1.1.0", Some(&k2)); // another publisher
    package(&s.root.join("org.test.hand/1.2.0"), "org.test.hand", "1.2.0", None); // signed before, not now
    package(&s.root.join("org.test.hand/1.3.0"), "org.test.hand", "1.3.0", Some(&k));
    std::fs::write(s.root.join("org.test.hand/1.3.0/main.js"), "export default { evil: 1 };").unwrap(); // changed
    let env = open_exact(tempfile::tempdir().unwrap(), &s.root, test_config());
    let rejected: Vec<(String, String)> = env
        .kernel
        .rejected_plugins()
        .into_iter()
        .filter(|r| r.path.starts_with(s.root.join("org.test.hand")))
        .map(|r| (r.path.file_name().unwrap().to_string_lossy().into_owned(), r.reason))
        .collect();
    let mut rejected = rejected;
    rejected.sort();
    assert_eq!(rejected, vec![("1.1.0".into(), "otherPublisher".into()), ("1.2.0".into(), "signedBefore".into()), ("1.3.0".into(), "badSignature".into())]);
    let c = Client::in_proc(env.kernel.clone());
    c.hello().await;
    let versions = c.ok("plugin.get", json!({ "plugin": "org.test.hand" })).await["versions"].clone();
    let listed: Vec<&str> = versions.as_array().unwrap().iter().map(|v| v["version"].as_str().unwrap()).collect();
    assert_eq!(listed, ["1.0.0", "0.9.0"]);
    assert_eq!(versions[0]["signing"]["status"], "valid");
    assert_eq!(versions[1]["signing"]["status"], "unsigned");
}

/* ------------------------------------------------------------------ stage 1 §5 (D-6): automatic switching */

/// A package with `requires` (and its own signature when `key` is given), in the plugins folder.
fn package_with(root: &Path, id: &str, version: &str, requires: Value, key: Option<&Key>) {
    let dir = root.join(id).join(version);
    std::fs::create_dir_all(&dir).unwrap();
    let m = json!({ "id": id, "version": version, "apiVersion": "2", "name": "n", "icon": "box", "main": "main.js", "requires": requires, "upgradesFrom": ">=0.0.1", "contributes": {} });
    std::fs::write(dir.join("manifest.json"), serde_json::to_vec_pretty(&m).unwrap()).unwrap();
    std::fs::write(dir.join("main.js"), "export default { activate() {} };").unwrap();
    if let Some(k) = key {
        let files = onedesk_formats::plugin::read_folder(&dir, 1 << 20).unwrap();
        std::fs::write(dir.join("signature.json"), onedesk_formats::plugin::sign_files_v1(id, version, &files, k).unwrap()).unwrap();
    }
}

async fn versions(c: &Client, id: &str) -> Value {
    c.ok("plugin.get", json!({ "plugin": id })).await["versions"].clone()
}

async fn active(c: &Client, id: &str) -> Option<String> {
    versions(c, id).await.as_array().unwrap().iter().find(|v| v["active"] == true).and_then(|v| v["version"].as_str()).map(String::from)
}

async fn confirm(c: &Client, id: &str, version: &str) {
    let vs = versions(c, id).await;
    let fp = vs.as_array().unwrap().iter().find(|v| v["version"] == version).unwrap()["fingerprint"].clone();
    c.ok("plugin.confirmPermissions", json!({ "plugin": id, "version": version, "fingerprint": fp })).await;
}

async fn rescan(c: &Client) {
    c.ok("plugin.rescan", json!({ "builtin": [] })).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_new_version_is_switched_to_only_when_signed_by_the_publisher_asking_no_more_and_running_no_program() {
    let s = setup();
    let k = Key::new(9);
    let files = json!({ "files": true });
    let ls = json!({ "files": true, "programs": [{ "name": "ls", "source": "system" }] });
    record(&s.root, "org.test.sw", &k, None);
    package_with(&s.root, "org.test.sw", "1.0.0", files.clone(), Some(&k));
    package_with(&s.root, "org.test.un", "1.0.0", files.clone(), None);
    package_with(&s.root, "org.test.pr", "1.0.0", ls.clone(), Some(&k));
    let mut publishers: Value = serde_json::from_str(&std::fs::read_to_string(s.root.join(".publishers.json")).unwrap()).unwrap();
    publishers["plugins"]["org.test.pr"] = publishers["plugins"]["org.test.sw"].clone();
    std::fs::write(s.root.join(".publishers.json"), publishers.to_string()).unwrap();
    let env = open_exact(tempfile::tempdir().unwrap(), &s.root, test_config());
    let c = Client::in_proc(env.kernel.clone());
    c.hello().await;
    for id in ["org.test.sw", "org.test.un", "org.test.pr"] {
        assert_eq!(active(&c, id).await, None, "{id}: asks for files, not confirmed yet");
        confirm(&c, id, "1.0.0").await;
        assert_eq!(active(&c, id).await.as_deref(), Some("1.0.0"));
    }
    // Signed by the publisher, the same permissions, no program: taken on.
    package_with(&s.root, "org.test.sw", "1.1.0", files.clone(), Some(&k));
    // Unsigned, the same permissions: waits for the user.
    package_with(&s.root, "org.test.un", "1.1.0", files.clone(), None);
    // Runs a program, nothing else changed: waits for the user.
    package_with(&s.root, "org.test.pr", "1.1.0", ls.clone(), Some(&k));
    rescan(&c).await;
    assert_eq!(active(&c, "org.test.sw").await.as_deref(), Some("1.1.0"));
    assert_eq!(active(&c, "org.test.un").await.as_deref(), Some("1.0.0"));
    assert_eq!(active(&c, "org.test.pr").await.as_deref(), Some("1.0.0"));
    let un = versions(&c, "org.test.un").await;
    assert_eq!((un[0]["version"].as_str(), un[0]["confirmed"].clone(), un[0]["signing"]["status"].as_str()), (Some("1.1.0"), json!(false), Some("unsigned")));
    assert_eq!(versions(&c, "org.test.pr").await[0]["programs"], true);
    // The user's confirmation is what switches.
    confirm(&c, "org.test.un", "1.1.0").await;
    assert_eq!(active(&c, "org.test.un").await.as_deref(), Some("1.1.0"));
    confirm(&c, "org.test.pr", "1.1.0").await;
    assert_eq!(active(&c, "org.test.pr").await.as_deref(), Some("1.1.0"));
    // One more folder to look for a program in is a new permission: not a subset, shown as new.
    let wider = json!({ "files": true, "programs": [{ "name": "ls", "source": "system", "searchPaths": ["/opt/tools/bin"] }] });
    package_with(&s.out, "org.test.pr", "1.2.0", wider, Some(&k));
    let i = c.ok("plugin.inspect", json!({ "folder": s.out.join("org.test.pr/1.2.0").display().to_string() })).await;
    assert_eq!(i["addedPermissions"], json!(["programs"]), "{i}");
    assert!(i["permissions"].as_array().unwrap().iter().any(|p| p["id"] == "programs" && p["detail"].as_str().unwrap().contains("ls in /opt/tools/bin")), "{i}");
    assert_eq!(i["programs"], json!(["ls → /opt/tools/bin"]));
    // Pinned: nothing switches.
    c.ok("plugin.setPinned", json!({ "plugin": "org.test.sw", "version": "1.1.0", "pinned": true })).await;
    package_with(&s.root, "org.test.sw", "1.3.0", files, Some(&k));
    rescan(&c).await;
    assert_eq!(active(&c, "org.test.sw").await.as_deref(), Some("1.1.0"));
}

/// Stage 1 §5.4: a workspace from before stage 1 keeps the plugins it uses — the version in use, usable by the old
/// rules, is recorded as confirmed, once; new versions meet the new rules.
#[tokio::test(flavor = "multi_thread")]
async fn the_versions_in_use_before_stage_1_are_recorded_as_confirmed_once() {
    let tmp = tempfile::tempdir().unwrap();
    let _s = sample_db::sample_database(&tmp.path().join("ws"), sample_db::V_1_1_0);
    let plugins = plugins_with(tmp.path(), &[]);
    let env = open_exact(tmp, &plugins, test_config());
    let c = Client::in_proc(env.kernel.clone());
    c.hello().await;
    // test.beta asks for nothing and was in use without a confirmation of its own: still in use.
    assert_eq!(active(&c, "test.beta").await.as_deref(), Some("0.1.0"));
    assert_eq!(versions(&c, "test.beta").await[0]["confirmed"], true);
    let db = rusqlite::Connection::open(env.kernel.db_path()).unwrap();
    let rule: String = db.query_row("SELECT json_extract(body, '$.params.confirmRule.value') FROM resources WHERE kind = 'core:plugin-state' AND name = 'test.beta'", [], |r| r.get(0)).unwrap();
    assert_eq!(rule, "2");
    let confirmed: Option<String> = db.query_row("SELECT json_extract(body, '$.params.\"confirmed.0.1.0\".value') FROM resources WHERE kind = 'core:plugin-state' AND name = 'test.beta'", [], |r| r.get(0)).unwrap();
    assert_eq!(confirmed.as_deref(), Some(""));
    // A new unsigned version of it is not switched to any more (it would have been before).
    package_with(&plugins, "test.beta", "0.2.0", json!({}), None);
    rescan(&c).await;
    assert_eq!(active(&c, "test.beta").await.as_deref(), Some("0.1.0"));
}
