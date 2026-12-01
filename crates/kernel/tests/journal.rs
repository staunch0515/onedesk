//! Stage 4 §6, §7, §9 (同-12 to 同-14): every change to synced data is a journal entry, in the same transaction, one
//! per (unit, resource, kind of change); local things write none; entries are chained and hashed; permanent deletion
//! blanks what the journal held about the resource; a restored or replaced database gets a new writer.

mod common;

use common::{config_for, open_with, plugins_with, Client, Env};
use onedesk_formats::journal as fmt;
use rusqlite::Connection;
use serde_json::{json, Value};

const SHELF: &str = r#"
export default { activate(host) {
  host.pages.handle("p", { async render() { return { view: [] }; } });
} };
"#;

fn shelf() -> Value {
    json!({
        "pages": [{ "id": "p" }],
        "kinds": [{ "id": "volume", "label": "Volume", "icon": "book", "tree": "resources", "page": "p", "accepts": ["*"], "draggable": true, "unit": true }]
    })
}

async fn setup() -> (Env, Client, std::path::PathBuf) {
    let tmp = tempfile::tempdir().unwrap();
    let plugins = plugins_with(tmp.path(), &[("test.shelf", shelf(), SHELF)]);
    let env = open_with(tmp, &plugins, config_for(&plugins));
    let c = Client::in_proc(env.kernel.clone());
    c.hello().await;
    (env, c, plugins)
}

fn db(env: &Env) -> Connection {
    Connection::open(env.kernel.db_path()).unwrap()
}

fn entries(env: &Env) -> Vec<Value> {
    onedesk_kernel::journal::entries(&db(env)).unwrap()
}

/// The entries written since `from` (an index into `entries`).
fn since(env: &Env, from: usize) -> Vec<Value> {
    entries(env).split_off(from)
}

async fn item(c: &Client, name: &str, text: &str) -> String {
    let r = c.ok("page.save", json!({ "target": "new:test.alpha:item", "changes": { "name": name, "body.text": text } })).await;
    r["page"]["resourceId"].as_str().unwrap().to_string()
}

async fn volume(c: &Client, name: &str) -> String {
    let r = c.ok("page.save", json!({ "target": "new:test.shelf:volume", "changes": { "name": name } })).await;
    r["page"]["resourceId"].as_str().unwrap().to_string()
}

fn workspace(env: &Env) -> String {
    db(env).query_row("SELECT value FROM meta WHERE key = 'workspace_id'", [], |r| r.get(0)).unwrap()
}

fn ops(v: &[Value]) -> Vec<String> {
    v.iter().map(|e| e["op"].as_str().unwrap().to_string()).collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn each_change_writes_the_entries_it_should_and_only_the_changed_registers() {
    let (env, c, _) = setup().await;
    let ws = workspace(&env);
    // The workspace's first entries: the default nodes the kernel made, and this writer's device.
    let start = entries(&env);
    assert!(!start.is_empty());
    assert_eq!((start[0]["op"].as_str(), start[0]["what"].as_str()), (Some("aux"), Some("writer")));
    assert!(start.iter().all(|e| e["unit"] == ws.as_str()));

    let n = entries(&env).len();
    let id = item(&c, "First", "one").await;
    let made = since(&env, n);
    assert_eq!(ops(&made), vec!["create"]);
    let e = &made[0];
    assert_eq!((e["id"].as_str(), e["kind"].as_str(), e["unit"].as_str()), (Some(id.as_str()), Some("test.alpha:item"), Some(ws.as_str())));
    assert_eq!(e["fields"]["name"], json!({ "v": "First", "r": [] }));
    assert_eq!(e["fields"]["body.text"]["v"], "one");
    assert_eq!(e["place"]["parent"], Value::Null);
    assert_eq!(e["by"]["actor"], "user");
    assert!(e["by"]["device"].as_str().unwrap().starts_with("local-"), "{e}");

    // A rename writes the name only.
    let n = entries(&env).len();
    c.ok("page.save", json!({ "target": format!("resource:{id}"), "changes": { "name": "Second" } })).await;
    let set = since(&env, n);
    assert_eq!(ops(&set), vec!["set"]);
    // It replaces the head shown: the name the item was made with (the opening balance "0").
    assert_eq!(set[0]["fields"], json!({ "name": { "v": "Second", "r": ["0"] } }));

    // A save that changes nothing writes nothing.
    let n = entries(&env).len();
    c.ok("page.save", json!({ "target": format!("resource:{id}"), "changes": { "name": "Second" } })).await;
    assert_eq!(since(&env, n), Vec::<Value>::new());

    // A move: its place, nothing else.
    let g = c.ok("tree.createGroup", json!({ "tree": "resources", "name": "Other" })).await;
    let other = g["key"].as_str().unwrap().to_string();
    let n = entries(&env).len();
    c.ok("tree.move", json!({ "tree": "resources", "key": id, "target": other, "position": "inside" })).await;
    let moved = since(&env, n);
    assert_eq!(ops(&moved), vec!["place"]);
    assert_eq!(moved[0]["parent"], json!(other));

    // Into the trash: only the root of the batch has the deletion; out again.
    let n = entries(&env).len();
    c.ok("resource.delete", json!({ "id": other })).await;
    let del = since(&env, n);
    assert_eq!(ops(&del), vec!["delete"]);
    assert_eq!(del[0]["id"], json!(other));
    assert_eq!(del[0]["ids"].as_array().unwrap().len(), 2);
    let n = entries(&env).len();
    c.ok("resource.undelete", json!({ "id": other })).await;
    let back = since(&env, n);
    assert!(ops(&back).contains(&"undelete".to_string()), "{back:?}");
    assert_eq!(back.iter().filter(|e| e["op"] == "undelete").count(), 1);

    // A favourite is a side record of the workspace unit.
    let n = entries(&env).len();
    c.ok("resource.setFavorite", json!({ "id": id, "favorite": true })).await;
    let fav = since(&env, n);
    assert_eq!(ops(&fav), vec!["aux"]);
    assert_eq!((fav[0]["what"].as_str(), fav[0]["data"]["on"].as_bool()), (Some("favorite"), Some(true)));
}

#[tokio::test(flavor = "multi_thread")]
async fn local_things_and_failed_commands_write_nothing() {
    let (env, c, _) = setup().await;
    let id = item(&c, "Kept", "x").await;
    let n = entries(&env).len();
    // The shell's state, a plugin switched off and on (plugin state is this computer's), the use count.
    c.ok("ui.set", json!({ "key": "tabs", "value": [1, 2] })).await;
    c.ok("plugin.setEnabled", json!({ "plugin": "test.beta", "enabled": false })).await;
    c.ok("plugin.setEnabled", json!({ "plugin": "test.beta", "enabled": true })).await;
    // Refused: the name cannot be empty; nothing of it may stay.
    assert!(c.call("page.save", json!({ "target": format!("resource:{id}"), "changes": { "name": "" } })).await.is_err());
    assert_eq!(since(&env, n), Vec::<Value>::new());
}

#[tokio::test(flavor = "multi_thread")]
async fn entries_are_chained_hashed_and_long_ones_are_packed() {
    let (env, c, _) = setup().await;
    let long = "a long body that repeats itself ".repeat(100);
    let id = item(&c, "Long", &long).await;
    c.ok("page.save", json!({ "target": format!("resource:{id}"), "changes": { "body.text": "short" } })).await;
    let all = entries(&env);
    let mut last: std::collections::HashMap<(String, String), (i64, String)> = Default::default();
    for e in &all {
        let o = e.as_object().unwrap();
        assert!(fmt::verify(o), "{e}");
        assert_eq!(e["f"], 2, "stage 5 §8.1: format 2");
        let key = (e["unit"].as_str().unwrap().to_string(), e["w"].as_str().unwrap().to_string());
        let (n, prev) = last.get(&key).cloned().unwrap_or((0, String::new()));
        assert_eq!((e["n"].as_i64().unwrap(), e["prev"].as_str().unwrap()), (n + 1, prev.as_str()), "{e}");
        last.insert(key, (n + 1, e["hash"].as_str().unwrap().to_string()));
    }
    // Timestamps grow.
    let ts: Vec<&str> = all.iter().map(|e| e["ts"].as_str().unwrap()).collect();
    assert!(ts.windows(2).all(|w| w[0] < w[1]), "{ts:?}");
    let packed: Vec<(String, bool)> =
        db(&env).prepare("SELECT op, packed FROM journal WHERE rid = ?1 ORDER BY seq").unwrap().query_map([&id], |r| Ok((r.get(0)?, r.get(1)?))).unwrap().map(Result::unwrap).collect();
    assert_eq!(packed, vec![("create".to_string(), true), ("set".to_string(), false)]);
}

#[tokio::test(flavor = "multi_thread")]
async fn permanent_deletion_blanks_its_entries_keeps_the_chain_and_leaves_no_text() {
    let (env, c, _) = setup().await;
    let marker = "Qz7journalMarkerXy";
    let id = item(&c, "Doomed", marker).await;
    let keep = item(&c, "Kept", "after it").await;
    c.ok("page.save", json!({ "target": format!("resource:{id}"), "changes": { "body.text": format!("{marker} again") } })).await;
    c.ok("resource.delete", json!({ "id": id })).await;
    c.ok("resource.purge", json!({ "id": id })).await;
    let conn = db(&env);
    let blank: Vec<(String, Vec<u8>)> =
        conn.prepare("SELECT op, data FROM journal WHERE rid = ?1 ORDER BY seq").unwrap().query_map([&id], |r| Ok((r.get(0)?, r.get(1)?))).unwrap().map(Result::unwrap).collect();
    let (gone, purge): (Vec<_>, Vec<_>) = blank.iter().partition(|(op, _)| op != "purge");
    assert_eq!(gone.len(), 3, "create, set, delete");
    assert!(gone.iter().all(|(_, d)| d.as_slice() == fmt::PURGED.as_bytes()));
    assert_eq!(purge.len(), 1);
    let p: Value = serde_json::from_slice(&purge[0].1).unwrap();
    assert_eq!(p["ids"], json!([id]));
    // The chain: every entry's prev is the hash before it, the blanked ones included.
    let chain: Vec<(String, String)> = conn
        .prepare("SELECT prev, hash FROM journal WHERE unit = ?1 ORDER BY seq")
        .unwrap()
        .query_map([workspace(&env)], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert!(chain.windows(2).all(|w| w[1].0 == w[0].1));
    drop(conn);
    // D283: no version of its text in the files.
    let dir = env.kernel.db_path().parent().unwrap().to_path_buf();
    for f in ["workspace.db", "workspace.db-wal"] {
        let bytes = std::fs::read(dir.join(f)).unwrap_or_default();
        assert!(!bytes.windows(marker.len()).any(|w| w == marker.as_bytes()), "{marker} still in {f}");
    }
    assert!(entries(&env).iter().any(|e| e["id"] == keep.as_str()));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_book_is_its_own_unit_and_moving_a_page_in_writes_out_and_in() {
    let (env, c, _) = setup().await;
    let ws = workspace(&env);
    let n = entries(&env).len();
    let book = volume(&c, "Book").await;
    let made = since(&env, n);
    // The book's content in its unit; where it stands on the shelf in the workspace's.
    assert_eq!(ops(&made), vec!["create", "place"]);
    assert_eq!((made[0]["unit"].as_str(), made[1]["unit"].as_str()), (Some(book.as_str()), Some(ws.as_str())));
    let page = item(&c, "Page", "inside soon").await;
    let n = entries(&env).len();
    c.ok("tree.move", json!({ "tree": "resources", "key": page, "target": book, "position": "inside" })).await;
    let moved = since(&env, n);
    assert_eq!(ops(&moved), vec!["out", "in"]);
    assert_eq!((moved[0]["unit"].as_str(), moved[0]["to"].as_str()), (Some(ws.as_str()), Some(book.as_str())));
    assert_eq!(moved[1]["unit"], json!(book));
    assert_eq!(moved[1]["items"][0]["fields"]["body.text"]["v"], "inside soon");
    // Changes inside the book are the book's.
    let n = entries(&env).len();
    c.ok("page.save", json!({ "target": format!("resource:{page}"), "changes": { "name": "Page 1" } })).await;
    assert_eq!(since(&env, n)[0]["unit"], json!(book));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_restored_or_replaced_database_gets_a_new_writer() {
    let (env, c, plugins) = setup().await;
    let _ = item(&c, "One", "").await;
    let writer = |env: &Env| -> String { db(env).query_row("SELECT value FROM meta WHERE key = 'journal.writer'", [], |r| r.get(0)).unwrap() };
    let first = writer(&env);
    let reopen = |env: Env, c: Client| {
        drop(c);
        let Env { tmp, kernel } = env;
        drop(kernel);
        tmp
    };
    // Opening again: the same writer; workspace.json has it and the last timestamp.
    let tmp = reopen(env, c);
    let info: Value = serde_json::from_slice(&std::fs::read(tmp.path().join("ws/workspace.json")).unwrap()).unwrap();
    assert_eq!(info["writer"], json!(first));
    assert!(info["clock"].as_str().is_some_and(|c| c.ends_with(&first)), "{info}");
    let env = open_with(tmp, &plugins, config_for(&plugins));
    let c = Client::in_proc(env.kernel.clone());
    c.hello().await;
    assert_eq!(writer(&env), first);

    // As if the database came back from a backup: workspace.json saw a later timestamp.
    let tmp = reopen(env, c);
    let path = tmp.path().join("ws/workspace.json");
    let mut info: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    info["clock"] = json!(format!("{:012x}0000-{first}", u64::MAX >> 20));
    std::fs::write(&path, serde_json::to_vec(&info).unwrap()).unwrap();
    let env = open_with(tmp, &plugins, config_for(&plugins));
    let c = Client::in_proc(env.kernel.clone());
    c.hello().await;
    let second = writer(&env);
    assert_ne!(second, first);
    let _ = item(&c, "Two", "").await;
    let ws: Vec<String> = db(&env).prepare("SELECT DISTINCT writer FROM journal ORDER BY writer").unwrap().query_map([], |r| r.get(0)).unwrap().map(Result::unwrap).collect();
    assert_eq!(ws.len(), 2, "the old writer's entries stay");

    // Another copy's database in this folder: workspace.json names another writer.
    let tmp = reopen(env, c);
    let mut info: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    info["writer"] = json!("0123456789abcdef");
    std::fs::write(&path, serde_json::to_vec(&info).unwrap()).unwrap();
    let env = open_with(tmp, &plugins, config_for(&plugins));
    Client::in_proc(env.kernel.clone()).hello().await;
    assert!(![first, second].contains(&writer(&env)));
}

/// Stage 4 §14.5: nothing synced goes under a resource that is this computer's own.
#[tokio::test(flavor = "multi_thread")]
async fn a_synced_resource_is_not_put_under_a_local_one() {
    let (env, c, _) = setup().await;
    let g = c.ok("tree.createGroup", json!({ "tree": "resources", "name": "Local folder" })).await["key"].as_str().unwrap().to_string();
    // As a folder indexed from this computer's files is (`upsertByKey` gives it a key).
    db(&env).execute("UPDATE resources SET external_key = '/disk/folder' WHERE id = ?1", [&g]).unwrap();
    let e = c.call("tree.createGroup", json!({ "tree": "resources", "name": "Inside", "parent": g })).await.unwrap_err();
    assert_eq!(e.params.get("reason").map(String::as_str), Some("localParent"), "{e:?}");
    let other = c.ok("tree.createGroup", json!({ "tree": "resources", "name": "Synced" })).await["key"].as_str().unwrap().to_string();
    let e = c.call("tree.move", json!({ "tree": "resources", "key": other, "target": g, "position": "inside" })).await.unwrap_err();
    assert_eq!(e.params.get("reason").map(String::as_str), Some("localParent"), "{e:?}");
}

/// Stage 4 §0.4, §6.3 (L142): a workspace folder copied by hand is another workspace: a new id, a new writer, the
/// keychain entries along; the first folder keeps its own.
#[tokio::test(flavor = "multi_thread")]
async fn a_copied_folder_is_another_workspace_with_its_keys() {
    let tmp = tempfile::tempdir().unwrap();
    let dirs = tmp.path().join("workspaces");
    let (a, b) = (dirs.join("a"), dirs.join("b"));
    let (store, cfg) = {
        let (handle, store) = onedesk_kernel::secrets::SecretStoreHandle::memory();
        (store, onedesk_kernel::KernelConfig { secrets: handle, ..common::test_config() })
    };
    let id_a = {
        let k = onedesk_kernel::Kernel::open(&a, &common::fixtures(), cfg.clone()).unwrap();
        let c = Client::in_proc(std::sync::Arc::new(k));
        c.hello().await;
        c.ok("secrets.set", json!({ "name": "token", "value": "s3cret" })).await;
        c.ok("workspace.info", json!({})).await["id"].as_str().unwrap().to_string()
    };
    common::copy_dir(&a, &b);
    let k = onedesk_kernel::Kernel::open(&b, &common::fixtures(), cfg.clone()).unwrap();
    let c = Client::in_proc(std::sync::Arc::new(k));
    c.hello().await;
    let id_b = c.ok("workspace.info", json!({})).await["id"].as_str().unwrap().to_string();
    assert_ne!(id_a, id_b);
    let info: Value = serde_json::from_slice(&std::fs::read(b.join("workspace.json")).unwrap()).unwrap();
    assert_eq!(info["id"], json!(id_b));
    let writer = |d: &std::path::Path| -> String {
        Connection::open(d.join("workspace.db")).unwrap().query_row("SELECT value FROM meta WHERE key = 'journal.writer'", [], |r| r.get(0)).unwrap()
    };
    assert_ne!(writer(&a), writer(&b));
    assert!(store.accounts().contains(&format!("{id_b}/token")), "{:?}", store.accounts());
    drop(c);
    // The first folder keeps its id when opened again.
    let k = onedesk_kernel::Kernel::open(&a, &common::fixtures(), cfg).unwrap();
    assert_eq!(k.workspace_info().id, id_a);
}
