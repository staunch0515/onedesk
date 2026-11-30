//! Stage 4 §8 (同-5 to 同-8): every resource belongs to a sync unit — the outermost unit root above it (a book, sub-books
//! included), else the workspace. The roots are fixed when a resource is made; the unit follows moves.

mod common;

use common::{config_for, open_with, plugins_with, Client, Env};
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
        "kinds": [
            { "id": "volume", "label": "Volume", "icon": "book", "tree": "resources", "page": "p", "accepts": ["*"], "draggable": true, "unit": true },
            { "id": "sheet", "label": "Sheet", "icon": "file", "tree": "resources", "page": "p", "accepts": ["*"], "draggable": true }
        ]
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

async fn make(c: &Client, kind: &str, name: &str, parent: Option<&str>) -> String {
    let target = match parent {
        Some(p) => format!("new:test.shelf:{kind}?parent={p}"),
        None => format!("new:test.shelf:{kind}"),
    };
    let r = c.ok("page.save", json!({ "target": target, "changes": { "name": name } })).await;
    r["page"]["resourceId"].as_str().unwrap().to_string()
}

fn db(env: &Env) -> Connection {
    Connection::open(env.kernel.db_path()).unwrap()
}

/// (unit, unit_root) of a resource.
fn unit(env: &Env, id: &str) -> (String, i64) {
    db(env).query_row("SELECT unit, unit_root FROM resources WHERE id = ?1", [id], |r| Ok((r.get(0)?, r.get(1)?))).unwrap()
}

fn workspace(env: &Env) -> String {
    db(env).query_row("SELECT value FROM meta WHERE key = 'workspace_id'", [], |r| r.get(0)).unwrap()
}

async fn mv(c: &Client, id: &str, into: &str) {
    c.ok("tree.move", json!({ "tree": "resources", "key": id, "target": into, "position": "inside" })).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_book_and_everything_in_it_is_one_unit_and_the_rest_is_the_workspace() {
    let (env, c, _) = setup().await;
    let ws = workspace(&env);
    let v = make(&c, "volume", "V", None).await;
    let s = make(&c, "sheet", "S", Some(&v)).await;
    let v2 = make(&c, "volume", "V2", Some(&v)).await;
    let s2 = make(&c, "sheet", "S2", Some(&v2)).await;
    let loose = make(&c, "sheet", "L", None).await;
    assert_eq!(unit(&env, &v), (v.clone(), 1));
    assert_eq!(unit(&env, &s), (v.clone(), 0));
    // A book inside a book does not make a unit of its own (同-5): the outermost one wins.
    assert_eq!(unit(&env, &v2), (v.clone(), 1));
    assert_eq!(unit(&env, &s2), (v.clone(), 0));
    assert_eq!(unit(&env, &loose), (ws.clone(), 0));
    // The trees, environments and configuration the kernel made are the workspace's.
    let others: Vec<String> = db(&env)
        .prepare("SELECT DISTINCT unit FROM resources WHERE id NOT IN (?1, ?2, ?3, ?4)")
        .unwrap()
        .query_map(rusqlite::params![v, s, v2, s2], |r| r.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert_eq!(others, vec![ws.clone()]);

    // Moving the inner book out makes it a unit with what is in it; moving a loose page in puts it in the book.
    mv(&c, &v2, &loose).await;
    assert_eq!(unit(&env, &v2), (v2.clone(), 1));
    assert_eq!(unit(&env, &s2), (v2.clone(), 0));
    mv(&c, &loose, &v).await;
    assert_eq!(unit(&env, &loose), (v.clone(), 0));
    assert_eq!(unit(&env, &v2), (v.clone(), 1), "the book came along with the page it sits in");
    assert_eq!(unit(&env, &s2), (v.clone(), 0));
    // A deleted page moves with its parent too (it may be restored).
    c.ok("resource.delete", json!({ "id": s2 })).await;
    c.ok("tree.move", json!({ "tree": "resources", "key": v2, "target": null, "position": "inside" })).await;
    assert_eq!(unit(&env, &v2), (v2.clone(), 1));
    assert_eq!(unit(&env, &s2), (v2.clone(), 0));
}

#[tokio::test(flavor = "multi_thread")]
async fn the_roots_are_fixed_when_made_and_existing_rows_are_filled_once() {
    let (env, c, plugins) = setup().await;
    let ws = workspace(&env);
    let v = make(&c, "volume", "V", None).await;
    let s = make(&c, "sheet", "S", Some(&v)).await;
    let loose = make(&c, "sheet", "L", None).await;
    // As a database from before migration 0026 would be: nothing filled, not built yet.
    {
        let conn = db(&env);
        conn.execute("UPDATE resources SET unit = NULL, unit_root = NULL", []).unwrap();
        conn.execute("DELETE FROM meta WHERE key = 'units_built'", []).unwrap();
    }
    drop(c);
    let Env { tmp, kernel } = env;
    drop(kernel);
    let env = open_with(tmp, &plugins, config_for(&plugins));
    let c = Client::in_proc(env.kernel.clone());
    c.hello().await;
    assert_eq!(unit(&env, &v), (v.clone(), 1));
    assert_eq!(unit(&env, &s), (v.clone(), 0));
    assert_eq!(unit(&env, &loose), (ws.clone(), 0));
    let empty: i64 = db(&env).query_row("SELECT count(*) FROM resources WHERE unit IS NULL OR unit_root IS NULL", [], |r| r.get(0)).unwrap();
    assert_eq!(empty, 0);
    // Filled once: a root made by hand later is not re-derived from the kind at the next start.
    db(&env).execute("UPDATE resources SET unit_root = 0 WHERE id = ?1", [&v]).unwrap();
    drop(c);
    let Env { tmp, kernel } = env;
    drop(kernel);
    let env = open_with(tmp, &plugins, config_for(&plugins));
    Client::in_proc(env.kernel.clone()).hello().await;
    assert_eq!(unit(&env, &v).1, 0);
}
