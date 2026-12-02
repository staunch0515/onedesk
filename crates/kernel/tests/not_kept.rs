//! Stage 4.5b step 2 (docs/blueprint/stages/4-5-web.md §10.3, §12.1; D563): what is shown but never kept — a run's
//! output marked `ephemeral` and a “not kept” field — and a table whose rows another system pages, sorts and filters
//! (the page renders again with the query the shell put in its view state).

mod common;

use std::path::Path;
use std::time::Duration;

use common::*;
use onedesk_protocol::PROTOCOL_VERSION;
use serde_json::{json, Value};

const SECRET: &str = "S3CRET-6d1f0a";

const MAIN: &str = r#"
const ROWS = Array.from({ length: 23 }, (_, i) => ({ name: "row " + String(i).padStart(2, "0"), state: i % 3 === 0 ? "open" : "done" }));
export default { activate(host) {
  host.actions.handle("reveal", async (ctx, input) => ({ output: { type: "text", text: "the value is S3CRET-" + "6d1f0a" }, ephemeral: true, summary: { message: "revealed" } }));
  host.actions.handle("plain", async () => ({ output: { type: "text", text: "kept" } }));
  host.actions.handle("reveal-table", async () => ({ output: { type: "table", columns: [{ key: "n", label: "Name" }], rows: [["plain-" + "secret"]] }, ephemeral: true }));
  host.actions.handle("reveal-file", async () => ({ output: { type: "table", file: "x.csv", format: "csv" }, ephemeral: true }));
  host.pages.handle("p", { async render(ctx) {
    const q = JSON.parse((ctx.params && ctx.params["view.q"]) || "{}");
    let rows = ROWS.slice();
    for (const f of q.filters || []) rows = rows.filter((r) => f.op === "eq" ? r[f.column] === f.value : true);
    for (const s of (q.sorts || []).slice().reverse()) rows.sort((a, b) => (a[s.column] < b[s.column] ? -1 : a[s.column] > b[s.column] ? 1 : 0) * (s.asc ? 1 : -1));
    const offset = q.offset || 0, limit = 10;
    return { view: [
      { type: "form", id: "f", layout: "stack", fields: [{ name: "masked", label: "Masked", kind: "text", ephemeral: true, value: ctx.params["view.show"] === "1" ? "plain-" + "secret" : "•••" }] },
      { type: "table", id: "t", columns: [{ key: "name", label: "Name" }, { key: "state", label: "State" }],
        rows: rows.slice(offset, offset + limit).map((r) => [r.name, r.state]),
        queryParam: "view.q", paging: { offset, limit, total: rows.length },
        sortable: ["name"], sorts: q.sorts || [],
        filterable: [{ column: "state", operators: ["eq"], values: [{ value: "open", label: "Open" }, { value: "done", label: "Done" }] }],
        filters: q.filters || [] } ] };
  } });
  host.pages.handle("bad", { async render(ctx) {
    const which = ctx.params["view.which"];
    if (which === "bind") return { view: [{ type: "form", id: "f", layout: "stack", fields: [{ name: "a", label: "A", kind: "text", ephemeral: true, bind: "body.a", value: "x" }] }] };
    if (which === "value") return { view: [{ type: "form", id: "f", layout: "stack", fields: [{ name: "a", label: "A", kind: "text", value: "x" }] }] };
    if (which === "table") return { view: [{ type: "table", id: "t", columns: [{ key: "name", label: "Name" }], rows: [["a"]], paging: { offset: 0, limit: 10 } }] };
    return { view: [] };
  } });
} };
"#;

fn package(root: &Path) {
    let dir = root.join("test.nk").join("0.1.0");
    std::fs::create_dir_all(&dir).unwrap();
    let m = json!({ "id": "test.nk", "version": "0.1.0", "apiVersion": "2", "name": "NK", "icon": "box", "main": "main.js",
        "contributes": {
            "kinds": [
                { "id": "k", "label": "k", "icon": "box", "tree": "resources", "page": "p", "newName": "k" },
                { "id": "b", "label": "b", "icon": "box", "tree": "resources", "page": "bad", "newName": "b" }
            ],
            "pages": [{ "id": "p", "recompute": true }, { "id": "bad", "recompute": true }],
            "actions": [
                { "id": "reveal", "label": "r", "output": "text" },
                { "id": "plain", "label": "p", "output": "text" },
                { "id": "reveal-file", "label": "f", "output": "table" },
                { "id": "reveal-table", "label": "t", "output": "table" }
            ]
        } });
    std::fs::write(dir.join("manifest.json"), serde_json::to_vec_pretty(&m).unwrap()).unwrap();
    std::fs::write(dir.join("main.js"), MAIN).unwrap();
}

async fn run(c: &Client, action: &str, input: Value) -> Value {
    let id = c.ok("run.start", json!({ "action": format!("test.nk:{action}"), "target": "core:none", "tabId": "t", "input": input })).await;
    for _ in 0..500 {
        let r = c.ok("run.get", json!({ "id": id })).await;
        if r["status"] != "running" {
            return r;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("run did not end");
}

fn files_containing(dir: &Path, needle: &str) -> Vec<String> {
    let mut hits = Vec::new();
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let p = e.path();
        if p.is_dir() {
            hits.extend(files_containing(&p, needle));
        } else if std::fs::read(&p).is_ok_and(|b| String::from_utf8_lossy(&b).contains(needle)) {
            hits.push(p.display().to_string());
        }
    }
    hits
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn what_is_shown_but_not_kept_and_a_table_another_system_pages() {
    let tmp = tempfile::tempdir().unwrap();
    let plugins = tmp.path().join("plugins");
    package(&plugins);
    let env = open_with(tmp, &plugins, test_config());
    let c = Client::in_proc(env.kernel.clone());
    c.ok("hello", json!({ "protocol": PROTOCOL_VERSION })).await;

    // An output marked “not kept”: shown (run.get) while this worker runs, the history row says so and holds none.
    let r = run(&c, "reveal", json!({})).await;
    assert_eq!(r["status"], "success", "{r}");
    assert_eq!(r["output"]["text"], format!("the value is {SECRET}"));
    assert_eq!(r["summary"]["ephemeral"], true);
    let plain = run(&c, "plain", json!({})).await;
    assert!(plain["summary"].get("ephemeral").is_none(), "{plain}");
    assert_eq!(plain["output"]["text"], "kept");
    // a data file cannot be “not kept”
    let f = run(&c, "reveal-file", json!({})).await;
    assert_eq!(f["status"], "error");
    assert_eq!(f["error"]["code"], "badOutput");
    // D566: a “not kept” table is saved from the copy in memory, straight to where the person chose.
    let t = run(&c, "reveal-table", json!({})).await;
    assert_eq!(t["summary"]["ephemeral"], true, "{t}");
    #[cfg(feature = "transfer")]
    {
        let out_dir = tempfile::tempdir().unwrap();
        let to = out_dir.path().join("shown.csv");
        c.ok("run.export", json!({ "run": t["id"], "path": to.display().to_string(), "format": "csv" })).await;
        assert!(std::fs::read_to_string(&to).unwrap().contains("plain-secret"));
    }

    // The page: a “not kept” field is read-only with its own value; a server-paged table with its query.
    let id = c.ok("page.save", json!({ "target": "new:test.nk:k", "changes": { "name": "View" } })).await["page"]["resourceId"].as_str().unwrap().to_string();
    let target = format!("resource:{id}");
    let page = c.ok("page.resolve", json!({ "target": target })).await;
    let field = &page["view"][0]["fields"][0];
    assert_eq!(field["ephemeral"], true);
    assert_eq!(field["readOnly"], true, "the kernel makes it read-only: {field}");
    assert_eq!(field["value"], "•••");
    assert!(page["values"].get("masked").is_none(), "never a page value: {}", page["values"]);
    let table = &page["view"][1];
    assert_eq!(table["paging"], json!({ "offset": 0, "limit": 10, "total": 23 }));
    assert_eq!(table["rows"].as_array().unwrap().len(), 10);
    assert_eq!(table["queryParam"], "view.q");
    // the shell turns the page, sorts and filters: the query goes in the view state and the page renders again
    let query = json!({ "offset": 0, "sorts": [{ "column": "name", "asc": false }], "filters": [{ "column": "state", "op": "eq", "value": "open" }] });
    let again = c.ok("page.resolve", json!({ "target": target, "context": { "params": { "view.q": query.to_string(), "view.show": "1" } } })).await;
    let t = &again["view"][1];
    assert_eq!(t["paging"]["total"], 8, "{t}");
    assert_eq!(t["rows"][0][0], "row 21");
    assert_eq!(t["sorts"], json!([{ "column": "name", "asc": false }]));
    assert_eq!(t["filters"], json!([{ "column": "state", "op": "eq", "value": "open" }]));
    assert_eq!(again["view"][0]["fields"][0]["value"], "plain-secret");

    // A field that binds and is “not kept”, a value on a field that is not, paging without a query: refused.
    let bad = c.ok("page.save", json!({ "target": "new:test.nk:b", "changes": { "name": "Bad" } })).await["page"]["resourceId"].as_str().unwrap().to_string();
    for which in ["bind", "value", "table"] {
        let e = c.call("page.resolve", json!({ "target": format!("resource:{bad}"), "context": { "params": { "view.which": which } } })).await.unwrap_err();
        assert_eq!(e.params.get("reason").map(String::as_str), Some("badOutput"), "{which}: {e:?}");
    }

    // Nothing of the revealed value is anywhere in the data folder.
    env.kernel.shutdown();
    assert_eq!(files_containing(&env.path(), SECRET), Vec::<String>::new());
    assert_eq!(files_containing(&env.path(), "plain-secret"), Vec::<String>::new());
}
