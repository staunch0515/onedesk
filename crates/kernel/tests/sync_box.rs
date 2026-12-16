//! Stage 5 §21 (同-23 to 同-28, 同-40, 同-43): copies of one person's workspace through a sync box. The box here is a
//! folder the test reads and writes itself (the app's goes through a plugin, stage 5 §7.3), and it can be made to
//! behave like a cloud drive: new files seen late, conflict copies, stray `._` files, half-written files.
#![cfg(feature = "sync")]

mod common;
#[path = "common/devices.rs"]
mod devices;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use common::*;
use devices::{assert_pair, assert_same, make, Device};
use onedesk_kernel::person::Store as People;
use onedesk_kernel::secrets::SecretStoreHandle;
use onedesk_kernel::sync::{BoxStore, Fut};
use serde_json::{json, Value};

/* ------------------------------------------------------------------ a box in a folder */

/// A sync box in a folder. `late`: a new file shows in listings only after that many more listings (a cloud drive
/// that is slow to tell); `litter`: every write also leaves a conflict copy and a `._` file beside it.
pub struct FolderBox {
    pub dir: PathBuf,
    late: usize,
    litter: bool,
    unseen: Mutex<BTreeMap<String, usize>>,
}

impl FolderBox {
    pub fn new(dir: &Path) -> Arc<FolderBox> {
        std::fs::create_dir_all(dir).unwrap();
        Arc::new(FolderBox { dir: dir.to_path_buf(), late: 0, litter: false, unseen: Mutex::new(BTreeMap::new()) })
    }

    pub fn cloudy(dir: &Path, late: usize) -> Arc<FolderBox> {
        std::fs::create_dir_all(dir).unwrap();
        Arc::new(FolderBox { dir: dir.to_path_buf(), late, litter: true, unseen: Mutex::new(BTreeMap::new()) })
    }

    fn all(&self) -> Vec<String> {
        fn walk(root: &Path, dir: &Path, out: &mut Vec<String>) {
            for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
                let p = e.path();
                if p.is_dir() {
                    walk(root, &p, out);
                } else {
                    out.push(p.strip_prefix(root).unwrap().to_string_lossy().replace('\\', "/"));
                }
            }
        }
        let mut v = Vec::new();
        walk(&self.dir, &self.dir, &mut v);
        v.sort();
        v
    }

    /// Every byte in the box, for looking for plain text.
    pub fn bytes(&self) -> Vec<(String, Vec<u8>)> {
        self.all().into_iter().map(|n| (n.clone(), std::fs::read(self.dir.join(&n)).unwrap())).collect()
    }
}

impl BoxStore for FolderBox {
    fn list<'a>(&'a self, prefix: &'a str) -> Fut<'a, Vec<String>> {
        Box::pin(async move {
            let mut unseen = self.unseen.lock().unwrap();
            let mut out = Vec::new();
            for n in self.all() {
                if !n.starts_with(prefix) {
                    continue;
                }
                if let Some(left) = unseen.get_mut(&n) {
                    if *left > 0 {
                        *left -= 1;
                        continue;
                    }
                }
                out.push(n);
            }
            Ok(out)
        })
    }

    fn read<'a>(&'a self, name: &'a str) -> Fut<'a, Option<Vec<u8>>> {
        Box::pin(async move { Ok(std::fs::read(self.dir.join(name)).ok()) })
    }

    fn write<'a>(&'a self, name: &'a str, bytes: Vec<u8>) -> Fut<'a, bool> {
        Box::pin(async move {
            let path = self.dir.join(name);
            if path.exists() {
                return Ok(false);
            }
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            let tmp = path.with_file_name(format!(".tmp-{}", rand_hex()));
            std::fs::write(&tmp, &bytes).unwrap();
            std::fs::rename(&tmp, &path).unwrap();
            if self.late > 0 {
                self.unseen.lock().unwrap().insert(name.to_string(), self.late);
            }
            if self.litter {
                let base = path.file_name().unwrap().to_string_lossy().to_string();
                std::fs::write(path.with_file_name(format!("{base} (1)")), b"conflict copy").unwrap();
                std::fs::write(path.with_file_name(format!("._{base}")), b"apple double").unwrap();
                std::fs::write(path.with_file_name(format!(".tmp-{}", rand_hex())), &bytes[..bytes.len() / 2]).unwrap();
            }
            Ok(true)
        })
    }

    fn replace<'a>(&'a self, name: &'a str, bytes: Vec<u8>) -> Fut<'a, ()> {
        Box::pin(async move {
            let path = self.dir.join(name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            let tmp = path.with_file_name(format!(".tmp-{}", rand_hex()));
            std::fs::write(&tmp, &bytes).unwrap();
            std::fs::rename(&tmp, &path).unwrap();
            Ok(())
        })
    }

    fn remove<'a>(&'a self, name: &'a str) -> Fut<'a, ()> {
        Box::pin(async move {
            let _ = std::fs::remove_file(self.dir.join(name));
            Ok(())
        })
    }
}

fn rand_hex() -> String {
    let mut b = [0u8; 6];
    getrandom::fill(&mut b).unwrap();
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/* ------------------------------------------------------------------ one person's devices */

/// The devices of one person: each a copy of one workspace (made on the first, copied), each with its own keychain
/// and device key, all in the person's card.
pub struct Person {
    pub ds: Vec<Device>,
    pub plugins: PathBuf,
    /// The first device's identity folder and keychain (to admit more devices).
    first: (PathBuf, SecretStoreHandle),
    secrets: Vec<SecretStoreHandle>,
}

fn people(dir: &Path, secrets: &SecretStoreHandle) -> People {
    People::new(dir.to_path_buf(), secrets.clone())
}

/// A device of the person: its identity folder made by recovering with the first device's code (the way 身-6 step 4
/// does it), then every device's card merged on every device.
fn admit(first: &(PathBuf, SecretStoreHandle), dir: &Path, secrets: &SecretStoreHandle, name: &str) {
    let a = people(&first.0, &first.1);
    let code = a.recovery_code(None).unwrap().join(" ");
    let card = a.me().unwrap();
    let b = people(dir, secrets);
    let joined = b.recovery_join(&code, Some(&card), false, name).unwrap();
    a.merge_own(&joined).unwrap();
}

/// 8-0 §14 step 6: `n` devices of one person, the second and later logged in with a OneDesk from before 8-0 (no
/// receiving key of the new lock in their certificates; the first holds the root and has it).
pub async fn person_partly_old(n: usize) -> Person {
    use onedesk_formats::doc::Doc;
    use onedesk_formats::identity::{PairRequest, PAIR};
    let (ds, plugins) = devices::devices(n).await;
    let mut secrets = Vec::new();
    let first_dir = ds[0].env.tmp.path().join("identity");
    let first_s = ds[0].kernel().secrets_for_test();
    let a = people(&first_dir, &first_s);
    a.create("Me", "", "d0", None, &[]).unwrap();
    secrets.push(first_s.clone());
    for (i, d) in ds.iter().enumerate().skip(1) {
        let s = d.kernel().secrets_for_test();
        let b = people(&d.env.tmp.path().join("identity"), &s);
        let (req, check) = b.pair_request("K7Q2M4XH", &format!("d{i}")).unwrap();
        let mut r: PairRequest = req.body().unwrap();
        r.box_keys.clear();
        let req = Doc::make(&r, PAIR, &b.device_signer().unwrap()).unwrap();
        a.admit(&req, &check).unwrap();
        secrets.push(s);
    }
    let all = a.me().unwrap();
    for d in &ds[1..] {
        people(&d.env.tmp.path().join("identity"), &d.kernel().secrets_for_test()).join_with_card(&all).unwrap();
    }
    Person { ds, plugins, first: (first_dir, first_s), secrets }
}

/// `n` devices of one person sharing a copy of one workspace (stage 4's harness, plus identities).
pub async fn person(n: usize) -> Person {
    let (ds, plugins) = devices::devices(n).await;
    let mut secrets = Vec::new();
    let mut first = None;
    for (i, d) in ds.iter().enumerate() {
        let dir = d.env.tmp.path().join("identity");
        let s = d.kernel().secrets_for_test();
        if i == 0 {
            people(&dir, &s).create("Me", "", "d0", None, &[]).unwrap();
            first = Some((dir.clone(), s.clone()));
        } else {
            admit(first.as_ref().unwrap(), &dir, &s, &format!("d{i}"));
        }
        secrets.push(s);
    }
    let first = first.unwrap();
    // Every device knows every other (the cards merged).
    let all = people(&first.0, &first.1).me().unwrap();
    for d in &ds[1..] {
        let s = d.kernel().secrets_for_test();
        people(&d.env.tmp.path().join("identity"), &s).merge_own(&all).unwrap();
    }
    Person { ds, plugins, first, secrets }
}

impl Person {
    /// A new device of this person, waiting to join (an empty workspace folder marked `joining`).
    pub async fn new_device(&mut self, name: &str) -> Device {
        let tmp = tempfile::tempdir().unwrap();
        let ws = tmp.path().join("ws");
        std::fs::create_dir_all(&ws).unwrap();
        std::fs::write(ws.join("workspace.json"), serde_json::to_vec(&json!({ "id": "joining-copy", "name": "Work", "joining": true })).unwrap()).unwrap();
        let (h, _) = SecretStoreHandle::memory();
        let mut cfg = config_for(&self.plugins);
        cfg.secrets = h.clone();
        admit(&self.first, &tmp.path().join("identity"), &h, name);
        let all = people(&self.first.0, &self.first.1).me().unwrap();
        for d in &self.ds {
            people(&d.env.tmp.path().join("identity"), &d.kernel().secrets_for_test()).merge_own(&all).unwrap();
        }
        let env = open_with(tmp, &self.plugins, cfg);
        let c = Client::in_proc(env.kernel.clone());
        c.hello().await;
        self.secrets.push(h);
        Device { env, c, name: name.into() }
    }
}

impl Person {
    /// A new computer of nobody yet, waiting to join (stage 5 §27: it logs in through the box).
    pub async fn bare_device(&mut self) -> Device {
        let tmp = tempfile::tempdir().unwrap();
        let ws = tmp.path().join("ws");
        std::fs::create_dir_all(&ws).unwrap();
        std::fs::write(ws.join("workspace.json"), serde_json::to_vec(&json!({ "id": "joining-copy", "name": "Work", "joining": true })).unwrap()).unwrap();
        let (h, _) = SecretStoreHandle::memory();
        let mut cfg = config_for(&self.plugins);
        cfg.secrets = h.clone();
        let env = open_with(tmp, &self.plugins, cfg);
        let c = Client::in_proc(env.kernel.clone());
        c.hello().await;
        self.secrets.push(h);
        Device { env, c, name: "new".into() }
    }

    /// The first device's recovery code (what is on the person's recovery card).
    pub fn recovery_code(&self) -> String {
        people(&self.first.0, &self.first.1).recovery_code(None).unwrap().join(" ")
    }
}

/// Opens a device's workspace again (after it took another workspace's id).
pub async fn reopen(d: Device, plugins: &Path) -> Device {
    let Device { env, c, name } = d;
    drop(c);
    let secrets = env.kernel.secrets_for_test();
    let Env { tmp, kernel } = env;
    kernel.shutdown();
    drop(kernel);
    let mut cfg = config_for(plugins);
    cfg.secrets = secrets;
    let env = open_with(tmp, plugins, cfg);
    let c = Client::in_proc(env.kernel.clone());
    c.hello().await;
    Device { env, c, name }
}

async fn round(d: &Device, b: &FolderBox) -> Value {
    d.kernel().sync_round(b).await.unwrap()
}

/// Rounds on every device until a whole pass moves nothing.
async fn settle(ds: &[&Device], b: &FolderBox) {
    for _ in 0..30 {
        let mut moved = 0;
        for d in ds {
            let r = round(d, b).await;
            moved += r["sent"].as_u64().unwrap() + r["taken"].as_u64().unwrap();
        }
        if moved == 0 {
            // Once more each, so every `seen` is written after everything was taken.
            for d in ds {
                round(d, b).await;
            }
            return;
        }
    }
    panic!("the copies never settled through the box");
}

fn text(d: &Device, id: &str) -> Option<String> {
    d.db().query_row("SELECT json_extract(body, '$.text') FROM resources WHERE id = ?1", [id], |r| r.get(0)).ok()
}

/* ------------------------------------------------------------------ the tests */

#[tokio::test(flavor = "multi_thread")]
async fn two_copies_go_through_the_box_and_check_each_other() {
    let p = person(2).await;
    let (a, b) = (&p.ds[0], &p.ds[1]);
    let tmp = tempfile::tempdir().unwrap();
    let bx = FolderBox::new(&tmp.path().join("box"));
    let setup = a.kernel().sync_setup(&*bx, "box-resource").await.unwrap();
    assert!(setup["units"].as_u64().unwrap() >= 1, "{setup}");
    // The other copy has this workspace already: it simply uses the box.
    let used = b.kernel().sync_setup(&*bx, "box-resource").await.unwrap();
    assert_eq!(used["attached"], true, "{used}");
    let book = make(&a.c, "book", "Book", None).await;
    let page = make(&a.c, "page", "Page", Some(&book)).await;
    a.c.ok("page.save", json!({ "target": format!("resource:{page}"), "changes": { "body.text": "hello from a" } })).await;
    settle(&[a, b], &bx).await;
    assert_eq!(text(b, &page).as_deref(), Some("hello from a"));
    b.c.ok("page.save", json!({ "target": format!("resource:{page}"), "changes": { "name": "Renamed on b" } })).await;
    settle(&[a, b], &bx).await;
    let name: String = a.db().query_row("SELECT name FROM resources WHERE id = ?1", [&page], |r| r.get(0)).unwrap();
    assert_eq!(name, "Renamed on b");
    assert_same(&p.ds);
    // The self-check found nothing, and each copy wrote one.
    for d in [a, b] {
        let mismatches: i64 = d.db().query_row("SELECT count(*) FROM unit_sync WHERE mismatch IS NOT NULL", [], |r| r.get(0)).unwrap();
        assert_eq!(mismatches, 0);
        let checked: i64 = d.db().query_row("SELECT count(*) FROM unit_sync WHERE digest IS NOT NULL", [], |r| r.get(0)).unwrap();
        assert!(checked >= 2, "the workspace and the book");
    }
    // Nothing in the box says what is in it.
    for (name, bytes) in bx.bytes() {
        for secret in ["hello from a", "Renamed on b", "Book"] {
            assert!(!bytes.windows(secret.len()).any(|w| w == secret.as_bytes()), "{secret} in {name}");
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_new_device_joins_from_the_snapshots_and_ends_the_same() {
    let mut p = person(1).await;
    let tmp = tempfile::tempdir().unwrap();
    let bx = FolderBox::new(&tmp.path().join("box"));
    let book = make(&p.ds[0].c, "book", "Book", None).await;
    let page = make(&p.ds[0].c, "page", "Page", Some(&book)).await;
    p.ds[0].c.ok("page.save", json!({ "target": format!("resource:{page}"), "changes": { "body.text": "before the box" } })).await;
    p.ds[0].kernel().sync_setup(&*bx, "box-resource").await.unwrap();
    // Changed after the box was set up: in a segment, not in the snapshot.
    p.ds[0].c.ok("page.save", json!({ "target": format!("resource:{page}"), "changes": { "body.text": "after the box" } })).await;
    round(&p.ds[0], &bx).await;
    let c = p.new_device("d-new").await;
    // No key for it yet: it waits (and takes the workspace's id first).
    assert!(c.kernel().sync_adopt(&*bx).await.unwrap(), "it takes the box's workspace id");
    let c = reopen(c, &p.plugins.clone()).await;
    let r = c.kernel().sync_join(&*bx).await.unwrap();
    assert_eq!(r["waiting"], "key", "{r}");
    // The first device sees the new one in the card and gives it the keys in its next round.
    round(&p.ds[0], &bx).await;
    let r = c.kernel().sync_join(&*bx).await.unwrap();
    assert_eq!(r["joined"], true, "{r}");
    settle(&[&p.ds[0], &c], &bx).await;
    assert_eq!(text(&c, &page).as_deref(), Some("after the box"));
    assert_pair(&p.ds[0], &c);
    // It made none of a new workspace's own resources: one root environment, one root configuration.
    let envs: i64 = c.db().query_row("SELECT count(*) FROM resources WHERE kind = 'core:env' AND parent_id IS NULL", [], |r| r.get(0)).unwrap();
    assert_eq!(envs, 1);
    // And it goes on like any copy.
    c.c.ok("page.save", json!({ "target": format!("resource:{page}"), "changes": { "body.text": "from the new one" } })).await;
    settle(&[&p.ds[0], &c], &bx).await;
    assert_eq!(text(&p.ds[0], &page).as_deref(), Some("from the new one"));
    assert_pair(&p.ds[0], &c);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_cloudy_box_with_late_files_and_litter_still_ends_the_same() {
    let p = person(3).await;
    let tmp = tempfile::tempdir().unwrap();
    let bx = FolderBox::cloudy(&tmp.path().join("box"), 2);
    p.ds[0].kernel().sync_setup(&*bx, "box-resource").await.unwrap();
    for d in &p.ds[1..] {
        d.kernel().sync_setup(&*bx, "box-resource").await.unwrap();
    }
    let book = make(&p.ds[0].c, "book", "Book", None).await;
    let mut pages = Vec::new();
    for (i, d) in p.ds.iter().enumerate() {
        pages.push(make(&d.c, "page", &format!("P{i}"), None).await);
    }
    for (i, d) in p.ds.iter().enumerate() {
        round(d, &bx).await;
        d.c.ok("page.save", json!({ "target": format!("resource:{}", pages[i]), "changes": { "body.text": format!("text {i}") } })).await;
    }
    let all: Vec<&Device> = p.ds.iter().collect();
    settle(&all, &bx).await;
    assert_same(&p.ds);
    let _ = book;
}

/// The app's own plugin that keeps a sync box in a folder (found by what it implements, the kernel's tests name no
/// plugin), put into a test plugins folder: (its id, its box kind).
fn with_folder_plugin(plugins: &Path) -> (String, String) {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../plugins");
    for e in std::fs::read_dir(&root).unwrap().flatten() {
        let Ok(m) = std::fs::read(e.path().join("manifest.json")) else { continue };
        let m: Value = serde_json::from_slice(&m).unwrap();
        let Some(kind) = m["implements"]["onedesk.store/1"]["kind"].as_str() else { continue };
        if m["requires"]["files"] != true {
            continue;
        }
        let id = m["id"].as_str().unwrap().to_string();
        let to = plugins.join(&id).join(m["version"].as_str().unwrap());
        copy_dir(&e.path(), &to);
        return (id.clone(), format!("{id}:{kind}"));
    }
    panic!("no plugin keeps a sync box in a folder");
}

#[tokio::test(flavor = "multi_thread")]
async fn two_computers_through_the_folder_box_plugin_from_new() {
    // The box is a resource made from "new" (原-19), kept by the folder plugin in a folder granted to it.
    let p = person(1).await;
    let (plugin, kind) = with_folder_plugin(&p.plugins);
    let mut p = p;
    let a = reopen(p.ds.remove(0), &p.plugins.clone()).await;
    let tmp = tempfile::tempdir().unwrap();
    let folder = std::fs::canonicalize(tmp.path()).unwrap().join("OneDesk box");
    std::fs::create_dir_all(&folder).unwrap();
    let made = a.c.ok("page.save", json!({ "target": format!("new:{kind}"), "changes": { "name": "My box" } })).await;
    let box_id = made["page"]["resourceId"].as_str().unwrap().to_string();
    a.c.ok("plugin.grantFolder", json!({ "plugin": plugin, "path": folder.display().to_string() })).await;
    a.c.ok("page.save", json!({ "target": format!("resource:{box_id}"), "changes": { "body.folder": folder.display().to_string() } })).await;
    let page = make(&a.c, "page", "Through the plugin", None).await;
    let r = a.kernel().sync_setup_box(&box_id).await.unwrap();
    assert!(r["units"].as_u64().unwrap() >= 1, "{r}");
    assert!(folder.join("box.json").exists() && folder.join("tips").is_dir());
    // The other computer: same person, an empty workspace waiting to join, the same folder.
    p.ds.push(a);
    let c = p.new_device("laptop").await;
    // The interface keeps its settings as soon as it opens the waiting workspace; that must not stop the join.
    c.c.ok("workspace.setConfig", json!({ "name": "ui.language", "value": "en-US" })).await;
    c.c.ok("plugin.grantFolder", json!({ "plugin": plugin, "path": folder.display().to_string() })).await;
    // It has no box resource yet: the folder plugin is asked with the box's kind; the box's own resource comes with
    // the workspace.
    let r = c.kernel().sync_join_kind(&kind).await.unwrap();
    assert_eq!(r["reopen"], true, "{r}");
    let c = reopen(c, &p.plugins.clone()).await;
    round(&p.ds[0], &FolderBox::new(&folder)).await;
    let r = c.kernel().sync_join_kind(&kind).await.unwrap();
    assert_eq!(r["joined"], true, "{r}");
    // The box's resource is the one the first computer made (its folder is the one given here).
    let used: String = c.db().query_row("SELECT value FROM meta WHERE key = 'sync.box'", [], |r| r.get(0)).unwrap();
    assert_eq!(used, box_id);
    let name: Option<String> = c.db().query_row("SELECT name FROM resources WHERE id = ?1", [&page], |r| r.get(0)).ok();
    assert_eq!(name.as_deref(), Some("Through the plugin"));
    // From now on a round goes through the plugin on both.
    c.c.ok("page.save", json!({ "target": format!("resource:{page}"), "changes": { "body.text": "from the laptop" } })).await;
    c.kernel().sync_now().await.unwrap();
    p.ds[0].kernel().sync_now().await.unwrap();
    assert_eq!(text(&p.ds[0], &page).as_deref(), Some("from the laptop"));
}

fn segments(b: &FolderBox) -> usize {
    b.bytes().iter().filter(|(n, _)| n.contains("/log/") && !n.contains("._") && !n.contains(".tmp-") && !n.contains(" (")).count()
}

#[tokio::test(flavor = "multi_thread")]
async fn what_every_copy_has_is_cleaned_away_and_a_late_copy_starts_from_a_snapshot() {
    // Stage 5 §9.2, §10 (同-26).
    let mut p = person(2).await;
    let tmp = tempfile::tempdir().unwrap();
    let bx = FolderBox::new(&tmp.path().join("box"));
    for d in &p.ds {
        d.kernel().sync_setup(&*bx, "box-resource").await.unwrap();
    }
    let page = make(&p.ds[0].c, "page", "Page", None).await;
    for i in 0..30 {
        round(&p.ds[i % 2], &bx).await;
        p.ds[i % 2].c.ok("page.save", json!({ "target": format!("resource:{page}"), "changes": { "body.text": format!("v{i}") } })).await;
        round(&p.ds[i % 2], &bx).await;
    }
    let all: Vec<&Device> = p.ds.iter().collect();
    settle(&all, &bx).await;
    let before = segments(&bx);
    assert!(before > 0);
    // Snapshots are written by the copy that wrote last; then everything every copy has goes.
    for _ in 0..2 {
        for d in &p.ds {
            d.kernel().sync_maintain(&*bx, 90).await.unwrap();
            round(d, &bx).await;
        }
    }
    // Force a snapshot of every unit (the 500-entry mark is far): what is covered and seen by both goes.
    for d in &p.ds {
        let units: Vec<String> = d.db().prepare("SELECT unit FROM unit_sync").unwrap().query_map([], |r| r.get(0)).unwrap().map(Result::unwrap).collect();
        for u in units {
            d.db().execute("UPDATE unit_sync SET snapshot = NULL WHERE unit = ?1", [&u]).unwrap();
        }
    }
    for _ in 0..3 {
        for d in &p.ds {
            round(d, &bx).await;
            d.kernel().sync_maintain(&*bx, 90).await.unwrap();
        }
    }
    let after = segments(&bx);
    assert!(after < before, "segments {before} → {after}");
    let journal: i64 = p.ds[0].db().query_row("SELECT count(*) FROM journal", [], |r| r.get(0)).unwrap();
    let left: Vec<(String, String, i64)> = p.ds[0].db().prepare("SELECT unit, writer, count(*) FROM journal GROUP BY unit, writer").unwrap().query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).unwrap().map(Result::unwrap).collect();
    let snaps: Vec<(String, Option<String>)> = p.ds[0].db().prepare("SELECT unit, snapshot FROM unit_sync").unwrap().query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap().map(Result::unwrap).collect();
    let seen: Vec<(String, String, String, i64)> = p.ds[0].db().prepare("SELECT writer, unit, of_writer, upto FROM peer_seen").unwrap().query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))).unwrap().map(Result::unwrap).collect();
    assert!(journal < 30, "this copy's journal was cleaned too: {journal} {left:?} {snaps:?} {seen:?}");
    assert_same(&p.ds);
    // A new copy joins after the cleaning: from the snapshots.
    let c = p.new_device("late").await;
    assert!(c.kernel().sync_adopt(&*bx).await.unwrap());
    let c = reopen(c, &p.plugins.clone()).await;
    round(&p.ds[0], &bx).await;
    assert_eq!(c.kernel().sync_join(&*bx).await.unwrap()["joined"], true);
    settle(&[&p.ds[0], &p.ds[1], &c], &bx).await;
    assert_eq!(text(&c, &page).as_deref(), Some("v29"));
    assert_pair(&p.ds[0], &c);
    // A copy away "too long" (0 days here) holds nothing back; when it comes back it starts from a snapshot.
    let away = p.ds.remove(1);
    away.c.ok("page.save", json!({ "target": format!("resource:{page}"), "changes": { "name": "Named while away" } })).await;
    for i in 0..5 {
        p.ds[0].c.ok("page.save", json!({ "target": format!("resource:{page}"), "changes": { "body.text": format!("w{i}") } })).await;
        round(&p.ds[0], &bx).await;
        round(&c, &bx).await;
    }
    for d in [&p.ds[0], &c] {
        d.db().execute("UPDATE unit_sync SET snapshot = NULL", []).unwrap();
    }
    for _ in 0..3 {
        for d in [&p.ds[0], &c] {
            round(d, &bx).await;
            d.kernel().sync_maintain(&*bx, 0).await.unwrap();
        }
    }
    // The box says how long is "away" (here 0 days); the copy coming back knows it was away.
    away.kernel().sync_maintain(&*bx, 0).await.unwrap();
    settle(&[&p.ds[0], &c, &away], &bx).await;
    assert_eq!(text(&away, &page).as_deref(), Some("w4"));
    let name: String = p.ds[0].db().query_row("SELECT name FROM resources WHERE id = ?1", [&page], |r| r.get(0)).unwrap();
    assert_eq!(name, "Named while away", "what it did while away still arrives");
    assert_pair(&p.ds[0], &away);
    assert_pair(&p.ds[0], &c);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_revoked_device_is_cut_off_at_what_was_seen_and_cannot_read_what_comes_after() {
    // Stage 5 §10.2 (身-12, 同-27): device 2 is revoked on device 0 (which keeps the root key).
    let p = person(3).await;
    let tmp = tempfile::tempdir().unwrap();
    let bx = FolderBox::new(&tmp.path().join("box"));
    for d in &p.ds {
        d.kernel().sync_setup(&*bx, "box-resource").await.unwrap();
    }
    let page = make(&p.ds[2].c, "page", "From the lost one", None).await;
    let all: Vec<&Device> = p.ds.iter().collect();
    settle(&all, &bx).await;
    let lost = people(&p.ds[2].env.tmp.path().join("identity"), &p.ds[2].kernel().secrets_for_test()).current().unwrap().device.device;
    let keeper = people(&p.first.0, &p.first.1);
    let card = keeper.revoke(&lost, 0, "lost", None).unwrap();
    // The news reaches device 1 (the registry, in the app); the lost device itself does not hear of it.
    people(&p.ds[1].env.tmp.path().join("identity"), &p.ds[1].kernel().secrets_for_test()).merge_own(&card).unwrap();
    round(&p.ds[0], &bx).await;
    round(&p.ds[1], &bx).await;
    // The lost device goes on writing (even with a clock set back): nothing of it is taken any more.
    p.ds[2].c.ok("page.save", json!({ "target": format!("resource:{page}"), "changes": { "body.text": "forged" } })).await;
    round(&p.ds[2], &bx).await;
    p.ds[0].c.ok("page.save", json!({ "target": format!("resource:{page}"), "changes": { "name": "Kept by the others" } })).await;
    settle(&[&p.ds[0], &p.ds[1]], &bx).await;
    for d in &p.ds[..2] {
        assert_ne!(text(d, &page).as_deref(), Some("forged"));
    }
    assert_pair(&p.ds[0], &p.ds[1]);
    // Every unit has a key of a new epoch, and the lost device was not given it.
    let newest = |d: &Device| -> i64 { d.db().query_row("SELECT MAX(epoch) FROM unit_keys", [], |r| r.get(0)).unwrap() };
    round(&p.ds[2], &bx).await;
    assert_eq!(newest(&p.ds[0]), 2);
    assert_eq!(newest(&p.ds[1]), 2);
    assert_eq!(newest(&p.ds[2]), 1, "the lost device has no key of what comes after");
    let name: String = p.ds[2].db().query_row("SELECT name FROM resources WHERE id = ?1", [&page], |r| r.get(0)).unwrap();
    assert_ne!(name, "Kept by the others", "it cannot read what was written after");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_picture_in_a_page_travels_with_it() {
    // Stage 5 §7.1 step 4: the file goes into the box encrypted and comes out checked against its hash.
    let p = person(2).await;
    let tmp = tempfile::tempdir().unwrap();
    let bx = FolderBox::new(&tmp.path().join("box"));
    for d in &p.ds {
        d.kernel().sync_setup(&*bx, "box-resource").await.unwrap();
    }
    let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR".to_vec();
    png.extend(3u32.to_be_bytes());
    png.extend(2u32.to_be_bytes());
    png.extend([8, 6, 0, 0, 0, 42]);
    let info = p.ds[0].c.call_as(Some("t"), "blob.put", json!({ "data": onedesk_kernel::secrets::base64(&png) })).await.unwrap();
    let h = info["blob"].as_str().unwrap().to_string();
    let page = make(&p.ds[0].c, "page", "With a picture", None).await;
    p.ds[0].c.ok("page.save", json!({ "target": format!("resource:{page}"), "changes": { "body.text": format!("look: ![x](blob:{h})") } })).await;
    let all: Vec<&Device> = p.ds.iter().collect();
    settle(&all, &bx).await;
    let file = p.ds[1].kernel().db_path().parent().unwrap().join("blobs");
    let got = walk_find(&file, &h).expect("the picture arrived");
    assert_eq!(std::fs::read(got).unwrap(), png);
    let ty: String = p.ds[1].db().query_row("SELECT type FROM blobs WHERE hash = ?1", [&h], |r| r.get(0)).unwrap();
    assert_eq!(ty, "image/png");
    assert!(!bx.bytes().iter().any(|(_, b)| b.windows(8).any(|w| w == &png[..8])), "not in the clear in the box");
    assert_same(&p.ds);
}

fn walk_find(dir: &Path, name: &str) -> Option<PathBuf> {
    for e in std::fs::read_dir(dir).ok()?.flatten() {
        let p = e.path();
        if p.is_dir() {
            if let Some(f) = walk_find(&p, name) {
                return Some(f);
            }
        } else if p.file_name().is_some_and(|n| n.to_string_lossy().starts_with(name)) {
            return Some(p);
        }
    }
    None
}

#[tokio::test(flavor = "multi_thread")]
async fn a_secret_is_handed_to_one_other_device_and_only_its_name_syncs() {
    // Stage 5 §16 (同-22).
    let p = person(3).await;
    let tmp = tempfile::tempdir().unwrap();
    let bx = FolderBox::new(&tmp.path().join("box"));
    for d in &p.ds {
        d.kernel().sync_setup(&*bx, "box-resource").await.unwrap();
    }
    p.ds[0].c.ok("secrets.set", json!({ "name": "api-token", "value": "s3cr3t-v4lue" })).await;
    let all: Vec<&Device> = p.ds.iter().collect();
    settle(&all, &bx).await;
    // The name went everywhere, the value nowhere.
    for d in &p.ds[1..] {
        let names: i64 = d.db().query_row("SELECT count(*) FROM secret_names WHERE name = 'api-token'", [], |r| r.get(0)).unwrap();
        assert_eq!(names, 1);
        assert!(d.kernel().secrets_for_test().0.get(&format!("{}/api-token", d.kernel().workspace_id())).unwrap().is_none());
    }
    let to = people(&p.ds[1].env.tmp.path().join("identity"), &p.ds[1].kernel().secrets_for_test()).current().unwrap().device.device;
    let file = p.ds[0].kernel().hand_off(&*bx, "api-token", &to).await.unwrap();
    for (name, bytes) in bx.bytes() {
        assert!(!bytes.windows(12).any(|w| w == b"s3cr3t-v4lue"), "the value is in the clear in {name}");
    }
    round(&p.ds[1], &bx).await;
    round(&p.ds[2], &bx).await;
    let got = |d: &Device| d.kernel().secrets_for_test().0.get(&format!("{}/api-token", d.kernel().workspace_id())).unwrap();
    assert_eq!(got(&p.ds[1]).as_deref(), Some("s3cr3t-v4lue"));
    assert_eq!(got(&p.ds[2]), None, "only the device it was handed to");
    // Taken: the sender removes the file.
    round(&p.ds[0], &bx).await;
    assert!(!bx.dir.join(&file).exists());
    for d in &p.ds {
        let leak: i64 = d.db().query_row("SELECT count(*) FROM journal WHERE CAST(data AS TEXT) LIKE '%s3cr3t%'", [], |r| r.get(0)).unwrap();
        assert_eq!(leak, 0);
    }
}

/* ------------------------------------------------------------------ a small WebDAV server */

/// A WebDAV server on 127.0.0.1 keeping files in `root` (PROPFIND depth 1, GET, PUT with `If-None-Match: *`, MKCOL,
/// DELETE; keep-alive and chunked bodies): enough for the web address sync box.
fn dav_server(root: PathBuf) -> u16 {
    use std::io::{BufRead, BufReader, Read, Write};
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for s in l.incoming().flatten() {
            let root = root.clone();
            std::thread::spawn(move || {
                let mut w = s.try_clone().unwrap();
                let mut r = BufReader::new(s);
                loop {
                    let mut line = String::new();
                    if r.read_line(&mut line).unwrap_or(0) == 0 {
                        return;
                    }
                    let mut parts = line.split_whitespace();
                    let (method, target) = (parts.next().unwrap_or("").to_string(), parts.next().unwrap_or("/").to_string());
                    let mut headers = BTreeMap::new();
                    loop {
                        let mut h = String::new();
                        r.read_line(&mut h).unwrap();
                        let h = h.trim_end().to_string();
                        if h.is_empty() {
                            break;
                        }
                        if let Some((k, v)) = h.split_once(':') {
                            headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
                        }
                    }
                    let mut body = Vec::new();
                    if let Some(n) = headers.get("content-length").and_then(|n| n.parse::<usize>().ok()) {
                        body.resize(n, 0);
                        r.read_exact(&mut body).unwrap();
                    } else if headers.get("transfer-encoding").is_some_and(|t| t.contains("chunked")) {
                        loop {
                            let mut size = String::new();
                            r.read_line(&mut size).unwrap();
                            let n = usize::from_str_radix(size.trim(), 16).unwrap_or(0);
                            let mut chunk = vec![0; n + 2];
                            r.read_exact(&mut chunk).unwrap();
                            if n == 0 {
                                break;
                            }
                            body.extend_from_slice(&chunk[..n]);
                        }
                    }
                    let rel: String = percent_decode(target.split('?').next().unwrap_or("/"));
                    let path = root.join(rel.trim_start_matches('/'));
                    let (status, out): (u16, Vec<u8>) = match method.as_str() {
                        "PROPFIND" if path.is_dir() => {
                            let mut x = String::from(r#"<?xml version="1.0"?><D:multistatus xmlns:D="DAV:">"#);
                            let mut add = |href: &str, dir: bool| {
                                x.push_str(&format!("<D:response><D:href>{href}</D:href><D:propstat><D:prop><D:resourcetype>{}</D:resourcetype></D:prop></D:propstat></D:response>", if dir { "<D:collection/>" } else { "" }));
                            };
                            add(&rel, true);
                            for e in std::fs::read_dir(&path).unwrap().flatten() {
                                let n = e.file_name().to_string_lossy().to_string();
                                let dir = e.path().is_dir();
                                add(&format!("{}/{n}", rel.trim_end_matches('/')), dir);
                            }
                            x.push_str("</D:multistatus>");
                            (207, x.into_bytes())
                        }
                        "PROPFIND" => (404, vec![]),
                        "MKCOL" if path.exists() => (405, vec![]),
                        "MKCOL" => {
                            std::fs::create_dir_all(&path).unwrap();
                            (201, vec![])
                        }
                        "PUT" if headers.get("if-none-match").is_some_and(|v| v == "*") && path.exists() => (412, vec![]),
                        "PUT" => {
                            std::fs::write(&path, &body).unwrap();
                            (201, vec![])
                        }
                        "GET" => match std::fs::read(&path) {
                            Ok(b) if path.is_file() => (200, b),
                            _ => (404, vec![]),
                        },
                        "DELETE" => (if std::fs::remove_file(&path).is_ok() { 204 } else { 404 }, vec![]),
                        _ => (400, vec![]),
                    };
                    let head = format!("HTTP/1.1 {status} X\r\nContent-Length: {}\r\nContent-Type: application/octet-stream\r\n\r\n", out.len());
                    if w.write_all(head.as_bytes()).and_then(|_| w.write_all(&out)).is_err() {
                        return;
                    }
                }
            });
        }
    });
    port
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let Ok(v) = u8::from_str_radix(&s[i + 1..i + 3], 16) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).to_string()
}

/// The app's own plugin that keeps a sync box at a network address (found by what it implements and asks for).
fn with_web_plugin(plugins: &Path) -> String {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../plugins");
    for e in std::fs::read_dir(&root).unwrap().flatten() {
        let Ok(m) = std::fs::read(e.path().join("manifest.json")) else { continue };
        let m: Value = serde_json::from_slice(&m).unwrap();
        let Some(kind) = m["implements"]["onedesk.store/1"]["kind"].as_str() else { continue };
        if m["requires"]["network"]["fromResources"] != true {
            continue;
        }
        let id = m["id"].as_str().unwrap().to_string();
        copy_dir(&e.path(), &plugins.join(&id).join(m["version"].as_str().unwrap()));
        return format!("{id}:{kind}");
    }
    panic!("no plugin keeps a sync box at an address");
}

#[tokio::test(flavor = "multi_thread")]
async fn two_computers_through_a_web_address_box() {
    let p = person(2).await;
    let kind = with_web_plugin(&p.plugins);
    let mut p = p;
    let a = reopen(p.ds.remove(0), &p.plugins.clone()).await;
    let b = reopen(p.ds.remove(0), &p.plugins.clone()).await;
    let tmp = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(tmp.path().join("dav")).unwrap();
    let port = dav_server(tmp.path().to_path_buf());
    let url = format!("http://127.0.0.1:{port}/dav/");
    let made = a.c.ok("page.save", json!({ "target": format!("new:{kind}"), "changes": { "name": "NAS", "body.url": url } })).await;
    let box_id = made["page"]["resourceId"].as_str().unwrap().to_string();
    a.kernel().sync_setup_box(&box_id).await.unwrap();
    assert!(tmp.path().join("dav/box.json").exists());
    let page = make(&a.c, "page", "Over the network", None).await;
    a.c.ok("page.save", json!({ "target": format!("resource:{page}"), "changes": { "body.text": "from a" } })).await;
    a.kernel().sync_now().await.unwrap();
    // The other copy has the workspace (and so the box's resource): it uses the box too.
    b.kernel().sync_round(&*FolderBox::new(&tmp.path().join("dav"))).await.unwrap();
    // A snapshot taken in left this computer's own rows (its plugins' states) alone.
    let states: i64 = b.db().query_row("SELECT count(*) FROM resources WHERE tree = 'core:plugin-state'", [], |r| r.get(0)).unwrap();
    assert!(states > 0);
    b.kernel().sync_setup_box(&box_id).await.unwrap();
    b.kernel().sync_now().await.unwrap();
    assert_eq!(text(&b, &page).as_deref(), Some("from a"));
    b.c.ok("page.save", json!({ "target": format!("resource:{page}"), "changes": { "body.text": "from b" } })).await;
    b.kernel().sync_now().await.unwrap();
    a.kernel().sync_now().await.unwrap();
    assert_eq!(text(&a, &page).as_deref(), Some("from b"));
}

#[tokio::test(flavor = "multi_thread")]
async fn two_computers_through_a_git_repository_box() {
    // 同-1: a bare repository on this computer stands for "any git host".
    if !Path::new("/usr/bin/git").exists() {
        return;
    }
    let p = person(2).await;
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../plugins-external");
    let mut kind = String::new();
    for e in std::fs::read_dir(&root).unwrap().flatten() {
        let Ok(m) = std::fs::read(e.path().join("manifest.json")) else { continue };
        let m: Value = serde_json::from_slice(&m).unwrap();
        if m["implements"]["onedesk.store/1"]["kind"].is_string() && m["requires"]["programs"][0]["name"] == "git" {
            let id = m["id"].as_str().unwrap().to_string();
            copy_dir(&e.path(), &p.plugins.join(&id).join(m["version"].as_str().unwrap()));
            kind = format!("{id}:{}", m["implements"]["onedesk.store/1"]["kind"].as_str().unwrap());
            // What it depends on comes along (stage 6 §12.4: the mirror in the same plugin uses the book's export).
            for d in m["depends"].as_array().into_iter().flatten() {
                let dep = d["id"].as_str().unwrap();
                for base in ["../../plugins", "../../plugins-external"] {
                    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join(base).join(dep);
                    let Ok(dm) = std::fs::read(src.join("manifest.json")) else { continue };
                    let dm: Value = serde_json::from_slice(&dm).unwrap();
                    copy_dir(&src, &p.plugins.join(dep).join(dm["version"].as_str().unwrap()));
                }
            }
        }
    }
    assert!(!kind.is_empty(), "no plugin keeps a sync box in git");
    let mut p = p;
    let a = reopen(p.ds.remove(0), &p.plugins.clone()).await;
    let b = reopen(p.ds.remove(0), &p.plugins.clone()).await;
    let tmp = tempfile::tempdir().unwrap();
    let bare = std::fs::canonicalize(tmp.path()).unwrap().join("box.git");
    assert!(std::process::Command::new("/usr/bin/git").args(["init", "--quiet", "--bare", "-b", "main"]).arg(&bare).status().unwrap().success());
    let made = a.c.ok("page.save", json!({ "target": format!("new:{kind}"), "changes": { "name": "Repo", "body.remote": bare.display().to_string() } })).await;
    let box_id = made["page"]["resourceId"].as_str().unwrap().to_string();
    a.kernel().sync_setup_box(&box_id).await.unwrap();
    let page = make(&a.c, "page", "Through git", None).await;
    a.c.ok("page.save", json!({ "target": format!("resource:{page}"), "changes": { "body.text": "committed" } })).await;
    a.kernel().sync_now().await.unwrap();
    // The other computer: a clone of its own reads the box (here first by hand, the way it learns of the box).
    let peek = tmp.path().join("peek");
    assert!(std::process::Command::new("/usr/bin/git").args(["clone", "--quiet"]).arg(&bare).arg(&peek).status().unwrap().success());
    b.kernel().sync_round(&*FolderBox::new(&peek)).await.unwrap();
    // What it wrote into that clone goes to the repository (as the plugin would have done).
    for args in [vec!["add", "-A"], vec!["-c", "user.name=t", "-c", "user.email=t@t", "commit", "--quiet", "-m", "b"], vec!["push", "--quiet", "origin", "HEAD:main"]] {
        assert!(std::process::Command::new("/usr/bin/git").arg("-C").arg(&peek).args(&args).status().unwrap().success(), "{args:?}");
    }
    b.kernel().sync_setup_box(&box_id).await.unwrap();
    b.kernel().sync_now().await.unwrap();
    assert_eq!(text(&b, &page).as_deref(), Some("committed"));
    b.c.ok("page.save", json!({ "target": format!("resource:{page}"), "changes": { "body.text": "from b, through git" } })).await;
    let r = b.kernel().sync_now().await.unwrap();
    let log = std::process::Command::new("/usr/bin/git").arg("-C").arg(&bare).args(["log", "--oneline", "--stat", "-5"]).output().unwrap();
    let r2 = a.kernel().sync_now().await.unwrap();
    assert_eq!(text(&a, &page).as_deref(), Some("from b, through git"), "{r}\n{r2}\n{}", String::from_utf8_lossy(&log.stdout));
}

/* ------------------------------------------------------------------ three copies at random through a box (§21.1) */

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: usize) -> usize {
        if n == 0 { 0 } else { (self.next() % n as u64) as usize }
    }
    fn chance(&mut self, percent: u64) -> bool {
        self.next() % 100 < percent
    }
}

/// One random change on a copy: make, rename, edit, move, delete, restore, delete for good, favourite.
async fn random_change(d: &Device, rng: &mut Rng, n: usize) {
    let live: Vec<String> = d.db().prepare("SELECT id FROM resources WHERE tree = 'resources' AND deleted_at IS NULL AND kind LIKE 'test.shelf:%'").unwrap().query_map([], |r| r.get(0)).unwrap().map(Result::unwrap).collect();
    let gone: Vec<String> = d.db().prepare("SELECT id FROM resources WHERE tree = 'resources' AND deleted_at IS NOT NULL AND kind LIKE 'test.shelf:%'").unwrap().query_map([], |r| r.get(0)).unwrap().map(Result::unwrap).collect();
    let pick = |rng: &mut Rng, v: &[String]| v.get(rng.below(v.len())).cloned();
    let roll = rng.below(100);
    let _ = if roll < 25 || live.is_empty() {
        let kind = if rng.chance(20) { "book" } else { "page" };
        let parent = if rng.chance(60) { pick(rng, &live) } else { None };
        let target = match parent {
            Some(p) => format!("new:test.shelf:{kind}?parent={p}"),
            None => format!("new:test.shelf:{kind}"),
        };
        d.c.call("page.save", json!({ "target": target, "changes": { "name": format!("{kind} {n}") } })).await.map(|_| ())
    } else if roll < 50 {
        let id = pick(rng, &live).unwrap();
        d.c.call("page.save", json!({ "target": format!("resource:{id}"), "changes": { "body.text": format!("text {n} {}", "word ".repeat(rng.below(40))) } })).await.map(|_| ())
    } else if roll < 60 {
        let id = pick(rng, &live).unwrap();
        d.c.call("page.save", json!({ "target": format!("resource:{id}"), "changes": { "name": format!("name {n}") } })).await.map(|_| ())
    } else if roll < 72 {
        let id = pick(rng, &live).unwrap();
        let to = pick(rng, &live);
        d.c.call("tree.move", json!({ "tree": "resources", "key": id, "target": to, "position": "inside" })).await.map(|_| ())
    } else if roll < 82 {
        let id = pick(rng, &live).unwrap();
        d.c.call("resource.delete", json!({ "id": id })).await.map(|_| ())
    } else if roll < 90 {
        let Some(id) = pick(rng, &gone) else { return };
        d.c.call("resource.undelete", json!({ "id": id })).await.map(|_| ())
    } else if roll < 94 {
        let Some(id) = pick(rng, &gone) else { return };
        d.c.call("resource.purge", json!({ "id": id })).await.map(|_| ())
    } else {
        let id = pick(rng, &live).unwrap();
        d.c.call("resource.setFavorite", json!({ "id": id, "favorite": rng.chance(60) })).await.map(|_| ())
    };
}

/// The first computer with a folder box from "new" (the folder plugin), one page in it; the plugin and the box's kind.
async fn first_with_box() -> (Person, Device, PathBuf, String, String, String, tempfile::TempDir) {
    let p = person(1).await;
    let (plugin, kind) = with_folder_plugin(&p.plugins);
    let mut p = p;
    let a = reopen(p.ds.remove(0), &p.plugins.clone()).await;
    let tmp = tempfile::tempdir().unwrap();
    let folder = std::fs::canonicalize(tmp.path()).unwrap().join("OneDesk box");
    std::fs::create_dir_all(&folder).unwrap();
    let made = a.c.ok("page.save", json!({ "target": format!("new:{kind}"), "changes": { "name": "My box" } })).await;
    let box_id = made["page"]["resourceId"].as_str().unwrap().to_string();
    a.c.ok("plugin.grantFolder", json!({ "plugin": plugin, "path": folder.display().to_string() })).await;
    a.c.ok("page.save", json!({ "target": format!("resource:{box_id}"), "changes": { "body.folder": folder.display().to_string() } })).await;
    let page = make(&a.c, "page", "Written on the first", None).await;
    a.kernel().sync_setup_box(&box_id).await.unwrap();
    (p, a, folder, plugin, kind, page, tmp)
}

/// Rounds only when the test asks: the kernel's own round (every 30 s, auto on) could take a file in `pair/` first on a
/// busy machine, and the test's round would then have nothing to say.
async fn by_hand_only(ds: &[&Device]) {
    for d in ds {
        let id: String = d.db().query_row("SELECT value FROM meta WHERE key = 'sync.box'", [], |r| r.get(0)).unwrap();
        d.c.ok("page.save", json!({ "target": format!("resource:{id}"), "changes": { "body.auto": false } })).await;
        let auto: Option<bool> = d.db().query_row("SELECT json_extract(body, '$.auto') FROM resources WHERE id = ?1", [&id], |r| r.get(0)).unwrap();
        assert_eq!(auto, Some(false));
    }
}

/// The second computer, logged in already: joins through the box (asking again while its keys are on their way).
async fn join_through(p: &Person, a: &Device, c: Device, kind: &str) -> Device {
    let r = c.c.ok("sync.join", json!({ "kind": kind })).await;
    assert_eq!(r["reopen"], true, "{r}");
    let c = reopen(c, &p.plugins.clone()).await;
    let mut r = json!(null);
    for _ in 0..5 {
        a.kernel().sync_now().await.unwrap();
        r = c.c.ok("sync.join", json!({ "kind": kind })).await;
        if r["joined"] == true {
            break;
        }
    }
    assert_eq!(r["joined"], true, "{r}");
    c
}

/// Stage 5 §27 (D560): a new computer logs in through the box — its request, the check code compared and agreed on
/// the first, the answer only it opens — then joins; no identity registry anywhere.
#[tokio::test(flavor = "multi_thread")]
async fn a_new_computer_logs_in_through_the_box_and_joins() {
    let (mut p, a, folder, plugin, kind, page, _tmp) = first_with_box().await;
    let b = p.bare_device().await;
    b.c.ok("plugin.grantFolder", json!({ "plugin": plugin, "path": folder.display().to_string() })).await;
    // The interface keeps a setting at once (§26.13); and nobody is logged in here yet.
    b.c.ok("workspace.setConfig", json!({ "name": "ui.language", "value": "en-US" })).await;
    let started = b.c.ok("sync.pairStart", json!({ "kind": kind, "deviceName": "Laptop" })).await;
    let check = started["check"].as_str().unwrap().to_string();
    assert!(folder.join("pair").join(onedesk_formats::identity::compact(started["device"].as_str().unwrap())).exists());
    assert_eq!(b.c.ok("sync.pairPoll", json!({ "kind": kind })).await["joined"], false);
    // The first computer sees the request with the same check code; a wrong code is refused.
    let reqs = a.c.ok("sync.pairRequests", json!({})).await;
    assert_eq!(reqs.as_array().unwrap().len(), 1, "{reqs}");
    assert_eq!(reqs[0]["check"], json!(check));
    assert_eq!(reqs[0]["name"], "Laptop");
    let device = reqs[0]["device"].as_str().unwrap().to_string();
    assert!(a.c.call("sync.pairApprove", json!({ "device": device, "check": "AAAA-AAAA-AAAA" })).await.is_err());
    a.c.ok("sync.pairApprove", json!({ "device": device, "check": check })).await;
    assert_eq!(a.c.ok("sync.pairRequests", json!({})).await.as_array().unwrap().len(), 0, "admitted: no longer asking");
    // The second computer opens the answer: logged in; its request is gone from the box.
    assert_eq!(b.c.ok("sync.pairPoll", json!({ "kind": kind })).await["joined"], true);
    assert!(!folder.join("pair").join(onedesk_formats::identity::compact(&device)).exists());
    let b = join_through(&p, &a, b, &kind).await;
    let name: Option<String> = b.db().query_row("SELECT name FROM resources WHERE id = ?1", [&page], |r| r.get(0)).ok();
    assert_eq!(name.as_deref(), Some("Written on the first"));
    // And changes go both ways.
    b.c.ok("page.save", json!({ "target": format!("resource:{page}"), "changes": { "body.text": "from the laptop" } })).await;
    b.kernel().sync_now().await.unwrap();
    a.kernel().sync_now().await.unwrap();
    assert_eq!(text(&a, &page).as_deref(), Some("from the laptop"));
}

/// Stage 5 §27, 身-6 step 4: with the recovery card, a new computer logs itself in and puts the person's card into the
/// box; the first computer takes it in by itself and gives it its keys. A card of someone else is not taken.
#[tokio::test(flavor = "multi_thread")]
async fn with_the_recovery_card_a_new_computer_logs_itself_in_and_the_first_takes_its_card() {
    let (mut p, a, folder, plugin, kind, page, _tmp) = first_with_box().await;
    // Somebody else's card in the box: not taken.
    let other = tempfile::tempdir().unwrap();
    let (os, _) = SecretStoreHandle::memory();
    let stranger = people(other.path(), &os).create("Stranger", "", "x", None, &[]).unwrap();
    std::fs::create_dir_all(folder.join("pair")).unwrap();
    std::fs::write(folder.join("pair").join("0000000000000000-card"), serde_json::to_vec(&stranger.card).unwrap()).unwrap();
    let b = p.bare_device().await;
    b.c.ok("plugin.grantFolder", json!({ "plugin": plugin, "path": folder.display().to_string() })).await;
    b.c.ok("sync.pairRecover", json!({ "kind": kind, "code": p.recovery_code(), "deviceName": "New laptop" })).await;
    let before = a.c.ok("app.identity", json!({})).await;
    let b = join_through(&p, &a, b, &kind).await;
    let after = a.c.ok("app.identity", json!({})).await;
    assert_eq!(after["person"]["devices"].as_array().unwrap().len(), before["person"]["devices"].as_array().unwrap().len() + 1, "{after}");
    assert!(!after.to_string().contains("Stranger"));
    let name: Option<String> = b.db().query_row("SELECT name FROM resources WHERE id = ?1", [&page], |r| r.get(0)).ok();
    assert_eq!(name.as_deref(), Some("Written on the first"));
    // Its card leaves the box once it has its keys.
    b.kernel().sync_now().await.unwrap();
    let left: Vec<String> = std::fs::read_dir(folder.join("pair")).unwrap().flatten().map(|e| e.file_name().to_string_lossy().to_string()).filter(|n| !n.starts_with("0000") && !n.ends_with("-own-card")).collect();
    assert!(left.is_empty(), "{left:?}");
}

/// D806 (7-5 item 1): with the later lock in use, a computer that does not hold the root asks for its key of it through
/// the box by itself; the computer holding the root checks the request on its next round, signs the certificate again
/// and answers with the card, leaving a line in the activity and a notice; the asking computer takes the card in. A
/// request it cannot check is set aside with a notice, not dropped.
#[tokio::test(flavor = "multi_thread")]
async fn a_computer_gets_its_key_of_the_new_lock_through_the_box() {
    use onedesk_formats::algorithms::{self as alg, Entry, Kind, Status};
    onedesk_formats::keys::drill::enable();
    let (mut p, a, folder, plugin, kind, _page, _tmp) = first_with_box().await;
    let b = p.bare_device().await;
    b.c.ok("plugin.grantFolder", json!({ "plugin": plugin, "path": folder.display().to_string() })).await;
    b.c.ok("sync.pairRecover", json!({ "kind": kind, "code": p.recovery_code(), "deviceName": "Laptop" })).await;
    let b = join_through(&p, &a, b, &kind).await;
    by_hand_only(&[&a, &b]).await;
    let id_a = people(&a.env.tmp.path().join("identity"), &a.kernel().secrets_for_test());
    let id_b = people(&b.env.tmp.path().join("identity"), p.secrets.last().unwrap());
    // The table: test-dup in use, on both; the computer holding the root takes it up.
    let mut table = alg::builtin();
    table.issued = 1;
    table.items.push(Entry { name: "test-dup".into(), kind: Kind::Sign, status: Status::InUse, since: 0 });
    for id in [&id_a, &id_b] {
        let mut st = id.alg_state();
        st.official = Some(table.clone());
        id.save_alg_state(&st).unwrap();
    }
    id_a.follow_table(&["ed25519", "test-dup"]).unwrap();
    let bdev = id_b.device_file().unwrap().device;
    let dir = folder.join("pair");
    let at = |suffix: &str| dir.join(format!("{}{suffix}", onedesk_formats::identity::compact(&bdev)));
    let later_keys = |id: &People| id.me().unwrap().devices.get(&bdev).unwrap().0.sign_keys().unwrap();
    assert!(later_keys(&id_a).is_empty());

    // The laptop asks by itself.
    b.kernel().sync_now().await.unwrap();
    assert!(at("-later").exists());
    // The first takes it up on its round: the answer is there, the request gone, a line in the activity.
    let r = a.kernel().sync_now().await.unwrap();
    assert!(r.to_string().contains("laterKeyAdmitted"), "{r}");
    assert!(at("-later-answer").exists() && !at("-later").exists());
    assert_eq!(later_keys(&id_a).len(), 1);
    let lines: i64 = a.db().query_row("SELECT COUNT(*) FROM audit WHERE op = 'identity.laterKeyAdmitted' AND object = 'Laptop'", [], |r| r.get(0)).unwrap();
    assert_eq!(lines, 1);
    // The laptop takes the card in, and asks no more.
    b.kernel().sync_now().await.unwrap();
    assert!(!at("-later-answer").exists() && !at("-later").exists());
    assert_eq!(later_keys(&id_b), later_keys(&id_a));
    b.kernel().sync_now().await.unwrap();
    assert!(!at("-later").exists(), "nothing more to ask");

    // A request of a device that is not this person's: set aside, said in a notice.
    std::fs::write(dir.join("0000000000000000-later"), b"{}").unwrap();
    let r = a.kernel().sync_now().await.unwrap();
    assert!(r.to_string().contains("laterKeyAside"), "{r}");
    assert!(dir.join("0000000000000000-later-aside").exists() && !dir.join("0000000000000000-later").exists());
}

/// D807 (7-5 item 2): the user stops a lock early on one computer; the other takes the stricter table on its next round
/// (sealed to the person's computers, signed by the one that wrote it). A copy not signed by one of this person's
/// computers is not taken, and said in a notice.
#[tokio::test(flavor = "multi_thread")]
async fn stopping_a_lock_early_on_one_computer_reaches_the_other() {
    use onedesk_formats::algorithms::Status;
    let (mut p, a, folder, plugin, kind, _page, _tmp) = first_with_box().await;
    let b = p.bare_device().await;
    b.c.ok("plugin.grantFolder", json!({ "plugin": plugin, "path": folder.display().to_string() })).await;
    b.c.ok("sync.pairRecover", json!({ "kind": kind, "code": p.recovery_code(), "deviceName": "Laptop" })).await;
    let b = join_through(&p, &a, b, &kind).await;
    by_hand_only(&[&a, &b]).await;
    let id_a = people(&a.env.tmp.path().join("identity"), &a.kernel().secrets_for_test());
    let id_b = people(&b.env.tmp.path().join("identity"), p.secrets.last().unwrap());
    // The laptop logged itself in with the recovery code: it learns of the first computer from the person's card.
    id_b.merge_own(&id_a.me().unwrap()).unwrap();
    let status = |id: &People| id.alg_state().in_force().get("sha256").map(|e| (e.status, e.since));
    assert_eq!(status(&id_b).map(|x| x.0), Some(Status::InUse));
    let mut st = id_a.alg_state();
    assert!(st.tighten("sha256", Status::VerifyOnly, 1_900_000_000_000));
    id_a.save_alg_state(&st).unwrap();
    a.kernel().sync_now().await.unwrap();
    let adev = onedesk_formats::identity::compact(&id_a.device_file().unwrap().device);
    let file = folder.join("pair").join(format!("{adev}-algorithms"));
    assert!(file.exists());
    assert!(!String::from_utf8_lossy(&std::fs::read(&file).unwrap()).contains("verifyOnly"), "sealed");
    let r = b.kernel().sync_now().await.unwrap();
    assert!(r.to_string().contains("ownTableTaken"), "{r}");
    assert_eq!(status(&id_b), Some((Status::VerifyOnly, 1_900_000_000_000)));
    // The same copy under the name of a computer that is not this person's: not taken, said once.
    std::fs::copy(&file, folder.join("pair").join("0000000000000000-algorithms")).unwrap();
    let r = b.kernel().sync_now().await.unwrap();
    assert!(r.to_string().contains("ownTableIgnored"), "{r}");
    let r = b.kernel().sync_now().await.unwrap();
    assert!(!r.to_string().contains("ownTableIgnored"), "once: {r}");
}

/// Three copies change at random and do rounds at random through a cloudy box (late files, litter); a fourth joins
/// part way; snapshots and cleaning happen; in the end every copy is the same (同-40 through the box).
/// `ONEDESK_SOAK_MINUTES` runs it that long instead of a fixed number of steps; `ONEDESK_SOAK_DIR` puts the box in
/// that folder (an iCloud Drive folder, say) — stage 5 §21.3.
/// What every copy has of the resources whose parts differ between `a` and `b`: their journal entries, heads, and
/// the snapshots they were taken from (`ONEDESK_SYNC_DEBUG`).
fn explain(all: &[&Device], a: &[String], b: &[String]) -> String {
    let mut msg = String::new();
    let ids: std::collections::BTreeSet<String> = a.iter().filter(|x| !b.contains(x)).chain(b.iter().filter(|x| !a.contains(x))).filter_map(|x| serde_json::from_str::<Value>(x).ok()?["id"].as_str().map(String::from)).collect();
    for id in &ids {
        for d in all {
            let db = d.db();
            let rows: Vec<String> = db.prepare("SELECT ts || ' ' || unit || ' ' || op || ' ' || writer || ' ' || seq || ' ' || CASE WHEN packed THEN 'packed' ELSE substr(CAST(data AS TEXT), 1, 200) END FROM journal WHERE rid = ?1 ORDER BY ts").unwrap().query_map([id], |r| r.get(0)).unwrap().map(Result::unwrap).collect();
            let heads: Vec<(String, String)> = db.prepare("SELECT field, ts FROM field_heads WHERE resource_id = ?1").unwrap().query_map([id], |r| Ok((r.get(0)?, r.get(1)?))).unwrap().map(Result::unwrap).collect();
            let snaps: Vec<String> = db.prepare("SELECT unit FROM snapshot_rows WHERE resource_id = ?1").unwrap().query_map([id], |r| r.get(0)).unwrap().map(Result::unwrap).collect();
            let cover: Vec<(String, String, String, i64)> = db.prepare("SELECT v.unit, v.other, v.writer, v.upto FROM snapshot_cover v JOIN snapshot_rows s ON s.unit = v.unit WHERE s.resource_id = ?1").unwrap().query_map([id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))).unwrap().map(Result::unwrap).collect();
            let unit_now: Option<String> = db.query_row("SELECT unit FROM resources WHERE id = ?1", [id], |r| r.get(0)).ok();
            let seen: Vec<(String, String, i64)> = db.prepare("SELECT unit, writer, upto FROM journal_seen WHERE unit IN (SELECT DISTINCT unit FROM journal WHERE rid = ?1) ORDER BY unit, writer").unwrap().query_map([id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).unwrap().map(Result::unwrap).collect();
            let waiting: Vec<(String, String, i64, String)> = db.prepare("SELECT unit, writer, seq, reason FROM journal_waiting ORDER BY unit, writer, seq LIMIT 5").unwrap().query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))).unwrap().map(Result::unwrap).collect();
            let purged: Vec<(String, String, String)> = db.prepare("SELECT id, ts, unit FROM purged WHERE id = ?1 OR id IN (SELECT json_extract(value, '$.parent') FROM field_heads WHERE resource_id = ?1 AND field = 'place') OR id = (SELECT parent_id FROM resources WHERE id = ?1)").unwrap().query_map([id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).unwrap().map(Result::unwrap).collect();
            let row: Option<(Option<String>, String, Option<i64>)> = db.query_row("SELECT parent_id, ord, deleted_at FROM resources WHERE id = ?1", [id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).ok();
            let hv: Vec<(String, String, Option<String>)> = db.prepare("SELECT field, ts, value FROM field_heads WHERE resource_id = ?1 AND field IN ('place', 'deleted')").unwrap().query_map([id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).unwrap().map(Result::unwrap).collect();
            msg.push_str(&format!("\n  [{}] {id} unit {unit_now:?} heads {heads:?} snapshots {snaps:?} cover {cover:?}\n     row {row:?} hv {hv:?} purged {purged:?}\n     seen {seen:?}\n     waiting {waiting:?}", d.name));
            if let Some(Some(par)) = row.as_ref().map(|r| r.0.clone()) {
                let pj: Vec<String> = db.prepare("SELECT ts || ' ' || unit || ' ' || op || ' ' || writer || ' ' || seq || ' ' || CASE WHEN packed THEN 'packed' ELSE substr(CAST(data AS TEXT), 1, 120) END FROM journal WHERE rid = ?1 ORDER BY ts").unwrap().query_map([&par], |r| r.get(0)).unwrap().map(Result::unwrap).collect();
                msg.push_str(&format!("\n     parent {par} exists {} journal {pj:?}", db.query_row("SELECT COUNT(*) FROM resources WHERE id = ?1", [&par], |r| r.get::<_, i64>(0)).unwrap()));
            }
            for r in rows {
                msg.push_str(&format!("\n     {r}"));
            }
        }
    }
    msg
}

/// Panics with what differs when a round's self-check found a difference.
/// The test's own log of every place head put in or taken out on a copy (diagnostics, `ONEDESK_HEAD_TRACE`).
fn head_log_install(d: &Device) {
    // `ONEDESK_HEAD_TRACE=all`: every register, on every copy; otherwise places, on the late copy.
    let all = std::env::var("ONEDESK_HEAD_TRACE").as_deref() == Ok("all");
    let (wi, wd) = if all { ("1", "1") } else { ("NEW.field = 'place'", "OLD.field = 'place'") };
    d.db().execute_batch(&format!(
        "CREATE TABLE IF NOT EXISTS zz_step (step INTEGER); INSERT INTO zz_step SELECT -1 WHERE NOT EXISTS (SELECT 1 FROM zz_step);
         CREATE TABLE IF NOT EXISTS zz_head_log (n INTEGER PRIMARY KEY, step INTEGER, op TEXT, rid TEXT, ts TEXT, value TEXT, j INTEGER);
         CREATE TRIGGER IF NOT EXISTS zz_hi AFTER INSERT ON field_heads WHEN {wi} BEGIN
           INSERT INTO zz_head_log (step, op, rid, ts, value, j) VALUES ((SELECT step FROM zz_step), 'in ' || NEW.field, NEW.resource_id, NEW.ts, NEW.value, (SELECT max(rowid) FROM journal)); END;
         CREATE TRIGGER IF NOT EXISTS zz_hd AFTER DELETE ON field_heads WHEN {wd} BEGIN
           INSERT INTO zz_head_log (step, op, rid, ts, value, j) VALUES ((SELECT step FROM zz_step), 'out ' || OLD.field, OLD.resource_id, OLD.ts, OLD.value, (SELECT max(rowid) FROM journal)); END;
         CREATE TRIGGER IF NOT EXISTS zz_ri AFTER INSERT ON field_replaced BEGIN
           INSERT INTO zz_head_log (step, op, rid, ts, value, j) VALUES ((SELECT step FROM zz_step), 'replaced-in ' || NEW.field, NEW.resource_id, NEW.ts, NULL, (SELECT max(rowid) FROM journal)); END;
         CREATE TRIGGER IF NOT EXISTS zz_rd AFTER DELETE ON field_replaced BEGIN
           INSERT INTO zz_head_log (step, op, rid, ts, value, j) VALUES ((SELECT step FROM zz_step), 'replaced-out ' || OLD.field, OLD.resource_id, OLD.ts, NULL, (SELECT max(rowid) FROM journal)); END;"
    ))
    .unwrap();
}

/// `ONEDESK_HEAD_TRACE=all`: what every copy's log has for the resources two copies differ on.
fn head_log_rows(all: &[&Device], ids: &std::collections::BTreeSet<String>) -> String {
    let mut msg = String::new();
    for id in ids {
        msg.push_str(&format!("\n head log of {id}"));
        for d in all {
            let db = d.db();
            let has: bool = db.query_row("SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE name = 'zz_head_log')", [], |r| r.get(0)).unwrap();
            if !has {
                continue;
            }
            let log: Vec<String> = db
                .prepare(
                    "SELECT line FROM (SELECT j + 0.5 AS k, n, step || ' j' || j || ' ' || op || ' ' || ts || ' ' || substr(COALESCE(value, '-'), 1, 60) AS line FROM zz_head_log WHERE rid = ?1
                     UNION ALL SELECT rowid, 0, '  journal j' || rowid || ' ' || unit || ' ' || writer || '#' || seq || ' ' || op || ' ' || ts || ' ' || substr(CASE WHEN packed = 0 THEN CAST(data AS TEXT) ELSE '(packed)' END, 1, 90) FROM journal WHERE rid = ?1)
                     ORDER BY k, n",
                )
                .unwrap()
                .query_map([id], |r| r.get(0))
                .unwrap()
                .map(Result::unwrap)
                .collect();
            msg.push_str(&format!("\n  [{}]", d.name));
            for l in log {
                msg.push_str(&format!("\n    {l}"));
            }
        }
    }
    msg
}

/// Every resource whose place heads differ between the first copy and the one with the log, and that log for it.
fn head_log_diff(all: &[&Device]) -> String {
    let mut msg = String::new();
    let heads = |d: &Device| -> BTreeMap<String, String> {
        d.db().prepare("SELECT resource_id, group_concat(ts, ',') FROM (SELECT resource_id, ts FROM field_heads WHERE field = 'place' ORDER BY ts) GROUP BY resource_id").unwrap().query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap().map(Result::unwrap).collect()
    };
    let first = heads(all[0]);
    for d in all {
        let has_log: bool = d.db().query_row("SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE name = 'zz_head_log')", [], |r| r.get(0)).unwrap();
        if !has_log {
            continue;
        }
        let mine = heads(d);
        let ids: std::collections::BTreeSet<&String> = first.keys().chain(mine.keys()).filter(|k| first.get(*k) != mine.get(*k)).collect();
        for id in ids {
            msg.push_str(&format!("\n place heads of {id}: first {:?} {} {:?}", first.get(id), d.name, mine.get(id)));
            let log: Vec<String> = d.db().prepare("SELECT step || ' ' || op || ' ' || ts || ' ' || COALESCE(value, '-') FROM zz_head_log WHERE rid = ?1 ORDER BY n").unwrap().query_map([id], |r| r.get(0)).unwrap().map(Result::unwrap).collect();
            for l in log {
                msg.push_str(&format!("\n    {l}"));
            }
        }
    }
    msg
}

/// With `ONEDESK_SOAK_DIR`, a copy's database as it is now, next to the box (`<dir>/<name>-<when>.db`).
fn keep_db(d: &Device, when: &str) {
    if let Ok(dir) = std::env::var("ONEDESK_SOAK_DIR") {
        let to = PathBuf::from(dir).join(format!("{}-{when}.db", d.name));
        let _ = std::fs::remove_file(&to);
        d.db().execute("VACUUM INTO ?1", [to.to_string_lossy()]).unwrap();
    }
}

fn check_round(r: &Value, all: &[&Device], seed: u64, i: usize, who: &str) {
    if std::env::var("ONEDESK_SYNC_DEBUG").is_ok() {
        for n in r["notices"].as_array().into_iter().flatten() {
            if matches!(n["code"].as_str(), Some("rekeyed" | "loadedAgain" | "restartedFromSnapshot")) || (who == "late" && !matches!(n["code"].as_str(), Some("synced" | "nothingNew"))) {
                eprintln!("seed {seed} step {i} {who}: {n}");
            }
        }
    }
    if !r["mismatches"].as_array().unwrap().is_empty() {
                for d in all {
                    keep_db(d, "fail");
                }
                let unit = r["mismatches"][0]["unit"].as_str().unwrap().to_string();
                let parts: Vec<(String, Vec<String>, String)> = all.iter().map(|d| (d.name.clone(), onedesk_kernel::digest::parts(&d.db(), &unit).unwrap(), serde_json::to_string(&d.kernel().journal_progress().unwrap().into_iter().filter(|((u, _), _)| *u == unit).collect::<Vec<_>>()).unwrap())).collect();
                // The copies that have as much of the unit as each other, and what differs between them.
                let mut msg = String::new();
                let mut differing = std::collections::BTreeSet::new();
                let sorted = |v: &str| {
                    let mut x: Vec<Value> = serde_json::from_str(v).unwrap();
                    x.sort_by_key(|e| e.to_string());
                    x
                };
                for (i, (n1, a, v1)) in parts.iter().enumerate() {
                    for (n2, b, v2) in &parts[i + 1..] {
                        if sorted(v1) == sorted(v2) && a != b {
                            for x in a.iter().filter(|x| !b.contains(x)).chain(b.iter().filter(|x| !a.contains(x))) {
                                if let Some(id) = serde_json::from_str::<Value>(x).ok().and_then(|v| v["id"].as_str().map(String::from)) {
                                    differing.insert(id);
                                }
                            }
                            msg.push_str(&format!("\n== {n1} vs {n2}\n vec {v1}\n only first: {:?}\n only other: {:?}", a.iter().filter(|x| !b.contains(x)).collect::<Vec<_>>(), b.iter().filter(|x| !a.contains(x)).collect::<Vec<_>>()));
                            if std::env::var("ONEDESK_SYNC_DEBUG").is_ok() {
                                msg.push_str(&explain(all, a, b));
                            }
                        }
                    }
                }
                if std::env::var("ONEDESK_SYNC_DEBUG").is_ok() {
                    // No two copies at the same progress: the one that found it against the first, and its orphans.
                    if let (Some((_, a, v1)), Some((_, b, v2))) = (parts.iter().find(|(n, _, _)| n == who), parts.first()) {
                        for x in a.iter().filter(|x| !b.contains(x)).chain(b.iter().filter(|x| !a.contains(x))) {
                            if let Some(id) = serde_json::from_str::<Value>(x).ok().and_then(|v| v["id"].as_str().map(String::from)) {
                                differing.insert(id);
                            }
                        }
                        msg.push_str(&format!("\n== {who} vs first\n vec {v1}\n vec first {v2}\n only {who}: {:?}\n only first: {:?}", a.iter().filter(|x| !b.contains(x)).collect::<Vec<_>>(), b.iter().filter(|x| !a.contains(x)).collect::<Vec<_>>()));
                    }
                    for n in r["notices"].as_array().unwrap() {
                        if n["code"] != "orphanPlaced" && n["code"] != "cycleFixed" {
                            continue;
                        }
                        let id = n["params"]["id"].as_str().unwrap_or_default();
                        msg.push_str(&format!("\n {} {id}", n["code"]));
                        for d in all {
                            let db = d.db();
                            let row: Option<String> = db.query_row("SELECT json_array(r.unit, r.parent_id, (SELECT json_array(p.unit, p.deleted_at) FROM resources p WHERE p.id = r.parent_id), (SELECT group_concat(ts || '=' || COALESCE(value, ''), ' | ') FROM field_heads WHERE resource_id = r.id AND field = 'place')) FROM resources r WHERE r.id = ?1", [id], |x| x.get(0)).ok();
                            msg.push_str(&format!("\n   [{}] {row:?}", d.name));
                        }
                    }
                }
                if std::env::var("ONEDESK_HEAD_TRACE").is_ok() {
                    msg.push_str(&head_log_diff(all));
                    msg.push_str(&head_log_rows(all, &differing));
                }
                panic!("seed {seed} step {i}, a round on {who}: {r}{msg}");
            }
}

/// 8-0 §14 step 6: a device that is still "old" asks for nothing (a request set aside makes it wait); "installing the
/// new version" takes that away, and it asks for its key of the new lock through the box by itself.
fn hold_back(dir: &Path, d: &Device, hold: bool) {
    let id = people(&d.env.tmp.path().join("identity"), &d.kernel().secrets_for_test()).device_file().unwrap().device;
    let f = dir.join("pair").join(format!("{}-later-aside", onedesk_formats::identity::compact(&id)));
    if hold {
        std::fs::create_dir_all(f.parent().unwrap()).unwrap();
        std::fs::write(f, b"{}").unwrap();
    } else {
        let _ = std::fs::remove_file(f);
    }
}

async fn through_the_box_at_random(seed: u64, steps: usize) {
    let mut p = person_partly_old(3).await;
    if std::env::var("ONEDESK_HEAD_TRACE").as_deref() == Ok("all") {
        for d in &p.ds {
            head_log_install(d);
        }
    }
    let minutes: Option<u64> = std::env::var("ONEDESK_SOAK_MINUTES").ok().and_then(|m| m.parse().ok());
    let tmp = tempfile::tempdir().unwrap();
    let dir = std::env::var("ONEDESK_SOAK_DIR").map(|d| PathBuf::from(d).join(format!("onedesk-soak-{seed}"))).unwrap_or_else(|_| tmp.path().join("box"));
    let bx = FolderBox::cloudy(&dir, 1);
    let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
    p.ds[0].kernel().sync_setup(&*bx, "box-resource").await.unwrap();
    // 8-0: the two others start "old".
    let mut old = [false, true, true];
    for d in &p.ds[1..] {
        hold_back(&dir, d, true);
        d.kernel().sync_setup(&*bx, "box-resource").await.unwrap();
    }
    let attacker: Vec<OldKey> = p.ds.iter().map(|d| old_key(d, &people(&d.env.tmp.path().join("identity"), &d.kernel().secrets_for_test()))).collect();
    let mut stopped = false;
    let mut copies: Vec<Vec<(String, Vec<u8>)>> = Vec::new();
    let started = std::time::Instant::now();
    let mut joined: Option<Device> = None;
    let mut i = 0;
    loop {
        i += 1;
        let done = match minutes {
            Some(m) => started.elapsed().as_secs() >= m * 60,
            None => i > steps,
        };
        if done {
            break;
        }
        if std::env::var("ONEDESK_HEAD_TRACE").is_ok() {
            for d in p.ds.iter().chain(joined.iter()) {
                let _ = d.db().execute("UPDATE zz_step SET step = ?1", [i as i64]);
            }
        }
        let k = rng.below(p.ds.len());
        random_change(&p.ds[k], &mut rng, i).await;
        if rng.chance(30) {
            let k = rng.below(p.ds.len());
            let r = round(&p.ds[k], &bx).await;
            let mut all: Vec<&Device> = p.ds.iter().collect();
            if let Some(c) = &joined {
                all.push(c);
            }
            check_round(&r, &all, seed, i, &p.ds[k].name);
        }
        if rng.chance(2) {
            let k = rng.below(p.ds.len());
            p.ds[k].kernel().sync_maintain(&*bx, 90).await.unwrap();
        }
        // 8-0: a device gets the new version; the first stops the old lock early (once); someone copies the box.
        if rng.chance(1) {
            let k = rng.below(p.ds.len());
            if old[k] {
                hold_back(&dir, &p.ds[k], false);
                old[k] = false;
            }
        }
        if !stopped && rng.chance(1) && rng.chance(30) {
            let id = people(&p.first.0, &p.first.1);
            let mut st = id.alg_state();
            st.tighten(onedesk_formats::envelope::SUITE, onedesk_formats::algorithms::Status::VerifyOnly, 1);
            id.save_alg_state(&st).unwrap();
            stopped = true;
        }
        if rng.chance(1) && copies.len() < 3 {
            copies.push(bx.bytes());
        }
        if let Some(c) = &joined {
            if rng.chance(20) {
                let r = round(c, &bx).await;
                let mut all: Vec<&Device> = p.ds.iter().collect();
                all.push(c);
                check_round(&r, &all, seed, i, &c.name);
            }
        }
        // D890 (§28): an opening place never stands beside another place head.
        {
            let mut all: Vec<&Device> = p.ds.iter().collect();
            if let Some(c) = &joined {
                all.push(c);
            }
            for d in all {
                let db = d.db();
                let bad: Vec<(String, String)> = db.prepare("SELECT a.resource_id, (SELECT group_concat(ts, ',') FROM field_heads x WHERE x.resource_id = a.resource_id AND x.field = 'place') FROM field_heads a WHERE a.field = 'place' AND a.ts = '0' AND EXISTS (SELECT 1 FROM field_heads b WHERE b.resource_id = a.resource_id AND b.field = 'place' AND b.ts <> '0')").unwrap().query_map([], |x| Ok((x.get(0)?, x.get(1)?))).unwrap().map(Result::unwrap).collect();
                assert!(bad.is_empty(), "seed {seed} step {i}: an opening place beside another on {}: {bad:?}", d.name);
            }
        }
        if joined.is_none() && i == steps / 2 {
            let c = p.new_device("late").await;
            if c.kernel().sync_adopt(&*bx).await.unwrap() {
                let c = reopen(c, &p.plugins.clone()).await;
                if std::env::var("ONEDESK_HEAD_TRACE").is_ok() {
                    head_log_install(&c);
                }
                // A cloud drive shows new files late: the join page asks again until the keys are there.
                let mut r = json!(null);
                for _ in 0..10 {
                    round(&p.ds[0], &bx).await;
                    r = c.kernel().sync_join(&*bx).await.unwrap();
                    if r["joined"] == true {
                        break;
                    }
                }
                assert_eq!(r["joined"], true, "seed {seed}: {r}");
                if std::env::var("ONEDESK_SYNC_DEBUG").is_ok() {
                    let n = |d: &Device| -> i64 { d.db().query_row("SELECT count(*) FROM resources", [], |r| r.get(0)).unwrap() };
                    eprintln!("seed {seed} step {i}: late joined {r} rows late {} d0 {}", n(&c), n(&p.ds[0]));
                }
                if std::env::var("ONEDESK_CYCLE_TRACE").is_ok() {
                    for d in p.ds.iter().chain(std::iter::once(&c)) {
                        eprintln!("DB {} = {}", d.name, d.db().path().unwrap_or_default());
                    }
                }
                for d in p.ds.iter().chain(std::iter::once(&c)) {
                    keep_db(d, "join");
                }
                joined = Some(c);
            }
        }
    }
    // Every device has the new version by the end.
    for (k, d) in p.ds.iter().enumerate() {
        if old[k] {
            hold_back(&dir, d, false);
        }
    }
    let mut all: Vec<&Device> = p.ds.iter().collect();
    if let Some(c) = &joined {
        all.push(c);
    }
    for _ in 0..3 {
        settle(&all, &bx).await;
    }
    // 8-0: after the maintenance the box is all in the new lock: every key file of the units' current keys is, and a
    // copy taken now opens nothing with every device's first-generation key; a copy taken before opened only through
    // the old lock's key files (what it read it read through them).
    // (A copy whose old snapshot is the unit's last in an older key writes a new one, and removes the old one in a later
    // pass, once the new one is listed: D884.)
    for _ in 0..6 {
        for d in &all {
            d.kernel().sync_maintain(&*bx, 90).await.unwrap();
        }
        settle(&all, &bx).await;
    }
    // Per unit: the key files of the current epoch all in the new lock, none of an older one left (the cloud drive's
    // own litter, conflict copies and `._` files, is not the box's: like its bin, §9.3).
    let mut units: BTreeMap<String, BTreeMap<u32, std::collections::BTreeSet<String>>> = BTreeMap::new();
    for (name, bytes) in bx.bytes() {
        if !name.contains("/keys/") || !onedesk_formats::boxfile::is_ours(&name) {
            continue;
        }
        let Some((epoch, _, _)) = onedesk_kernel::sync::keys::key_name_parts(&name) else { continue };
        let (h, _) = onedesk_formats::envelope::header(&bytes).unwrap();
        units.entry(name.split("/keys/").next().unwrap().to_string()).or_default().entry(epoch).or_default().extend(h.to.iter().map(|t| h.suite_of(t).to_string()));
    }
    for (u, epochs) in &units {
        if epochs.len() != 1 {
            // What still uses an older epoch, and who has key files of which.
            let mut why = String::new();
            for (name, bytes) in bx.bytes() {
                if !name.starts_with(&format!("{u}/")) || !onedesk_formats::boxfile::is_ours(&name) {
                    continue;
                }
                if name.contains("/keys/") {
                    let suites = onedesk_formats::envelope::header(&bytes).map(|(h, _)| h.to.iter().map(|t| h.suite_of(t).to_string()).collect::<Vec<_>>().join(",")).unwrap_or_default();
                    why.push_str(&format!("\n  {name} {suites}"));
                } else if let Ok(e) = onedesk_formats::boxfile::epoch_of(&bytes) {
                    why.push_str(&format!("\n  {name} epoch {e}"));
                }
            }
            for d in &all {
                let id = people(&d.env.tmp.path().join("identity"), &d.kernel().secrets_for_test()).device_file().unwrap().device;
                why.push_str(&format!("\n  {} = {}", d.name, onedesk_formats::identity::compact(&id)));
                if std::env::var("ONEDESK_SYNC_DEBUG").is_ok() {
                    let db = d.db();
                    let one = |q: &str| -> String { db.query_row(q, [u], |r| r.get::<_, Option<String>>(0)).ok().flatten().unwrap_or_default() };
                    why.push_str(&format!(
                        "\n    writer {} rejoinAfter {} keys {} seen {} journal {}",
                        one("SELECT value FROM meta WHERE key = 'journal.writer' AND ?1 IS NOT NULL"),
                        one("SELECT value FROM meta WHERE key = 'sync.rejoinAfter' AND ?1 IS NOT NULL"),
                        one("SELECT group_concat(epoch, ',') FROM unit_keys WHERE unit = ?1"),
                        one("SELECT group_concat(writer || ':' || upto, ',') FROM journal_seen WHERE unit = ?1"),
                        one("SELECT group_concat(writer || '#' || seq || ' ' || op || ' ' || ts, ' | ') FROM journal WHERE unit = ?1"),
                    ));
                }
            }
            panic!("seed {seed}: unit {u} keeps key files of older epochs: {epochs:?}{why}");
        }
        assert!(epochs.values().all(|s| s.iter().all(|x| x == onedesk_formats::envelope::XWING)), "seed {seed}: unit {u}: {epochs:?}");
    }
    let ours: Vec<(String, Vec<u8>)> = bx.bytes().into_iter().filter(|(n, _)| onedesk_formats::boxfile::is_ours(n)).collect();
    assert_eq!(harvest(&ours, &attacker), (0, 0), "seed {seed}: the copy after opens with the old keys");
    for c in &copies {
        let c: Vec<(String, Vec<u8>)> = c.iter().filter(|(n, _)| onedesk_formats::boxfile::is_ours(n)).cloned().collect();
        let (k, read) = harvest(&c, &attacker);
        assert!(read == 0 || k > 0, "seed {seed}");
    }
    if std::env::var("ONEDESK_SYNC_DEBUG").is_ok() {
        for d in &all {
            let meta: Vec<(String, String)> = d.db().prepare("SELECT key, substr(value, 1, 80) FROM meta WHERE key LIKE 'sync.%' AND key NOT IN ('sync.tipsAt', 'sync.awayDays')").unwrap().query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap().map(Result::unwrap).collect();
            eprintln!("seed {seed}: meta on {}: {meta:?}", d.name);
        }
        // An entry waiting for a resource never seen here ("missing"): what it is, and where every copy has that resource.
        for d in &all {
            let rows: Vec<(String, String, i64, Vec<u8>, bool)> = d.db().prepare("SELECT unit, writer, seq, data, packed FROM journal_waiting WHERE reason = 'missing'").unwrap().query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))).unwrap().map(Result::unwrap).collect();
            for (unit, writer, seq, data, packed) in rows {
                let e: Value = serde_json::from_str(&onedesk_formats::journal::unpack(&data, packed).unwrap()).unwrap();
                let rid = e["rid"].as_str().or(e["id"].as_str()).unwrap_or_default().to_string();
                eprintln!("seed {seed}: on {} waiting {unit} {writer} {seq}: ts {} op {} rid {rid} body {}", d.name, e["ts"], e["op"], e["body"].to_string().chars().take(300).collect::<String>());
                for o in &all {
                    let db = o.db();
                    let row: Option<String> = db.query_row("SELECT json_array(unit, parent_id, deleted_at, kind) FROM resources WHERE id = ?1", [&rid], |r| r.get(0)).ok();
                    let purged: Vec<String> = db.prepare("SELECT ts FROM purged WHERE id = ?1").unwrap().query_map([&rid], |r| r.get(0)).unwrap().map(Result::unwrap).collect();
                    let journal: Vec<String> = db.prepare("SELECT ts || ' ' || unit || ' ' || op || ' ' || writer || ' ' || seq FROM journal WHERE rid = ?1 ORDER BY ts").unwrap().query_map([&rid], |r| r.get(0)).unwrap().map(Result::unwrap).collect();
                    let units: Vec<(String, String)> = db.prepare("SELECT unit, COALESCE(snapshot, '') FROM unit_sync").unwrap().query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))).unwrap().map(Result::unwrap).filter(|(u, _)| *u == unit).map(|(u, s)| (u, s.chars().take(200).collect())).collect();
                    eprintln!("   [{}] row {row:?} purged {purged:?} unit_sync {units:?}\n     journal {journal:?}", o.name);
                }
            }
        }
        for d in &all[1..] {
            for (u, h) in all[0].digests() {
                if d.digests().get(&u) != Some(&h) {
                    let a = onedesk_kernel::digest::parts(&all[0].db(), &u).unwrap();
                    let b = onedesk_kernel::digest::parts(&d.db(), &u).unwrap();
                    eprintln!("seed {seed}: unit {u} differs between {} and {}{}", all[0].name, d.name, explain(&all, &a, &b));
                }
            }
        }
    }
    if std::env::var("ONEDESK_HEAD_TRACE").is_ok() {
        eprintln!("seed {seed}: place heads{}", head_log_diff(&all));
    }
    for d in &all {
        keep_db(d, "end");
    }
    for d in &all[1..] {
        assert_pair(all[0], d);
    }
    for d in &all {
        let w: i64 = d.db().query_row("SELECT count(*) FROM journal_waiting", [], |r| r.get(0)).unwrap();
        assert_eq!(w, 0, "seed {seed}: entries left waiting on {}", d.name);
        let m: i64 = d.db().query_row("SELECT count(*) FROM unit_sync WHERE mismatch IS NOT NULL", [], |r| r.get(0)).unwrap();
        assert_eq!(m, 0, "seed {seed}: the self-check found a difference on {}", d.name);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn three_copies_at_random_through_a_cloudy_box_end_the_same() {
    let seeds: Vec<u64> = std::env::var("ONEDESK_SEED").ok().and_then(|s| s.parse().ok()).map(|s| vec![s]).unwrap_or_else(|| (1..=4).collect());
    for seed in seeds {
        through_the_box_at_random(seed, 160).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "the long run (同-40 through the box, stage 5 §21.1): 40 seeds × 800 steps; ONEDESK_SOAK_MINUTES / ONEDESK_SOAK_DIR for the soak (§21.3)"]
async fn three_copies_at_random_through_a_box_long_run() {
    let seeds: u64 = std::env::var("ONEDESK_SOAK_SEEDS").ok().and_then(|s| s.parse().ok()).unwrap_or(40);
    let first: u64 = std::env::var("ONEDESK_SOAK_FROM").ok().and_then(|s| s.parse().ok()).unwrap_or(100);
    for seed in first..first + seeds {
        through_the_box_at_random(seed, 800).await;
    }
}

/* ------------------------------------------------------------------ stage 5 §21.4: a year through a box */

fn median(v: &mut [f64]) -> f64 {
    v.sort_by(|a, b| a.partial_cmp(b).unwrap());
    if v.is_empty() { 0.0 } else { v[v.len() / 2] }
}

fn p95(v: &mut [f64]) -> f64 {
    v.sort_by(|a, b| a.partial_cmp(b).unwrap());
    if v.is_empty() { 0.0 } else { v[(v.len() * 95 / 100).min(v.len() - 1)] }
}

/// Stage 5 §21.4: the year's workspace `baseline.rs` makes (`ONEDESK_BASELINE_DIR=<dir>`, then
/// `ONEDESK_SYNC_MEASURE=<dir>/scale-1`) put into a folder box: how long the first device's setup takes, how big the
/// box and its snapshots are, how long a round with nothing new takes, how long a new device takes to join, and how
/// long a save takes on that device while it takes 1,000 changes from the box. Prints one `SYNC_MEASURE` JSON line.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "measurement (stage 5 §21.4): ONEDESK_SYNC_MEASURE=<baseline dir>/scale-1; --release --nocapture"]
async fn measure_a_year_through_a_folder_box() {
    let Some(src) = std::env::var_os("ONEDESK_SYNC_MEASURE").map(PathBuf::from) else {
        eprintln!("ONEDESK_SYNC_MEASURE is not set");
        return;
    };
    let ms = |t: std::time::Instant| t.elapsed().as_secs_f64() * 1000.0;
    let work = tempfile::tempdir().unwrap();
    let plugins = work.path().join("plugins");
    copy_dir(&src.join("plugins"), &plugins);
    let d0tmp = tempfile::tempdir().unwrap();
    copy_dir(&src.join("ws"), &d0tmp.path().join("ws"));
    let (h, _) = SecretStoreHandle::memory();
    let id_dir = d0tmp.path().join("identity");
    people(&id_dir, &h).create("Me", "", "d0", None, &[]).unwrap();
    let mut cfg = config_for(&plugins);
    cfg.secrets = h.clone();
    let env = open_with(d0tmp, &plugins, cfg);
    let c = Client::in_proc(env.kernel.clone());
    c.hello().await;
    let d0 = Device { env, c, name: "d0".into() };
    let bx = FolderBox::new(&work.path().join("box"));

    // The first device starts the box: every unit's key, a snapshot of each, the journal as segments.
    let t = std::time::Instant::now();
    d0.kernel().sync_setup(&*bx, "box-resource").await.unwrap();
    let setup_ms = ms(t);
    let files = bx.bytes();
    let box_mb = files.iter().map(|(_, b)| b.len()).sum::<usize>() as f64 / 1e6;
    let snap_mb = files.iter().filter(|(n, _)| n.contains("/snap/")).map(|(_, b)| b.len()).sum::<usize>() as f64 / 1e6;
    let units = files.iter().filter(|(n, _)| n.contains("/snap/")).count();

    // Rounds with nothing new.
    let mut empty = Vec::new();
    for _ in 0..20 {
        let t = std::time::Instant::now();
        round(&d0, &bx).await;
        empty.push(ms(t));
    }

    // A new device joins: adopts the workspace's id, opens again, loads every snapshot and takes the segments.
    let mut p = Person { ds: vec![d0], plugins: plugins.clone(), first: (id_dir, h.clone()), secrets: vec![h] };
    let t = std::time::Instant::now();
    let late = p.new_device("late").await;
    assert!(late.kernel().sync_adopt(&*bx).await.unwrap());
    let late = reopen(late, &p.plugins.clone()).await;
    // The first device hands the unit keys to the new one in its next round.
    round(&p.ds[0], &bx).await;
    let r = late.kernel().sync_join(&*bx).await.unwrap();
    assert_eq!(r["joined"], true, "{r}");
    round(&late, &bx).await;
    let join_ms = ms(t);
    round(&p.ds[0], &bx).await;
    assert_pair(&p.ds[0], &late);

    // 1,000 changes on the first device, then the new one takes them while it saves a page again and again.
    let ids: Vec<String> = p.ds[0]
        .db()
        .prepare("SELECT id FROM resources WHERE kind = 'test.base:page' AND deleted_at IS NULL ORDER BY id LIMIT 1200")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    // The new device saves pages of its own (200 of them in turn, like the baseline's "save any page").
    let (mine, theirs) = ids.split_at(200);
    for (i, id) in theirs.iter().enumerate() {
        p.ds[0].c.ok("page.save", json!({ "target": format!("resource:{id}"), "changes": { "name": format!("changed {i}") } })).await;
    }
    round(&p.ds[0], &bx).await;
    let k = late.kernel().clone();
    let b2 = bx.clone();
    let taking = tokio::spawn(async move { k.sync_round(&*b2).await.unwrap() });
    let mut saves = Vec::new();
    let mut n = 0;
    while !taking.is_finished() {
        n += 1;
        let t = std::time::Instant::now();
        late.c.ok("page.save", json!({ "target": format!("resource:{}", mine[n % mine.len()]), "changes": { "name": format!("saved {n}") } })).await;
        saves.push(ms(t));
    }
    let taken = taking.await.unwrap();
    let mut quiet = Vec::new();
    let sent = late.kernel().writes_sent();
    for i in 0..30 {
        let t = std::time::Instant::now();
        late.c.ok("page.save", json!({ "target": format!("resource:{}", mine[(i + 100) % mine.len()]), "changes": { "name": format!("quiet {i}") } })).await;
        quiet.push(ms(t));
    }
    let per_save = (late.kernel().writes_sent() - sent) as f64 / 30.0;
    round(&late, &bx).await;
    round(&p.ds[0], &bx).await;
    assert_pair(&p.ds[0], &late);

    let out = json!({
        "setupMs": setup_ms.round(),
        "boxMB": (box_mb * 10.0).round() / 10.0,
        "snapshotsMB": (snap_mb * 10.0).round() / 10.0,
        "units": units,
        "emptyRoundMs": { "median": median(&mut empty), "p95": p95(&mut empty) },
        "joinMs": join_ms.round(),
        "takeThousand": { "taken": taken["taken"], "saves": saves.len(), "saveMedianMs": median(&mut saves.clone()), "saveP95Ms": p95(&mut saves), "quietSaveMedianMs": median(&mut quiet), "writesPerSave": per_save },
    });
    println!("SYNC_MEASURE {out}");
}

/// The trial (2026-12-03): the first computer's person has a device revoked before the box (its cutoff is written
/// after the snapshot); the second logs in through the box, joins, and the app is quit and opened again: it is the
/// same writer (taking the other's entries in does not look like a database put back from a backup), and what it
/// writes reaches the first, again and again.
#[tokio::test(flavor = "multi_thread")]
async fn after_joining_through_the_box_and_a_restart_the_second_still_sends() {
    let p = person(2).await;
    let (plugin, kind) = with_folder_plugin(&p.plugins);
    let mut p = p;
    let gone = p.ds.remove(1);
    let lost = people(&gone.env.tmp.path().join("identity"), &gone.kernel().secrets_for_test()).current().unwrap().device.device;
    people(&p.first.0, &p.first.1).revoke(&lost, 0, "old", None).unwrap();
    let a = reopen(p.ds.remove(0), &p.plugins.clone()).await;
    let tmp = tempfile::tempdir().unwrap();
    let folder = std::fs::canonicalize(tmp.path()).unwrap().join("OneDesk box");
    std::fs::create_dir_all(&folder).unwrap();
    let made = a.c.ok("page.save", json!({ "target": format!("new:{kind}"), "changes": { "name": "Box" } })).await;
    let box_id = made["page"]["resourceId"].as_str().unwrap().to_string();
    a.c.ok("plugin.grantFolder", json!({ "plugin": plugin, "path": folder.display().to_string() })).await;
    a.c.ok("page.save", json!({ "target": format!("resource:{box_id}"), "changes": { "body.folder": folder.display().to_string() } })).await;
    let page = make(&a.c, "page", "Written on the first", None).await;
    a.kernel().sync_setup_box(&box_id).await.unwrap();
    let b = p.bare_device().await;
    // The second computer reaches the same folder by another path (a shared folder, mounted).
    let link = tmp.path().join("mounted");
    std::os::unix::fs::symlink(&folder, &link).unwrap();
    b.c.ok("plugin.grantFolder", json!({ "plugin": plugin, "path": link.display().to_string() })).await;
    let started = b.c.ok("sync.pairStart", json!({ "kind": kind, "deviceName": "Mac Pro" })).await;
    let check = started["check"].as_str().unwrap().to_string();
    let reqs = a.c.ok("sync.pairRequests", json!({})).await;
    a.c.ok("sync.pairApprove", json!({ "device": reqs[0]["device"], "check": check })).await;
    assert_eq!(b.c.ok("sync.pairPoll", json!({ "kind": kind })).await["joined"], true);
    p.ds.push(a);
    let b = join_through(&p, &p.ds[0], b, &kind).await;
    // The first's snapshot was written before its keys turned over (a device was revoked): the second opens it all
    // the same — the page and the box's own resource are here (§25.14 item 3).
    let name: Option<String> = b.db().query_row("SELECT name FROM resources WHERE id = ?1", [&page], |r| r.get(0)).ok();
    assert_eq!(name.as_deref(), Some("Written on the first"));
    let has_box: bool = b.db().query_row("SELECT EXISTS(SELECT 1 FROM resources WHERE id = ?1 AND deleted_at IS NULL)", [&box_id], |r| r.get(0)).unwrap();
    assert!(has_box, "the box's resource did not come with the snapshot");
    let writer = |d: &Device| -> String { d.db().query_row("SELECT value FROM meta WHERE key = 'journal.writer'", [], |r| r.get(0)).unwrap() };
    let before = writer(&b);
    let mut b = reopen(b, &p.plugins.clone()).await;
    assert_eq!(writer(&b), before, "a new writer after the restart");
    for i in 0..3 {
        b.c.ok("page.save", json!({ "target": format!("resource:{page}"), "changes": { "body.text": format!("from B {i}") } })).await;
        b.c.ok("sync.now", json!({})).await;
        p.ds[0].c.ok("sync.now", json!({})).await;
        assert_eq!(text(&p.ds[0], &page), Some(format!("from B {i}")));
        b.c.ok("sync.now", json!({})).await;
        b = reopen(b, &p.plugins.clone()).await;
    }
}

/// A copy whose writer changes (its database put back from a backup) sends the new writer's entries from the first:
/// what was sent before was the old writer's.
#[tokio::test(flavor = "multi_thread")]
async fn a_new_writer_sends_its_entries_from_the_first() {
    let p = person(2).await;
    let tmp = tempfile::tempdir().unwrap();
    let bx = FolderBox::new(&tmp.path().join("box"));
    for d in &p.ds {
        d.kernel().sync_setup(&*bx, "box-resource").await.unwrap();
    }
    let page = make(&p.ds[0].c, "page", "Shared", None).await;
    let all: Vec<&Device> = p.ds.iter().collect();
    settle(&all, &bx).await;
    let mut p = p;
    let a = p.ds.remove(0);
    // As if the database were put back: the clock noted in workspace.json is ahead of its journal.
    let file = a.env.tmp.path().join("ws").join("workspace.json");
    let a = {
        let Device { env, c, name } = a;
        drop(c);
        let secrets = env.kernel.secrets_for_test();
        let Env { tmp, kernel } = env;
        kernel.shutdown();
        drop(kernel);
        let mut v: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
        v["clock"] = json!("ffffffffffff0000-x");
        std::fs::write(&file, serde_json::to_vec(&v).unwrap()).unwrap();
        let mut cfg = config_for(&p.plugins);
        cfg.secrets = secrets;
        let env = open_with(tmp, &p.plugins, cfg);
        let c = Client::in_proc(env.kernel.clone());
        c.hello().await;
        Device { env, c, name }
    };
    a.c.ok("page.save", json!({ "target": format!("resource:{page}"), "changes": { "body.text": "after the restore" } })).await;
    round(&a, &bx).await;
    round(&p.ds[0], &bx).await;
    assert_eq!(text(&p.ds[0], &page).as_deref(), Some("after the restore"));
}

#[tokio::test(flavor = "multi_thread")]
async fn an_original_goes_to_the_other_computer_and_checks_the_same_there() {
    // 7-0 §6.4 (D600): an original kept on one computer comes to the other with the next sync — the row through the
    // journal, the bytes as a file — and checking it again there says what it says here.
    let p = person(2).await;
    let tmp = tempfile::tempdir().unwrap();
    let bx = FolderBox::new(&tmp.path().join("box"));
    for d in &p.ds {
        d.kernel().sync_setup(&*bx, "box-resource").await.unwrap();
    }
    let bytes = std::fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join("../formats/tests/data/v1-letter.odletter")).unwrap();
    let h = onedesk_kernel::blobs::hash(&bytes);
    let dir = p.ds[0].kernel().db_path().parent().unwrap().to_path_buf();
    onedesk_kernel::blobs::write_file(&dir, &h, &bytes).unwrap();
    let page = make(&p.ds[0].c, "page", "A letter", None).await;
    let cmd = onedesk_kernel::pipeline::Command::Original { what: "letter-in".into(), rid: Some(page.clone()), blob: h.clone(), size: bytes.len() as i64, ty: onedesk_kernel::originals::TYPE.into(), backed: false };
    p.ds[0].kernel().execute_for_test(onedesk_kernel::pipeline::Actor::User, cmd).await.unwrap();
    let here = p.ds[0].c.ok("original.check", json!({ "digest": h })).await;
    assert_eq!(here["signing"]["status"], "valid", "{here}");
    let all: Vec<&Device> = p.ds.iter().collect();
    settle(&all, &bx).await;
    let there = p.ds[1].c.ok("original.list", json!({})).await;
    assert_eq!((there[0]["what"].as_str(), there[0]["resource"].as_str(), there[0]["here"].clone()), (Some("letter-in"), Some(page.as_str()), json!(true)), "{there}");
    assert_eq!(p.ds[1].c.ok("original.check", json!({ "digest": h })).await, here);
    assert!(!bx.bytes().iter().any(|(_, b)| b.windows(16).any(|w| w == &bytes[30..46])), "not in the clear in the box");
    assert_same(&p.ds);
}

/* ------------------------------------------------------------------ the two-computer trial, §25.14 items 2, 4, 5 */

fn writer_of(d: &Device) -> String {
    d.db().query_row("SELECT value FROM meta WHERE key = 'journal.writer'", [], |r| r.get(0)).unwrap()
}

fn cutoffs(d: &Device) -> i64 {
    d.db().query_row("SELECT count(*) FROM aux_log WHERE what = 'cutoff'", [], |r| r.get(0)).unwrap()
}

fn newest_epoch(d: &Device) -> i64 {
    d.db().query_row("SELECT MAX(epoch) FROM unit_keys", [], |r| r.get(0)).unwrap()
}

fn has_notice(r: &Value, code: &str) -> bool {
    r["notices"].as_array().is_some_and(|n| n.iter().any(|x| x["code"] == code))
}

/// A box file made to look written with a key of an epoch nobody here has been given yet (the epoch is in the clear).
fn as_if_newer_epoch(bx: &FolderBox, name: &str) {
    let path = bx.dir.join(name);
    let mut bytes = std::fs::read(&path).unwrap();
    bytes[5..9].copy_from_slice(&99u32.to_be_bytes());
    std::fs::write(&path, bytes).unwrap();
}

/// §25.14 item 2: the first computer wrote a revoked device's cutoff after its snapshot. The new computer takes the
/// box's entries before it deals with revocations, so it finds that cutoff: no second one, no extra key epoch.
#[tokio::test(flavor = "multi_thread")]
async fn a_new_computer_takes_the_cutoff_written_after_the_snapshot_and_turns_no_key() {
    let mut p = person(2).await;
    let gone = p.ds.remove(1);
    let lost = people(&gone.env.tmp.path().join("identity"), &gone.kernel().secrets_for_test()).current().unwrap().device.device;
    people(&p.first.0, &p.first.1).revoke(&lost, 0, "old", None).unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let bx = FolderBox::new(&tmp.path().join("box"));
    let page = make(&p.ds[0].c, "page", "Written on the first", None).await;
    p.ds[0].kernel().sync_setup(&*bx, "box-resource").await.unwrap();
    assert_eq!(cutoffs(&p.ds[0]), 1);
    assert_eq!(newest_epoch(&p.ds[0]), 2, "the first turned the keys over once");
    let c = p.new_device("d-new").await;
    assert!(c.kernel().sync_adopt(&*bx).await.unwrap());
    let c = reopen(c, &p.plugins.clone()).await;
    assert_eq!(c.kernel().sync_join(&*bx).await.unwrap()["waiting"], "key");
    round(&p.ds[0], &bx).await;
    let r = c.kernel().sync_join(&*bx).await.unwrap();
    assert_eq!(r["joined"], true, "{r}");
    let name: Option<String> = c.db().query_row("SELECT name FROM resources WHERE id = ?1", [&page], |r| r.get(0)).ok();
    assert_eq!(name.as_deref(), Some("Written on the first"));
    assert_eq!(cutoffs(&c), 1, "the new computer wrote a cutoff of its own");
    assert_eq!(newest_epoch(&c), 2, "the new computer turned the keys over again");
    settle(&[&p.ds[0], &c], &bx).await;
    assert_eq!(cutoffs(&p.ds[0]), 1);
    assert_eq!(newest_epoch(&p.ds[0]), 2);
    assert_pair(&p.ds[0], &c);
}

/// §25.14 item 4: another computer's tips do not open on the joining one yet (written with a key it has not been
/// given): what that computer wrote would be left out, so the join waits instead of saying "joined".
#[tokio::test(flavor = "multi_thread")]
async fn joining_waits_while_another_computers_tips_do_not_open() {
    let mut p = person(2).await;
    let tmp = tempfile::tempdir().unwrap();
    let bx = FolderBox::new(&tmp.path().join("box"));
    for d in &p.ds {
        d.kernel().sync_setup(&*bx, "box-resource").await.unwrap();
    }
    let book = make(&p.ds[1].c, "book", "Book of the second", None).await;
    let all: Vec<&Device> = p.ds.iter().collect();
    settle(&all, &bx).await;
    let c = p.new_device("d-new").await;
    assert!(c.kernel().sync_adopt(&*bx).await.unwrap());
    let c = reopen(c, &p.plugins.clone()).await;
    round(&p.ds[0], &bx).await;
    let tips = format!("tips/{}", writer_of(&p.ds[1]));
    let kept = std::fs::read(bx.dir.join(&tips)).unwrap();
    as_if_newer_epoch(&bx, &tips);
    let r = c.kernel().sync_join(&*bx).await.unwrap();
    assert_eq!(r["waiting"], "key", "joined without the second computer's units: {r}");
    std::fs::write(bx.dir.join(&tips), kept).unwrap();
    let r = c.kernel().sync_join(&*bx).await.unwrap();
    assert_eq!(r["joined"], true, "{r}");
    let name: Option<String> = c.db().query_row("SELECT name FROM resources WHERE id = ?1", [&book], |r| r.get(0)).ok();
    assert_eq!(name.as_deref(), Some("Book of the second"));
}

/// §25.14 item 4: in the joining round a unit waits for its key (made after the snapshots, its key not given to this
/// computer yet): not "joined" with that unit missing — the join waits, and asked again it finishes.
#[tokio::test(flavor = "multi_thread")]
async fn joining_waits_while_a_unit_in_the_round_waits_for_its_key() {
    let mut p = person(1).await;
    let tmp = tempfile::tempdir().unwrap();
    let bx = FolderBox::new(&tmp.path().join("box"));
    p.ds[0].kernel().sync_setup(&*bx, "box-resource").await.unwrap();
    // Made after the snapshots: it comes from its entries.
    let book = make(&p.ds[0].c, "book", "A later book", None).await;
    round(&p.ds[0], &bx).await;
    let unit: String = p.ds[0].db().query_row("SELECT unit FROM resources WHERE id = ?1", [&book], |r| r.get(0)).unwrap();
    let c = p.new_device("d-new").await;
    assert!(c.kernel().sync_adopt(&*bx).await.unwrap());
    let c = reopen(c, &p.plugins.clone()).await;
    round(&p.ds[0], &bx).await;
    // The new computer's key of the book's unit has not arrived yet.
    let first = onedesk_formats::identity::compact(&people(&p.first.0, &p.first.1).current().unwrap().device.device);
    let keys: Vec<(PathBuf, Vec<u8>)> = std::fs::read_dir(bx.dir.join(&unit).join("keys"))
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .filter(|p| !p.file_name().unwrap().to_string_lossy().ends_with(&first))
        .map(|p| (p.clone(), std::fs::read(&p).unwrap()))
        .collect();
    assert!(!keys.is_empty());
    for (path, _) in &keys {
        std::fs::remove_file(path).unwrap();
    }
    let r = c.kernel().sync_join(&*bx).await.unwrap();
    assert_eq!(r["waiting"], "key", "joined with the book missing: {r}");
    assert_eq!(c.c.ok("sync.status", json!({})).await["joining"], true);
    for (path, bytes) in keys {
        std::fs::write(path, bytes).unwrap();
    }
    let r = c.kernel().sync_join(&*bx).await.unwrap();
    assert_eq!(r["joined"], true, "{r}");
    let name: Option<String> = c.db().query_row("SELECT name FROM resources WHERE id = ?1", [&book], |r| r.get(0)).ok();
    assert_eq!(name.as_deref(), Some("A later book"));
    settle(&[&p.ds[0], &c], &bx).await;
    assert_pair(&p.ds[0], &c);
}

/// §25.14 item 4: a computer whose tips do not open here is not counted as gone when cleaning: nothing it may not
/// have taken yet is removed from the box.
#[tokio::test(flavor = "multi_thread")]
async fn cleaning_keeps_what_a_computer_with_unreadable_tips_may_still_need() {
    let p = person(2).await;
    let tmp = tempfile::tempdir().unwrap();
    let bx = FolderBox::new(&tmp.path().join("box"));
    for d in &p.ds {
        d.kernel().sync_setup(&*bx, "box-resource").await.unwrap();
    }
    let page = make(&p.ds[0].c, "page", "Shared", None).await;
    let all: Vec<&Device> = p.ds.iter().collect();
    settle(&all, &bx).await;
    // The first writes; the second has not taken it. Its tips have not opened here for a long time.
    p.ds[0].c.ok("page.save", json!({ "target": format!("resource:{page}"), "changes": { "body.text": "not taken yet" } })).await;
    as_if_newer_epoch(&bx, &format!("tips/{}", writer_of(&p.ds[1])));
    let r = round(&p.ds[0], &bx).await;
    assert!(has_notice(&r, "badBoxFile") || has_notice(&r, "waitingForKey"), "{r}");
    let db = p.ds[0].db();
    db.execute("UPDATE peers SET last_tips = 0", []).unwrap();
    // A snapshot that covers it is due.
    db.execute("UPDATE unit_sync SET snapshot = NULL", []).unwrap();
    let before = segments(&bx);
    p.ds[0].kernel().sync_maintain(&*bx, 90).await.unwrap();
    assert_eq!(segments(&bx), before, "segments the second may still need were cleaned away");
    round(&p.ds[1], &bx).await;
    assert_eq!(text(&p.ds[1], &page).as_deref(), Some("not taken yet"));
}

/// §25.14 item 4: the earliest cutoff of a revoked device names none of a writer of it that another copy had taken
/// (the copy that wrote it had never seen that writer): that copy notes how far it had it, and everyone takes as much.
#[tokio::test(flavor = "multi_thread")]
async fn a_cutoff_without_one_of_the_revoked_writers_is_completed_by_a_copy_that_had_it() {
    let p = person(3).await;
    let tmp = tempfile::tempdir().unwrap();
    let bx = FolderBox::new(&tmp.path().join("box"));
    p.ds[0].kernel().sync_setup(&*bx, "box-resource").await.unwrap();
    p.ds[1].kernel().sync_setup(&*bx, "box-resource").await.unwrap();
    p.ds[2].kernel().sync_setup(&*bx, "box-resource").await.unwrap();
    // The third writes; only the second takes it before the third is lost.
    let page = make(&p.ds[2].c, "page", "Before it was lost", None).await;
    round(&p.ds[2], &bx).await;
    round(&p.ds[1], &bx).await;
    let name: Option<String> = p.ds[1].db().query_row("SELECT name FROM resources WHERE id = ?1", [&page], |r| r.get(0)).ok();
    assert_eq!(name.as_deref(), Some("Before it was lost"));
    let lost = people(&p.ds[2].env.tmp.path().join("identity"), &p.ds[2].kernel().secrets_for_test()).current().unwrap().device.device;
    // Lost from now on: what it signed before still reads.
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis() as i64;
    let card = people(&p.first.0, &p.first.1).revoke(&lost, now, "lost", None).unwrap();
    people(&p.ds[1].env.tmp.path().join("identity"), &p.ds[1].kernel().secrets_for_test()).merge_own(&card).unwrap();
    // The first has never seen the third's writer: its cutoff names nothing of it.
    round(&p.ds[0], &bx).await;
    settle(&[&p.ds[0], &p.ds[1]], &bx).await;
    let name: Option<String> = p.ds[0].db().query_row("SELECT name FROM resources WHERE id = ?1", [&page], |r| r.get(0)).ok();
    assert_eq!(name.as_deref(), Some("Before it was lost"), "what the lost device wrote before is left out on the first");
    assert_pair(&p.ds[0], &p.ds[1]);
    assert_eq!(newest_epoch(&p.ds[0]), 2);
    assert_eq!(newest_epoch(&p.ds[1]), 2);
}

/// §25.14 item 4: starting a unit over from a snapshot puts this copy's own entries on it again; one that does not
/// read is not dropped without a word — the unit is not started over, and the round says why.
#[tokio::test(flavor = "multi_thread")]
async fn starting_over_does_not_drop_an_own_entry_that_does_not_read() {
    let p = person(2).await;
    let tmp = tempfile::tempdir().unwrap();
    let bx = FolderBox::new(&tmp.path().join("box"));
    for d in &p.ds {
        d.kernel().sync_setup(&*bx, "box-resource").await.unwrap();
    }
    let page = make(&p.ds[0].c, "page", "Shared", None).await;
    let all: Vec<&Device> = p.ds.iter().collect();
    settle(&all, &bx).await;
    // The second writes, snapshots, and its segments are cleaned away (as if the first had been away long).
    p.ds[1].c.ok("page.save", json!({ "target": format!("resource:{page}"), "changes": { "body.text": "from the second" } })).await;
    round(&p.ds[1], &bx).await;
    p.ds[1].db().execute("UPDATE unit_sync SET snapshot = NULL", []).unwrap();
    for (name, _) in bx.bytes() {
        if name.contains("/snap/") {
            std::fs::remove_file(bx.dir.join(&name)).unwrap();
        }
    }
    assert_eq!(p.ds[1].kernel().sync_maintain(&*bx, 90).await.unwrap()[0], 1, "a snapshot was due");
    let w1 = writer_of(&p.ds[1]);
    for (name, _) in bx.bytes() {
        if name.contains(&format!("/log/{w1}/")) {
            std::fs::remove_file(bx.dir.join(&name)).unwrap();
        }
    }
    // The first's own newest entry does not read any more.
    p.ds[0].c.ok("page.save", json!({ "target": format!("resource:{page}"), "changes": { "name": "Renamed on the first" } })).await;
    let w0 = writer_of(&p.ds[0]);
    let db = p.ds[0].db();
    let unit: String = db.query_row("SELECT unit FROM resources WHERE id = ?1", [&page], |r| r.get(0)).unwrap();
    db.execute("UPDATE journal SET data = x'ff00ff', packed = 1 WHERE unit = ?1 AND writer = ?2 AND seq = (SELECT MAX(seq) FROM journal WHERE unit = ?1 AND writer = ?2)", [&unit, &w0]).unwrap();
    let own = |db: &rusqlite::Connection| -> i64 { db.query_row("SELECT count(*) FROM journal WHERE unit = ?1 AND writer = ?2", [&unit, &w0], |r| r.get(0)).unwrap() };
    let had = own(&db);
    db.execute("UPDATE meta SET value = '0' WHERE key = 'sync.tipsAt'", []).unwrap();
    let r = round(&p.ds[0], &bx).await;
    assert!(!has_notice(&r, "loadedCheckpoint"), "started over and dropped the entry: {r}");
    assert!(has_notice(&r, "unreadableEntries"), "{r}");
    assert_eq!(own(&db), had);
}

/// D780: one of this copy's own entries does not read when it is to go out. It used to go as a blank — on the other
/// computer a permanent deletion it could not check, and what the entry did was lost there without a word. Now
/// neither it nor anything after it goes, the round says why, and the other computer has nothing in its place.
#[tokio::test(flavor = "multi_thread")]
async fn an_own_entry_that_does_not_read_is_not_sent_as_a_deletion() {
    let p = person(2).await;
    let tmp = tempfile::tempdir().unwrap();
    let bx = FolderBox::new(&tmp.path().join("box"));
    for d in &p.ds {
        d.kernel().sync_setup(&*bx, "box-resource").await.unwrap();
    }
    let page = make(&p.ds[0].c, "page", "Shared", None).await;
    let all: Vec<&Device> = p.ds.iter().collect();
    settle(&all, &bx).await;
    let w0 = writer_of(&p.ds[0]);
    let db = p.ds[0].db();
    let unit: String = db.query_row("SELECT unit FROM resources WHERE id = ?1", [&page], |r| r.get(0)).unwrap();
    let last = |db: &rusqlite::Connection| -> i64 { db.query_row("SELECT COALESCE(MAX(seq), 0) FROM journal WHERE unit = ?1 AND writer = ?2", [&unit, &w0], |r| r.get(0)).unwrap() };
    let before = last(&db);
    // Two changes on the first; the first of them does not read any more (its stored bytes damaged).
    p.ds[0].c.ok("page.save", json!({ "target": format!("resource:{page}"), "changes": { "name": "Renamed once" } })).await;
    p.ds[0].c.ok("page.save", json!({ "target": format!("resource:{page}"), "changes": { "name": "Renamed twice" } })).await;
    assert!(last(&db) >= before + 2);
    db.execute("UPDATE journal SET data = x'ff00ff', packed = 1 WHERE unit = ?1 AND writer = ?2 AND seq = ?3", rusqlite::params![unit, w0, before + 1]).unwrap();
    let r = round(&p.ds[0], &bx).await;
    // The second takes what is in the box: nothing in place of the entry, and the page is as it was.
    round(&p.ds[1], &bx).await;
    let d1 = p.ds[1].db();
    let blanks: i64 = d1.query_row("SELECT count(*) FROM journal WHERE writer = ?1 AND op <> 'purge' AND data = CAST('{\"purged\":true}' AS BLOB)", [&w0], |r| r.get(0)).unwrap();
    assert_eq!(blanks, 0, "a blank (a permanent deletion) reached the second in place of the entry");
    let theirs: i64 = d1.query_row("SELECT COALESCE(MAX(seq), 0) FROM journal WHERE unit = ?1 AND writer = ?2", [&unit, &w0], |r| r.get(0)).unwrap();
    assert_eq!(theirs, before, "the second has nothing of the first's from the unreadable entry on");
    let name: String = d1.query_row("SELECT name FROM resources WHERE id = ?1", [&page], |r| r.get(0)).unwrap();
    assert_eq!(name, "Shared");
    // The first says why, and notes nothing from it on as sent.
    assert!(has_notice(&r, "unreadableEntries"), "{r}");
    let sent: i64 = db.query_row("SELECT sent_to FROM unit_sync WHERE unit = ?1", [&unit], |r| r.get(0)).unwrap();
    assert_eq!(sent, before, "nothing from the unreadable entry on went out");
    // Each round says it again, until the entry reads (or the unit is started over from a snapshot).
    let r = round(&p.ds[0], &bx).await;
    assert!(has_notice(&r, "unreadableEntries"), "{r}");
}

/// §25.14 item 4: the box's plugin says a file is there, and the file it was to hand over cannot be read here: an
/// error, not "the box has no such file".
#[tokio::test(flavor = "multi_thread")]
async fn a_file_the_plugin_read_that_does_not_arrive_is_an_error() {
    let mut p = person(1).await;
    let (plugin, kind) = with_folder_plugin(&p.plugins);
    // The copy of the plugin answers "found" and hands nothing over.
    let main = p.plugins.join(&plugin).read_dir().unwrap().flatten().next().unwrap().path().join("main.js");
    let js = std::fs::read_to_string(&main).unwrap();
    let js = js.replace("host.actions.handle(\"read\", (ctx, input) => read(ctx, input));", "host.actions.handle(\"read\", async () => done({ found: true }));");
    assert!(js.contains("done({ found: true })"));
    std::fs::write(&main, js).unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let folder = std::fs::canonicalize(tmp.path()).unwrap().join("OneDesk box");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("box.json"), b"{}").unwrap();
    let c = p.new_device("d-new").await;
    c.c.ok("plugin.grantFolder", json!({ "plugin": plugin, "path": folder.display().to_string() })).await;
    let e = c.kernel().sync_join_kind(&kind).await.unwrap_err();
    assert_eq!(e.params.get("reason").map(String::as_str), Some("boxUnreadable"), "{e:?}");
}

/// §25.14 item 1: a copy whose writer changed (its database put back) still sends what the old writer had not sent.
#[tokio::test(flavor = "multi_thread")]
async fn after_a_new_writer_the_old_writers_unsent_entries_still_go() {
    let p = person(2).await;
    let tmp = tempfile::tempdir().unwrap();
    let bx = FolderBox::new(&tmp.path().join("box"));
    for d in &p.ds {
        d.kernel().sync_setup(&*bx, "box-resource").await.unwrap();
    }
    let page = make(&p.ds[0].c, "page", "Shared", None).await;
    let all: Vec<&Device> = p.ds.iter().collect();
    settle(&all, &bx).await;
    let mut p = p;
    let a = p.ds.remove(0);
    // Written and not sent before the restart.
    a.c.ok("page.save", json!({ "target": format!("resource:{page}"), "changes": { "body.text": "before the restore" } })).await;
    let old = writer_of(&a);
    let file = a.env.tmp.path().join("ws").join("workspace.json");
    let a = {
        let Device { env, c, name } = a;
        drop(c);
        let secrets = env.kernel.secrets_for_test();
        let Env { tmp, kernel } = env;
        kernel.shutdown();
        drop(kernel);
        let mut v: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
        v["clock"] = json!("ffffffffffff0000-x");
        std::fs::write(&file, serde_json::to_vec(&v).unwrap()).unwrap();
        let mut cfg = config_for(&p.plugins);
        cfg.secrets = secrets;
        let env = open_with(tmp, &p.plugins, cfg);
        let c = Client::in_proc(env.kernel.clone());
        c.hello().await;
        Device { env, c, name }
    };
    assert_ne!(writer_of(&a), old);
    a.c.ok("page.save", json!({ "target": format!("resource:{page}"), "changes": { "name": "Renamed after" } })).await;
    round(&a, &bx).await;
    round(&p.ds[0], &bx).await;
    let name: String = p.ds[0].db().query_row("SELECT name FROM resources WHERE id = ?1", [&page], |r| r.get(0)).unwrap();
    assert_eq!(name, "Renamed after");
    assert_eq!(text(&p.ds[0], &page).as_deref(), Some("before the restore"), "the old writer's unsent entry never went");
    settle(&[&a, &p.ds[0]], &bx).await;
    assert_pair(&a, &p.ds[0]);
}

/// §25.14 item 5: this computer has a workspace from the same box already (one that did not finish joining): the new
/// one does not take the same id (it would be counted a copy made by hand and given another, again and again) — the
/// join says which workspace it is.
#[tokio::test(flavor = "multi_thread")]
async fn joining_where_a_workspace_of_the_box_is_already_says_which() {
    let mut p = person(1).await;
    let tmp = tempfile::tempdir().unwrap();
    let bx = FolderBox::new(&tmp.path().join("box"));
    p.ds[0].kernel().sync_setup(&*bx, "box-resource").await.unwrap();
    let ws: String = p.ds[0].db().query_row("SELECT value FROM meta WHERE key = 'workspace_id'", [], |r| r.get(0)).unwrap();
    let c = p.new_device("d-new").await;
    // A leftover from an earlier try, beside it (its folder comes first by name).
    let left = c.env.tmp.path().join("a-leftover");
    std::fs::create_dir_all(&left).unwrap();
    std::fs::write(left.join("workspace.json"), serde_json::to_vec(&json!({ "id": ws, "name": "Work (first try)", "joining": true })).unwrap()).unwrap();
    std::fs::write(left.join("workspace.db"), b"").unwrap();
    let e = c.kernel().sync_adopt(&*bx).await.unwrap_err();
    assert_eq!(e.params.get("reason").map(String::as_str), Some("alreadyHere"), "{e:?}");
    assert_eq!(e.params.get("name").map(String::as_str), Some("Work (first try)"));
    // Without it, the join goes on.
    std::fs::remove_dir_all(&left).unwrap();
    assert!(c.kernel().sync_adopt(&*bx).await.unwrap());
}

/// §25.14 item 5: after taking the box's id the workspace is opened again; the join goes on by itself there (the
/// page that asked may be gone), as soon as the keys are there.
#[tokio::test(flavor = "multi_thread")]
async fn after_opening_again_the_join_goes_on_by_itself() {
    let (mut p, a, folder, plugin, kind, page, _tmp) = first_with_box().await;
    let c = p.new_device("laptop").await;
    c.c.ok("plugin.grantFolder", json!({ "plugin": plugin, "path": folder.display().to_string() })).await;
    let r = c.c.ok("sync.join", json!({ "kind": kind })).await;
    assert_eq!(r["reopen"], true, "{r}");
    let c = reopen(c, &p.plugins.clone()).await;
    a.kernel().sync_now().await.unwrap();
    let mut joined = false;
    for _ in 0..40 {
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
        if !c.c.ok("sync.status", json!({})).await["joining"].as_bool().unwrap() {
            joined = true;
            break;
        }
    }
    assert!(joined, "nobody went on with the join after the workspace opened again");
    let name: Option<String> = c.db().query_row("SELECT name FROM resources WHERE id = ?1", [&page], |r| r.get(0)).ok();
    assert_eq!(name.as_deref(), Some("Written on the first"));
    // The page asking again is answered as joined.
    assert_eq!(c.c.ok("sync.join", json!({ "kind": kind })).await["joined"], true);
}

/// A package file (unsigned, from someone else) of a book `root` named `title` holding `rows` (id, kind, name, text,
/// links), describing `targets`.
/// A page in a test package: (id, kind, name, text, links as (text, id)).
type PackPage<'a> = (&'a str, &'a str, &'a str, &'a str, &'a [(&'a str, &'a str)]);

fn package_file(path: &Path, root: &str, title: &str, rows: &[PackPage], targets: &[(&str, &str, &str, &str)]) {
    use onedesk_formats::package::{PackPlace, PackRow, PackTarget, PackageFile};
    let mut resources = vec![PackRow { id: root.into(), kind: "test.shelf:book".into(), parent: None, pos: 0, name: title.into(), description: String::new(), tags: vec![], body: Default::default(), links: Default::default() }];
    for (i, (id, kind, name, text, links)) in rows.iter().enumerate() {
        let mut body = onedesk_formats::package::JsonMap::new();
        body.insert("text".into(), json!(text));
        resources.push(PackRow {
            id: (*id).into(), kind: format!("test.shelf:{kind}"), parent: Some(root.into()), pos: i as i64, name: (*name).into(), description: String::new(), tags: vec![], body,
            links: links.iter().map(|(a, b)| ((*a).into(), (*b).into())).collect(),
        });
    }
    let pkg = PackageFile {
        format: 2, publisher: "someone-elses-workspace".into(), publisher_name: "Someone".into(), root: root.into(), title: title.into(), edition: 1, printing: 1,
        variant: "teacher".into(), published_at: 1, resources, sealed: vec![], publisher_key: None, signature: None, letter: None, requires: vec![], starter: false, changed: None,
        targets: targets.iter().map(|(id, name, in_root, in_title)| ((*id).into(), PackTarget { name: (*name).into(), place: Some(PackPlace { root: (*in_root).into(), title: (*in_title).into(), ..Default::default() }) })).collect(),
    };
    std::fs::write(path, onedesk_formats::package::write(&pkg, &[], None).unwrap()).unwrap();
}

fn ref_target(d: &Device, source: &str) -> Option<String> {
    d.db().query_row("SELECT target_id FROM refs WHERE source_id = ?1", [source], |r| r.get(0)).unwrap()
}

/// D825: what a package said its references point to goes to the other computers with the copy, so a reference connects
/// alike everywhere — waiting on both, then connected to the same page by id, the reader's switch too — and building
/// the references again from nothing comes out the same.
#[tokio::test(flavor = "multi_thread")]
async fn a_copys_references_connect_alike_on_every_computer() {
    let p = person(2).await;
    let tmp = tempfile::tempdir().unwrap();
    let bx = FolderBox::new(&tmp.path().join("box"));
    for d in &p.ds {
        d.kernel().sync_setup(&*bx, "box-resource").await.unwrap();
    }
    let (a, b) = (&p.ds[0], &p.ds[1]);
    let (tables, units, drill, intro) = ("a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1", "a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2", "b1b1b1b1b1b1b1b1b1b1b1b1b1b1b1b1", "b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2");
    let files = tempfile::tempdir().unwrap();
    let (tf, df) = (files.path().join("tables.odpack"), files.path().join("drill.odpack"));
    package_file(&tf, tables, "Tables", &[(units, "page", "Units", "", &[])], &[]);
    package_file(&df, drill, "Drill", &[(intro, "page", "Intro", "see [[Units]]", &[("Units", units)])], &[(units, "Units", tables, "Tables")]);
    // A page of that name of the person's own, on every computer.
    let namesake = make(&a.c, "page", "Units", None).await;
    a.c.ok("package.import", json!({ "path": df.display().to_string() })).await;
    let all = [a, b];
    settle(&all, &bx).await;
    assert_eq!((ref_target(a, intro), ref_target(b, intro)), (None, None), "waits on both, never the namesake");
    // The switch on one computer holds on the other.
    let root = a.c.ok("resource.get", json!({ "id": intro })).await["copy"]["linksRoot"].clone();
    assert_eq!(root, json!(drill));
    a.c.ok("package.setGuess", json!({ "root": drill, "guess": true })).await;
    settle(&all, &bx).await;
    assert_eq!((ref_target(a, intro), ref_target(b, intro)), (Some(namesake.clone()), Some(namesake.clone())));
    b.c.ok("package.setGuess", json!({ "root": drill, "guess": false })).await;
    settle(&all, &bx).await;
    assert_eq!((ref_target(a, intro), ref_target(b, intro)), (None, None));
    // The book comes on the other computer: connected by id on both.
    b.c.ok("package.import", json!({ "path": tf.display().to_string() })).await;
    settle(&all, &bx).await;
    assert_eq!((ref_target(a, intro), ref_target(b, intro)), (Some(units.into()), Some(units.into())));
    // Built again from nothing (as a migration may ask): the same.
    b.db().execute_batch("DELETE FROM refs; DELETE FROM meta WHERE key = 'refs_built';").unwrap();
    let mut p = p;
    let b = p.ds.pop().unwrap();
    let b = reopen(b, &p.plugins).await;
    assert_eq!(ref_target(&b, intro), Some(units.into()));
}

/* ------------------------------------------------------------------ 8-0 §9: the box moves to the new lock */

/// Two computers of one person: the first holds the root; the second logged in with a OneDesk from before 8-0 (its
/// request listed no receiving key of the new lock). `old`: it also asks for none yet, as an old OneDesk would not (a
/// request set aside makes this one wait).
async fn one_new_one_old(old: bool) -> (Vec<Device>, People, People, Arc<FolderBox>, tempfile::TempDir) {
    use onedesk_formats::doc::Doc;
    use onedesk_formats::identity::{PairRequest, PAIR};
    let (ds, _plugins) = devices::devices(2).await;
    let id = |d: &Device| people(&d.env.tmp.path().join("identity"), &d.kernel().secrets_for_test());
    let (ia, ib) = (id(&ds[0]), id(&ds[1]));
    ia.create("Me", "", "Desk", None, &[]).unwrap();
    let (req, check) = ib.pair_request("K7Q2M4XH", "Old laptop").unwrap();
    let mut r: PairRequest = req.body().unwrap();
    r.box_keys.clear();
    let req = Doc::make(&r, PAIR, &ib.device_signer().unwrap()).unwrap();
    let card = ia.admit(&req, &check).unwrap();
    ib.join_with_card(&card).unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let bx = FolderBox::new(&tmp.path().join("box"));
    ds[0].kernel().sync_setup(&*bx, "box-resource").await.unwrap();
    if old {
        let bdev = onedesk_formats::identity::compact(&ib.device_file().unwrap().device);
        std::fs::create_dir_all(bx.dir.join("pair")).unwrap();
        std::fs::write(bx.dir.join("pair").join(format!("{bdev}-later-aside")), b"{}").unwrap();
    }
    ds[1].kernel().sync_setup(&*bx, "box-resource").await.unwrap();
    (ds, ia, ib, bx, tmp)
}

/// D893 (8-0 §9.2), seed 130's order. The first computer stops the first generation early and moves a book's key to
/// the new lock; nothing is written in the book from then on. A computer joining later knows neither the stop nor
/// that the third has the new lock: it hands the new key on to the third in the old lock. Once the third has the new
/// lock, the late one finds the old lock in that generation and moves the book on again. Every computer takes that
/// generation, though nothing is written with it, and only it is left, in the new lock only.
#[tokio::test(flavor = "multi_thread")]
async fn every_copy_ends_on_one_key_of_a_book_nobody_writes_in_any_more() {
    use onedesk_formats::algorithms::Status;
    use onedesk_formats::envelope::{SUITE, XWING};
    let mut p = person_partly_old(3).await;
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("box");
    let bx = FolderBox::new(&dir);
    p.ds[0].kernel().sync_setup(&*bx, "box-resource").await.unwrap();
    for d in &p.ds[1..] {
        hold_back(&dir, d, true);
        d.kernel().sync_setup(&*bx, "box-resource").await.unwrap();
    }
    let book = make(&p.ds[0].c, "book", "Z", None).await;
    make(&p.ds[0].c, "page", "In Z", Some(&book)).await;
    {
        let ds: Vec<&Device> = p.ds.iter().collect();
        rounds(&ds, &bx, 1).await;
    }
    let late = p.new_device("late").await;
    assert!(late.kernel().sync_adopt(&*bx).await.unwrap());
    let late = reopen(late, &p.plugins.clone()).await;
    let (d0, d1, d2) = (&p.ds[0], &p.ds[1], &p.ds[2]);
    // The second gets the new version; the first stops the first generation early and moves the keys on.
    hold_back(&dir, d1, false);
    rounds(&[d1, d0, d1], &bx, 1).await;
    let id0 = people(&p.first.0, &p.first.1);
    let mut st = id0.alg_state();
    assert!(st.tighten(SUITE, Status::VerifyOnly, 1));
    id0.save_alg_state(&st).unwrap();
    rounds(&[d0, d1], &bx, 2).await;
    // The late one joins: it hands the book's new key on to the third, still old to it, in the old lock.
    round(d0, &bx).await;
    assert_eq!(late.kernel().sync_join(&*bx).await.unwrap()["joined"], true);
    let suites = |bx: &FolderBox| -> BTreeMap<u32, std::collections::BTreeSet<String>> {
        let mut out: BTreeMap<u32, std::collections::BTreeSet<String>> = BTreeMap::new();
        for (name, bytes) in bx.bytes().into_iter().filter(|(n, _)| n.starts_with(&format!("{book}/keys/"))) {
            let Some((epoch, _, _)) = onedesk_kernel::sync::keys::key_name_parts(&name) else { continue };
            let Ok((h, _)) = onedesk_formats::envelope::header(&bytes) else { continue };
            out.entry(epoch).or_default().extend(h.to.iter().map(|t| h.suite_of(t).to_string()));
        }
        out
    };
    let top = |d: &Device| -> i64 { d.db().query_row("SELECT MAX(epoch) FROM unit_keys WHERE unit = ?1", [&book], |r| r.get(0)).unwrap() };
    let w = |d: &Device| -> String { d.db().query_row("SELECT value FROM meta WHERE key = 'journal.writer'", [], |r| r.get(0)).unwrap() };
    // It handed the book's key on to the third in the old lock, found the old lock in that generation, and moved the
    // book on.
    assert!(suites(&bx).get(&(top(d0) as u32)).is_some_and(|x| x.contains(SUITE)), "the old lock in that generation: {:?}", suites(&bx));
    assert!(top(&late) > top(d0), "the late one moved the book on: {} {}", top(&late), top(d0));
    // As the cleaning left it in the long run: the late one's snapshots of the book went with newer sets, and it never
    // wrote the book's `seen` again. Nothing in the book is in the new key.
    let lw = w(&late);
    for (name, _) in bx.bytes() {
        if name.starts_with(&format!("{book}/")) && (name.ends_with(&format!("-{lw}")) || name.ends_with(&format!("/seen/{lw}"))) {
            std::fs::remove_file(dir.join(&name)).unwrap();
        }
    }
    rounds(&[d0, d1], &bx, 2).await;
    assert_eq!((top(d0), top(d1)), (top(&late), top(&late)), "the others take the generation the late one moved the book to");
    // The third gets the new version.
    hold_back(&dir, d2, false);
    let all = [d2, d0, d1, &late];
    rounds(&all, &bx, 4).await;
    let t = top(&late);
    assert_eq!((top(d0), top(d1), top(d2)), (t, t, t), "every computer on the same generation of the book's key");
    let s = suites(&bx);
    assert_eq!(s.len(), 1, "one generation of the book's key is left: {s:?}");
    assert!(s.values().all(|x| x.iter().all(|y| y == XWING)), "{s:?}");
    assert_pair(d0, &late);
}

/// The suites of every key file in the box, by epoch.
fn key_suites(bx: &FolderBox) -> BTreeMap<u32, std::collections::BTreeSet<String>> {
    let mut out: BTreeMap<u32, std::collections::BTreeSet<String>> = BTreeMap::new();
    for (name, bytes) in bx.bytes() {
        let Some((epoch, _, _)) = name.contains("/keys/").then(|| onedesk_kernel::sync::keys::key_name_parts(&name)).flatten() else { continue };
        // A cloud drive's `._` litter is not an envelope.
        let Ok((h, _)) = onedesk_formats::envelope::header(&bytes) else { continue };
        out.entry(epoch).or_default().extend(h.to.iter().map(|t| h.suite_of(t).to_string()));
    }
    out
}

/// A first-generation receiving key, as whoever copied it off a computer would hold it.
struct OldKey {
    device: String,
    seed: [u8; 32],
}

impl onedesk_formats::envelope::BoxOpener for OldKey {
    fn device(&self) -> String {
        self.device.clone()
    }
    fn open(&self, suite: &str, enc: &[u8], ct: &[u8], info: &[u8], aad: &[u8]) -> Result<Vec<u8>, onedesk_formats::FormatError> {
        onedesk_formats::envelope::open_with_suite(suite, &self.seed, enc, ct, info, aad)
    }
}

fn old_key(d: &Device, id: &People) -> OldKey {
    let hex = d.kernel().secrets_for_test().0.get(onedesk_kernel::person::BOX_ACCOUNT).unwrap().unwrap();
    let seed: [u8; 32] = (0..32).map(|i| u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).unwrap()).collect::<Vec<_>>().try_into().unwrap();
    OldKey { device: id.device_file().unwrap().device, seed }
}

/// What the holder of `keys` reads of a copy of the box: the book keys it opens, and how many content files those open.
fn harvest(files: &[(String, Vec<u8>)], keys: &[OldKey]) -> (usize, usize) {
    let mut unit_keys = Vec::new();
    for (name, bytes) in files.iter().filter(|(n, _)| n.contains("/keys/")) {
        let unit = name.split("/keys/").next().unwrap();
        for k in keys {
            if let Ok((key, _, _)) = onedesk_formats::boxfile::open_key_file(bytes, unit, k, &|_: &str| None) {
                unit_keys.push(key);
            }
        }
    }
    let read = files.iter().filter(|(n, b)| !n.contains("/keys/") && unit_keys.iter().any(|k| onedesk_formats::boxfile::decrypt(k, n, b).is_ok())).count();
    (unit_keys.len(), read)
}

async fn rounds(ds: &[&Device], bx: &FolderBox, n: usize) {
    for _ in 0..n {
        settle(ds, bx).await;
        for d in ds {
            d.kernel().sync_maintain(bx, 90).await.unwrap();
        }
    }
}

async fn status(d: &Device) -> Value {
    d.c.ok("sync.status", json!({})).await
}

/// 8-0 §9.6: once both computers have the new lock the box gets new keys in it only (`rekey` in the log), is settled,
/// its files are encrypted again and the old key files go. The drill: someone holding both computers' first-generation
/// receiving keys reads everything of a copy of the box taken before, and nothing of one taken after.
#[tokio::test(flavor = "multi_thread")]
async fn the_box_moves_to_the_new_lock_and_a_copy_taken_before_is_all_the_old_lock_opens() {
    use onedesk_formats::envelope::{SUITE, XWING};
    let (ds, ia, ib, bx, _tmp) = one_new_one_old(true).await;
    let (a, b) = (&ds[0], &ds[1]);
    let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR".to_vec();
    png.extend([0, 0, 0, 3, 0, 0, 0, 2, 8, 6, 0, 0, 0, 42]);
    let info = a.c.call_as(Some("t"), "blob.put", json!({ "data": onedesk_kernel::secrets::base64(&png) })).await.unwrap();
    let h = info["blob"].as_str().unwrap().to_string();
    let page = make(&a.c, "page", "Before", None).await;
    a.c.ok("page.save", json!({ "target": format!("resource:{page}"), "changes": { "body.text": format!("secret before ![x](blob:{h})") } })).await;
    rounds(&[a, b], &bx, 1).await;
    assert_eq!(text(b, &page), Some(format!("secret before ![x](blob:{h})")));
    // The old laptop's key went in the old lock; nothing changed key yet; the status page waits for it.
    let suites = key_suites(&bx);
    assert_eq!(suites.keys().copied().collect::<Vec<_>>(), vec![1]);
    assert!(suites[&1].contains(SUITE) && suites[&1].contains(XWING), "{suites:?}");
    let s = status(a).await;
    assert_eq!(s["encryption"]["waiting"], json!(["Old laptop"]), "{s}");
    let attacker = [old_key(a, &ia), old_key(b, &ib)];
    let before = bx.bytes();
    let (k, read) = harvest(&before, &attacker);
    assert!(k > 0 && read > 0, "the drill is real: the copy from before opens ({k} keys, {read} files)");

    // The laptop is updated: it asks for its key of the new lock through the box; then the box moves.
    let bdev = onedesk_formats::identity::compact(&ib.device_file().unwrap().device);
    std::fs::remove_file(bx.dir.join("pair").join(format!("{bdev}-later-aside"))).unwrap();
    rounds(&[b, a, b], &bx, 1).await;
    assert!(ia.me().unwrap().devices.values().all(|(c, _)| !c.box_keys().unwrap().is_empty()), "both list the new lock");
    a.c.ok("page.save", json!({ "target": format!("resource:{page}"), "changes": { "name": "After" } })).await;
    rounds(&[a, b], &bx, 3).await;
    for d in [a, b] {
        let n: i64 = d.db().query_row("SELECT count(*) FROM aux_log WHERE what = 'rekey' AND json_extract(data, '$.reason') = 'suite'", [], |r| r.get(0)).unwrap();
        assert!(n >= 1, "a rekey record");
    }
    let suites = key_suites(&bx);
    assert!(suites.values().all(|s| s.iter().all(|x| x == XWING)), "only the new lock is left: {suites:?}");
    assert!(!suites.contains_key(&1), "the old key files are gone: {suites:?}");
    let s = status(a).await;
    assert_eq!((s["encryption"]["oldFiles"].as_f64(), s["encryption"]["waiting"].clone()), (Some(0.0), json!([])), "{s}");
    assert!(s["encryption"]["rekeyedAt"].as_f64().is_some(), "{s}");
    let name: String = b.db().query_row("SELECT name FROM resources WHERE id = ?1", [&page], |r| r.get(0)).unwrap();
    assert_eq!(name, "After");
    assert_same(&ds);
    // The drill, after: no key file opens with the first generation's keys, so nothing is read; and the keys taken
    // from the copy before open nothing that is there now.
    let after = bx.bytes();
    assert_eq!(harvest(&after, &attacker), (0, 0));
    let mut leaked = Vec::new();
    for (name, bytes) in before.iter().filter(|(n, _)| n.contains("/keys/")) {
        let unit = name.split("/keys/").next().unwrap();
        for k in &attacker {
            if let Ok((key, _, _)) = onedesk_formats::boxfile::open_key_file(bytes, unit, k, &|_: &str| None) {
                leaked.push(key);
            }
        }
    }
    let opened: Vec<&String> = after.iter().filter(|(n, b)| leaked.iter().any(|k| onedesk_formats::boxfile::decrypt(k, n, b).is_ok())).map(|(n, _)| n).collect();
    assert!(opened.is_empty(), "the old keys still open: {opened:?}");
}

/// 8-0 §9.6: an old computer holds the box back (the status page says so) and goes on syncing; once the first
/// generation is stopped early the box moves anyway and the old one is told to update. With "encrypt old files again"
/// off, only the keys change and the status counts the old files.
#[tokio::test(flavor = "multi_thread")]
async fn an_old_computer_holds_the_box_back_until_the_old_lock_is_stopped() {
    use onedesk_formats::algorithms::Status;
    use onedesk_formats::envelope::SUITE;
    let (ds, ia, _ib, bx, _tmp) = one_new_one_old(true).await;
    let (a, b) = (&ds[0], &ds[1]);
    a.c.ok("workspace.setConfig", json!({ "name": "sync.reencrypt", "value": "off" })).await;
    let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR".to_vec();
    png.extend([0, 0, 0, 3, 0, 0, 0, 2, 8, 6, 0, 0, 0, 7]);
    let info = a.c.call_as(Some("t"), "blob.put", json!({ "data": onedesk_kernel::secrets::base64(&png) })).await.unwrap();
    let h = info["blob"].as_str().unwrap().to_string();
    let page = make(&a.c, "page", "P", None).await;
    a.c.ok("page.save", json!({ "target": format!("resource:{page}"), "changes": { "body.text": format!("![x](blob:{h})") } })).await;
    rounds(&[a, b], &bx, 2).await;
    let rekeys = |d: &Device| -> i64 { d.db().query_row("SELECT count(*) FROM aux_log WHERE what = 'rekey'", [], |r| r.get(0)).unwrap() };
    assert_eq!(rekeys(a), 0, "held back by the old laptop");
    b.c.ok("page.save", json!({ "target": format!("resource:{page}"), "changes": { "name": "From the old one" } })).await;
    rounds(&[a, b], &bx, 1).await;
    let name: String = a.db().query_row("SELECT name FROM resources WHERE id = ?1", [&page], |r| r.get(0)).unwrap();
    assert_eq!(name, "From the old one", "it syncs as before");
    // The first generation stopped early on the first computer: the box moves; the old laptop gets no new key.
    let mut st = ia.alg_state();
    assert!(st.tighten(SUITE, Status::VerifyOnly, 1));
    ia.save_alg_state(&st).unwrap();
    rounds(&[a], &bx, 1).await;
    assert_eq!(rekeys(a), 1);
    let suites = key_suites(&bx);
    let newest = *suites.keys().max().unwrap();
    assert!(!suites[&newest].contains(SUITE), "{suites:?}");
    let s = status(a).await;
    assert_eq!(s["encryption"]["leftOut"], json!(["Old laptop"]), "{s}");
    // Encrypting again is off: the picture stays in the old key; the status counts it.
    assert_eq!(s["encryption"]["reencryptOff"], json!(true), "{s}");
    assert_eq!(s["encryption"]["oldFiles"].as_f64(), Some(1.0), "{s}");
    let blob = bx.bytes().into_iter().find(|(n, _)| n.contains("/blob/")).unwrap();
    assert_eq!(onedesk_formats::boxfile::epoch_of(&blob.1).unwrap(), 1);
}

/// D888 (§28 cases 2 and 3): a copy that deleted a book for good loads a snapshot of the book's unit written by a copy
/// that had not seen the deletion (a unit new to it, or built again): the book does not come back; a page made in it
/// meanwhile on the other copy comes, at the unit's top, as it does when its entry arrives.
#[tokio::test(flavor = "multi_thread")]
async fn a_snapshot_from_before_a_permanent_deletion_does_not_bring_it_back() {
    let p = person(2).await;
    let tmp = tempfile::tempdir().unwrap();
    let bx = FolderBox::new(&tmp.path().join("box"));
    for d in &p.ds {
        d.kernel().sync_setup(&*bx, "box-resource").await.unwrap();
    }
    let (a, b) = (&p.ds[0], &p.ds[1]);
    let book = make(&a.c, "book", "Book", None).await;
    let page = make(&a.c, "page", "Page", Some(&book)).await;
    settle(&[a, b], &bx).await;
    let unit: String = b.db().query_row("SELECT unit FROM resources WHERE id = ?1", [&page], |r| r.get(0)).unwrap();
    // The second, not having seen the deletion yet, makes a page in the book and writes the unit's snapshot.
    let meanwhile = make(&b.c, "page", "Meanwhile", Some(&book)).await;
    let snap = onedesk_kernel::sync::snapshot::take(&b.db(), &unit, &writer_of(b), "01a3000000000000-ffffffffffffffff").unwrap();
    a.c.ok("resource.delete", json!({ "id": book })).await;
    a.c.ok("resource.purge", json!({ "id": book })).await;
    round(a, &bx).await;
    let mut data = serde_json::to_value(&snap).unwrap();
    data["joining"] = json!(false);
    a.kernel().execute_for_test(onedesk_kernel::pipeline::Actor::Sync, onedesk_kernel::pipeline::Command::LoadSnapshot(Box::new(data))).await.unwrap();
    let back: i64 = a.db().query_row("SELECT count(*) FROM resources WHERE id IN (?1, ?2)", [&book, &page], |r| r.get(0)).unwrap();
    assert_eq!(back, 0, "what was deleted for good came back from the snapshot");
    let heads: i64 = a.db().query_row("SELECT count(*) FROM field_heads WHERE resource_id IN (?1, ?2)", [&book, &page], |r| r.get(0)).unwrap();
    assert_eq!(heads, 0);
    let parent: Option<Option<String>> = a.db().query_row("SELECT parent_id FROM resources WHERE id = ?1", [&meanwhile], |r| r.get(0)).ok();
    assert!(matches!(parent, Some(ref x) if x.as_deref() != Some(book.as_str())), "the page made meanwhile stays, not under the book: {parent:?}");
    // And it stands as on the copy that took the deletion's entry with the page already there.
    settle(&[a, b], &bx).await;
    assert_pair(a, b);
}

/// §28 case 1, as the long run's seed 108 had it: a page moved from one book into another while another copy renamed
/// it in the first. The first book's snapshot holds the rename (its entry is not taken again after it) but no longer
/// the page; the second book's snapshot is from before the rename; the first book's entries are cleaned away and the
/// cloud drive does not list the second copy's snapshot of the second book yet. A third copy joins from those.
/// Returns the box, the page, and the third copy (settled with the others).
async fn moved_away_and_renamed_where_it_was(p: &mut Person, tmp: &Path, before_d887: bool) -> (Arc<FolderBox>, String, Device) {
    for d in &p.ds {
        d.kernel().sync_as_before_d887_for_test(before_d887);
    }
    let dir = tmp.join("box");
    let bx = FolderBox::new(&dir);
    for d in &p.ds {
        d.kernel().sync_setup(&*bx, "box-resource").await.unwrap();
    }
    let first = make(&p.ds[0].c, "book", "First", None).await;
    let second = make(&p.ds[0].c, "book", "Second", None).await;
    let page = make(&p.ds[0].c, "page", "Page", Some(&first)).await;
    {
        let all: Vec<&Device> = p.ds.iter().collect();
        settle(&all, &bx).await;
    }
    let unit_of = |d: &Device, id: &str| -> String { d.db().query_row("SELECT unit FROM resources WHERE id = ?1", [id], |r| r.get(0)).unwrap() };
    let (u1, u2) = (unit_of(&p.ds[0], &first), unit_of(&p.ds[0], &second));
    assert_ne!(u1, u2);
    // The box as it is now, for the first copy to go on with (it does not see the rename).
    let behind = tmp.join("behind");
    copy_dir(&dir, &behind);
    let old = FolderBox::new(&behind);
    {
        let (a, b) = (&p.ds[0], &p.ds[1]);
        // At the same time: the first moves the page into the second book; the second renames it (in the first book).
        a.c.ok("tree.move", json!({ "tree": "resources", "key": page, "target": second, "position": "inside" })).await;
        b.c.ok("page.save", json!({ "target": format!("resource:{page}"), "changes": { "name": "Renamed" } })).await;
        // The first sends the move into both boxes and writes the second book's snapshot without the rename.
        round(a, &bx).await;
        round(a, &old).await;
        a.db().execute("UPDATE unit_sync SET snapshot = NULL WHERE unit = ?1", [&u2]).unwrap();
        a.kernel().sync_maintain(&*old, 90).await.unwrap();
        // The second takes the move, sends the rename and writes the first book's snapshot, with the rename.
        round(b, &bx).await;
        round(b, &bx).await;
        b.db().execute("UPDATE unit_sync SET snapshot = NULL WHERE unit = ?1", [&u1]).unwrap();
        b.kernel().sync_maintain(&*bx, 90).await.unwrap();
        // The second book's snapshot from the first copy goes into the box.
        let have: std::collections::BTreeSet<String> = bx.bytes().into_iter().map(|(n, _)| n).collect();
        for (n, bytes) in old.bytes() {
            if n.starts_with(&format!("{u2}/snap/")) && !have.contains(&n) {
                let to = dir.join(&n);
                std::fs::create_dir_all(to.parent().unwrap()).unwrap();
                std::fs::write(to, bytes).unwrap();
            }
        }
    }
    // Both take everything; what every copy has is cleaned from the box (the snapshots stay as they are).
    for _ in 0..3 {
        for d in &p.ds {
            round(d, &bx).await;
            d.kernel().sync_maintain(&*bx, 90).await.unwrap();
        }
    }
    // The cloud drive does not list the second copy's snapshot of the second book yet (its set is partly there).
    let hidden: Vec<(PathBuf, PathBuf)> = bx
        .bytes()
        .into_iter()
        .filter(|(n, _)| n.starts_with(&format!("{u2}/snap/")) && n.ends_with(&writer_of(&p.ds[1])))
        .map(|(n, _)| (dir.join(&n), tmp.join(n.replace('/', "_"))))
        .collect();
    assert_eq!(hidden.len(), 1);
    for (from, to) in &hidden {
        std::fs::rename(from, to).unwrap();
    }
    let c = p.new_device("late").await;
    assert!(c.kernel().sync_adopt(&*bx).await.unwrap());
    let c = reopen(c, &p.plugins.clone()).await;
    round(&p.ds[0], &bx).await;
    assert_eq!(c.kernel().sync_join(&*bx).await.unwrap()["joined"], true);
    for (from, to) in &hidden {
        std::fs::rename(to, from).unwrap();
    }
    c.kernel().sync_as_before_d887_for_test(before_d887);
    let all: Vec<&Device> = p.ds.iter().chain(std::iter::once(&c)).collect();
    settle(&all, &bx).await;
    (bx, page, c)
}

fn name_of(d: &Device, id: &str) -> String {
    d.db().query_row("SELECT name FROM resources WHERE id = ?1", [id], |r| r.get(0)).unwrap()
}

/// D887 (§28 case 1): the copy joining from those snapshots still has the rename.
#[tokio::test(flavor = "multi_thread")]
async fn a_change_made_in_the_book_a_page_left_reaches_a_copy_joining_from_snapshots() {
    let mut p = person(2).await;
    let tmp = tempfile::tempdir().unwrap();
    let (_bx, page, c) = moved_away_and_renamed_where_it_was(&mut p, tmp.path(), false).await;
    assert_eq!(name_of(&p.ds[0], &page), "Renamed");
    assert_eq!(name_of(&c, &page), "Renamed", "the joining copy lost the rename");
    assert_pair(&p.ds[0], &c);
}


/// D889 (§28 case 4): the workspace unit built from a snapshot that holds where a book stands (its place entry is not
/// taken again, and the place is kept for the book until it comes); then the book's own entries arrive, its parent
/// page deleted for good here: no opening place beside the one kept for it.
#[tokio::test(flavor = "multi_thread")]
async fn a_root_whose_place_came_first_gets_no_opening_place_beside_it() {
    let p = person(2).await;
    let tmp = tempfile::tempdir().unwrap();
    let bx = FolderBox::new(&tmp.path().join("box"));
    for d in &p.ds {
        d.kernel().sync_setup(&*bx, "box-resource").await.unwrap();
    }
    let (a, b) = (&p.ds[0], &p.ds[1]);
    let outer = make(&a.c, "page", "Outer", None).await;
    settle(&[a, b], &bx).await;
    // At the same time: the second deletes the page for good; the first makes a book under it (a unit of its own,
    // whose place is the workspace unit's register).
    b.c.ok("resource.delete", json!({ "id": outer })).await;
    b.c.ok("resource.purge", json!({ "id": outer })).await;
    round(b, &bx).await;
    let inner = make(&a.c, "book", "Inner", Some(&outer)).await;
    let ws: String = a.db().query_row("SELECT unit FROM resources WHERE id = ?1", [&outer], |r| r.get(0)).unwrap();
    let own: String = a.db().query_row("SELECT unit FROM resources WHERE id = ?1", [&inner], |r| r.get(0)).unwrap();
    assert_ne!(own, ws, "the book is a unit of its own");
    round(a, &bx).await;
    // The first's snapshot of the workspace unit, with the book's place in it (and the page, which it still has).
    let snap = onedesk_kernel::sync::snapshot::take(&a.db(), &ws, &writer_of(a), "01a3000000000000-ffffffffffffffff").unwrap();
    assert!(snap.places.iter().any(|pl| pl.0 == inner), "the snapshot says where the book stands");
    let mut data = serde_json::to_value(&snap).unwrap();
    data["joining"] = json!(false);
    b.kernel().execute_for_test(onedesk_kernel::pipeline::Actor::Sync, onedesk_kernel::pipeline::Command::LoadSnapshot(Box::new(data))).await.unwrap();
    let places = |d: &Device| -> Vec<String> { d.db().prepare("SELECT ts FROM field_heads WHERE resource_id = ?1 AND field = 'place' ORDER BY ts").unwrap().query_map([&inner], |r| r.get(0)).unwrap().map(Result::unwrap).collect() };
    assert_eq!(places(b).len(), 1, "the place is kept for the book");
    // The book's own entries.
    round(b, &bx).await;
    let early = places(b);
    assert!(!(early.contains(&"0".to_string()) && early.len() > 1), "an opening place beside the kept one: {early:?}");
    settle(&[a, b], &bx).await;
    assert_eq!(places(b), places(a));
    assert_pair(a, b);
}


/* ------------------------------------------------- D891: snapshots of two moments meeting in one copy */

/// A snapshot of `unit` as copy `d` has it now (what its maintenance would write).
fn snapshot_now(d: &Device, unit: &str) -> Value {
    std::thread::sleep(std::time::Duration::from_millis(3));
    let ms = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis();
    let s = onedesk_kernel::sync::snapshot::take(&d.db(), unit, &writer_of(d), &format!("{ms:016x}")).unwrap();
    serde_json::to_value(&s).unwrap()
}

/// Loads snapshots into a copy the way joining does: each (in this order), then the places of other units' roots
/// each holds.
async fn load_joining(d: &Device, snaps: &[&Value]) {
    use onedesk_kernel::pipeline::{Actor, Command};
    for s in snaps {
        let mut data = (*s).clone();
        data["joining"] = Value::Bool(true);
        d.kernel().execute_for_test(Actor::Sync, Command::LoadSnapshot(Box::new(data))).await.unwrap();
    }
    for s in snaps {
        if s["places"].as_array().is_none_or(|p| p.is_empty()) {
            continue;
        }
        let mut data = (*s).clone();
        for k in ["rows", "heads", "replaced", "purged", "aux", "elsewhere"] {
            data[k] = json!([]);
        }
        data["cover"] = json!({});
        data["joining"] = Value::Bool(true);
        data["placesOnly"] = Value::Bool(true);
        d.kernel().execute_for_test(Actor::Sync, Command::LoadSnapshot(Box::new(data))).await.unwrap();
    }
}




/// D894 (§28.1, seed 108 case A): a page's text written in the workspace unit, then its parent moved into a book and
/// the text written again there, replacing the first. A copy that has both starts the workspace unit again from a
/// snapshot from before the first write: the page is in the book here, so it keeps its own row — and the first write,
/// taken again after the snapshot, is still replaced: it does not come back beside the second.
#[tokio::test(flavor = "multi_thread")]
async fn a_text_replaced_in_another_unit_stays_replaced_after_a_restart_from_a_snapshot() {
    let p = person(2).await;
    let tmp = tempfile::tempdir().unwrap();
    let bx = FolderBox::new(&tmp.path().join("box"));
    for d in &p.ds {
        d.kernel().sync_setup(&*bx, "box-resource").await.unwrap();
    }
    let (a, b) = (&p.ds[0], &p.ds[1]);
    let book = make(&a.c, "book", "B", None).await;
    let q = make(&a.c, "page", "Q", None).await;
    let page = make(&a.c, "page", "P", Some(&q)).await;
    settle(&[a, b], &bx).await;
    let ws = unit_of_row(a, &page);
    let before = snapshot_now(b, &ws);
    let save = json!({ "target": format!("resource:{page}"), "changes": { "body.text": "first" } });
    a.c.ok("page.save", save).await;
    a.c.ok("tree.move", json!({ "tree": "resources", "key": q, "target": book, "position": "inside" })).await;
    a.c.ok("page.save", json!({ "target": format!("resource:{page}"), "changes": { "body.text": "second" } })).await;
    assert_eq!(unit_of_row(a, &page), book);
    settle(&[a, b], &bx).await;
    assert_eq!(heads_of(b, &page, "body.text").len(), 1);
    // The second starts the workspace unit again from the snapshot from before (as after a gap in the box).
    let mut data = before.clone();
    data["joining"] = Value::Bool(false);
    b.kernel().execute_for_test(onedesk_kernel::pipeline::Actor::Sync, onedesk_kernel::pipeline::Command::LoadSnapshot(Box::new(data))).await.unwrap();
    settle(&[a, b], &bx).await;
    assert_eq!(heads_of(b, &page, "body.text"), heads_of(a, &page, "body.text"), "the first write stays replaced");
    assert_pair(a, b);
}

/// D903 (§28.1, seed 127 run Q3-15): as D894, but the page is made after the snapshot, so the snapshot does not hold
/// it. The copy that wrote the second text starts the workspace unit again from that snapshot: the page is not one of
/// its rows and stays as it is here — and the first write, taken again after the snapshot, came back beside the second
/// as a head, on this copy alone.
#[tokio::test(flavor = "multi_thread")]
async fn a_text_replaced_in_another_unit_stays_replaced_after_a_restart_from_a_snapshot_from_before_the_page() {
    let p = person(2).await;
    let tmp = tempfile::tempdir().unwrap();
    let bx = FolderBox::new(&tmp.path().join("box"));
    for d in &p.ds {
        d.kernel().sync_setup(&*bx, "box-resource").await.unwrap();
    }
    let (a, b) = (&p.ds[0], &p.ds[1]);
    let book = make(&a.c, "book", "B", None).await;
    let q = make(&a.c, "page", "Q", None).await;
    settle(&[a, b], &bx).await;
    let ws = unit_of_row(a, &q);
    let before = snapshot_now(b, &ws);
    let page = make(&a.c, "page", "P", Some(&q)).await;
    a.c.ok("page.save", json!({ "target": format!("resource:{page}"), "changes": { "body.text": "first" } })).await;
    settle(&[a, b], &bx).await;
    b.c.ok("tree.move", json!({ "tree": "resources", "key": q, "target": book, "position": "inside" })).await;
    b.c.ok("page.save", json!({ "target": format!("resource:{page}"), "changes": { "body.text": "second" } })).await;
    assert_eq!(unit_of_row(b, &page), book);
    settle(&[a, b], &bx).await;
    assert_eq!(heads_of(a, &page, "body.text").len(), 1);
    let mut data = before.clone();
    data["joining"] = Value::Bool(false);
    b.kernel().execute_for_test(onedesk_kernel::pipeline::Actor::Sync, onedesk_kernel::pipeline::Command::LoadSnapshot(Box::new(data))).await.unwrap();
    settle(&[a, b], &bx).await;
    assert_eq!(heads_of(b, &page, "body.text"), heads_of(a, &page, "body.text"), "the first write stays replaced");
    assert_pair(a, b);
}

/// D904 (§28.1, seed 108 run P3-28): page P stands in book N, N in book E, and E wants to be under P — a loop, broken
/// where the newest place is: E's, so E stands at the top. Copy a puts P in the trash and restores it: the restore
/// writes P's place again, now the newest, so P moves out and E goes back under it. The other copy did so; copy a
/// settled the loop before its own new place was written, and kept E at the top, P in E's book — two units counted
/// otherwise on a alone (the self-check of copies at one vector failed). The same for a move of P within N.
#[tokio::test(flavor = "multi_thread")]
async fn a_copy_breaks_a_loop_at_its_own_newest_place_as_the_others_do() {
    let p = person(2).await;
    let tmp = tempfile::tempdir().unwrap();
    let bx = FolderBox::new(&tmp.path().join("box"));
    for d in &p.ds {
        d.kernel().sync_setup(&*bx, "box-resource").await.unwrap();
    }
    let (a, b) = (&p.ds[0], &p.ds[1]);
    let e = make(&a.c, "book", "E", None).await;
    let n = make(&a.c, "book", "N", None).await;
    let pg = make(&a.c, "page", "P", None).await;
    let k = make(&a.c, "page", "K", Some(&pg)).await;
    let l = make(&a.c, "page", "L", Some(&n)).await;
    settle(&[a, b], &bx).await;
    a.c.ok("tree.move", json!({ "tree": "resources", "key": n, "target": e, "position": "inside" })).await;
    settle(&[a, b], &bx).await;
    // The loop, E's place the newest: E stands at the top.
    a.c.ok("tree.move", json!({ "tree": "resources", "key": pg, "target": n, "position": "inside" })).await;
    b.c.ok("tree.move", json!({ "tree": "resources", "key": e, "target": pg, "position": "inside" })).await;
    settle(&[a, b], &bx).await;
    let parent = |d: &Device, id: &str| -> Option<String> { d.db().query_row("SELECT parent_id FROM resources WHERE id = ?1", [id], |r| r.get(0)).unwrap() };
    assert_eq!(parent(a, &e), None, "E stands at the top");
    assert_pair(a, b);
    a.c.ok("resource.delete", json!({ "id": pg })).await;
    settle(&[a, b], &bx).await;
    a.c.ok("resource.undelete", json!({ "id": pg })).await;
    assert_eq!(parent(a, &e).as_deref(), Some(pg.as_str()), "P's place is the newest: E goes back under it");
    assert_ne!(unit_of_row(a, &k), e, "P is out of E's book, and what is under it");
    settle(&[a, b], &bx).await;
    assert_pair(a, b);
    // E's place the newest again (under K, below P), then a move of P within N on a.
    b.c.ok("tree.move", json!({ "tree": "resources", "key": e, "target": k, "position": "inside" })).await;
    settle(&[a, b], &bx).await;
    assert_eq!(parent(a, &e), None);
    a.c.ok("tree.move", json!({ "tree": "resources", "key": pg, "target": l, "position": "before" })).await;
    assert_eq!(parent(a, &e).as_deref(), Some(k.as_str()), "P's place is the newest again");
    settle(&[a, b], &bx).await;
    assert_pair(a, b);
}

/// Run 37's order (D895): book B stands under page P. One copy permanently deletes B itself (the entry is in B's unit),
/// another, not knowing that yet, the page P with B under it. Before D895 the second wrote one entry, in the workspace
/// unit, and kept B's deletion on record there: its snapshot of B's unit said B's making was in and held neither B nor
/// its deletion, while the first copy's workspace snapshot (B's deletion on record in B's unit there) did not have it
/// either. A copy joining from those two waited for ever for B, with the first copy's entries of B behind it.
#[tokio::test(flavor = "multi_thread")]
async fn a_book_purged_with_its_page_stays_purged_on_a_copy_joining_from_two_moments() {
    let mut p = person(2).await;
    let tmp = tempfile::tempdir().unwrap();
    let (bx, late) = three_on_a_box(&mut p, tmp.path()).await;
    let (a, b) = (&p.ds[0], &p.ds[1]);
    let page = make(&a.c, "page", "P", None).await;
    let book = make(&a.c, "book", "B", Some(&page)).await;
    settle(&[a, b], &bx).await;
    let ws = onedesk_kernel::units::workspace_unit(&a.db()).unwrap();
    assert_eq!(unit_of_row(a, &book), book);
    // Something in B's unit that needs B.
    a.c.ok("page.save", json!({ "target": format!("resource:{book}"), "changes": { "body.text": "written" } })).await;
    a.c.ok("resource.delete", json!({ "id": book })).await;
    // In the box before the permanent deletion (as it was written then, not blanked).
    round(a, &bx).await;
    a.c.ok("resource.purge", json!({ "id": book })).await;
    round(a, &bx).await;
    b.c.ok("resource.delete", json!({ "id": page })).await;
    b.c.ok("resource.purge", json!({ "id": page })).await;
    let s_book = snapshot_now(b, &book);
    settle(&[a, b], &bx).await;
    let s_ws = snapshot_now(a, &ws);
    load_joining(&late, &[&s_ws, &s_book]).await;
    let all: Vec<&Device> = p.ds.iter().chain(std::iter::once(&late)).collect();
    settle(&all, &bx).await;
    let waiting: i64 = late.db().query_row("SELECT COUNT(*) FROM journal_waiting", [], |r| r.get(0)).unwrap();
    assert_eq!(waiting, 0, "nothing waits on the joining copy");
    assert_pair(a, &late);
    assert_pair(b, &late);
}

/// Run R-10's order (D896): book A is made in book B on one copy while another, not knowing A, deletes B for good. A
/// stays (made meanwhile) and stands at the top as a book of its own, though nothing in A's own unit made it: the entry
/// that did is in B's. The first copy then writes a whole set before anyone wrote in A: before D896 the set held only
/// the units this copy had exchanged entries of, so not A, while B's snapshot said A's making was in. A copy joining
/// from those snapshots had A from nowhere, and everything written in A waited for it for ever.
#[tokio::test(flavor = "multi_thread")]
async fn a_book_left_standing_by_a_purge_is_in_the_set_a_copy_joins_from() {
    let mut p = person(2).await;
    let tmp = tempfile::tempdir().unwrap();
    let (bx, late) = three_on_a_box(&mut p, tmp.path()).await;
    let (a, b) = (&p.ds[0], &p.ds[1]);
    let outer = make(&a.c, "book", "B", None).await;
    settle(&[a, b], &bx).await;
    let inner = make(&a.c, "book", "A", Some(&outer)).await;
    round(a, &bx).await;
    b.c.ok("resource.delete", json!({ "id": outer })).await;
    b.c.ok("resource.purge", json!({ "id": outer })).await;
    settle(&[a, b], &bx).await;
    assert_eq!(unit_of_row(a, &inner), inner, "A is a book of its own now");
    let ws = onedesk_kernel::units::workspace_unit(&a.db()).unwrap();
    // The units of a's whole set at this moment.
    let units = set_units(a);
    let snaps: Vec<Value> = units.iter().map(|u| snapshot_now(a, u)).collect();
    assert!(units.contains(&ws) && units.contains(&outer) && units.contains(&inner), "A is in the set");
    // Its maintenance writes A's snapshot too (with a key made for it: nobody wrote in A yet), here asked for a whole set
    // as another copy asks (D891).
    a.db().execute("INSERT INTO meta (key, value) VALUES ('sync.setWanted', '0') ON CONFLICT(key) DO UPDATE SET value = '0'", []).unwrap();
    assert!(a.kernel().sync_maintain(&*bx, 90).await.unwrap()[0].as_u64().unwrap() > 0, "a set was written");
    assert!(bx.bytes().iter().any(|(n, _)| n.starts_with(&format!("{inner}/snap/"))), "a snapshot of A is in the box");
    let kid = make(&b.c, "page", "in A", Some(&inner)).await;
    settle(&[a, b], &bx).await;
    load_joining(&late, &snaps.iter().collect::<Vec<_>>()).await;
    let all: Vec<&Device> = p.ds.iter().chain(std::iter::once(&late)).collect();
    settle(&all, &bx).await;
    let waiting: i64 = late.db().query_row("SELECT COUNT(*) FROM journal_waiting", [], |r| r.get(0)).unwrap();
    assert_eq!(waiting, 0, "nothing waits on the joining copy");
    assert_eq!(name_of(&late, &kid), "in A");
    assert_pair(a, &late);
    assert_pair(b, &late);
}

/// D899 (§28.1): copy a makes a book at the top (a unit of its own) and writes a whole set with it; copy b, which has
/// not taken the book yet, writes a newer set without it. A copy joining afterwards takes b's set — the book was made
/// after it as far as b goes (b's workspace snapshot covers nothing of it) — and the book from its entries. Before, b's
/// set did not count as whole and the copy fell back to a's older one, whose later entries may be cleaned away already
/// (in the long runs: entries left waiting for good; here the workspace is started over from a snapshot).
#[tokio::test(flavor = "multi_thread")]
async fn a_set_written_before_a_new_book_reached_its_copy_still_counts_for_a_copy_joining() {
    let mut p = person(2).await;
    let tmp = tempfile::tempdir().unwrap();
    let bx = FolderBox::new(&tmp.path().join("box"));
    for d in &p.ds {
        d.kernel().sync_setup(&*bx, "box-resource").await.unwrap();
    }
    let (fresh, w1) = {
        let (a, b) = (&p.ds[0], &p.ds[1]);
        make(&a.c, "page", "Before", None).await;
        settle(&[a, b], &bx).await;
        let want = |d: &Device| d.db().execute("INSERT INTO meta (key, value) VALUES ('sync.setWanted', '0') ON CONFLICT(key) DO UPDATE SET value = '0'", []).unwrap();
        let fresh = make(&a.c, "book", "N", None).await;
        make(&a.c, "page", "In N", Some(&fresh)).await;
        round(a, &bx).await;
        assert_eq!(unit_of_row(a, &fresh), fresh, "N is a unit of its own");
        want(a);
        assert!(a.kernel().sync_maintain(&*bx, 90).await.unwrap()[0].as_u64().unwrap() > 0, "a wrote a set");
        // b writes in the workspace and a newer set, before it has taken N (its round comes after).
        let w1 = make(&b.c, "page", "W1", None).await;
        want(b);
        assert!(b.kernel().sync_maintain(&*bx, 90).await.unwrap()[0].as_u64().unwrap() > 0, "b wrote a set");
        // Both take everything: b's W1 is in every copy and in b's set, so the box may clean b's workspace segments
        // away (done here by hand, as b's maintenance does once it is due).
        round(b, &bx).await;
        round(a, &bx).await;
        let ws = onedesk_kernel::units::workspace_unit(&a.db()).unwrap();
        let b_writer: String = b.db().query_row("SELECT value FROM meta WHERE key = 'journal.writer'", [], |r| r.get(0)).unwrap();
        let prefix = format!("{ws}/log/{b_writer}/");
        let segs: Vec<String> = bx.bytes().into_iter().map(|(n, _)| n).filter(|n| n.starts_with(&prefix)).collect();
        assert!(!segs.is_empty());
        for n in segs {
            onedesk_kernel::sync::BoxStore::remove(&*bx, &n).await.unwrap();
        }
        (fresh, w1)
    };
    let late = p.new_device("late").await;
    assert!(late.kernel().sync_adopt(&*bx).await.unwrap());
    let late = reopen(late, &p.plugins.clone()).await;
    round(&p.ds[0], &bx).await;
    let j = late.kernel().sync_join(&*bx).await.unwrap();
    assert_eq!(j["joined"], true, "{j}");
    // From a's older set it would lack b's workspace entries (cleaned away) and start the workspace over.
    assert_eq!(j["round"]["notices"], json!([]), "joined from b's newer set, nothing started over: {j}");
    let all: Vec<&Device> = p.ds.iter().chain(std::iter::once(&late)).collect();
    settle(&all, &bx).await;
    let waiting: i64 = late.db().query_row("SELECT COUNT(*) FROM journal_waiting", [], |r| r.get(0)).unwrap();
    assert_eq!(waiting, 0, "nothing waits on the joining copy");
    assert_eq!(name_of(&late, &fresh), "N");
    assert_eq!(name_of(&late, &w1), "W1");
    assert_pair(&p.ds[0], &late);
    assert_pair(&p.ds[1], &late);
}

/// D900 (§28.1): copy b makes a page in book N; copy a takes it, moves it into book M and writes a whole set, whose
/// snapshot of M holds the page. A slow cloud drive does not list b's entry or tips yet, nor the set's snapshot of N;
/// copy c, which has not taken b's entry, writes a newer set, of which only the snapshot of N is listed yet. A copy
/// joining takes a's set with N from c's snapshot: M's rows hold what b's entry did, and its vector of N has nothing of b — it holds more than its vector
/// says. In the long runs (seed 108, three of four failures in 48) a copy at that same vector without b's entry was
/// there, and the self-check reported a mismatch: the row had gone from one unit to another by the settling after a
/// purge, which writes no entry carrying the row (here a move's entry carries it, so c has the page too). Now a unit
/// holding rows ahead of what this copy has taken has no self-check until those entries come.
#[tokio::test(flavor = "multi_thread")]
async fn a_copy_holding_rows_ahead_of_its_vector_does_not_check_itself_against_one_at_that_vector() {
    let mut p = person(3).await;
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("box");
    let bx = FolderBox::new(&dir);
    for d in &p.ds {
        d.kernel().sync_setup(&*bx, "box-resource").await.unwrap();
    }
    let (n, m) = {
        let all: Vec<&Device> = p.ds.iter().collect();
        let a = &p.ds[0];
        let n = make(&a.c, "book", "N", None).await;
        let m = make(&a.c, "book", "M", None).await;
        make(&a.c, "page", "Page", Some(&n)).await;
        settle(&all, &bx).await;
        (n, m)
    };
    let hide_where = |keep: &dyn Fn(&str) -> bool| -> Vec<(PathBuf, PathBuf)> {
        let v: Vec<(PathBuf, PathBuf)> =
            bx.bytes().into_iter().map(|(f, _)| f).filter(|f| keep(f)).map(|f| (dir.join(&f), tmp.path().join(f.replace('/', "_")))).collect();
        for (from, to) in &v {
            std::fs::rename(from, to).unwrap();
        }
        v
    };
    let (a, b, c) = (&p.ds[0], &p.ds[1], &p.ds[2]);
    let q = make(&b.c, "page", "By b", Some(&n)).await;
    round(b, &bx).await;
    round(a, &bx).await;
    assert_eq!(name_of(a, &q), "By b");
    // The cloud drive does not list b's entry in N or its tips yet.
    let bw = writer_of(b);
    let mut hidden = hide_where(&|f: &str| f.starts_with(&format!("{n}/log/{bw}/")) || f == format!("tips/{bw}"));
    assert_eq!(hidden.len(), 2, "b's entry in N and its tips");
    a.c.ok("tree.move", json!({ "tree": "resources", "key": q, "target": m, "position": "inside" })).await;
    round(a, &bx).await;
    assert_eq!(unit_of_row(a, &q), m);
    a.db().execute("INSERT INTO meta (key, value) VALUES ('sync.setWanted', '0') ON CONFLICT(key) DO UPDATE SET value = '0'", []).unwrap();
    assert!(a.kernel().sync_maintain(&*bx, 90).await.unwrap()[0].as_u64().unwrap() > 0, "a wrote a set");
    // Nor the set's snapshot of N.
    hidden.extend(hide_where(&|f: &str| f.starts_with(&format!("{n}/snap/"))));
    // c takes a's move and writes a newer set, without b's entry.
    round(c, &bx).await;
    c.db().execute("INSERT INTO meta (key, value) VALUES ('sync.setWanted', '1') ON CONFLICT(key) DO UPDATE SET value = '1'", []).unwrap();
    assert!(c.kernel().sync_maintain(&*bx, 90).await.unwrap()[0].as_u64().unwrap() > 0, "c wrote a set");
    // Of c's set only its snapshot of N is listed yet.
    let cw = writer_of(c);
    hidden.extend(hide_where(&|f: &str| f.contains("/snap/") && f.contains(&cw) && !f.starts_with(&format!("{n}/"))));
    assert!(bx.bytes().iter().any(|(f, _)| f.starts_with(&format!("{n}/snap/")) && f.contains(&cw)), "c's snapshot of N");
    let late = p.new_device("late").await;
    assert!(late.kernel().sync_adopt(&*bx).await.unwrap());
    let late = reopen(late, &p.plugins.clone()).await;
    round(&p.ds[0], &bx).await;
    let j = late.kernel().sync_join(&*bx).await.unwrap();
    assert_eq!(j["joined"], true, "{j}");
    // D906, D909: neither newer set is whole in the box yet: the copy loads the newest whole checkpoint instead.
    let digest = |d: &Device| -> Option<String> { d.db().query_row("SELECT digest FROM unit_sync WHERE unit = ?1", [&m], |r| r.get(0)).ok().flatten() };
    // The joining copy writes in M (a unit it checks itself in from then on).
    make(&late.c, "page", "By late", Some(&m)).await;
    for _ in 0..3 {
        for d in [&p.ds[2], &late] {
            let r = round(d, &bx).await;
            assert_eq!(r["mismatches"], json!([]), "on {}: {r}", d.name);
        }
    }
    assert!(late.db().query_row("SELECT 1 FROM unit_sync WHERE unit = ?1", [&m], |_| Ok(())).is_ok());
    for (from, to) in &hidden {
        std::fs::create_dir_all(from.parent().unwrap()).unwrap();
        std::fs::rename(to, from).unwrap();
    }
    let all: Vec<&Device> = p.ds.iter().chain(std::iter::once(&late)).collect();
    settle(&all, &bx).await;
    for d in &all {
        assert_eq!(unit_of_row(d, &q), m, "on {}", d.name);
    }
    assert_eq!(name_of(&late, &q), "By b");
    // Maintenance writes this copy's `seen` of every unit (a round, of those it took or sent in).
    late.kernel().sync_maintain(&*bx, 90).await.unwrap();
    assert!(digest(&late).is_some(), "the self-check of M is back");
    assert_pair(&p.ds[0], &late);
    assert_pair(&p.ds[2], &late);
}

/// D901 (§28.1, 40×800 seed 127): copy a makes book B and moves a page into it; copy b, not knowing, moves the page
/// into book D. Both moves replace the same place: the page keeps both. a takes b's move (the page now stands in D)
/// and writes a whole set, whose snapshot of B no longer holds the page. b meets B for the first time while a slow
/// cloud drive does not list B's entries yet: built from that snapshot, B's entry moving the page in is "taken" and
/// its place on the page (now in D) is lost on b alone. A copy the others still count has every segment it lacks in
/// the box (nothing is cleaned before its `seen` says it has it): it waits for B's entries instead.
#[tokio::test(flavor = "multi_thread")]
async fn a_copy_meeting_a_new_book_takes_its_entries_not_its_snapshot_while_it_is_counted() {
    let p = person(3).await;
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("box");
    let bx = FolderBox::new(&dir);
    for d in &p.ds {
        d.kernel().sync_setup(&*bx, "box-resource").await.unwrap();
    }
    let all: Vec<&Device> = p.ds.iter().collect();
    let (a, b) = (&p.ds[0], &p.ds[1]);
    let book_d = make(&a.c, "book", "D", None).await;
    let page = make(&a.c, "page", "Page", None).await;
    settle(&all, &bx).await;
    let book_b = make(&a.c, "book", "B", None).await;
    a.c.ok("tree.move", json!({ "tree": "resources", "key": page, "target": book_b, "position": "inside" })).await;
    b.c.ok("tree.move", json!({ "tree": "resources", "key": page, "target": book_d, "position": "inside" })).await;
    round(a, &bx).await;
    // The cloud drive does not list B's entries yet.
    let hidden: Vec<(PathBuf, PathBuf)> = bx
        .bytes()
        .into_iter()
        .map(|(f, _)| f)
        .filter(|f| f.starts_with(&format!("{book_b}/log/")))
        .map(|f| (dir.join(&f), tmp.path().join(f.replace('/', "_"))))
        .collect();
    assert!(!hidden.is_empty());
    for (from, to) in &hidden {
        std::fs::rename(from, to).unwrap();
    }
    round(b, &bx).await;
    round(a, &bx).await;
    assert_eq!(heads_of(a, &page, "place").len(), 2, "a has both moves");
    assert_eq!(unit_of_row(a, &page), book_d);
    a.db().execute("INSERT INTO meta (key, value) VALUES ('sync.setWanted', '0') ON CONFLICT(key) DO UPDATE SET value = '0'", []).unwrap();
    assert!(a.kernel().sync_maintain(&*bx, 90).await.unwrap()[0].as_u64().unwrap() > 0, "a wrote a set");
    assert!(bx.bytes().iter().any(|(f, _)| f.starts_with(&format!("{book_b}/snap/"))), "a's snapshot of B");
    round(b, &bx).await;
    assert!(!b.db().query_row("SELECT 1 FROM resources WHERE id = ?1", [&book_b], |_| Ok(())).is_ok(), "b waits for B's entries");
    for (from, to) in &hidden {
        std::fs::create_dir_all(from.parent().unwrap()).unwrap();
        std::fs::rename(to, from).unwrap();
    }
    settle(&all, &bx).await;
    for d in &all {
        assert_eq!(heads_of(d, &page, "place"), heads_of(a, &page, "place"), "on {}", d.name);
    }
    assert_pair(a, b);
    assert_pair(a, &p.ds[2]);
}

/// D902 (§28.1, seed 127 with traces): copy b writes a whole set; then copy a makes a page in book U, deletes it for
/// good (its entries in a's journal are blanked: the marker alone) and makes another, and sends them. a loads again
/// from b's set: its own entries after the set are put on again — read as stored, the blanked ones were no entries and
/// dropped, the chain here went back to the set's end, and a's next entry took a number already sent with other
/// content: every other copy refused a's entries in U from then on ("brokenChain"). Now they go on as they went out.
#[tokio::test(flavor = "multi_thread")]
async fn a_copy_loading_again_keeps_its_own_entries_blanked_by_a_permanent_deletion() {
    let p = person(2).await;
    let tmp = tempfile::tempdir().unwrap();
    let bx = FolderBox::new(&tmp.path().join("box"));
    for d in &p.ds {
        d.kernel().sync_setup(&*bx, "box-resource").await.unwrap();
    }
    let (a, b) = (&p.ds[0], &p.ds[1]);
    let book = make(&a.c, "book", "U", None).await;
    make(&a.c, "page", "Kept", Some(&book)).await;
    settle(&[a, b], &bx).await;
    b.db().execute("INSERT INTO meta (key, value) VALUES ('sync.setWanted', '0') ON CONFLICT(key) DO UPDATE SET value = '0'", []).unwrap();
    assert!(b.kernel().sync_maintain(&*bx, 90).await.unwrap()[0].as_u64().unwrap() > 0, "b wrote a set");
    let gone = make(&a.c, "page", "Gone", Some(&book)).await;
    a.c.ok("resource.delete", json!({ "id": gone })).await;
    a.c.ok("resource.purge", json!({ "id": gone })).await;
    make(&a.c, "page", "After", Some(&book)).await;
    round(a, &bx).await;
    let aw = writer_of(a);
    let unit: String = a.db().query_row("SELECT unit FROM resources WHERE id = ?1", [&book], |r| r.get(0)).unwrap();
    let end = |d: &Device| -> i64 { d.db().query_row("SELECT upto FROM journal_seen WHERE unit = ?1 AND writer = ?2", [&unit, &aw], |r| r.get(0)).unwrap() };
    let before = end(a);
    let blanked: i64 = a.db().query_row("SELECT count(*) FROM journal WHERE unit = ?1 AND writer = ?2 AND CAST(data AS TEXT) = '{\"purged\":true}'", [&unit, &aw], |r| r.get(0)).unwrap();
    assert!(blanked > 0, "a's entries about the page deleted for good are blanked");
    a.db().execute("INSERT INTO meta (key, value) VALUES ('sync.wantCheckpoint', '0') ON CONFLICT(key) DO UPDATE SET value = '0'", []).unwrap();
    let r = round(a, &bx).await;
    assert!(has_notice(&r, "loadedCheckpoint"), "{r}");
    assert!(!waits_to_load_again(a), "a loaded again from b's checkpoint");
    assert_eq!(end(a), before, "a's own chain in U goes on where it was");
    make(&a.c, "page", "Later", Some(&book)).await;
    round(a, &bx).await;
    let r = round(b, &bx).await;
    assert_eq!(r["refused"], 0, "{r}");
    settle(&[a, b], &bx).await;
    assert_eq!(end(b), end(a));
    assert_pair(a, b);
}

/// The units a copy writes a whole set of (`write_snapshot_set_after`).
fn set_units(d: &Device) -> Vec<String> {
    onedesk_kernel::sync::snapshot::set_units(&d.db()).unwrap()
}

fn unit_of_row(d: &Device, id: &str) -> String {
    d.db().query_row("SELECT unit FROM resources WHERE id = ?1", [id], |r| r.get(0)).unwrap()
}

fn heads_of(d: &Device, id: &str, field: &str) -> Vec<String> {
    let c = d.db();
    let mut q = c.prepare("SELECT ts FROM field_heads WHERE resource_id = ?1 AND field = ?2 ORDER BY ts").unwrap();
    q.query_map([id, field], |r| r.get(0)).unwrap().collect::<Result<_, _>>().unwrap()
}

fn waits_to_load_again(d: &Device) -> bool {
    d.db().query_row("SELECT 1 FROM meta WHERE key = 'sync.wantCheckpoint'", [], |_| Ok(())).is_ok()
}

/// Three copies of one person on a box; the third (`late`) settled with the others and then left out of the rounds.
async fn three_on_a_box(p: &mut Person, tmp: &Path) -> (Arc<FolderBox>, Device) {
    let bx = FolderBox::new(&tmp.join("box"));
    for d in &p.ds {
        d.kernel().sync_setup(&*bx, "box-resource").await.unwrap();
    }
    let c = p.new_device("late").await;
    assert!(c.kernel().sync_adopt(&*bx).await.unwrap());
    let c = reopen(c, &p.plugins.clone()).await;
    round(&p.ds[0], &bx).await;
    assert_eq!(c.kernel().sync_join(&*bx).await.unwrap()["joined"], true);
    (bx, c)
}

/// Until nobody waits to load again (at most `n` passes: every copy a round, the others their maintenance).
async fn until_loaded_again(all: &[&Device], late: &Device, bx: &FolderBox, n: usize) -> usize {
    for i in 0..n {
        if !waits_to_load_again(late) {
            return i;
        }
        round(late, bx).await;
        for d in all.iter().filter(|d| d.name != late.name) {
            round(d, bx).await;
            d.kernel().sync_maintain(bx, 90).await.unwrap();
        }
        round(late, bx).await;
    }
    if waits_to_load_again(late) { n + 1 } else { n }
}

/// Run 17's order (D891, §28), with checkpoints (D907): book E stands in book P. At the same time one copy moves E to
/// the top and another moves it within P; the first writes a checkpoint before it takes the other's move. A copy
/// joining from that checkpoint takes the other move after it, from the box: both places stand, as everywhere.
#[tokio::test(flavor = "multi_thread")]
async fn a_root_moved_two_ways_at_once_keeps_both_places_on_a_copy_joining_from_a_checkpoint() {
    let mut p = person(2).await;
    let tmp = tempfile::tempdir().unwrap();
    let bx = FolderBox::new(&tmp.path().join("box"));
    for d in &p.ds {
        d.kernel().sync_setup(&*bx, "box-resource").await.unwrap();
    }
    let book_p = make(&p.ds[0].c, "book", "P", None).await;
    let book_f = make(&p.ds[0].c, "book", "F", Some(&book_p)).await;
    let book_e = make(&p.ds[0].c, "book", "E", Some(&book_p)).await;
    {
        let all: Vec<&Device> = p.ds.iter().collect();
        settle(&all, &bx).await;
    }
    {
        let (a, b) = (&p.ds[0], &p.ds[1]);
        a.c.ok("tree.move", json!({ "tree": "resources", "key": book_e, "target": null, "position": "inside" })).await;
        b.c.ok("tree.move", json!({ "tree": "resources", "key": book_e, "target": book_f, "position": "before" })).await;
        round(a, &bx).await;
        a.db().execute("INSERT INTO meta (key, value) VALUES ('sync.setWanted', '0') ON CONFLICT(key) DO UPDATE SET value = '0'", []).unwrap();
        a.kernel().sync_maintain(&*bx, 90).await.unwrap();
        round(b, &bx).await;
    }
    let late = joined_device(&mut p, &bx, "late").await;
    let all: Vec<&Device> = p.ds.iter().chain(std::iter::once(&late)).collect();
    settle(&all, &bx).await;
    assert_eq!(heads_of(&p.ds[0], &book_e, "place").len(), 2, "the two moves stand side by side");
    for d in &all {
        assert_eq!(heads_of(d, &book_e, "place"), heads_of(&p.ds[0], &book_e, "place"), "on {}", d.name);
        let m: i64 = d.db().query_row("SELECT count(*) FROM unit_sync WHERE mismatch IS NOT NULL", [], |r| r.get(0)).unwrap();
        assert_eq!(m, 0, "on {}", d.name);
    }
    assert_pair(&p.ds[0], &late);
    assert_pair(&p.ds[1], &late);
}





/// Run 6's order (D891, §28): book R, made in book Q, is moved out of Q to the top; then it is deleted and brought
/// back and moved again, which replaces the move's heads. The joining copy loads R's own unit from after that, and Q's
/// from just after the move (it holds R as made there, with the move's heads). Before D891 heads the newer snapshot had
/// replaced came back beside the newer ones; now the copy keeps the side that had every entry the other had.
#[tokio::test(flavor = "multi_thread")]
async fn heads_replaced_after_a_move_out_of_a_book_do_not_come_back_on_a_copy_joining_from_two_moments() {
    heads_replaced_after_a_move_out_of_a_book(false).await;
}

/// The same, with the newer snapshot of the book's unit loaded first (run 6's other order).
#[tokio::test(flavor = "multi_thread")]
async fn heads_replaced_after_a_move_out_of_a_book_do_not_come_back_whichever_snapshot_comes_first() {
    heads_replaced_after_a_move_out_of_a_book(true).await;
}

async fn heads_replaced_after_a_move_out_of_a_book(newer_first: bool) {
    let mut p = person(2).await;
    let tmp = tempfile::tempdir().unwrap();
    let (bx, late) = three_on_a_box(&mut p, tmp.path()).await;
    let qb = make(&p.ds[0].c, "book", "Q", None).await;
    let other = make(&p.ds[0].c, "book", "Other", None).await;
    let rb = make(&p.ds[0].c, "book", "R", Some(&qb)).await;
    let all: Vec<&Device> = p.ds.iter().chain(std::iter::once(&late)).collect();
    settle(&all, &bx).await;
    let uq = unit_of_row(&p.ds[0], &qb);
    let ws = onedesk_kernel::units::workspace_unit(&p.ds[0].db()).unwrap();
    let (a, b) = (&p.ds[0], &p.ds[1]);
    a.c.ok("tree.move", json!({ "tree": "resources", "key": rb, "target": null, "position": "inside" })).await;
    round(a, &bx).await;
    let s_q = snapshot_now(a, &uq);
    round(b, &bx).await;
    b.c.ok("resource.delete", json!({ "id": rb })).await;
    b.c.ok("resource.undelete", json!({ "id": rb })).await;
    let others: Vec<&Device> = p.ds.iter().collect();
    settle(&others, &bx).await;
    a.c.ok("tree.move", json!({ "tree": "resources", "key": rb, "target": other, "position": "before" })).await;
    settle(&others, &bx).await;
    // Q's snapshot from now: R made there, standing elsewhere (`elsewhere`).
    let (s_r, s_ws) = (snapshot_now(b, &uq), snapshot_now(b, &ws));
    let want = (heads_of(a, &rb, "place"), heads_of(a, &rb, "deleted"));
    if newer_first {
        load_joining(&late, &[&s_q, &s_ws, &s_r]).await;
    } else {
        load_joining(&late, &[&s_ws, &s_r, &s_q]).await;
    }
    until_loaded_again(&all, &late, &bx, 3).await;
    settle(&all, &bx).await;
    assert_eq!((heads_of(&late, &rb, "place"), heads_of(&late, &rb, "deleted")), want, "replaced heads came back");
    assert_pair(&p.ds[0], &late);
    assert_pair(&p.ds[1], &late);
}


/* ------------------------------------------------- stage 5 §5-1 (D905–D914): checkpoints */

fn ckpts(bx: &FolderBox) -> Vec<String> {
    let mut v: Vec<String> = bx.bytes().into_iter().map(|(n, _)| n).filter(|n| n.starts_with("ckpt/") && onedesk_formats::boxfile::is_ours(n)).collect();
    v.sort();
    v
}

fn meta_of(d: &Device, key: &str) -> Option<String> {
    d.db().query_row("SELECT value FROM meta WHERE key = ?1", [key], |r| r.get(0)).ok()
}

/// A new device of the person joined through the box (keys issued by the first device's round first).
async fn joined_device(p: &mut Person, bx: &FolderBox, name: &str) -> Device {
    let c = p.new_device(name).await;
    assert!(c.kernel().sync_adopt(bx).await.unwrap());
    let c = reopen(c, &p.plugins.clone()).await;
    round(&p.ds[0], bx).await;
    let r = c.kernel().sync_join(bx).await.unwrap();
    assert_eq!(r["joined"], true, "{r}");
    c
}

/// D909: two copies write a checkpoint at about the same time; a joining copy that sees only the older list loads that
/// one, another loads the newer: both end the same as everyone.
#[tokio::test(flavor = "multi_thread")]
async fn two_checkpoints_at_once_either_one_ends_the_same() {
    let mut p = person(2).await;
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("box");
    let bx = FolderBox::new(&dir);
    for d in &p.ds {
        d.kernel().sync_setup(&*bx, "box-resource").await.unwrap();
    }
    let (a, b) = (&p.ds[0], &p.ds[1]);
    let book = make(&a.c, "book", "Book", None).await;
    let page = make(&a.c, "page", "Page", Some(&book)).await;
    settle(&[a, b], &bx).await;
    // At the same time: a moves the page to the top, b renames it; each writes a checkpoint before taking the other's.
    a.c.ok("tree.move", json!({ "tree": "resources", "key": page, "target": book, "position": "before" })).await;
    b.c.ok("page.save", json!({ "target": format!("resource:{page}"), "changes": { "name": "Renamed" } })).await;
    round(a, &bx).await;
    round(b, &bx).await;
    a.kernel().sync_maintain(&*bx, 90).await.unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(3)).await;
    b.kernel().sync_maintain(&*bx, 90).await.unwrap();
    let names = ckpts(&bx);
    let newest = names.last().unwrap().clone();
    assert!(newest.ends_with(&writer_of(b)), "{names:?}");
    let c1 = joined_device(&mut p, &bx, "late1").await;
    // The cloud drive does not list b's list yet for the second one.
    let hidden = tmp.path().join("hidden");
    std::fs::rename(dir.join(&newest), &hidden).unwrap();
    let c2 = joined_device(&mut p, &bx, "late2").await;
    std::fs::rename(&hidden, dir.join(&newest)).unwrap();
    assert_eq!(meta_of(&c1, "sync.checkpoint").map(|n| format!("ckpt/{n}")), Some(newest.clone()));
    assert_ne!(meta_of(&c2, "sync.checkpoint").map(|n| format!("ckpt/{n}")), Some(newest));
    let all: Vec<&Device> = p.ds.iter().chain([&c1, &c2]).collect();
    settle(&all, &bx).await;
    assert_eq!(name_of(&c2, &page), "Renamed");
    for d in &all[1..] {
        assert_pair(all[0], d);
    }
    for d in &all {
        assert_eq!(meta_of(d, "sync.catchingUp"), None, "{} caught up", d.name);
        let m: i64 = d.db().query_row("SELECT count(*) FROM unit_sync WHERE mismatch IS NOT NULL", [], |r| r.get(0)).unwrap();
        assert_eq!(m, 0);
    }
}

/// D907, D910: a copy counted as gone comes back after the entries it lacks were cleaned away: the whole book again
/// from a checkpoint, and what it wrote meanwhile and never sent is kept and goes out.
#[tokio::test(flavor = "multi_thread")]
async fn a_copy_back_after_its_entries_were_cleaned_loads_the_book_again_and_keeps_its_own() {
    let p = person(2).await;
    let tmp = tempfile::tempdir().unwrap();
    let bx = FolderBox::new(&tmp.path().join("box"));
    for d in &p.ds {
        d.kernel().sync_setup(&*bx, "box-resource").await.unwrap();
    }
    let (a, b) = (&p.ds[0], &p.ds[1]);
    let page = make(&a.c, "page", "Page", None).await;
    let mine = make(&b.c, "page", "Mine", None).await;
    settle(&[a, b], &bx).await;
    // b is away; meanwhile it renames its page (never sent) and a goes on, and cleans what b has not taken.
    b.c.ok("page.save", json!({ "target": format!("resource:{mine}"), "changes": { "name": "Mine, offline" } })).await;
    for i in 0..3 {
        a.c.ok("page.save", json!({ "target": format!("resource:{page}"), "changes": { "name": format!("Page {i}") } })).await;
        round(a, &bx).await;
    }
    let other = make(&a.c, "book", "New book", None).await;
    round(a, &bx).await;
    for i in 0..3 {
        a.db().execute("INSERT INTO meta (key, value) VALUES ('sync.setWanted', ?1) ON CONFLICT(key) DO UPDATE SET value = excluded.value", [format!("{i}")]).unwrap();
        a.kernel().sync_maintain(&*bx, 0).await.unwrap();
        tokio::time::sleep(std::time::Duration::from_millis(3)).await;
    }
    let ws: String = a.db().query_row("SELECT unit FROM resources WHERE id = ?1", [&page], |r| r.get(0)).unwrap();
    let wa = writer_of(a);
    assert!(
        !bx.bytes().iter().any(|(n, _)| n.starts_with(&format!("{ws}/log/{wa}/")) && onedesk_formats::boxfile::is_ours(n)),
        "a's entries are cleaned away"
    );
    // b comes back, counted as gone by then.
    b.db().execute("UPDATE meta SET value = '0' WHERE key = 'sync.tipsAt'", []).unwrap();
    let r = round(b, &bx).await;
    assert!(has_notice(&r, "loadedCheckpoint"), "{r}");
    assert_eq!(name_of(b, &page), "Page 2");
    assert_eq!(name_of(b, &mine), "Mine, offline", "its own change stays");
    assert_eq!(name_of(b, &other), "New book");
    settle(&[a, b], &bx).await;
    assert_eq!(name_of(a, &mine), "Mine, offline", "and goes out");
    assert_pair(a, b);
}

/// D909, D913: a box without any checkpoint (the other computers not updated yet): the joining copy waits and asks;
/// another copy writes one at its next maintenance; then it joins.
#[tokio::test(flavor = "multi_thread")]
async fn a_joining_copy_waits_for_a_checkpoint_when_the_box_has_none() {
    let mut p = person(1).await;
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("box");
    let bx = FolderBox::new(&dir);
    let a = &p.ds[0];
    a.kernel().sync_setup(&*bx, "box-resource").await.unwrap();
    let page = make(&a.c, "page", "Page", None).await;
    round(a, &bx).await;
    a.db().execute("INSERT INTO meta (key, value) VALUES ('sync.checkpointed', '1')", []).unwrap();
    for n in ckpts(&bx) {
        std::fs::remove_file(dir.join(n)).unwrap();
    }
    let c = p.new_device("late").await;
    assert!(c.kernel().sync_adopt(&*bx).await.unwrap());
    let c = reopen(c, &p.plugins.clone()).await;
    let a = &p.ds[0];
    round(a, &bx).await;
    let r = c.kernel().sync_join(&*bx).await.unwrap();
    assert_eq!(r["waiting"], "checkpoint", "{r}");
    assert!(ckpts(&bx).is_empty());
    a.kernel().sync_maintain(&*bx, 90).await.unwrap();
    assert_eq!(ckpts(&bx).len(), 1, "written for the joining copy");
    let r = c.kernel().sync_join(&*bx).await.unwrap();
    assert_eq!(r["joined"], true, "{r}");
    settle(&[a, &c], &bx).await;
    assert_eq!(name_of(&c, &page), "Page");
    assert_pair(a, &c);
}

/// D912: a segment goes only when every kept checkpoint covers it — what follows the older one stays until a newer
/// pair covers it — and a copy's own older checkpoints go a maintenance after two newer ones are there.
#[tokio::test(flavor = "multi_thread")]
async fn cleaning_keeps_what_follows_every_kept_checkpoint() {
    let p = person(1).await;
    let tmp = tempfile::tempdir().unwrap();
    let bx = FolderBox::new(&tmp.path().join("box"));
    let a = &p.ds[0];
    a.kernel().sync_setup(&*bx, "box-resource").await.unwrap();
    let page = make(&a.c, "page", "Page", None).await;
    round(a, &bx).await;
    let ws: String = a.db().query_row("SELECT unit FROM resources WHERE id = ?1", [&page], |r| r.get(0)).unwrap();
    let wa = writer_of(a);
    let segs = || -> Vec<String> { bx.bytes().into_iter().map(|(n, _)| n).filter(|n| n.starts_with(&format!("{ws}/log/{wa}/")) && onedesk_formats::boxfile::is_ours(n)).collect() };
    let force = |a: &Device| {
        std::thread::sleep(std::time::Duration::from_millis(3));
        let ms = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis();
        a.db().execute("INSERT INTO meta (key, value) VALUES ('sync.setWanted', ?1) ON CONFLICT(key) DO UPDATE SET value = excluded.value", [format!("{ms:016x}-~")]).unwrap();
    };
    a.kernel().sync_maintain(&*bx, 90).await.unwrap();
    let one = ckpts(&bx);
    // A change after the first checkpoint, then a second checkpoint: the first still holds the change back.
    a.c.ok("page.save", json!({ "target": format!("resource:{page}"), "changes": { "name": "X" } })).await;
    round(a, &bx).await;
    let x_seg = segs().into_iter().max().unwrap();
    force(a);
    a.kernel().sync_maintain(&*bx, 90).await.unwrap();
    assert!(segs().contains(&x_seg), "the older kept checkpoint does not cover it: it stays");
    // A third: the two kept cover it now.
    force(a);
    a.kernel().sync_maintain(&*bx, 90).await.unwrap();
    assert!(!segs().contains(&x_seg), "covered by both kept checkpoints: cleaned");
    a.kernel().sync_maintain(&*bx, 90).await.unwrap();
    let now = ckpts(&bx);
    assert!(one.iter().all(|n| !now.contains(n)), "the oldest of its own goes: {one:?} {now:?}");
    assert_eq!(now.len(), 2);
}

/// Asks a copy's next maintenance for a checkpoint written after now (as another copy's `want` does).
fn ask_checkpoint(d: &Device) {
    std::thread::sleep(std::time::Duration::from_millis(3));
    let ms = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis();
    d.db().execute("INSERT INTO meta (key, value) VALUES ('sync.setWanted', ?1) ON CONFLICT(key) DO UPDATE SET value = excluded.value", [format!("{ms:016x}-~")]).unwrap();
}

fn segments_of(bx: &FolderBox, unit: &str, writer: &str) -> Vec<String> {
    bx.bytes().into_iter().map(|(n, _)| n).filter(|n| n.starts_with(&format!("{unit}/log/{writer}/")) && onedesk_formats::boxfile::is_ours(n)).collect()
}

/// §4.3 (D909): the newest checkpoint lists a file the box does not have (deleted halfway, or not shown yet): the
/// joining copy takes the one before it, and ends the same.
#[tokio::test(flavor = "multi_thread")]
async fn a_checkpoint_missing_a_file_is_passed_over_for_the_one_before() {
    let mut p = person(1).await;
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("box");
    let bx = FolderBox::new(&dir);
    p.ds[0].kernel().sync_setup(&*bx, "box-resource").await.unwrap();
    let page = make(&p.ds[0].c, "page", "Page", None).await;
    round(&p.ds[0], &bx).await;
    let first = ckpts(&bx);
    assert_eq!(first.len(), 1);
    p.ds[0].c.ok("page.save", json!({ "target": format!("resource:{page}"), "changes": { "name": "Later" } })).await;
    round(&p.ds[0], &bx).await;
    ask_checkpoint(&p.ds[0]);
    p.ds[0].kernel().sync_maintain(&*bx, 90).await.unwrap();
    let newest = ckpts(&bx).last().unwrap().clone();
    assert_ne!(Some(&newest), first.last());
    // One snapshot of that set is gone.
    let id = newest.strip_prefix("ckpt/").unwrap().to_string();
    let snap = bx.bytes().into_iter().map(|(n, _)| n).find(|n| n.contains("/snap/") && n.ends_with(&id)).unwrap();
    let aside = tmp.path().join("aside");
    std::fs::rename(dir.join(&snap), &aside).unwrap();
    let c = joined_device(&mut p, &bx, "late").await;
    assert_eq!(meta_of(&c, "sync.checkpoint").map(|n| format!("ckpt/{n}")), first.last().cloned(), "the older, whole one");
    std::fs::rename(&aside, dir.join(&snap)).unwrap();
    let a = &p.ds[0];
    settle(&[a, &c], &bx).await;
    assert_eq!(name_of(&c, &page), "Later");
    assert_pair(a, &c);
}

/// §4.3 (D907, D909): after loading, the entries that follow the loaded checkpoint are gone from the box (a newer pair
/// of checkpoints covers them): a copy counted as gone loads the newer one.
#[tokio::test(flavor = "multi_thread")]
async fn a_gap_after_the_loaded_checkpoint_takes_a_newer_one() {
    let mut p = person(1).await;
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("box");
    let bx = FolderBox::new(&dir);
    p.ds[0].kernel().sync_setup(&*bx, "box-resource").await.unwrap();
    let page = make(&p.ds[0].c, "page", "Page", None).await;
    round(&p.ds[0], &bx).await;
    let c = joined_device(&mut p, &bx, "late").await;
    let loaded = meta_of(&c, "sync.checkpoint").unwrap();
    let a = &p.ds[0];
    settle(&[a, &c], &bx).await;
    // c is away; a goes on, writes a newer checkpoint, and what follows c's is gone.
    a.c.ok("page.save", json!({ "target": format!("resource:{page}"), "changes": { "name": "While away" } })).await;
    round(a, &bx).await;
    ask_checkpoint(a);
    a.kernel().sync_maintain(&*bx, 90).await.unwrap();
    let ws = unit_of_row(a, &page);
    for n in segments_of(&bx, &ws, &writer_of(a)) {
        std::fs::remove_file(dir.join(n)).unwrap();
    }
    c.db().execute("UPDATE meta SET value = '0' WHERE key = 'sync.tipsAt'", []).unwrap();
    let r = round(&c, &bx).await;
    assert!(has_notice(&r, "loadedCheckpoint"), "{r}");
    assert_ne!(meta_of(&c, "sync.checkpoint").unwrap(), loaded, "a newer one");
    assert_eq!(name_of(&c, &page), "While away");
    settle(&[a, &c], &bx).await;
    assert_pair(a, &c);
}

/// D914 (§10 item 3): a unit's key arrives late on a copy that is still counted: the unit is taken from its first
/// entry, which the box still has — nothing is loaded from a checkpoint.
#[tokio::test(flavor = "multi_thread")]
async fn a_key_that_arrives_later_takes_the_unit_from_its_first_entry() {
    let p = person(2).await;
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("box");
    let bx = FolderBox::new(&dir);
    for d in &p.ds {
        d.kernel().sync_setup(&*bx, "box-resource").await.unwrap();
    }
    let (a, b) = (&p.ds[0], &p.ds[1]);
    settle(&[a, b], &bx).await;
    let book = make(&a.c, "book", "Book", None).await;
    let page = make(&a.c, "page", "In the book", Some(&book)).await;
    round(a, &bx).await;
    let unit = unit_of_row(a, &book);
    // b's key of the book does not show yet.
    let keys: Vec<String> = bx.bytes().into_iter().map(|(n, _)| n).filter(|n| n.starts_with(&format!("{unit}/keys/"))).collect();
    assert!(!keys.is_empty());
    let hidden: Vec<(PathBuf, PathBuf)> = keys.iter().map(|n| (dir.join(n), tmp.path().join(n.replace('/', "_")))).collect();
    for (from, to) in &hidden {
        std::fs::rename(from, to).unwrap();
    }
    let r = round(b, &bx).await;
    assert!(!has_notice(&r, "loadedCheckpoint"), "{r}");
    for (from, to) in &hidden {
        std::fs::rename(to, from).unwrap();
    }
    let r = round(b, &bx).await;
    assert!(!has_notice(&r, "loadedCheckpoint"), "taken from the first entry, not loaded: {r}");
    assert_eq!(name_of(b, &page), "In the book");
    assert_eq!(meta_of(b, "sync.checkpoint"), None);
    settle(&[a, b], &bx).await;
    assert_pair(a, b);
}

/// §9 (D913): a computer of the version before cleans by its own rule, and segments after the newest checkpoint are
/// gone. A copy counted as gone loads what checkpoint there is, still lacks entries, asks for a newer one, and loads
/// that once another copy's maintenance writes it.
#[tokio::test(flavor = "multi_thread")]
async fn an_old_computers_cleaning_makes_a_copy_ask_for_a_newer_checkpoint() {
    let p = person(2).await;
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("box");
    let bx = FolderBox::new(&dir);
    for d in &p.ds {
        d.kernel().sync_setup(&*bx, "box-resource").await.unwrap();
    }
    let (a, b) = (&p.ds[0], &p.ds[1]);
    let page = make(&a.c, "page", "Page", None).await;
    settle(&[a, b], &bx).await;
    a.c.ok("page.save", json!({ "target": format!("resource:{page}"), "changes": { "name": "Cleaned by an old one" } })).await;
    round(a, &bx).await;
    let ws = unit_of_row(a, &page);
    for n in segments_of(&bx, &ws, &writer_of(a)) {
        std::fs::remove_file(dir.join(n)).unwrap();
    }
    b.db().execute("UPDATE meta SET value = '0' WHERE key = 'sync.tipsAt'", []).unwrap();
    round(b, &bx).await;
    let r = round(b, &bx).await;
    assert!(waits_to_load_again(b), "asks for a newer checkpoint: {r}");
    // a sees the ask in b's `seen` and writes one at its maintenance.
    round(a, &bx).await;
    a.kernel().sync_maintain(&*bx, 90).await.unwrap();
    let r = round(b, &bx).await;
    assert!(has_notice(&r, "loadedCheckpoint"), "{r}");
    assert!(!waits_to_load_again(b));
    assert_eq!(name_of(b, &page), "Cleaned by an old one");
    settle(&[a, b], &bx).await;
    assert_pair(a, b);
}

/// D907: a copy still counted waits for a unit's first entries the box does not show — but not for ever: after a day
/// they count as gone, and the whole book comes from a checkpoint that holds the unit.
#[tokio::test(flavor = "multi_thread")]
async fn a_wait_for_entries_the_box_does_not_show_ends_in_a_reload() {
    let p = person(2).await;
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("box");
    let bx = FolderBox::new(&dir);
    for d in &p.ds {
        d.kernel().sync_setup(&*bx, "box-resource").await.unwrap();
    }
    let (a, b) = (&p.ds[0], &p.ds[1]);
    settle(&[a, b], &bx).await;
    let book = make(&a.c, "book", "Book", None).await;
    let page = make(&a.c, "page", "In the book", Some(&book)).await;
    round(a, &bx).await;
    let unit = unit_of_row(a, &book);
    // Cleaned away (by a computer that counted b as gone sooner), after a checkpoint that holds the book.
    ask_checkpoint(a);
    a.kernel().sync_maintain(&*bx, 90).await.unwrap();
    for n in segments_of(&bx, &unit, &writer_of(a)) {
        std::fs::remove_file(dir.join(n)).unwrap();
    }
    round(b, &bx).await;
    assert!(meta_of(b, "sync.heldSince").is_some(), "b waits for the book's entries");
    assert!(b.db().query_row("SELECT 1 FROM resources WHERE id = ?1", [&page], |_| Ok(())).is_err());
    // A day later.
    b.db().execute("UPDATE meta SET value = '0' WHERE key = 'sync.heldSince'", []).unwrap();
    let r = round(b, &bx).await;
    assert!(has_notice(&r, "loadedCheckpoint"), "{r}");
    assert_eq!(meta_of(b, "sync.heldSince"), None);
    assert_eq!(name_of(b, &page), "In the book");
    settle(&[a, b], &bx).await;
    assert_pair(a, b);
}

/// D917 (long run seed 136): a joining copy that wrote its tips already (an earlier try waited for a key) can open
/// only an older checkpoint — the cloud drive does not show the newer one whole yet — and what follows that one is
/// cleaned away (the newer ones cover it). It does not wait as for files shown late: it asks for a newer checkpoint
/// and loads it.
#[tokio::test(flavor = "multi_thread")]
async fn a_joining_copy_that_loaded_an_older_checkpoint_takes_a_newer_one_for_what_was_cleaned() {
    let mut p = person(1).await;
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("box");
    let bx = FolderBox::new(&dir);
    p.ds[0].kernel().sync_setup(&*bx, "box-resource").await.unwrap();
    let page = make(&p.ds[0].c, "page", "Page", None).await;
    round(&p.ds[0], &bx).await;
    let older = ckpts(&bx).last().unwrap().clone();
    p.ds[0].c.ok("page.save", json!({ "target": format!("resource:{page}"), "changes": { "name": "After the older one" } })).await;
    round(&p.ds[0], &bx).await;
    ask_checkpoint(&p.ds[0]);
    p.ds[0].kernel().sync_maintain(&*bx, 90).await.unwrap();
    let newer = ckpts(&bx).last().unwrap().clone();
    assert_ne!(older, newer);
    let ws = unit_of_row(&p.ds[0], &page);
    for n in segments_of(&bx, &ws, &writer_of(&p.ds[0])) {
        std::fs::remove_file(dir.join(n)).unwrap();
    }
    let aside = tmp.path().join("newer");
    std::fs::rename(dir.join(&newer), &aside).unwrap();
    let c = p.new_device("late").await;
    assert!(c.kernel().sync_adopt(&*bx).await.unwrap());
    let c = reopen(c, &p.plugins.clone()).await;
    // Its tips went out in an earlier try.
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis().to_string();
    c.db().execute("INSERT INTO meta (key, value) VALUES ('sync.tipsAt', ?1) ON CONFLICT(key) DO UPDATE SET value = excluded.value", [&now]).unwrap();
    round(&p.ds[0], &bx).await;
    let r = c.kernel().sync_join(&*bx).await.unwrap();
    assert_eq!(r["joined"], true, "{r}");
    assert_eq!(meta_of(&c, "sync.checkpoint").map(|n| format!("ckpt/{n}")), Some(older));
    assert!(waits_to_load_again(&c), "asks for a newer one: {r}");
    std::fs::rename(&aside, dir.join(&newer)).unwrap();
    let r = round(&c, &bx).await;
    assert!(has_notice(&r, "loadedCheckpoint"), "{r}");
    assert_eq!(meta_of(&c, "sync.checkpoint").map(|n| format!("ckpt/{n}")), Some(newer));
    let a = &p.ds[0];
    settle(&[a, &c], &bx).await;
    assert_eq!(name_of(&c, &page), "After the older one");
    assert_eq!(meta_of(&c, "sync.catchingUp"), None);
    assert_pair(a, &c);
}

/// Seed 127 run S127-4: copy b makes a page in the workspace unit, writes its text, then moves it into a book. Copy a
/// takes the book's entries first — the page comes whole with the move, b's text in it — while the cloud drive does
/// not show b's new workspace-unit entries yet, and writes the text again, replacing b's, which it knows only from
/// that content. When b's text arrives, it is replaced already: it does not come back beside a's as a head, on a alone.
#[tokio::test(flavor = "multi_thread")]
async fn a_text_written_over_one_known_only_from_a_moved_page_stays_replaced_when_that_write_arrives() {
    let p = person(2).await;
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("box");
    let bx = FolderBox::new(&dir);
    for d in &p.ds {
        d.kernel().sync_setup(&*bx, "box-resource").await.unwrap();
    }
    let (a, b) = (&p.ds[0], &p.ds[1]);
    let book = make(&a.c, "book", "B", None).await;
    let q = make(&a.c, "page", "Q", None).await;
    settle(&[a, b], &bx).await;
    let ws = unit_of_row(a, &q);
    let before: std::collections::BTreeSet<String> = segments_of(&bx, &ws, &writer_of(b)).into_iter().collect();
    let page = make(&b.c, "page", "P", None).await;
    b.c.ok("page.save", json!({ "target": format!("resource:{page}"), "changes": { "body.text": "first" } })).await;
    round(b, &bx).await;
    b.c.ok("tree.move", json!({ "tree": "resources", "key": page, "target": book, "position": "inside" })).await;
    round(b, &bx).await;
    assert_eq!(unit_of_row(b, &page), book);
    // The cloud drive does not show b's new workspace-unit entries yet.
    let hidden: Vec<(PathBuf, PathBuf)> = segments_of(&bx, &ws, &writer_of(b))
        .into_iter()
        .filter(|n| !before.contains(n))
        .map(|n| (dir.join(&n), tmp.path().join(n.replace('/', "_"))))
        .collect();
    assert!(!hidden.is_empty());
    for (from, to) in &hidden {
        std::fs::rename(from, to).unwrap();
    }
    round(a, &bx).await;
    assert_eq!(unit_of_row(a, &page), book, "the page came with the move");
    assert_eq!(heads_of(a, &page, "body.text"), heads_of(b, &page, "body.text"), "with b's text");
    a.c.ok("page.save", json!({ "target": format!("resource:{page}"), "changes": { "body.text": "second" } })).await;
    round(a, &bx).await;
    for (from, to) in &hidden {
        std::fs::rename(to, from).unwrap();
    }
    settle(&[a, b], &bx).await;
    assert_eq!(heads_of(a, &page, "body.text").len(), 1, "the first write stays replaced");
    assert_eq!(heads_of(a, &page, "body.text"), heads_of(b, &page, "body.text"));
    assert_pair(a, b);
}
