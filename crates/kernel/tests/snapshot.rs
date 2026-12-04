#![cfg(feature = "letters")]
//! Stage 6 §12.4 (D583): `host.resources.snapshot` — the raw rows of the one subtree the user picked in a reference
//! field of the resource being run; never another; never withheld fields or what a run showed as not to be kept; only
//! in a run; in pages. One generic test plugin (the kernel knows no book and no mirror). Temporary folders only.

mod common;

use std::path::Path;
use std::time::Duration;

use common::*;
use serde_json::{json, Value};

const MAIN: &str = r#"
const call = async (ctx, method, args) => {
  const [cap, op] = String(method).split(".");
  try { const r = await ctx.host[cap][op](...(args || [])); return { ok: r === undefined ? null : r }; }
  catch (e) { return { error: e.code || String(e), params: e.params || {} }; }
};
export default {
  activate(host) {
    host.actions.handle("read", async (ctx, input) => ({ output: { type: "text", text: JSON.stringify(await call(ctx, "resources.snapshot", input.args)) } }));
    host.actions.handle("reveal", async () => ({
      output: { type: "table", columns: [{ key: "who", label: "Who" }], rows: [["Zhang Wei 13800138000"]] },
      ephemeral: true,
    }));
    host.commands.handle("probe", async (ctx, context) => [{ type: "copy", text: JSON.stringify(await call(ctx, "resources.snapshot", ((context && context.args) || {}).args || [])) }]);
  },
};
"#;

fn plugins(dir: &Path, snapshot: bool) -> std::path::PathBuf {
    let root = plugins_with(dir, &[]);
    let pkg = root.join("test.snap").join("0.1.0");
    std::fs::create_dir_all(&pkg).unwrap();
    let k = |id: &str, extra: Value| {
        let mut v = json!({ "id": id, "label": id, "icon": "box", "tree": "resources", "draggable": true, "accepts": ["*"] });
        v.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        v
    };
    let m = json!({ "id": "test.snap", "version": "0.1.0", "apiVersion": "2", "name": "n", "icon": "box", "main": "main.js",
        "requires": { "resources": true, "snapshot": snapshot },
        "contributes": {
            "kinds": [
                k("shelf", json!({})),
                k("q", json!({ "fields": { "answer": { "type": "text", "withheld": true }, "note": { "type": "longtext" } } })),
                k("mirror", json!({ "fields": { "book": { "type": "ref" } } }))
            ],
            "actions": [{ "id": "read", "label": "r", "output": "text" }, { "id": "reveal", "label": "v", "output": "table" }],
            "commands": [{ "id": "probe", "label": "probe", "icon": "box" }]
        } });
    std::fs::write(pkg.join("manifest.json"), serde_json::to_vec_pretty(&m).unwrap()).unwrap();
    std::fs::write(pkg.join("main.js"), MAIN).unwrap();
    root
}

async fn save(c: &Client, target: &str, changes: Value) -> String {
    c.ok("page.save", json!({ "target": target, "changes": changes })).await["page"]["resourceId"].as_str().unwrap().to_string()
}

async fn run(c: &Client, action: &str, resource: Option<&str>, input: Value) -> Value {
    let mut p = json!({ "action": format!("test.snap:{action}"), "target": "core:none", "tabId": "t", "input": input });
    if let Some(r) = resource {
        p["resourceId"] = json!(r);
        p["target"] = json!(format!("resource:{r}"));
    }
    let id = c.ok("run.start", p).await;
    for _ in 0..500 {
        let r = c.ok("run.get", json!({ "id": id })).await;
        if r["status"] != "running" {
            return r;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("run did not end");
}

async fn read(c: &Client, mirror: &str, args: Value) -> Value {
    let r = run(c, "read", Some(mirror), json!({ "args": args })).await;
    assert_eq!(r["status"], "success", "{r}");
    serde_json::from_str(r["output"]["text"].as_str().unwrap()).unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn only_the_book_the_user_picked_is_read_and_never_withheld_or_not_kept_fields() {
    let tmp = tempfile::tempdir().unwrap();
    let root = plugins(tmp.path(), true);
    let env = open_with(tempfile::tempdir().unwrap(), &root, config_for(&root));
    let c = Client::in_proc(env.kernel.clone());
    c.hello().await;

    let book = save(&c, "new:test.snap:shelf", json!({ "name": "Math" })).await;
    let q1 = save(&c, &format!("new:test.snap:q?parent={book}"), json!({ "name": "Q1", "body.answer": "8", "body.note": "Zhang Wei 13800138000" })).await;
    save(&c, &format!("new:test.snap:q?parent={book}"), json!({ "name": "Q2", "body.answer": "9", "body.note": "plain" })).await;
    let other = save(&c, "new:test.snap:shelf", json!({ "name": "Diary" })).await;
    let mirror = save(&c, "new:test.snap:mirror", json!({ "name": "Mirror", "body.book": book })).await;

    // Another book than the one picked on the page: refused; so is one asked for outside a run, or with no page.
    let no = read(&c, &mirror, json!([other])).await;
    assert_eq!((no["error"].as_str(), no["params"]["reason"].as_str()), (Some("denied"), Some("notChosen")), "{no}");
    let no = read(&c, &mirror, json!([q1])).await;
    assert_eq!(no["params"]["reason"], "notChosen", "{no}");
    let r = run(&c, "read", None, json!({ "args": [book] })).await;
    let no: Value = serde_json::from_str(r["output"]["text"].as_str().unwrap()).unwrap();
    assert_eq!(no["params"]["reason"], "notChosen", "{no}");
    let r = c.ok("command.execute", json!({ "id": "test.snap:probe", "context": { "args": { "args": [book] } } })).await;
    let text = r.as_array().and_then(|a| a.iter().find(|x| x["type"] == "copy")).and_then(|x| x["text"].as_str()).unwrap().to_string();
    let no: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(no["params"]["reason"], "notInRun", "{no}");

    // The picked book: all its rows; the withheld answers are not there and are said to be left out.
    let got = read(&c, &mirror, json!([book])).await["ok"].clone();
    assert_eq!(got["total"], 3, "{got}");
    let rows = got["rows"].as_array().unwrap();
    assert_eq!(rows.iter().map(|r| r["name"].as_str().unwrap()).collect::<Vec<_>>(), ["Math", "Q1", "Q2"]);
    assert!(rows.iter().all(|r| r["body"].get("answer").is_none()), "{got}");
    assert_eq!(rows[1]["body"]["note"], "Zhang Wei 13800138000");
    let left: Vec<(String, String)> = got["left"].as_array().unwrap().iter().map(|l| (l["field"].as_str().unwrap_or("").into(), l["reason"].as_str().unwrap().into())).collect();
    assert_eq!(left, [("answer".to_string(), "withheld".to_string()), ("answer".into(), "withheld".into())]);

    // In pages.
    let p1 = read(&c, &mirror, json!([book, { "limit": 2 }])).await["ok"].clone();
    assert_eq!((p1["rows"].as_array().unwrap().len(), p1["next"].as_u64()), (2, Some(2)), "{p1}");
    let p2 = read(&c, &mirror, json!([book, { "offset": 2, "limit": 2 }])).await["ok"].clone();
    assert_eq!((p2["rows"][0]["name"].as_str(), p2["next"].is_null()), (Some("Q2"), true), "{p2}");
    let no = read(&c, &mirror, json!([book, { "limit": 501 }])).await;
    assert_eq!(no["error"], "invalidParams", "{no}");

    // Once a run has shown a value as not to be kept, a field holding it is left out too.
    assert_eq!(run(&c, "reveal", None, json!({})).await["status"], "success");
    let got = read(&c, &mirror, json!([book])).await["ok"].clone();
    assert!(got["rows"][1]["body"].get("note").is_none(), "{got}");
    assert_eq!(got["rows"][2]["body"]["note"], "plain");
    assert!(got["left"].as_array().unwrap().iter().any(|l| l["id"] == json!(q1) && l["field"] == "note" && l["reason"] == "notKept"), "{got}");
    let dump = serde_json::to_string(&got).unwrap();
    assert!(!dump.contains("13800138000") && !dump.contains("\"8\""), "{dump}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn without_the_permission_nothing_is_read() {
    let tmp = tempfile::tempdir().unwrap();
    let root = plugins(tmp.path(), false);
    let env = open_with(tempfile::tempdir().unwrap(), &root, config_for(&root));
    let c = Client::in_proc(env.kernel.clone());
    c.hello().await;
    let book = save(&c, "new:test.snap:shelf", json!({ "name": "Math" })).await;
    let mirror = save(&c, "new:test.snap:mirror", json!({ "name": "Mirror", "body.book": book })).await;
    let no = read(&c, &mirror, json!([book])).await;
    assert_eq!(no["params"]["reason"], "notRequested", "{no}");
}
