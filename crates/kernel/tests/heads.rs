//! Stage 4 §10, §13 (同-15, 同-19): the heads of each register follow local writes; whether a resource is in the trash
//! is worked out from the deletion registers; permanent deletion leaves a tombstone.

mod common;

use common::{fixtures, open, Client, Env};
use onedesk_kernel::journal::{derive_deleted, entries, heads};
use rusqlite::Connection;
use serde_json::{json, Value};

async fn setup() -> (Env, Client) {
    let env = open(&fixtures());
    let c = Client::in_proc(env.kernel.clone());
    c.hello().await;
    (env, c)
}

fn db(env: &Env) -> Connection {
    Connection::open(env.kernel.db_path()).unwrap()
}

async fn item(c: &Client, name: &str, parent: Option<&str>) -> String {
    let target = match parent {
        Some(p) => format!("new:test.alpha:item?parent={p}"),
        None => "new:test.alpha:item".to_string(),
    };
    let r = c.ok("page.save", json!({ "target": target, "changes": { "name": name, "body.text": "" } })).await;
    r["page"]["resourceId"].as_str().unwrap().to_string()
}

async fn group(c: &Client, name: &str, parent: Option<&str>) -> String {
    let g = c.ok("tree.createGroup", json!({ "tree": "resources", "name": name, "parent": parent })).await;
    g["key"].as_str().unwrap().to_string()
}

/// The `ts` of the last journal entry about `id`.
fn last_ts(env: &Env, id: &str) -> String {
    entries(&db(env)).unwrap().into_iter().rfind(|e| e["id"] == id).unwrap()["ts"].as_str().unwrap().to_string()
}

async fn rename(c: &Client, id: &str, name: &str) {
    c.ok("page.save", json!({ "target": format!("resource:{id}"), "changes": { "name": name } })).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_local_write_replaces_the_head_shown_and_leaves_one() {
    let (env, c) = setup().await;
    let id = item(&c, "A", None).await;
    // Made: the opening balance, nothing stored.
    assert_eq!(heads(&db(&env), &id, "name").unwrap(), vec!["0"]);
    let stored: i64 = db(&env).query_row("SELECT count(*) FROM field_heads WHERE resource_id = ?1", [&id], |r| r.get(0)).unwrap();
    assert_eq!(stored, 0);
    rename(&c, &id, "B").await;
    let first = last_ts(&env, &id);
    assert_eq!(heads(&db(&env), &id, "name").unwrap(), vec![first.clone()]);
    rename(&c, &id, "C").await;
    let second = last_ts(&env, &id);
    assert_eq!(heads(&db(&env), &id, "name").unwrap(), vec![second.clone()]);
    let e = entries(&db(&env)).unwrap().into_iter().rfind(|e| e["id"] == id.as_str()).unwrap();
    assert_eq!(e["fields"]["name"]["r"], json!([first]));
    // The value of a single head is the row's.
    let v: Option<String> = db(&env).query_row("SELECT value FROM field_heads WHERE resource_id = ?1 AND field = 'name'", [&id], |r| r.get(0)).unwrap();
    assert_eq!(v, None);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_text_write_keeps_an_unseen_change_but_other_registers_take_all_heads() {
    let (env, c) = setup().await;
    let id = item(&c, "Mine", None).await;
    // Another device changed the name and the text without seeing this one (step 7 puts such heads in).
    let other = "000000000001ffff-77aa00bb11cc22dd";
    {
        let conn = db(&env);
        conn.execute("INSERT INTO field_heads (resource_id, field, ts, value) VALUES (?1, 'name', ?2, '\"Theirs\"')", rusqlite::params![id, other]).unwrap();
        conn.execute("INSERT INTO field_heads (resource_id, field, ts, value) VALUES (?1, 'body.n', ?2, '3')", rusqlite::params![id, other]).unwrap();
        conn.execute("INSERT INTO field_heads (resource_id, field, ts, value) VALUES (?1, 'body.n', '0000000000020000-5a', NULL)", rusqlite::params![id]).unwrap();
    }
    // One stored head (it replaced the opening balance): the one shown; a local write replaces it.
    rename(&c, &id, "Mine again").await;
    let now = heads(&db(&env), &id, "name").unwrap();
    assert_eq!(now, vec![last_ts(&env, &id)], "the only stored head was the one shown: replaced");
    // Two stored text heads: only the newest goes.
    {
        let conn = db(&env);
        conn.execute("INSERT INTO field_heads (resource_id, field, ts, value) VALUES (?1, 'name', ?2, '\"Theirs\"')", rusqlite::params![id, other]).unwrap();
    }
    let shown = last_ts(&env, &id);
    rename(&c, &id, "Third").await;
    let mut want = vec![other.to_string(), last_ts(&env, &id)];
    want.sort();
    assert_eq!(heads(&db(&env), &id, "name").unwrap(), want);
    let e = entries(&db(&env)).unwrap().into_iter().rfind(|e| e["id"] == id.as_str()).unwrap();
    assert_eq!(e["fields"]["name"]["r"], json!([shown]));
    // Not text (a number): every head is replaced.
    c.ok("page.save", json!({ "target": format!("resource:{id}"), "changes": { "body.n": 5 } })).await;
    let e = entries(&db(&env)).unwrap().into_iter().rfind(|e| e["id"] == id.as_str()).unwrap();
    assert_eq!(e["fields"]["body.n"]["r"].as_array().unwrap().len(), 2, "{e}");
    assert_eq!(heads(&db(&env), &id, "body.n").unwrap(), vec![last_ts(&env, &id)]);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_trash_is_worked_out_from_the_deletion_registers() {
    let (env, c) = setup().await;
    let book = group(&c, "Book", None).await;
    let chapter = group(&c, "Chapter", Some(&book)).await;
    let page = item(&c, "Page", Some(&chapter)).await;
    let other = item(&c, "Other", Some(&book)).await;
    let check = |env: &Env| {
        let conn = db(env);
        assert_eq!(derive_deleted(&conn, &book).unwrap(), 0, "the derived state is what the pipeline wrote");
    };
    // The page alone first, then the whole book; restoring the book leaves the page where it was (#4).
    c.ok("resource.delete", json!({ "id": page })).await;
    check(&env);
    c.ok("resource.delete", json!({ "id": book })).await;
    check(&env);
    let registers: Vec<String> =
        db(&env).prepare("SELECT resource_id FROM field_heads WHERE field = 'deleted' AND value <> 'null' ORDER BY resource_id").unwrap().query_map([], |r| r.get(0)).unwrap().map(Result::unwrap).collect();
    let mut want = vec![book.clone(), page.clone()];
    want.sort();
    assert_eq!(registers, want, "only the roots of the batches");
    c.ok("resource.undelete", json!({ "id": book })).await;
    check(&env);
    let state = |id: &str| -> Option<i64> { db(&env).query_row("SELECT deleted_at FROM resources WHERE id = ?1", [id], |r| r.get(0)).unwrap() };
    assert!(state(&book).is_none() && state(&chapter).is_none() && state(&other).is_none());
    assert!(state(&page).is_some());
    // Wiping the derived columns and working them out again gives the same.
    let before: Vec<(String, Option<i64>, Option<String>)> = rows(&env);
    db(&env).execute("UPDATE resources SET deleted_at = NULL, delete_batch = NULL", []).unwrap();
    let roots: Vec<String> = db(&env).prepare("SELECT id FROM resources WHERE parent_id IS NULL").unwrap().query_map([], |r| r.get(0)).unwrap().map(Result::unwrap).collect();
    for r in roots {
        derive_deleted(&db(&env), &r).unwrap();
    }
    assert_eq!(rows(&env), before);
    // Restoring the page.
    c.ok("resource.undelete", json!({ "id": page })).await;
    check(&env);
    assert!(state(&page).is_none());
}

fn rows(env: &Env) -> Vec<(String, Option<i64>, Option<String>)> {
    db(env).prepare("SELECT id, deleted_at, delete_batch FROM resources ORDER BY id").unwrap().query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).unwrap().map(Result::unwrap).collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn permanent_deletion_leaves_a_tombstone_and_no_heads() {
    let (env, c) = setup().await;
    let g = group(&c, "G", None).await;
    let inner = item(&c, "Inner", Some(&g)).await;
    rename(&c, &inner, "Inner 2").await;
    c.ok("resource.delete", json!({ "id": g })).await;
    c.ok("resource.purge", json!({ "id": g })).await;
    let conn = db(&env);
    let gone: Vec<(String, String)> = conn.prepare("SELECT id, unit FROM purged ORDER BY id").unwrap().query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap().map(Result::unwrap).collect();
    let ws: String = conn.query_row("SELECT value FROM meta WHERE key = 'workspace_id'", [], |r| r.get(0)).unwrap();
    let mut want = vec![(g.clone(), ws.clone()), (inner.clone(), ws)];
    want.sort();
    assert_eq!(gone, want);
    let heads_left: i64 = conn.query_row("SELECT count(*) FROM field_heads WHERE resource_id IN (?1, ?2)", [&g, &inner], |r| r.get(0)).unwrap();
    assert_eq!(heads_left, 0);
    let purge: Value = entries(&conn).unwrap().into_iter().find(|e| e["op"] == "purge").unwrap();
    let ts: String = conn.query_row("SELECT ts FROM purged WHERE id = ?1", [&g], |r| r.get(0)).unwrap();
    assert_eq!(purge["ts"], json!(ts));
}
