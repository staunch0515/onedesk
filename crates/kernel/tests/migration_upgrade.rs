//! Release 1.0 (D452 §3): a database at ANY published migration version upgrades to the latest, opened the way the
//! app opens it (file in a temporary folder, `Workspace::open` / `Kernel::open`). Never touches user data.
//!
//! From the first formal release (1.1.0 = migrations 0001–0014, D460) the databases upgraded here hold data that
//! looks real (`common/sample_db.rs`), and every row written before the upgrade must still be there after it.

mod common;
#[path = "common/sample_db.rs"]
mod sample_db;

use std::collections::BTreeMap;

use common::{config_for, fixtures, open_exact, Client, Env};
use onedesk_kernel::workspace::{Workspace, DB_FILE, MIGRATIONS};
use rusqlite::types::Value as Sql;
use rusqlite::{params, Connection};
use sample_db::{sample_database, Sample, BEFORE_ORDER_KEYS, V_1_1_0, V_1_1_0_LAST, WORKSPACE_ID, WORKSPACE_NAME};
use serde_json::{json, Value};

fn schema_version(conn: &Connection) -> usize {
    conn.query_row("SELECT value FROM meta WHERE key = 'schema_version'", [], |r| r.get::<_, String>(0)).unwrap().parse().unwrap()
}

/// Builds an empty database exactly as an app of version `k` (first `k` migrations) would have created it.
fn database_at(dir: &std::path::Path, k: usize) {
    let conn = Connection::open(dir.join(DB_FILE)).unwrap();
    for (i, (_, sql)) in MIGRATIONS.iter().enumerate().take(k) {
        conn.execute_batch(sql).unwrap();
        conn.execute("INSERT INTO meta (key, value) VALUES ('schema_version', ?1) ON CONFLICT(key) DO UPDATE SET value = excluded.value", [(i + 1).to_string()]).unwrap();
    }
}

/* ------------------------------------------------------------------ comparing a database before and after */

struct Table {
    cols: Vec<String>,
    rows: Vec<Vec<Sql>>,
}

fn rows_of(conn: &Connection, table: &str, cols: &[String]) -> Vec<Vec<Sql>> {
    let mut st = conn.prepare(&format!("SELECT {} FROM {table}", cols.join(", "))).unwrap();
    let n = cols.len();
    let rows = st.query_map([], |r| (0..n).map(|i| r.get::<_, Sql>(i)).collect::<rusqlite::Result<Vec<_>>>()).unwrap();
    rows.collect::<rusqlite::Result<_>>().unwrap()
}

fn has_table(conn: &Connection, name: &str) -> bool {
    conn.query_row("SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1)", [name], |r| r.get(0)).unwrap()
}

fn columns(conn: &Connection, table: &str) -> Vec<String> {
    let mut st = conn.prepare(&format!("SELECT name FROM pragma_table_info('{table}')")).unwrap();
    let cols = st.query_map([], |r| r.get(0)).unwrap().collect::<rusqlite::Result<_>>().unwrap();
    cols
}

fn count(conn: &Connection, table: &str) -> i64 {
    conn.query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| r.get(0)).unwrap()
}

/// Every row of every table, by table. The search index is left out: it is derived from the resources (0003 drops
/// and the kernel rebuilds it), and is checked by searching.
fn dump(conn: &Connection) -> BTreeMap<String, Table> {
    let mut st = conn.prepare("SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%' AND name NOT LIKE 'search%'").unwrap();
    let names: Vec<String> = st.query_map([], |r| r.get(0)).unwrap().collect::<rusqlite::Result<_>>().unwrap();
    names
        .into_iter()
        .map(|t| {
            let cols = columns(conn, &t);
            let rows = rows_of(conn, &t, &cols);
            (t, Table { cols, rows })
        })
        .collect()
}

/// What the rows written by version `k` must look like after the upgrade and the kernel's start: the same, but for
/// the three changes the design asks for.
fn expected(k: usize, mut before: BTreeMap<String, Table>, s: &Sample) -> BTreeMap<String, Table> {
    // The version itself.
    let meta = before.get_mut("meta").unwrap();
    meta.rows.retain(|r| r[0] != Sql::Text("schema_version".into()));
    // 0014 (D448): nothing is visible to AI clients until someone says so.
    if k < 14 {
        let res = before.get_mut("resources").unwrap();
        let i = res.cols.iter().position(|c| c == "ai_visible").unwrap();
        res.rows.iter_mut().for_each(|r| r[i] = Sql::Integer(0));
    }
    // 0021 (stage 0 wrap-up): the environment and the configuration node a workspace started with are named by a key.
    if k < 21 {
        let res = before.get_mut("resources").unwrap();
        let col = |n: &str| res.cols.iter().position(|c| c == n).unwrap();
        let (kind, parent, name) = (col("kind"), col("parent_id"), col("name"));
        for r in res.rows.iter_mut() {
            let root = matches!(r[parent], Sql::Null);
            match (&r[kind], &r[name]) {
                (Sql::Text(k), Sql::Text(n)) if root && k == "core:env" && n == "Default" => r[name] = Sql::Text("core:env.default".into()),
                (Sql::Text(k), Sql::Text(n)) if root && k == "core:config" && n == "Workspace" => r[name] = Sql::Text("core:config.default".into()),
                _ => {}
            }
        }
    }
    // 0025 (stage 4 §11): `pos` gives way to the order key (`migration_0025_…` checks the order).
    if k <= BEFORE_ORDER_KEYS {
        let res = before.get_mut("resources").unwrap();
        let i = res.cols.iter().position(|c| c == "pos").unwrap();
        res.cols.remove(i);
        res.rows.iter_mut().for_each(|r| {
            r.remove(i);
        });
    }
    // 0026 (stage 4 §8): `visibility` was never used and is gone (`unit`, `unit_root` are new: checked on their own).
    if k <= BEFORE_ORDER_KEYS + 1 {
        let res = before.get_mut("resources").unwrap();
        let i = res.cols.iter().position(|c| c == "visibility").unwrap();
        res.cols.remove(i);
        res.rows.iter_mut().for_each(|r| {
            r.remove(i);
        });
    }
    // From 0026 the kernel fills `unit_root` and `unit` at its first start (`migration_0026_…` checks them).
    if k > BEFORE_ORDER_KEYS + 1 {
        let res = before.get_mut("resources").unwrap();
        for col in ["unit_root", "unit"] {
            let i = res.cols.iter().position(|c| c == col).unwrap();
            res.cols.remove(i);
            res.rows.iter_mut().for_each(|r| {
                r.remove(i);
            });
        }
    }
    // 0027 (stage 4 §15): `outbox` was never used and is gone.
    before.remove("outbox");
    // `writers.device` is this computer's id once it writes (stage 4 §6.2): the sample's is another computer's.
    if let Some(w) = before.get_mut("writers") {
        let i = w.cols.iter().position(|c| c == "device").unwrap();
        w.cols.remove(i);
        w.rows.iter_mut().for_each(|r| {
            r.remove(i);
        });
    }
    // Kernel-design §8: a run that was going when the app stopped is ended at the next start (checked on its own).
    if let Some(runs) = before.get_mut("runs") {
        runs.rows.retain(|r| r[0] != Sql::Text(s.run_running.clone()));
    }
    before
}

/// Every expected row is in the database, column by column (rows the new version added are fine). `except`: ids
/// of resources the test itself changed since.
fn assert_rows_kept(conn: &Connection, want: &BTreeMap<String, Table>, except: &[String], what: &str) {
    for (name, t) in want {
        assert!(has_table(conn, name), "{what}: table {name} is gone");
        let now_cols = columns(conn, name);
        for c in &t.cols {
            assert!(now_cols.contains(c), "{what}: column {name}.{c} is gone");
        }
        let now = rows_of(conn, name, &t.cols);
        for row in &t.rows {
            if except.iter().any(|id| row.iter().any(|v| matches!(v, Sql::Text(x) if x.contains(id.as_str())))) {
                continue;
            }
            // Stage 1 (§5.4, D-6): at the first start each plugin's state records `confirmRule` once (and the version in
            // use its confirmation when it had none): those rows change on purpose (tests/signing.rs checks how); here
            // they only have to be there.
            if name == "resources" && row.iter().any(|v| matches!(v, Sql::Text(x) if x == "core:plugin-state")) {
                assert!(now.iter().any(|r| r[0] == row[0]), "{what}: a plugin state row is gone: {:?}", row[0]);
                continue;
            }
            assert!(now.contains(row), "{what}: a row of {name} was lost or changed:\n  {:?}\n  columns {:?}", row, t.cols);
        }
    }
}

/// The sample of version `k`, what must survive of it, and the kernel opened on it (the way the app does).
struct Upgraded {
    s: Sample,
    want: BTreeMap<String, Table>,
    env: Env,
    c: Client,
}

impl Upgraded {
    fn db(&self) -> Connection {
        Connection::open(self.env.kernel.db_path()).unwrap()
    }
}

/// The sample of version `k` in a new temporary folder, not opened yet.
fn sample_in(k: usize) -> (tempfile::TempDir, Sample) {
    let tmp = tempfile::tempdir().unwrap();
    let s = sample_database(&tmp.path().join("ws"), k);
    (tmp, s)
}

async fn upgrade(tmp: tempfile::TempDir, s: Sample, k: usize) -> Upgraded {
    let before = {
        let conn = Connection::open(tmp.path().join("ws").join(DB_FILE)).unwrap();
        assert_eq!(schema_version(&conn), k);
        dump(&conn)
    };
    // The sample has rows in every table its version has (a new migration's table needs sample rows too).
    for (name, t) in &before {
        assert!(!t.rows.is_empty(), "the sample of version {k} has no rows in {name}");
    }
    let want = expected(k, before, &s);
    let env = open_exact(tmp, &fixtures(), config_for(&fixtures()));
    let c = Client::in_proc(env.kernel.clone());
    c.hello().await;
    Upgraded { s, want, env, c }
}

async fn upgrade_sample(k: usize) -> Upgraded {
    let (tmp, s) = sample_in(k);
    upgrade(tmp, s, k).await
}

/// Version, soundness of the file, and the run that was going when the old app stopped.
fn assert_upgraded(u: &Upgraded, k: usize) {
    let db = u.db();
    assert_eq!(schema_version(&db), MIGRATIONS.len(), "from version {k}");
    let ok: String = db.query_row("PRAGMA integrity_check", [], |r| r.get(0)).unwrap();
    assert_eq!(ok, "ok", "from version {k}");
    let id: String = db.query_row("SELECT value FROM meta WHERE key = 'workspace_id'", [], |r| r.get(0)).unwrap();
    assert_eq!(id, WORKSPACE_ID, "from version {k}");
    let ai: i64 = db.query_row("SELECT COUNT(*) FROM resources WHERE ai_visible <> 0", [], |r| r.get(0)).unwrap();
    assert_eq!(ai, 0, "from version {k}: 0014 turns every old row off");
    if k >= 5 {
        let (title, status, error, ended, progress, input): (String, String, String, Option<i64>, Option<String>, String) = db
            .query_row("SELECT title, status, error, ended_at, progress, input FROM runs WHERE id = ?1", [&u.s.run_running], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?))
            })
            .unwrap();
        assert_eq!((title.as_str(), status.as_str(), input.as_str()), ("上线检查清单", "error", "{}"), "from version {k}");
        assert_eq!(serde_json::from_str::<Value>(&error).unwrap()["code"], "interrupted");
        assert!(ended.is_some() && progress.is_none());
    }
}

async fn item(c: &Client, name: &str, text: &str) -> String {
    let r = c.ok("page.save", json!({ "target": "new:test.alpha:item", "changes": { "name": name, "body.text": text } })).await;
    r["page"]["resourceId"].as_str().unwrap().to_string()
}

fn titles(found: &Value) -> Vec<String> {
    found.as_array().unwrap().iter().map(|r| r["title"].as_str().unwrap().to_string()).collect()
}

fn labels(nodes: &Value) -> Vec<String> {
    nodes["nodes"].as_array().unwrap().iter().map(|n| n["label"].as_str().unwrap_or_default().to_string()).collect()
}

#[test]
fn every_published_migration_file_is_registered_in_order() {
    let mut files: Vec<String> = std::fs::read_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/migrations"))
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().trim_end_matches(".sql").to_string())
        .filter(|name| !name.starts_with("._")) // the repo lives on exFAT, where macOS leaves `._*` companion files
        .collect();
    files.sort();
    let registered: Vec<String> = MIGRATIONS.iter().map(|(n, _)| n.to_string()).collect();
    assert_eq!(files, registered);
    for (i, name) in registered.iter().enumerate() {
        assert!(name.starts_with(&format!("{:04}_", i + 1)), "{name} out of order");
    }
}

/// A database that was created but never used (no rows at all); with data: see the end of this file.
#[test]
fn an_empty_database_at_every_published_version_opens_and_reaches_the_latest() {
    for k in 1..=MIGRATIONS.len() {
        let tmp = tempfile::tempdir().unwrap();
        database_at(tmp.path(), k);
        let (_ws, conn) = Workspace::open(tmp.path()).unwrap_or_else(|e| panic!("upgrade from version {k}: {e}"));
        assert_eq!(schema_version(&conn), MIGRATIONS.len(), "from version {k}");
        // Opening again is a no-op.
        drop(conn);
        drop(_ws);
        let (_ws2, conn2) = Workspace::open(tmp.path()).unwrap_or_else(|e| panic!("reopen after upgrade from {k}: {e}"));
        assert_eq!(schema_version(&conn2), MIGRATIONS.len());
        let ok: String = conn2.query_row("PRAGMA integrity_check", [], |r| r.get(0)).unwrap();
        assert_eq!(ok, "ok", "from version {k}");
    }
}

/// D487 §33: a workspace of 0018 with a stamp and a read-only copy keeps them; they are unsigned (no key) afterwards.
#[test]
fn stamps_and_copies_before_signatures_are_kept_unsigned() {
    let tmp = tempfile::tempdir().unwrap();
    let at = MIGRATIONS.iter().position(|(n, _)| *n == "0018_stamps").unwrap() + 1;
    database_at(tmp.path(), at);
    {
        let conn = Connection::open(tmp.path().join(DB_FILE)).unwrap();
        conn.execute("INSERT INTO stamps (resource_id, seq, label, signer, at, actor) VALUES ('r1', 1, 'Signed', 'A', 1, 'user')", []).unwrap();
        conn.execute("INSERT INTO copies (root_id, publisher, publisher_name, title, edition, printing, variant, published_at, imported_at) VALUES ('b1', 'ws', 'P', 'T', 1, 1, 'student', 1, 1)", []).unwrap();
    }
    let (_ws, conn) = Workspace::open(tmp.path()).unwrap();
    let (label, key): (String, Option<String>) = conn.query_row("SELECT label, signature FROM stamps WHERE resource_id = 'r1'", [], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
    assert_eq!((label.as_str(), key), ("Signed", None));
    let pk: Option<String> = conn.query_row("SELECT publisher_key FROM copies WHERE root_id = 'b1'", [], |r| r.get(0)).unwrap();
    assert_eq!(pk, None);
    let n: i64 = conn.query_row("SELECT COUNT(*) FROM identity", [], |r| r.get(0)).unwrap();
    assert_eq!(n, 0);
}


/* ------------------------------------------------------------------ databases that hold data (D460) */

#[test]
fn the_first_formal_release_is_migration_0014() {
    // `git show v1.1.0:crates/kernel/src/workspace.rs` registers 0001–0014.
    assert_eq!(MIGRATIONS[V_1_1_0 - 1].0, V_1_1_0_LAST);
}

/// The whole of rule 6 for the first release: a 1.1.0 workspace that was really used opens in this version with
/// every row it had, and the kernel shows that data as before.
#[tokio::test(flavor = "multi_thread")]
async fn a_1_1_0_workspace_with_data_upgrades_and_keeps_every_row() {
    let u = upgrade_sample(V_1_1_0).await;
    let (s, c) = (&u.s, &u.c);
    assert_upgraded(&u, V_1_1_0);
    // Before anything is opened (opening a page counts a use).
    assert_rows_kept(&u.db(), &u.want, &[], "1.1.0");
    // `workspace.json` keeps the name; the id is the database's.
    let info: Value = serde_json::from_slice(&std::fs::read(u.env.tmp.path().join("ws/workspace.json")).unwrap()).unwrap();
    assert_eq!((info["id"].as_str(), info["name"].as_str()), (Some(WORKSPACE_ID), Some(WORKSPACE_NAME)));
    // The start added one resource and no other: the node of the default tree (D473), which 1.1.0 did not have.
    let db = u.db();
    let added: Vec<String> = {
        let old: Vec<&Sql> = u.want["resources"].rows.iter().map(|r| &r[0]).collect();
        let mut st = db.prepare("SELECT id, kind FROM resources").unwrap();
        let all: Vec<(String, String)> = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap().collect::<rusqlite::Result<_>>().unwrap();
        all.into_iter().filter(|(id, _)| !old.contains(&&Sql::Text(id.clone()))).map(|(_, kind)| kind).collect()
    };
    assert_eq!(added, vec!["core:tree"]);

    /* The old data, through the kernel. */
    assert_eq!(labels(&c.ok("tree.children", json!({ "tree": "resources" })).await), vec!["支付网关", "周报与纪要", "上线检查清单", "旧版对账脚本"]);
    assert_eq!(labels(&c.ok("tree.children", json!({ "tree": "resources", "parent": s.group_gateway })).await), vec!["订单接口", "退款流程说明"]);
    assert_eq!(labels(&c.ok("tree.children", json!({ "tree": "resources", "parent": s.group_orders })).await), vec!["查询订单状态", "创建退款单"]);
    assert_eq!(labels(&c.ok("tree.children", json!({ "tree": "env" })).await), vec!["core:env.default"]);
    assert_eq!(labels(&c.ok("tree.children", json!({ "tree": "env", "parent": s.env_default })).await), vec!["测试环境", "生产环境"]);
    assert_eq!(labels(&c.ok("tree.children", json!({ "tree": "config" })).await), vec!["core:config.default"]);
    let favorites = labels(&c.ok("tree.children", json!({ "tree": "favorites" })).await);
    for name in ["查询订单状态", "退款流程说明", "支付网关"] {
        assert!(favorites.iter().any(|f| f == name), "{name} in {favorites:?}");
    }

    let q = c.ok("resource.get", json!({ "id": s.item_query })).await;
    assert_eq!((q["name"].as_str(), q["rev"].as_i64(), q["favorite"].as_bool()), (Some("查询订单状态"), Some(3), Some(true)));
    assert_eq!(q["tags"], json!(["订单", "只读"]));
    assert_eq!(q["location"], json!(["", "支付网关", "订单接口"]));
    assert!(q["body"]["text"].as_str().unwrap().ends_with("对账见 [[尚未写的对账文档]]"));
    // A kind whose plugin is not here: the nested body comes back whole.
    let n = c.ok("resource.get", json!({ "id": s.note_refund })).await;
    assert_eq!(n["state"], "missing-plugin");
    assert_eq!(n["body"]["owner"], json!({ "name": "王芳", "dept": "财务结算组", "contacts": ["wangfang@example.com", "分机 8021"] }));
    assert_eq!(n["body"]["sections"][1]["children"][1]["text"], "超过 ¥5,000 需主管复核（见 [[上线检查清单]]）。");
    assert_eq!(n["body"]["limits"], json!({ "perDay": 200, "maxAmount": 50000.5, "currencies": ["CNY", "USD"], "autoApprove": false, "note": null }));
    let k = c.ok("resource.get", json!({ "id": s.item_checklist })).await;
    assert_eq!((k["origin"].as_str(), k["createdBy"].as_str()), (Some("original"), Some("plugin:test.alpha@0.1.0")));
    let key: String = db.query_row("SELECT external_key FROM resources WHERE id = ?1", [&s.item_checklist], |r| r.get(0)).unwrap();
    assert_eq!(key, "jira:OPS-1287");

    // History with its restore link (0002).
    let h = c.ok("resource.history", json!({ "id": s.item_refund })).await;
    assert_eq!((h[0]["op"].as_str(), h[0]["restoredFrom"].as_str(), h[0]["rev"].as_i64()), (Some("restore"), Some("1:body.text"), Some(3)));
    assert_eq!((h[1]["op"].as_str(), h[1]["after"].as_str()), (Some("update"), Some("POST /v3/refunds（草稿，未上线）")));
    // The deleted batch: its top only.
    let del = c.ok("resource.listDeleted", Value::Null).await;
    assert_eq!(del.as_array().unwrap().iter().map(|r| r["name"].as_str().unwrap()).collect::<Vec<_>>(), vec!["旧版接口（已下线）"]);
    // Search (the index 1.1.0 kept), names and text.
    assert_eq!(titles(&c.ok("search.query", json!({ "text": "退款流程" })).await), vec!["退款流程说明", "查询订单状态"]);
    assert_eq!(titles(&c.ok("search.query", json!({ "text": "财务结算组" })).await), vec!["退款流程说明"]);
    assert_eq!(titles(&c.ok("search.query", json!({ "text": "v1 退款" })).await), Vec::<String>::new(), "deleted resources are not found");
    // Runs.
    let kept = c.ok("run.get", json!({ "id": s.run_kept })).await;
    assert_eq!((kept["status"].as_str(), kept["keptName"].as_str(), kept["envName"].as_str()), (Some("success"), Some("拆单订单的返回样例"), Some("生产环境")));
    assert_eq!(kept["summary"], json!({ "rows": 2, "message": "两笔拆单", "durationMs": 430 }));
    assert_eq!(c.ok("run.get", json!({ "id": s.run_failed })).await["error"]["code"], "timeout");
    assert_eq!(c.ok("run.get", json!({ "id": s.run_running })).await["error"]["code"], "interrupted");
    // Secret names and who uses them; references; the audit view.
    let secrets = c.ok("secrets.list", json!({})).await;
    assert_eq!(secrets.as_array().unwrap().iter().map(|x| x["name"].as_str().unwrap()).collect::<Vec<_>>(), vec!["github.token", "支付网关/测试密钥"]);
    assert_eq!(secrets[1]["usedBy"], json!([s.env_default]));
    let out = c.ok("refs.outgoing", json!({ "id": s.item_query })).await;
    assert_eq!(out.as_array().unwrap().iter().map(|r| r["state"].as_str().unwrap()).collect::<Vec<_>>(), vec!["ok", "missing", "ok"]);
    assert_eq!(out[0]["target"]["id"], s.note_refund.as_str());
    assert_eq!(c.ok("refs.incoming", json!({ "id": s.note_refund })).await.as_array().unwrap().len(), 2);
    let denied = c.ok("audit.list", json!({ "result": "denied" })).await;
    assert_eq!((denied.as_array().unwrap().len(), denied[0]["target"].as_str()), (1, Some("查询订单状态")));
}

/// After the upgrade the kernel writes: a new resource, a change to an old one, a deletion, bringing a deleted
/// batch back. Old and new rows live together, and the workspace opens again afterwards.
#[tokio::test(flavor = "multi_thread")]
async fn after_the_upgrade_the_kernel_writes_next_to_the_old_data() {
    let u = upgrade_sample(V_1_1_0).await;
    let (s, c) = (&u.s, &u.c);
    assert_upgraded(&u, V_1_1_0);
    let history_before = rows_of(&u.db(), &format!("revisions WHERE resource_id = '{}' ORDER BY rev", s.item_query), &u.want["revisions"].cols);
    assert_eq!(history_before.len(), 3);

    // A new resource, moved into a group that 1.1.0 made.
    let new = item(c, "退款对账（新版）", "GET /v2/refunds/reconcile").await;
    c.ok("tree.move", json!({ "tree": "resources", "key": new, "target": s.group_orders, "position": "inside" })).await;
    assert_eq!(labels(&c.ok("tree.children", json!({ "tree": "resources", "parent": s.group_orders })).await), vec!["查询订单状态", "创建退款单", "退款对账（新版）"]);
    // An old resource changed: one more revision on top of the three it had.
    c.ok("page.save", json!({ "target": format!("resource:{}", s.item_query), "changes": { "body.text": "GET /v2/orders/{orderId}?expand=refunds", "name": "查询订单状态（含退款）" } })).await;
    let q = c.ok("resource.get", json!({ "id": s.item_query })).await;
    assert_eq!((q["name"].as_str(), q["rev"].as_i64(), q["favorite"].as_bool()), (Some("查询订单状态（含退款）"), Some(4), Some(true)));
    assert_eq!(q["tags"], json!(["订单", "只读"]), "fields that were not changed stay");
    let history_after = rows_of(&u.db(), &format!("revisions WHERE resource_id = '{}' ORDER BY rev", s.item_query), &u.want["revisions"].cols);
    assert_eq!(history_after.len(), 4);
    assert_eq!(history_after[..3], history_before[..], "the old revisions are as they were");
    let h = c.ok("resource.history", json!({ "id": s.item_query })).await;
    assert!(h.as_array().unwrap().iter().any(|e| e["rev"] == 4 && e["field"] == "name" && e["before"] == "查询订单状态"));
    assert_eq!(titles(&c.ok("search.query", json!({ "text": "expand=refunds" })).await), vec!["查询订单状态（含退款）"]);
    // An old resource deleted.
    c.ok("resource.delete", json!({ "id": s.item_checklist })).await;
    assert_eq!(labels(&c.ok("tree.children", json!({ "tree": "resources" })).await), vec!["支付网关", "周报与纪要", "旧版对账脚本"]);
    // The batch 1.1.0 deleted comes back whole.
    c.ok("resource.undelete", json!({ "id": s.deleted_group })).await;
    assert_eq!(labels(&c.ok("tree.children", json!({ "tree": "resources", "parent": s.deleted_group })).await), vec!["v1 查询订单", "v1 退款"]);
    let del = c.ok("resource.listDeleted", Value::Null).await;
    assert_eq!(del.as_array().unwrap().iter().map(|r| r["name"].as_str().unwrap()).collect::<Vec<_>>(), vec!["上线检查清单"]);
    // An old environment's value changed, an old favorite removed.
    c.ok("params.set", json!({ "node": s.env_test, "name": "host", "value": "gateway.uat.example.com" })).await;
    c.ok("resource.setFavorite", json!({ "id": s.note_refund, "favorite": false })).await;

    // Everything the test did not touch is as 1.1.0 left it.
    let touched = [&s.item_query, &s.item_checklist, &s.deleted_group, &s.deleted_items[0], &s.deleted_items[1], &s.env_test, &s.note_refund, &s.group_orders].map(String::clone);
    assert_rows_kept(&u.db(), &u.want, &touched, "1.1.0 after writes");
    assert_upgraded(&u, V_1_1_0);

    // The upgraded workspace opens again, with the old and the new.
    let Upgraded { env, c, s, want, .. } = u;
    drop(c);
    let Env { tmp, kernel } = env;
    drop(kernel);
    let env = open_exact(tmp, &fixtures(), config_for(&fixtures()));
    let c = Client::in_proc(env.kernel.clone());
    c.hello().await;
    assert_eq!(c.ok("resource.get", json!({ "id": new })).await["name"], "退款对账（新版）");
    assert_eq!(c.ok("resource.get", json!({ "id": s.item_query })).await["rev"], 4);
    assert_rows_kept(&Connection::open(env.kernel.db_path()).unwrap(), &want, &touched, "1.1.0 reopened");
}

/* ------------------------------------------------------------------ one check per migration without one elsewhere
   (0002–0008, 0010–0014 and 0019 have theirs in workspace.rs, round5.rs, round19.rs, refs.rs and above) */

/// 0009: the index on names. A database of 0008 with data gets it, and looking an old resource up by name uses it.
#[tokio::test(flavor = "multi_thread")]
async fn migration_0009_indexes_the_names_of_existing_resources() {
    let before_0009 = MIGRATIONS.iter().position(|(n, _)| *n == "0009_resource_names").unwrap();
    let (tmp, s) = sample_in(before_0009);
    {
        let conn = Connection::open(tmp.path().join("ws").join(DB_FILE)).unwrap();
        let n: i64 = conn.query_row("SELECT COUNT(*) FROM sqlite_master WHERE type = 'index' AND name = 'resources_name'", [], |r| r.get(0)).unwrap();
        assert_eq!(n, 0);
    }
    let u = upgrade(tmp, s, before_0009).await;
    let db = u.db();
    let (table, sql): (String, String) =
        db.query_row("SELECT tbl_name, sql FROM sqlite_master WHERE type = 'index' AND name = 'resources_name'", [], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
    assert_eq!(table, "resources");
    assert!(sql.replace(' ', "").ends_with("(name)"), "{sql}");
    let plan: String = db.query_row("EXPLAIN QUERY PLAN SELECT id FROM resources WHERE name = '退款流程说明'", [], |r| r.get(3)).unwrap();
    assert!(plan.contains("resources_name"), "{plan}");
    // Every old resource, deleted ones too, is found by its name through the index.
    let res = &u.want["resources"];
    let (id, name) = (res.cols.iter().position(|c| c == "id").unwrap(), res.cols.iter().position(|c| c == "name").unwrap());
    assert!(res.rows.len() >= 20);
    for row in &res.rows {
        let mut st = db.prepare("SELECT id FROM resources INDEXED BY resources_name WHERE name = ?1").unwrap();
        let found: Vec<Sql> = st.query_map([&row[name]], |r| r.get(0)).unwrap().collect::<rusqlite::Result<_>>().unwrap();
        assert!(found.contains(&row[id]), "{:?} not found by name", row[name]);
    }
    assert_eq!(c_names(&u.c, "退款流程说明").await, vec![u.s.note_refund.clone()]);
    assert_rows_kept(&db, &u.want, &[], "0008");
}

/// What `[[name]]` completion offers for a name (the kernel's own look-up by name).
async fn c_names(c: &Client, text: &str) -> Vec<String> {
    let v = c.ok("refs.suggest", json!({ "text": text })).await;
    v.as_array().unwrap().iter().filter(|x| x["name"] == text).map(|x| x["id"].as_str().unwrap().to_string()).collect()
}

/// 0015: `default_env`. Old rows follow the place above (NULL); the kernel can then name an environment on them.
#[tokio::test(flavor = "multi_thread")]
async fn migration_0015_leaves_old_resources_without_a_default_environment() {
    let u = upgrade_sample(V_1_1_0).await;
    let (s, c, db) = (&u.s, &u.c, u.db());
    assert!(columns(&db, "resources").contains(&"default_env".to_string()));
    let named: i64 = db.query_row("SELECT COUNT(*) FROM resources WHERE default_env IS NOT NULL", [], |r| r.get(0)).unwrap();
    assert_eq!(named, 0);
    for id in [&s.item_query, &s.group_orders, &s.env_test] {
        assert_eq!(c.ok("page.resolve", json!({ "target": format!("resource:{id}"), "context": {} })).await["defaultEnv"], Value::Null);
    }
    // An old group gets one; the old item under it shows it, and may name its own.
    c.ok("page.save", json!({ "target": format!("resource:{}", s.group_orders), "changes": { "defaultEnv": s.env_test } })).await;
    let of = |id: &str| db.query_row("SELECT default_env FROM resources WHERE id = ?1", [id], |r| r.get::<_, Option<String>>(0)).unwrap();
    assert_eq!(of(&s.group_orders), Some(s.env_test.clone()));
    assert_eq!(of(&s.item_query), None);
    c.ok("page.save", json!({ "target": format!("resource:{}", s.item_query), "changes": { "defaultEnv": s.env_prod } })).await;
    assert_eq!(of(&s.item_query), Some(s.env_prod.clone()));
    assert_eq!(c.ok("page.resolve", json!({ "target": format!("resource:{}", s.item_query), "context": {} })).await["defaultEnv"], s.env_prod.as_str());
}

/// 0016: `blobs` and `blob_uses` start empty on an old workspace and take rows about old resources.
#[tokio::test(flavor = "multi_thread")]
async fn migration_0016_adds_empty_blob_tables() {
    let u = upgrade_sample(V_1_1_0).await;
    let db = u.db();
    assert_eq!((count(&db, "blobs"), count(&db, "blob_uses")), (0, 0));
    let hash = "2c26b46b68ffc68ff99b453c1d30413413422d706483bfa0f98a5e886266e7ae";
    db.execute("INSERT INTO blobs (hash, type, size, created_at) VALUES (?1, 'image/png', 1024, 1)", [hash]).unwrap();
    db.execute("INSERT INTO blob_uses (resource_id, hash) VALUES (?1, ?2)", [u.s.note_review.as_str(), hash]).unwrap();
    // Width and height are optional; one use per resource and content.
    let (w, h): (Option<i64>, Option<i64>) = db.query_row("SELECT width, height FROM blobs WHERE hash = ?1", [hash], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
    assert_eq!((w, h), (None, None));
    assert!(db.execute("INSERT INTO blob_uses (resource_id, hash) VALUES (?1, ?2)", [u.s.note_review.as_str(), hash]).is_err());
    assert!(db.execute("INSERT INTO blobs (hash, type, size, created_at) VALUES (?1, 'image/png', 1024, 1)", [hash]).is_err());
    let plan: String = db.query_row("EXPLAIN QUERY PLAN SELECT resource_id FROM blob_uses WHERE hash = 'x'", [], |r| r.get(3)).unwrap();
    assert!(plan.contains("blob_uses_hash"), "{plan}");
}

/// 0017: `copies` and `sealed` start empty: nothing of an old workspace is taken for a read-only copy.
#[tokio::test(flavor = "multi_thread")]
async fn migration_0017_adds_empty_copy_tables_and_old_resources_stay_writable() {
    let u = upgrade_sample(V_1_1_0).await;
    let (s, c, db) = (&u.s, &u.c, u.db());
    assert_eq!((count(&db, "copies"), count(&db, "sealed")), (0, 0));
    for id in [&s.group_gateway, &s.item_query, &s.note_refund, &s.env_prod] {
        assert_eq!(c.ok("resource.get", json!({ "id": id })).await["readOnly"], false);
    }
    db.execute(
        "INSERT INTO copies (root_id, publisher, publisher_name, title, edition, printing, variant, published_at, imported_at) VALUES (?1, 'ws', '架构组', '接口规范', 1, 1, 'reader', 1, 2)",
        [s.group_reports.as_str()],
    )
    .unwrap();
    db.execute("INSERT INTO sealed (resource_id, field, salt, hashes) VALUES (?1, 'body.answer', 'salt', '[]')", [s.note_weekly.as_str()]).unwrap();
    assert_eq!((count(&db, "copies"), count(&db, "sealed")), (1, 1));
    // One copy per root, one fingerprint set per field.
    assert!(db.execute("INSERT INTO copies (root_id, publisher, publisher_name, title, edition, printing, variant, published_at, imported_at) VALUES (?1, 'ws', 'P', 'T', 2, 1, 'reader', 1, 2)", [s.group_reports.as_str()]).is_err());
    assert!(db.execute("INSERT INTO sealed (resource_id, field, salt, hashes) VALUES (?1, 'body.answer', 'salt2', '[]')", [s.note_weekly.as_str()]).is_err());
    // 0019 on top: the publisher's key is unknown for such a row.
    let key: Option<String> = db.query_row("SELECT publisher_key FROM copies WHERE root_id = ?1", [s.group_reports.as_str()], |r| r.get(0)).unwrap();
    assert_eq!(key, None);
}

/// 0018: `stamps`, `stamp_log`, `frozen` start empty: no old resource is stamped, so all can still be changed.
#[tokio::test(flavor = "multi_thread")]
async fn migration_0018_adds_empty_stamp_tables() {
    let u = upgrade_sample(V_1_1_0).await;
    let (s, db) = (&u.s, u.db());
    assert_eq!((count(&db, "stamps"), count(&db, "stamp_log"), count(&db, "frozen")), (0, 0, 0));
    // With the columns 0018 gave them (0019's stay empty: an unsigned stamp).
    // From 0028 (stage 4 §2 item 11) a stamp is told apart by its timestamp, not its number.
    db.execute("INSERT INTO stamps (resource_id, ts, seq, label, signer, at, actor) VALUES (?1, 't1', 1, '已评审', '李雷', 1, 'user')", [s.note_review.as_str()]).unwrap();
    db.execute("INSERT INTO stamps (resource_id, ts, seq, label, signer, at, actor) VALUES (?1, 't2', 2, '已归档', '王芳', 2, 'user')", [s.note_review.as_str()]).unwrap();
    assert!(db.execute("INSERT INTO stamps (resource_id, ts, seq, label, signer, at, actor) VALUES (?1, 't2', 2, 'x', 'y', 3, 'user')", [s.note_review.as_str()]).is_err());
    db.execute("INSERT INTO stamp_log (resource_id, action, label, signer, rev, at, actor) VALUES (?1, 'stamp', '已评审', '李雷', 1, 1, 'user')", [s.note_review.as_str()]).unwrap();
    db.execute("INSERT INTO stamp_log (resource_id, action, reason, rev, at, actor) VALUES (?1, 'remove', '盖错了', 1, 2, 'user')", [s.note_review.as_str()]).unwrap();
    let ids: Vec<i64> = db.prepare("SELECT id FROM stamp_log ORDER BY id").unwrap().query_map([], |r| r.get(0)).unwrap().collect::<rusqlite::Result<_>>().unwrap();
    assert_eq!(ids, vec![1, 2]);
    db.execute("INSERT INTO frozen (resource_id, key, result) VALUES (?1, 'body.decisions:0', '{}')", [s.note_review.as_str()]).unwrap();
    assert!(db.execute("INSERT INTO frozen (resource_id, key, result) VALUES (?1, 'body.decisions:0', '{}')", [s.note_review.as_str()]).is_err());
    let (key, sig): (Option<String>, Option<String>) = db.query_row("SELECT signer_key, signature FROM stamps WHERE seq = 1", [], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
    assert_eq!((key, sig), (None, None));
    let plan: String = db.query_row("EXPLAIN QUERY PLAN SELECT id FROM stamp_log WHERE resource_id = 'x'", [], |r| r.get(3)).unwrap();
    assert!(plan.contains("stamp_log_resource"), "{plan}");
}

/// 0019 on a 1.1.0 workspace (its tables of 0017/0018 are new and empty; `stamps_and_copies_before_signatures_are_kept_unsigned`
/// above covers rows of 0018): no identity until one is made, and only one can be.
#[tokio::test(flavor = "multi_thread")]
async fn migration_0019_leaves_an_old_workspace_without_an_identity() {
    let u = upgrade_sample(V_1_1_0).await;
    let db = u.db();
    assert_eq!(count(&db, "identity"), 0);
    db.execute("INSERT INTO identity (id, name, org, public_key, created_at) VALUES (1, '李雷', '研发部', 'k', 1)", []).unwrap();
    assert!(db.execute("INSERT INTO identity (id, name, org, public_key, created_at) VALUES (2, '王芳', '研发部', 'k2', 1)", []).is_err());
}

/// 0020: `letters` and `letter_replies` start empty; a letter may be kept once sent and once received under one id.
#[tokio::test(flavor = "multi_thread")]
async fn migration_0020_adds_empty_letter_tables() {
    let u = upgrade_sample(V_1_1_0).await;
    let (s, db) = (&u.s, u.db());
    assert_eq!((count(&db, "letters"), count(&db, "letter_replies")), (0, 0));
    let letter = "INSERT INTO letters (id, dir, resource_id, peer_name, subject, comment, to_json, tasks_json, pages_json, at) VALUES ('l1', ?1, ?2, '韩梅梅', '请确认评审纪要', '', '[]', '[]', '[]', 1)";
    db.execute(letter, ["out", s.note_review.as_str()]).unwrap();
    db.execute(letter, ["in", s.note_review.as_str()]).unwrap();
    assert!(db.execute(letter, ["out", s.note_review.as_str()]).is_err());
    // The optional columns of a letter are empty unless given.
    let (peer_key, due): (Option<String>, Option<String>) = db.query_row("SELECT peer_key, due FROM letters WHERE dir = 'out'", [], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
    assert_eq!((peer_key, due), (None, None));
    let reply = "INSERT INTO letter_replies (letter_id, from_key, from_name, at, payload) VALUES ('l1', ?1, '韩梅梅', 2, '{}')";
    db.execute(reply, ["key-a"]).unwrap();
    db.execute(reply, ["key-b"]).unwrap();
    assert!(db.execute(reply, ["key-a"]).is_err(), "one reply per sender");
    let plan: String = db.query_row("EXPLAIN QUERY PLAN SELECT id FROM letters WHERE resource_id = 'x'", [], |r| r.get(3)).unwrap();
    assert!(plan.contains("letters_resource"), "{plan}");
}

/// 0021: on a 1.1.0 workspace the environment and configuration node it started with (`Default`, `Workspace`) are named
/// by a key the interface says in its language; a renamed one, or one below them, keeps its name; search finds them by the key.
#[tokio::test(flavor = "multi_thread")]
async fn migration_0021_names_the_starting_environment_and_configuration_by_a_key() {
    let (tmp, s) = sample_in(V_1_1_0);
    {
        let conn = Connection::open(tmp.path().join("ws").join(DB_FILE)).unwrap();
        // A child environment that happens to be called `Default` is not the one the workspace started with.
        conn.execute("UPDATE resources SET name = 'Default' WHERE parent_id = ?1 AND kind = 'core:env' AND name = '测试环境'", [&s.env_default]).unwrap();
    }
    let u = upgrade(tmp, s, V_1_1_0).await;
    let db = u.db();
    let name = |id: &str| -> String { db.query_row("SELECT name FROM resources WHERE id = ?1", [id], |r| r.get(0)).unwrap() };
    assert_eq!(name(&u.s.env_default), "core:env.default");
    let cfg: String = db.query_row("SELECT name FROM resources WHERE kind = 'core:config' AND parent_id IS NULL", [], |r| r.get(0)).unwrap();
    assert_eq!(cfg, "core:config.default");
    let kids = labels(&u.c.ok("tree.children", json!({ "tree": "env", "parent": u.s.env_default })).await);
    assert!(kids.contains(&"Default".to_string()), "{kids:?}");
    let hits: i64 = db.query_row("SELECT COUNT(*) FROM search WHERE search MATCH 'name:\"env.default\"'", [], |r| r.get(0)).unwrap();
    assert_eq!(hits, 1, "the search index has the new name");
}

/// 0023 (stage 4 §17.3): old revisions keep their whole snapshots (`body_at` empty); a later save that does not change
/// the body points at the last old one; old versions still read whole.
#[tokio::test(flavor = "multi_thread")]
async fn migration_0023_keeps_old_snapshots_and_new_saves_point_at_them() {
    let u = upgrade_sample(V_1_1_0).await;
    let (s, c, db) = (&u.s, &u.c, u.db());
    let empty: i64 = db.query_row("SELECT COUNT(*) FROM revisions WHERE body_at IS NOT NULL", [], |r| r.get(0)).unwrap();
    assert_eq!(empty, 0);
    let before = c.ok("resource.history", json!({ "id": s.item_query })).await;
    let old = c.ok("resource.get", json!({ "id": s.item_query })).await;
    let rev = old["rev"].as_i64().unwrap();
    c.ok("page.save", json!({ "target": format!("resource:{}", s.item_query), "changes": { "name": "改名以后" } })).await;
    let at: Option<i64> = db.query_row("SELECT body_at FROM revisions WHERE resource_id = ?1 AND rev = ?2", params![s.item_query, rev + 1], |r| r.get(0)).unwrap();
    assert_eq!(at, Some(rev), "points at the last old revision");
    let now = c.ok("resource.at", json!({ "id": s.item_query, "rev": rev + 1 })).await;
    assert_eq!(now["body"], old["body"]);
    let after = c.ok("resource.history", json!({ "id": s.item_query })).await;
    assert_eq!(after.as_array().unwrap().len(), before.as_array().unwrap().len() + 1, "only the rename is new");
    assert_eq!(after[0]["field"], "name");
}

/// 0024 (stage 4 §17.2): saves no longer scrub the search index; the old entries are found no more, and a permanent
/// deletion still leaves nothing of an old resource in the file.
#[tokio::test(flavor = "multi_thread")]
async fn migration_0024_turns_off_scrubbing_and_purge_still_leaves_nothing() {
    let u = upgrade_sample(V_1_1_0).await;
    let (s, c, db) = (&u.s, &u.c, u.db());
    let v: i64 = db.query_row("SELECT v FROM search_config WHERE k = 'secure-delete'", [], |r| r.get(0)).unwrap();
    assert_eq!(v, 0);
    let marker = "Wq8upgradeMarkerZz";
    c.ok("page.save", json!({ "target": format!("resource:{}", s.item_refund), "changes": { "body.text": marker } })).await;
    c.ok("page.save", json!({ "target": format!("resource:{}", s.item_refund), "changes": { "body.text": "以后的" } })).await;
    assert_eq!(c.ok("search.query", json!({ "text": marker })).await, json!([]));
    c.ok("resource.delete", json!({ "id": s.item_refund })).await;
    c.ok("resource.purge", json!({ "id": s.item_refund })).await;
    let dir = u.env.kernel.db_path().parent().unwrap().to_path_buf();
    for f in [DB_FILE, "workspace.db-wal"] {
        let bytes = std::fs::read(dir.join(f)).unwrap_or_default();
        assert!(!bytes.windows(marker.len()).any(|w| w == marker.as_bytes()), "{marker} still in {f}");
    }
}

/// Siblings, the trees among themselves and everything else per (tree, parent), in the order `sql` gives.
fn groups(conn: &Connection, sql: &str) -> BTreeMap<String, Vec<String>> {
    let mut st = conn.prepare(sql).unwrap();
    let rows: Vec<(String, String)> = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap().collect::<rusqlite::Result<_>>().unwrap();
    let mut out: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (group, id) in rows {
        out.entry(group).or_default().push(id);
    }
    out
}

const GROUP: &str = "CASE WHEN kind = 'core:tree' THEN 'trees' ELSE ifnull(tree, '-') || '/' || ifnull(parent_id, '-') END";

#[tokio::test(flavor = "multi_thread")]
async fn migration_0025_keeps_every_order_and_a_move_changes_only_the_moved_page() {
    let (tmp, s) = sample_in(V_1_1_0);
    let old = {
        let conn = Connection::open(tmp.path().join("ws").join(DB_FILE)).unwrap();
        // A page restored next to the one that took its place: two siblings with one number (sorted by id).
        conn.execute("UPDATE resources SET pos = 0 WHERE id = ?1", [&s.item_refund]).unwrap();
        groups(&conn, &format!("SELECT {GROUP}, id FROM resources ORDER BY pos, id"))
    };
    let u = upgrade(tmp, s, V_1_1_0).await;
    let db = u.db();
    assert!(!columns(&db, "resources").contains(&"pos".to_string()));
    // Rows the kernel adds at its first start (the default tree) are not part of the old order.
    let ids: Vec<&String> = old.values().flatten().collect();
    let mut now = groups(&db, &format!("SELECT {GROUP}, id FROM resources ORDER BY ord, id"));
    now.values_mut().for_each(|g| g.retain(|id| ids.contains(&id)));
    now.retain(|_, g| !g.is_empty());
    assert_eq!(now, old);
    assert!(old.values().any(|g| g.len() > 2), "the sample has a group worth ordering");
    let keys: Vec<(String, String)> = db.prepare("SELECT id, ord FROM resources").unwrap().query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap().map(Result::unwrap).collect();
    assert!(keys.iter().all(|(id, k)| onedesk_kernel::order_key::is_valid(k) && (k.starts_with('c') || !ids.contains(&id))), "{keys:?}");
    let index: i64 = db.query_row("SELECT COUNT(*) FROM sqlite_master WHERE name = 'resources_tree_parent_ord'", [], |r| r.get(0)).unwrap();
    assert_eq!(index, 1);

    // Moving the last page of the group to the front rewrites no sibling.
    let (s, c) = (&u.s, &u.c);
    let kids = labels(&c.ok("tree.children", json!({ "tree": "resources", "parent": s.group_orders })).await);
    let before: Vec<(String, String)> =
        db.prepare("SELECT id, ord FROM resources WHERE parent_id = ?1").unwrap().query_map([&s.group_orders], |r| Ok((r.get(0)?, r.get(1)?))).unwrap().map(Result::unwrap).collect();
    let first = db.query_row("SELECT id FROM resources WHERE parent_id = ?1 AND deleted_at IS NULL ORDER BY ord, id LIMIT 1", [&s.group_orders], |r| r.get::<_, String>(0)).unwrap();
    let last = db.query_row("SELECT id FROM resources WHERE parent_id = ?1 AND deleted_at IS NULL ORDER BY ord DESC, id DESC LIMIT 1", [&s.group_orders], |r| r.get::<_, String>(0)).unwrap();
    assert_ne!(first, last);
    c.ok("tree.move", json!({ "tree": "resources", "key": last, "target": first, "position": "before" })).await;
    let after: Vec<(String, String)> =
        db.prepare("SELECT id, ord FROM resources WHERE parent_id = ?1").unwrap().query_map([&s.group_orders], |r| Ok((r.get(0)?, r.get(1)?))).unwrap().map(Result::unwrap).collect();
    let moved: Vec<&String> = after.iter().filter(|x| !before.contains(x)).map(|(id, _)| id).collect();
    assert_eq!(moved, vec![&last]);
    let mut want = kids.clone();
    let l = want.pop().unwrap();
    want.insert(0, l);
    assert_eq!(labels(&c.ok("tree.children", json!({ "tree": "resources", "parent": s.group_orders })).await), want);
}

#[tokio::test(flavor = "multi_thread")]
async fn migration_0026_puts_every_old_row_in_the_workspace_unit() {
    let u = upgrade_sample(V_1_1_0).await;
    let db = u.db();
    assert!(!columns(&db, "resources").contains(&"visibility".to_string()));
    // The sample has no kind that makes a unit (no book): everything is the workspace's, and no row is a root.
    let units: Vec<(String, i64)> =
        db.prepare("SELECT DISTINCT unit, unit_root FROM resources").unwrap().query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap().map(Result::unwrap).collect();
    assert_eq!(units, vec![(WORKSPACE_ID.to_string(), 0)]);
    let built: i64 = db.query_row("SELECT count(*) FROM meta WHERE key = 'units_built'", [], |r| r.get(0)).unwrap();
    assert_eq!(built, 1);
    // New rows get theirs as they are made.
    let new = item(&u.c, "升级后新建", "x").await;
    let unit: String = db.query_row("SELECT unit FROM resources WHERE id = ?1", [&new], |r| r.get(0)).unwrap();
    assert_eq!(unit, WORKSPACE_ID);
}

#[tokio::test(flavor = "multi_thread")]
async fn migration_0027_starts_an_empty_journal_and_the_next_change_opens_the_chain() {
    let u = upgrade_sample(V_1_1_0).await;
    let db = u.db();
    assert!(!has_table(&db, "outbox"));
    for t in ["journal", "journal_seen", "journal_waiting", "writers"] {
        assert!(has_table(&db, t), "{t}");
    }
    // Nothing is written for what was there before (stage 4 §15: it is the opening balance).
    let before = onedesk_kernel::journal::entries(&db).unwrap();
    assert!(before.iter().all(|e| e["id"] != u.s.item_query.as_str()), "{before:?}");
    u.c.ok("page.save", json!({ "target": format!("resource:{}", u.s.item_query), "changes": { "body.text": "升级后改" } })).await;
    let after = onedesk_kernel::journal::entries(&db).unwrap();
    let mine: Vec<&Value> = after.iter().filter(|e| e["id"] == u.s.item_query.as_str()).collect();
    assert_eq!(mine.len(), 1);
    assert_eq!((mine[0]["op"].as_str(), mine[0]["fields"]["body.text"]["v"].as_str()), (Some("set"), Some("升级后改")));
    // The first entry of this writer in the workspace unit has no `prev`.
    let first = after.iter().find(|e| e["unit"] == WORKSPACE_ID && e["n"] == 1).unwrap();
    assert_eq!(first["prev"], "");
}

#[tokio::test(flavor = "multi_thread")]
async fn migration_0028_keeps_the_trash_and_the_stamps_in_their_order() {
    // Version 22: stamps signed by a device, deleted rows in batches.
    let u = upgrade_sample(22).await;
    let db = u.db();
    for t in ["field_heads", "field_replaced", "purged", "pending_loosen"] {
        assert!(has_table(&db, t), "{t}");
    }
    // Each stamp is told apart by a timestamp from its time and number, in the old order.
    let stamps: Vec<(String, i64, i64)> =
        db.prepare("SELECT ts, seq, at FROM stamps ORDER BY resource_id, ts").unwrap().query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).unwrap().map(Result::unwrap).collect();
    assert!(!stamps.is_empty());
    for (ts, seq, at) in &stamps {
        assert_eq!(ts, &format!("{at:012x}{seq:04x}-0"));
    }
    // The trash: one deletion register per batch root, and working the trash out from them changes nothing.
    let deleted: i64 = db.query_row("SELECT count(*) FROM resources WHERE deleted_at IS NOT NULL", [], |r| r.get(0)).unwrap();
    assert!(deleted > 0, "the sample has deleted rows");
    let roots: Vec<String> = db.prepare("SELECT id FROM resources WHERE parent_id IS NULL").unwrap().query_map([], |r| r.get(0)).unwrap().map(Result::unwrap).collect();
    for r in roots {
        assert_eq!(onedesk_kernel::journal::derive_deleted(&db, &r).unwrap(), 0, "{r}");
    }
    let registers: i64 = db.query_row("SELECT count(*) FROM field_heads WHERE field = 'deleted' AND ts = '0'", [], |r| r.get(0)).unwrap();
    assert!(registers > 0 && registers <= deleted);
}

#[tokio::test(flavor = "multi_thread")]
async fn migration_0029_fixes_what_the_existing_stamps_cover() {
    let u = upgrade_sample(22).await;
    let db = u.db();
    let stamped: Vec<String> = db.prepare("SELECT DISTINCT resource_id FROM stamps").unwrap().query_map([], |r| r.get(0)).unwrap().map(Result::unwrap).collect();
    assert!(!stamped.is_empty());
    for id in stamped {
        let (name, text): (String, Option<String>) =
            db.query_row("SELECT name, json_extract(body, '$.text') FROM resources WHERE id = ?1", [&id], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
        let fixed = |f: &str| -> Option<String> { db.query_row("SELECT value FROM stamp_values WHERE resource_id = ?1 AND field = ?2", rusqlite::params![id, f], |r| r.get(0)).ok() };
        assert_eq!(fixed("name"), Some(serde_json::to_string(&name).unwrap()));
        if let Some(t) = text {
            assert_eq!(fixed("body.text"), Some(serde_json::to_string(&t).unwrap()));
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn migration_0030_keeps_the_audit_and_lets_only_the_archive_take_rows_out() {
    let u = upgrade_sample(22).await;
    let db = u.db();
    assert!(has_table(&db, "overridden"));
    let n: i64 = db.query_row("SELECT count(*) FROM audit", [], |r| r.get(0)).unwrap();
    assert!(n > 0, "the sample has audit rows");
    assert!(db.execute("DELETE FROM audit", []).is_err(), "still append-only");
    assert!(db.execute("UPDATE audit SET op = 'x'", []).is_err());
    // With the archive's mark (set and cleared in one transaction by the kernel), a row may go.
    db.execute_batch("BEGIN; INSERT OR REPLACE INTO meta (key, value) VALUES ('audit.archiving', '1'); DELETE FROM audit WHERE seq = (SELECT min(seq) FROM audit); DELETE FROM meta WHERE key = 'audit.archiving'; COMMIT;").unwrap();
    let m: i64 = db.query_row("SELECT count(*) FROM audit", [], |r| r.get(0)).unwrap();
    assert_eq!(m, n - 1);
    assert!(db.execute("DELETE FROM audit", []).is_err());
}

#[tokio::test(flavor = "multi_thread")]
async fn migration_0031_notes_the_end_of_every_chain_and_keeps_the_side_records_apart() {
    // Version 30: a journal of one writer (two entries) and another device's progress.
    let u = upgrade_sample(30).await;
    let db = u.db();
    assert!(has_table(&db, "aux_log"));
    let writer = "5a3c9e01d2b4f687";
    let (upto, tail): (i64, Option<String>) =
        db.query_row("SELECT upto, tail FROM journal_seen WHERE unit = ?1 AND writer = ?2", rusqlite::params![WORKSPACE_ID, writer], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
    // Opening went on writing on the same chain; its end is noted with the last hash.
    let (max, last): (i64, String) =
        db.query_row("SELECT seq, hash FROM journal WHERE writer = ?1 ORDER BY seq DESC LIMIT 1", [writer], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
    assert!(max >= 2);
    assert_eq!((upto, tail), (max, Some(last.clone())), "the writer's own chain is noted with its last hash");
    // The other device's progress stays (it had no entries here to take a hash from).
    let other: i64 = db.query_row("SELECT upto FROM journal_seen WHERE writer = '77aa00bb11cc22dd'", [], |r| r.get(0)).unwrap();
    assert_eq!(other, 4);
    // The journal can go: the next entry of this copy still follows its chain (this copy has a new writer, §6.3, so
    // check that the noted end is what a chain continues from).
    db.execute("DELETE FROM journal", []).unwrap();
    assert_eq!(onedesk_kernel::journal::chain_end(&db, WORKSPACE_ID, writer).unwrap(), Some((max, last)));
}

/// 0039 (7-0 §6, D600): a 1.1.0 workspace gets an empty table of originals; one per bytes and what they were; the old
/// rows stay, and an original's file is not one of those nobody uses.
#[tokio::test(flavor = "multi_thread")]
async fn migration_0039_adds_an_empty_originals_table() {
    let u = upgrade_sample(V_1_1_0).await;
    let (s, db) = (&u.s, u.db());
    assert_eq!(count(&db, "originals"), 0);
    let ins = "INSERT INTO originals (digest, what, ref, at, blob, size, unit) VALUES ('d1', ?1, ?2, 1, 'd1', 10, 'u')";
    db.execute(ins, ["letter-in", s.note_review.as_str()]).unwrap();
    db.execute(ins, ["letter-out", s.note_review.as_str()]).unwrap();
    assert!(db.execute(ins, ["letter-in", s.note_review.as_str()]).is_err(), "one row per bytes and what");
    let plan: String = db.query_row("EXPLAIN QUERY PLAN SELECT digest FROM originals WHERE ref = 'x'", [], |r| r.get(3)).unwrap();
    assert!(plan.contains("originals_ref"), "{plan}");
    db.execute("INSERT INTO blobs (hash, type, size, created_at) VALUES ('d1', 'application/zip', 10, 0)", []).unwrap();
    assert!(onedesk_kernel::blobs::unused_before(&db, i64::MAX).unwrap().is_empty());
    assert_rows_kept(&db, &u.want, &[], "0039");
}

/// 0040 (7-0 §7, D620): a 1.1.0 workspace gets empty tables of proofs; a volume is found by any original in it.
#[tokio::test(flavor = "multi_thread")]
async fn migration_0040_adds_empty_proof_tables() {
    let u = upgrade_sample(V_1_1_0).await;
    let db = u.db();
    assert_eq!((count(&db, "proofs"), count(&db, "proof_leaves")), (0, 0));
    db.execute("INSERT INTO proofs (id, hash, root, made, by, count, leaves, unit, at) VALUES ('v1', 'sha256', 'r', 1, 'b', 1, '[]', 'u', 1)", []).unwrap();
    assert!(db.execute("INSERT INTO proofs (id, hash, root, made, by, count, leaves, unit, at) VALUES ('v1', 'sha256', 'r', 1, 'b', 1, '[]', 'u', 1)", []).is_err(), "one row per volume");
    let w: String = db.query_row("SELECT witnesses FROM proofs WHERE id = 'v1'", [], |r| r.get(0)).unwrap();
    assert_eq!(w, "[]");
    db.execute("INSERT INTO proof_leaves (digest, proof) VALUES ('d1', 'v1')", []).unwrap();
    assert!(db.execute("INSERT INTO proof_leaves (digest, proof) VALUES ('d1', 'v1')", []).is_err());
    let plan: String = db.query_row("EXPLAIN QUERY PLAN SELECT proof FROM proof_leaves WHERE digest = 'd1'", [], |r| r.get(3)).unwrap();
    assert!(plan.contains("INDEX") || plan.contains("PRIMARY"), "{plan}");
    assert_rows_kept(&db, &u.want, &[], "0040");
}

/// 0041 (7-0 §8.4, D631): a 1.1.0 workspace gets an empty list of whom it takes as a witness; one row per key.
#[tokio::test(flavor = "multi_thread")]
async fn migration_0041_adds_an_empty_witness_list() {
    let u = upgrade_sample(V_1_1_0).await;
    let db = u.db();
    assert_eq!(count(&db, "witness_trust"), 0);
    db.execute("INSERT INTO witness_trust (key, kind, trusted, at) VALUES ('k', 'postmark', 1, 1)", []).unwrap();
    assert!(db.execute("INSERT INTO witness_trust (key, kind, trusted, at) VALUES ('k', 'rfc3161', 1, 2)", []).is_err(), "one row per key");
    let name: String = db.query_row("SELECT name FROM witness_trust WHERE key = 'k'", [], |r| r.get(0)).unwrap();
    assert_eq!(name, "");
    assert_rows_kept(&db, &u.want, &[], "0041");
}

/// 0042 (7-0 §6.2, D832): originals kept before are not backed; a backing is marked.
#[tokio::test(flavor = "multi_thread")]
async fn migration_0042_marks_no_original_as_backed() {
    let u = upgrade_sample(V_1_1_0).await;
    let db = u.db();
    db.execute("INSERT INTO originals (digest, what, ref, at, blob, size, unit) VALUES ('d1', 'stamp', 'r', 1, 'd1', 10, 'u')", []).unwrap();
    db.execute("INSERT INTO originals (digest, what, ref, at, blob, size, unit, backed) VALUES ('d2', 'stamp', 'r', 2, 'd2', 10, 'u', 1)", []).unwrap();
    let backed: Vec<i64> = db.prepare("SELECT backed FROM originals ORDER BY digest").unwrap().query_map([], |r| r.get(0)).unwrap().map(Result::unwrap).collect();
    assert_eq!(backed, vec![0, 1]);
    assert_rows_kept(&db, &u.want, &[], "0042");
}

/// 0044 (stage 6.5 §15.1): the strangers' waiting letters and the ballots start empty; a letter waiting to go has no
/// time to wait for unless one is set.
#[tokio::test(flavor = "multi_thread")]
async fn migration_0044_adds_the_matching_tables_empty() {
    let u = upgrade_sample(V_1_1_0).await;
    let db = u.db();
    for t in ["letters_pending", "ballots_issued", "ballots_used", "ballot_mine"] {
        assert_eq!(count(&db, t), 0, "{t}");
    }
    db.execute("INSERT INTO post_sent (mailbox, name, recipient, recipient_name, letter, at) VALUES ('m', 'n', 'r', 'R', 'l', 1)", []).unwrap();
    let at: Option<i64> = db.query_row("SELECT send_at FROM post_sent WHERE name = 'n'", [], |r| r.get(0)).unwrap();
    assert_eq!(at, None);
    db.execute("INSERT INTO ballots_used (letter, mark, at) VALUES ('l', 'm1', 1)", []).unwrap();
    assert!(db.execute("INSERT INTO ballots_used (letter, mark, at) VALUES ('l', 'm1', 2)", []).is_err(), "a mark once per call");
    assert_rows_kept(&db, &u.want, &[], "0044");
}

/// 0043 (D825): a 1.1.0 workspace gets empty tables of what packages said their references point to; its references
/// stay as they were.
#[tokio::test(flavor = "multi_thread")]
async fn migration_0043_adds_empty_package_link_tables() {
    let u = upgrade_sample(V_1_1_0).await;
    let db = u.db();
    assert_eq!((count(&db, "pack_links"), count(&db, "pack_targets"), count(&db, "pack_roots")), (0, 0, 0));
    db.execute("INSERT INTO pack_links (resource_id, text, target_id, root) VALUES ('s', '甲', 't', 'r')", []).unwrap();
    assert!(db.execute("INSERT INTO pack_links (resource_id, text, target_id, root) VALUES ('s', '甲', 't2', 'r')", []).is_err(), "one target per text of a row");
    let plan: String = db.query_row("EXPLAIN QUERY PLAN SELECT resource_id FROM pack_links WHERE target_id = 't'", [], |r| r.get(3)).unwrap();
    assert!(plan.contains("INDEX"), "{plan}");
    db.execute("INSERT INTO pack_roots (root) VALUES ('r')", []).unwrap();
    let guess: i64 = db.query_row("SELECT guess FROM pack_roots WHERE root = 'r'", [], |r| r.get(0)).unwrap();
    assert_eq!(guess, 0, "not looked up by name unless the reader says so");
    db.execute("INSERT INTO pack_targets (id, name) VALUES ('t', '秒的认识')", []).unwrap();
    assert_rows_kept(&db, &u.want, &[], "0043");
}

/// 0045 (stage 7, D744–D748): a 1.1.0 workspace gets empty tables of shared books; its journal entries were written
/// under no members version and were not refused, so they stay as they were.
#[tokio::test(flavor = "multi_thread")]
async fn migration_0045_adds_empty_shared_book_tables_and_old_entries_name_no_members_version() {
    let u = upgrade_sample(V_1_1_0).await;
    let db = u.db();
    for t in ["unit_members", "unit_cutoffs", "unit_share", "share_signers", "submits", "posted"] {
        assert_eq!(count(&db, t), 0, "{t}");
    }
    let odd: i64 = db.query_row("SELECT count(*) FROM journal WHERE mv IS NOT NULL OR refused IS NOT NULL", [], |r| r.get(0)).unwrap();
    assert_eq!(odd, 0);
    db.execute("INSERT INTO unit_members (unit, v, hash, data, keeper, writer, custodian, ts) VALUES ('u', 1, 'h', '{}', 'k', NULL, 'c', 't')", []).unwrap();
    assert!(db.execute("INSERT INTO unit_members (unit, v, hash, data, keeper, writer, custodian, ts) VALUES ('u', 1, 'h2', '{}', 'k', NULL, 'c', 't')", []).is_err(), "one row per version");
    db.execute("INSERT INTO unit_share (unit, store, joined_at) VALUES ('u', 's', 1)", []).unwrap();
    let (label, sent): (String, i64) = db.query_row("SELECT label, sent FROM unit_share WHERE unit = 'u'", [], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
    assert_eq!((label.as_str(), sent), ("", 0));
    assert_rows_kept(&db, &u.want, &[], "0045");
}

/// 0046 (stage 7 §13, D849): who signed a shared box's writer gets the membership it signed with; rows from before
/// have none (signed in one's own name).
#[tokio::test(flavor = "multi_thread")]
async fn migration_0046_gives_share_signers_an_empty_membership() {
    let u = upgrade_sample(V_1_1_0).await;
    let db = u.db();
    db.execute("INSERT INTO share_signers (unit, writer, person, device, org, title, member) VALUES ('u', 'w', 'p', 'd', 'o', '会计', 'm1')", []).unwrap();
    let m: Option<String> = db.query_row("SELECT member FROM share_signers WHERE writer = 'w'", [], |r| r.get(0)).unwrap();
    assert_eq!(m.as_deref(), Some("m1"));
    assert_rows_kept(&db, &u.want, &[], "0046");
}

/* ------------------------------------------------------------------ every version, with data */

/// From every published version `k`, a database holding what an app of that version could have written (only the
/// tables and columns it had) reaches the latest with every row kept, takes writes, and opens again.
#[tokio::test(flavor = "multi_thread")]
async fn a_database_with_data_at_every_published_version_reaches_the_latest_with_its_rows() {
    for k in 1..=MIGRATIONS.len() {
        let what = format!("from version {k}");
        let u = upgrade_sample(k).await;
        assert_upgraded(&u, k);
        assert_rows_kept(&u.db(), &u.want, &[], &what);
        let (s, c) = (&u.s, &u.c);
        // The search index, whether it was kept (from 0003), rebuilt (0002's shape) or built for the first time.
        assert_eq!(titles(&c.ok("search.query", json!({ "text": "财务结算组" })).await), vec!["退款流程说明"], "{what}");
        assert_eq!(labels(&c.ok("tree.children", json!({ "tree": "resources", "parent": s.group_orders })).await), vec!["查询订单状态", "创建退款单"], "{what}");
        // Old and new together.
        let new = item(c, "升级后新建", &what).await;
        c.ok("page.save", json!({ "target": format!("resource:{}", s.item_query), "changes": { "body.text": "改过了" } })).await;
        c.ok("resource.delete", json!({ "id": s.item_checklist })).await;
        let q = c.ok("resource.get", json!({ "id": s.item_query })).await;
        assert_eq!((q["rev"].as_i64(), q["body"]["text"].as_str()), (Some(4), Some("改过了")), "{what}");
        let touched = [s.item_query.clone(), s.item_checklist.clone()];
        assert_rows_kept(&u.db(), &u.want, &touched, &what);
        // Opening again is a no-op for the schema and the data.
        let Upgraded { env, c, want, .. } = u;
        drop(c);
        let Env { tmp, kernel } = env;
        drop(kernel);
        let (_ws, conn) = Workspace::open(&tmp.path().join("ws")).unwrap_or_else(|e| panic!("reopen, {what}: {e}"));
        assert_eq!(schema_version(&conn), MIGRATIONS.len(), "{what}");
        let ok: String = conn.query_row("PRAGMA integrity_check", [], |r| r.get(0)).unwrap();
        assert_eq!(ok, "ok", "{what}");
        assert_rows_kept(&conn, &want, &touched, &what);
        let name: String = conn.query_row("SELECT name FROM resources WHERE id = ?1", [&new], |r| r.get(0)).unwrap();
        assert_eq!(name, "升级后新建", "{what}");
    }
}
