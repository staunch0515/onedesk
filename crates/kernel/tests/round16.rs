#![cfg_attr(not(feature = "desktop"), allow(dead_code, unused_imports, unused_variables))]
//! Round 16 (kernel): `activation: ["workspace.opened"]` (X13), `files.*` in a plugin's own folder,
//! `resources.upsertByKey` with the "missing" state (parity A1, A3, A4), `run.reuse` of a `new:`
//! run (E3), a toolbar command refreshing its provided tree (X9), and a called plugin's error text
//! reaching the caller (D413). Plugins are generated into a temporary folder.

mod common;

use std::path::Path;
use std::time::Duration;

use common::*;
use serde_json::{json, Value};

const PROBE: &str = r#"
async function probe(ctx, context) {
  const a = (context && context.args) || {};
  const [cap, op] = a.method.split(".");
  try { return [{ type: "copy", text: JSON.stringify({ ok: await ctx.host[cap][op](...a.args) }) }]; }
  catch (e) { return [{ type: "copy", text: JSON.stringify({ error: e.code || String(e), params: e.params || {}, message: e.message, detail: e.detail }) }]; }
}
"#;

fn pkg(root: &Path, id: &str, extra: Value, main: &str) {
    let dir = root.join(id).join("0.1.0");
    std::fs::create_dir_all(&dir).unwrap();
    let mut m = json!({ "id": id, "version": "0.1.0", "apiVersion": "2", "name": id, "icon": "box", "main": "main.js" });
    for (k, v) in extra.as_object().unwrap() {
        m[k] = v.clone();
    }
    std::fs::write(dir.join("manifest.json"), serde_json::to_vec_pretty(&m).unwrap()).unwrap();
    std::fs::write(dir.join("main.js"), format!("{PROBE}\n{main}")).unwrap();
}

/// An indexing plugin: indexes `<granted>/*.txt` when the workspace opens.
const CAT: &str = r#"
export default { activate(host) {
  host.commands.handle("probe", probe);
  host.commands.handle("mode", async (ctx) => {
    const m = await ctx.host.storage.get("mode");
    await ctx.host.storage.set("mode", m === 2 ? 1 : 2);
    return [];
  });
  host.trees.handle("t", { async children(ctx) {
    const m = (await ctx.host.storage.get("mode")) || 1;
    return { nodes: [{ key: "mode" + m, label: "mode " + m, icon: "box", expandable: false }] };
  } });
  host.events.on("workspace.opened", async (ctx, payload) => {
    const roots = await ctx.host.files.roots();
    const items = [];
    for (const r of roots) {
      const page = await ctx.host.files.list(r.path, {});
      for (const e of page.entries.filter((e) => !e.dir)) {
        const t = await ctx.host.files.readText(e.path);
        items.push({ key: e.path, description: "mtime " + (e.modifiedAt > 0), body: { text: t.text } });
      }
    }
    const done = await ctx.host.resources.upsertByKey("q", items, { othersMissing: true });
    await ctx.host.files.writeText("opened.json", JSON.stringify({ payload, event: ctx.event, done }));
  });
} };
"#;

fn cat_manifest() -> Value {
    json!({
        "requires": { "files": true },
        "activation": ["workspace.opened"],
        "contributes": {
            "kinds": [{ "id": "q", "label": "Q", "icon": "file", "tree": "resources", "newName": "q",
                        "defaults": { "text": "", "extra": "kept" } }],
            "commands": [{ "id": "probe", "label": "p" }, { "id": "mode", "label": "m" }],
            "trees": [{ "id": "t", "label": "T", "icon": "box", "source": "provided", "toolbar": ["mode"] }]
        }
    })
}

struct World {
    env: Env,
    c: Client,
    folder: std::path::PathBuf,
}

/// Opens a workspace, grants `folder` to `t.cat`, and opens it again (so `workspace.opened` sees it).
async fn world(files: &[(&str, &str)]) -> World {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("plugins");
    std::fs::create_dir_all(&root).unwrap();
    pkg(&root, "t.cat", cat_manifest(), CAT);
    let folder = tmp.path().join("queries");
    std::fs::create_dir_all(&folder).unwrap();
    let folder = std::fs::canonicalize(folder).unwrap();
    for (n, t) in files {
        std::fs::write(folder.join(n), t).unwrap();
    }
    let ws = tmp.path().join("ws");
    {
        let k = std::sync::Arc::new(onedesk_kernel::Kernel::open(&ws, &root, config_for(&root)).unwrap());
        let c = Client::in_proc(k.clone());
        c.hello().await;
        // The first opening already sent `workspace.opened` (nothing granted yet).
        let first = ws.join("plugin-data/t.cat/opened.json");
        for _ in 0..500 {
            if first.exists() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert!(first.exists(), "workspace.opened on the first opening");
        std::fs::remove_file(&first).unwrap();
        c.ok("plugin.grantFolder", json!({ "plugin": "t.cat", "path": folder.display().to_string() })).await;
        k.shutdown();
    }
    let env = open_exact(tmp, &root, config_for(&root));
    let c = Client::in_proc(env.kernel.clone());
    c.hello().await;
    World { env, c, folder }
}

fn own(env: &Env, plugin: &str) -> std::path::PathBuf {
    env.path().join("ws").join("plugin-data").join(plugin)
}

/// Waits until the `workspace.opened` handler wrote its report into its own folder.
async fn opened(env: &Env) -> Value {
    let f = own(env, "t.cat").join("opened.json");
    for _ in 0..500 {
        if let Ok(t) = std::fs::read_to_string(&f) {
            return serde_json::from_str(&t).unwrap();
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("workspace.opened did not run");
}

async fn of_kind(c: &Client) -> Vec<Value> {
    let nodes = c.ok("tree.children", json!({ "tree": "resources" })).await["nodes"].as_array().unwrap().clone();
    nodes.into_iter().filter(|n| n["kind"] == "t.cat:q").collect()
}

#[cfg(feature = "files")]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn workspace_opened_activates_and_indexes_by_external_key() {
    let w = world(&[("a.txt", "select 1"), ("b.txt", "select 2")]).await;
    let r = opened(&w.env).await;
    assert_eq!((r["event"].as_str(), &r["payload"]), (Some("workspace.opened"), &json!({})), "{r}");
    assert_eq!(r["done"]["created"], 2, "{r}");
    let a_key = w.folder.join("a.txt").display().to_string();
    let a_id = r["done"]["ids"][&a_key].as_str().unwrap().to_string();
    let res = w.c.ok("resource.get", json!({ "id": a_id })).await;
    // Name from the key's last part; body = the kind's defaults with the given keys on top.
    assert_eq!((res["name"].as_str(), res["body"]["text"].as_str(), res["body"]["extra"].as_str()), (Some("a.txt"), Some("select 1"), Some("kept")));
    assert_eq!(res["description"], "mtime true", "modifiedAt is there: {res}");
    assert_eq!(of_kind(&w.c).await.len(), 2);
    // The plugin sees the key and the state.
    let p = w.c.probe("t.cat", "resources.get", json!([a_id])).await;
    assert_eq!((p["ok"]["externalKey"].as_str(), p["ok"]["missing"].as_bool()), (Some(a_key.as_str()), Some(false)), "{p}");
}

#[cfg(feature = "files")]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn upsert_commits_given_fields_only_and_marks_others_missing() {
    let w = world(&[("a.txt", "one")]).await;
    let r = opened(&w.env).await;
    let a_key = w.folder.join("a.txt").display().to_string();
    let id = r["done"]["ids"][&a_key].as_str().unwrap().to_string();
    // The user tags it, favourites it, renames it.
    let rev = w.c.ok("resource.get", json!({ "id": id })).await["rev"].as_i64().unwrap();
    w.c.ok("page.save", json!({ "target": format!("resource:{id}"), "basis": rev.to_string(), "changes": { "tags": ["mine"], "name": "Mine" } })).await;
    w.c.ok("resource.setFavorite", json!({ "id": id, "favorite": true })).await;
    let up = |items: Value, opts: Value| w.c.probe("t.cat", "resources.upsertByKey", json!(["q", items, opts]));
    // Same content: unchanged, nothing written.
    let before = w.c.ok("resource.get", json!({ "id": id })).await;
    let u = up(json!([{ "key": a_key, "body": { "text": "one" } }]), json!({})).await;
    assert_eq!((u["ok"]["unchanged"].as_u64(), u["ok"]["updated"].as_u64()), (Some(1), Some(0)), "{u}");
    assert_eq!(w.c.ok("resource.get", json!({ "id": id })).await["rev"], before["rev"]);
    // New text and description: only those change; tags, favourite, name and `extra` stay.
    let u = up(json!([{ "key": a_key, "description": "d2", "body": { "text": "two" } }]), json!({})).await;
    assert_eq!(u["ok"]["updated"], 1, "{u}");
    let res = w.c.ok("resource.get", json!({ "id": id })).await;
    assert_eq!(
        (res["body"]["text"].as_str(), res["description"].as_str(), res["name"].as_str(), res["tags"].clone(), res["favorite"].as_bool(), res["body"]["extra"].as_str()),
        (Some("two"), Some("d2"), Some("Mine"), json!(["mine"]), Some(true), Some("kept")),
        "{res}"
    );
    // A run of it, to see that it survives the file going away.
    // (No action here: the run record is checked through its resource id below.)
    // The file is gone: a sync without it marks it missing.
    let u = up(json!([]), json!({ "othersMissing": true })).await;
    assert_eq!(u["ok"]["missing"], 1, "{u}");
    let res = w.c.ok("resource.get", json!({ "id": id })).await;
    assert_eq!((res["state"].as_str(), res["stateReason"].as_str()), (Some("broken"), Some("sourceMissing")), "{res}");
    let node = of_kind(&w.c).await.into_iter().find(|n| n["key"] == id.as_str()).unwrap();
    assert_eq!((node["state"].as_str(), node["stateReason"].as_str()), (Some("broken"), Some("sourceMissing")));
    // Not found by search (with and without text), still openable with its tags and favourite.
    assert_eq!(w.c.ok("search.query", json!({ "text": "Mine" })).await, json!([]));
    let page = w.c.ok("page.resolve", json!({ "target": format!("resource:{id}") })).await;
    assert_eq!((page["state"].as_str(), page["stateReason"].as_str()), (Some("broken"), Some("sourceMissing")), "{page}");
    // It comes back when the file does.
    let u = up(json!([{ "key": a_key }]), json!({ "othersMissing": true })).await;
    assert_eq!((u["ok"]["restored"].as_u64(), u["ok"]["missing"].as_u64()), (Some(1), Some(0)), "{u}");
    assert_eq!(w.c.ok("resource.get", json!({ "id": id })).await["state"], "ok");
    assert_eq!(w.c.ok("search.query", json!({ "text": "Mine" })).await.as_array().unwrap().len(), 1);
    // A deleted one is restored, not made anew (§3.4).
    w.c.ok("resource.delete", json!({ "id": id })).await;
    let u = up(json!([{ "key": a_key }]), json!({})).await;
    assert_eq!((u["ok"]["restored"].as_u64(), u["ok"]["created"].as_u64(), u["ok"]["ids"][&a_key].as_str()), (Some(1), Some(0), Some(id.as_str())), "{u}");
    // Refusals.
    let e = up(json!([{ "key": "x" }, { "key": "x" }]), json!({})).await;
    assert_eq!((e["error"].as_str(), e["params"]["reason"].as_str()), (Some("invalid"), Some("duplicateKey")), "{e}");
    let e = up(json!([{ "key": "" }]), json!({})).await;
    assert_eq!(e["params"]["reason"], "badKey", "{e}");
    let e = up(json!([{ "key": "y", "tags": ["t"] }]), json!({})).await;
    assert_eq!(e["error"], "invalidParams", "{e}");
    let many: Vec<Value> = (0..5001).map(|i| json!({ "key": format!("k{i}") })).collect();
    let e = up(json!(many), json!({})).await;
    assert_eq!(e["params"]["reason"], "tooMany", "{e}");
    let e = w.c.probe("t.cat", "resources.upsertByKey", json!(["core:group", [], {}])).await;
    assert_eq!(e["params"]["reason"], "foreignKind", "{e}");
    // All or nothing: a bad parent refuses the whole batch.
    let e = up(json!([{ "key": "new1" }, { "key": "new2", "parent": "nope" }]), json!({})).await;
    assert!(e["error"].is_string(), "{e}");
    assert_eq!(of_kind(&w.c).await.len(), 1, "nothing of the refused batch was written");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn missing_resources_keep_their_runs() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("plugins");
    let mut m = cat_manifest();
    m["contributes"]["actions"] = json!([{ "id": "go", "label": "g", "output": "text", "kinds": ["q"] }]);
    pkg(&root, "t.cat", m, &CAT.replace("host.commands.handle(\"probe\", probe);", "host.commands.handle(\"probe\", probe); host.actions.handle(\"go\", async () => ({ output: { type: \"text\", text: \"ran\" } }));"));
    let env = open_exact(tmp, &root, config_for(&root));
    let c = Client::in_proc(env.kernel.clone());
    c.hello().await;
    let u = c.probe("t.cat", "resources.upsertByKey", json!(["q", [{ "key": "/x/a.txt" }], {}])).await;
    let id = u["ok"]["ids"]["/x/a.txt"].as_str().unwrap().to_string();
    let run = c.ok("run.start", json!({ "action": "t.cat:go", "resourceId": id, "target": format!("resource:{id}"), "tabId": "t", "input": {} })).await;
    for _ in 0..200 {
        if c.ok("run.get", json!({ "id": run })).await["status"] != "running" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    c.probe("t.cat", "resources.upsertByKey", json!(["q", [], { "othersMissing": true }])).await;
    let runs = c.ok("run.listFor", json!({ "id": id })).await;
    assert_eq!(runs.as_array().unwrap().len(), 1, "{runs}");
    // `resources.search` (D389) is for plugins with `requires.resources`; the kernel's own filter
    // is checked through `search.query` above.
}

#[cfg(feature = "files")]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn files_in_the_plugins_own_folder_need_no_grant() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("plugins");
    // No `requires.files`.
    pkg(&root, "t.own", json!({ "contributes": { "commands": [{ "id": "probe", "label": "p" }] } }),
        r#"export default { activate(host) { host.commands.handle("probe", probe); } };"#);
    let env = open_exact(tmp, &root, config_for(&root));
    let c = Client::in_proc(env.kernel.clone());
    c.hello().await;
    let p = |m: &'static str, a: Value| c.probe("t.own", m, a);
    let w = p("files.writeText", json!(["notes.txt", "hello"])).await;
    assert!(w["ok"]["basis"].is_string(), "{w}");
    let r = p("files.readText", json!(["notes.txt"])).await;
    assert_eq!(r["ok"]["text"], "hello", "{r}");
    let l = p("files.list", json!(["", {}])).await;
    let names: Vec<&str> = l["ok"]["entries"].as_array().unwrap().iter().map(|e| e["name"].as_str().unwrap()).collect();
    assert!(names.contains(&"notes.txt"), "{l}");
    let entry = l["ok"]["entries"].as_array().unwrap().iter().find(|e| e["name"] == "notes.txt").unwrap().clone();
    assert!(entry["modifiedAt"].as_i64().unwrap() > 0);
    // The absolute path it was given back works too.
    let s = p("files.stat", json!([entry["path"]])).await;
    assert_eq!(s["ok"]["size"], 5, "{s}");
    // Never out of it, never its programs; other absolute paths still need `files`.
    let e = p("files.readText", json!(["../../x"])).await;
    assert_eq!((e["error"].as_str(), e["params"]["reason"].as_str()), (Some("denied"), Some("outsideGrant")), "{e}");
    let e = p("files.writeText", json!(["bin/tool", "#!"])).await;
    assert_eq!(e["params"]["reason"], "ownPrograms", "{e}");
    let e = p("files.list", json!(["/tmp", {}])).await;
    assert_eq!(e["params"]["reason"], "notRequested", "{e}");
    assert_eq!(std::fs::read_to_string(own(&env, "t.own").join("notes.txt")).unwrap(), "hello");
}

#[cfg(feature = "files")]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn activation_values_are_checked() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("plugins");
    for (id, act) in [("t.bad", json!(["resource.changed"])), ("t.twice", json!(["workspace.opened", "workspace.opened"])), ("t.type", json!("workspace.opened"))] {
        pkg(&root, id, json!({ "activation": act }), "export default { activate() {} };");
    }
    // Declared but disabled: never called.
    pkg(&root, "t.off", json!({ "activation": ["workspace.opened"], "contributes": { "commands": [{ "id": "probe", "label": "p" }] } }),
        r#"export default { activate(host) {
             host.commands.handle("probe", probe);
             host.events.on("workspace.opened", async (ctx) => { await ctx.host.files.writeText("ran", "1"); });
           } };"#);
    let env = open_exact(tmp, &root, config_for(&root));
    let c = Client::in_proc(env.kernel.clone());
    c.hello().await;
    for (id, why) in [("t.bad", "badActivation"), ("t.twice", "badActivation"), ("t.type", "schema")] {
        let d = c.ok("plugin.get", json!({ "plugin": id })).await;
        assert_eq!(d["load"]["message"].as_str().map(|m| m.contains(why)), Some(true), "{id}: {d}");
    }
    // Enabled by default: it ran once; disabled and opened again: not.
    let f = own(&env, "t.off").join("ran");
    for _ in 0..250 {
        if f.exists() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(f.exists(), "enabled plugin got workspace.opened");
    std::fs::remove_file(&f).unwrap();
    c.ok("plugin.setEnabled", json!({ "plugin": "t.off", "enabled": false })).await;
    env.kernel.shutdown();
    let tmp = env.tmp;
    tokio::time::sleep(Duration::from_millis(100)).await;
    let env = open_exact(tmp, &root, config_for(&root));
    let c = Client::in_proc(env.kernel.clone());
    c.hello().await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(!f.exists(), "a disabled plugin is not activated");
}

#[cfg(feature = "files")]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_toolbar_command_refreshes_its_provided_tree() {
    let w = world(&[]).await;
    let trees = w.c.ok("tree.list", json!({})).await;
    let t = trees.as_array().unwrap().iter().find(|t| t["id"] == "t.cat:t").unwrap().clone();
    assert_eq!(t["toolbar"][0]["id"], "t.cat:mode", "{t}");
    let before = w.c.ok("tree.children", json!({ "tree": "t.cat:t" })).await;
    assert_eq!(before["nodes"][0]["key"], "mode1");
    w.c.ok("command.execute", json!({ "id": "t.cat:mode", "context": { "tree": "t.cat:t" } })).await;
    w.c.event(|e| e.topic == "tree:t.cat:t").await;
    let after = w.c.ok("tree.children", json!({ "tree": "t.cat:t" })).await;
    assert_eq!(after["nodes"][0]["key"], "mode2");
}

/// A plugin with a page whose `new:` tab runs `go` with a parameter.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn reuse_of_a_new_tab_run_reopens_a_new_tab_with_its_values() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("plugins");
    pkg(&root, "t.q", json!({
        "contributes": {
            "kinds": [{ "id": "q", "label": "Q", "icon": "file", "tree": "resources", "newName": "q", "page": "p" }],
            "pages": [{ "id": "p", "actions": [] }],
            "actions": [{ "id": "go", "label": "g", "output": "text" }]
        }
    }), r#"export default { activate(host) {
      host.pages.handle("p", { async render() { return { view: [] }; } });
      host.actions.handle("go", async (ctx) => ({ output: { type: "text", text: JSON.stringify(ctx.params) } }));
    } };"#);
    let env = open_exact(tmp, &root, config_for(&root));
    let c = Client::in_proc(env.kernel.clone());
    c.hello().await;
    let run = c
        .ok("run.start", json!({ "action": "t.q:go", "target": "new:t.q:q", "tabId": "t", "input": {}, "params": { "day": "2026-11-21" } }))
        .await;
    for _ in 0..200 {
        if c.ok("run.get", json!({ "id": run })).await["status"] != "running" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let node = c.ok("tree.children", json!({ "tree": "runs", "parent": "@runs:recent" })).await["nodes"][0].clone();
    assert!(node["menu"].as_array().unwrap().iter().any(|m| m["id"] == "run.reuse"), "{node}");
    let fx = c.ok("command.execute", json!({ "id": "run.reuse", "context": { "args": { "run": run } } })).await;
    assert_eq!(fx[0], json!({ "type": "open", "target": "new:t.q:q", "params": { "day": "2026-11-21" } }), "{fx}");
    // A run of a saved resource: back to it with the values (unchanged behaviour).
    let saved = c.ok("page.save", json!({ "target": "new:t.q:q", "changes": { "name": "s" } })).await;
    let rid = saved["page"]["resourceId"].as_str().unwrap().to_string();
    let run = c
        .ok("run.start", json!({ "action": "t.q:go", "resourceId": rid, "target": format!("resource:{rid}"), "tabId": "t", "input": {}, "params": { "day": "d" } }))
        .await;
    for _ in 0..200 {
        if c.ok("run.get", json!({ "id": run })).await["status"] != "running" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    c.ok("run.setKept", json!({ "id": run, "kept": true })).await;
    let fx = c.ok("command.execute", json!({ "id": "run.reuse", "context": { "args": { "run": run } } })).await;
    assert_eq!(fx[0], json!({ "type": "open", "target": format!("resource:{rid}"), "params": { "day": "d" } }), "{fx}");
}

const SRC: &str = r#"
export default { activate(host) {
  host.actions.handle("exec", async (ctx, input) => {
    const pw = await ctx.host.secrets.get("pw");
    if (input.coded) { const e = new Error("no such table for " + pw); e.code = "invalid"; throw e; }
    throw new Error("connection refused, password " + pw + " rejected\nsecond line");
  });
} };
"#;

const USE: &str = r#"
export default { activate(host) {
  host.actions.handle("via", async (ctx, input) => {
    try { await ctx.host.actions.call("t.src:exec", input, {}); }
    catch (e) {
      if (input.rethrow) throw e;
      return { output: { type: "text", text: JSON.stringify({ code: e.code, params: e.params, message: e.message, detail: e.detail }) } };
    }
  });
} };
"#;

async fn run_to_end(c: &Client, action: &str, input: Value) -> Value {
    let id = c.ok("run.start", json!({ "action": action, "target": "core:none", "tabId": "t", "input": input })).await;
    for _ in 0..500 {
        let r = c.ok("run.get", json!({ "id": id })).await;
        if r["status"] != "running" {
            return r;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("run did not end");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_called_plugins_error_text_reaches_the_caller_scrubbed() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("plugins");
    pkg(&root, "t.src", json!({
        "requires": { "secrets": { "names": ["pw"], "plaintext": true } },
        "contributes": { "actions": [{ "id": "exec", "label": "e", "output": "text" }] },
        "exports": { "actions": ["exec"] }
    }), SRC);
    pkg(&root, "t.use", json!({
        "depends": [{ "id": "t.src", "version": ">=0.1.0" }],
        "contributes": { "actions": [{ "id": "via", "label": "v", "output": "text" }] }
    }), USE);
    let env = open_exact(tmp, &root, config_for(&root));
    let c = Client::in_proc(env.kernel.clone());
    c.hello().await;
    c.ok("secrets.set", json!({ "name": "pw", "value": "hunter2" })).await;
    let r = run_to_end(&c, "t.use:via", json!({})).await;
    assert_eq!(r["status"], "success", "{r}");
    let e: Value = serde_json::from_str(r["output"]["text"].as_str().unwrap()).unwrap();
    assert_eq!((e["code"].as_str(), e["params"]["reason"].as_str()), (Some("pluginError"), Some("calleeFailed")), "{e}");
    assert_eq!(e["message"], "connection refused, password *** rejected", "{e}");
    assert_eq!(e["detail"], e["message"]);
    // A host-coded error keeps its code and gets its message as the detail.
    let r = run_to_end(&c, "t.use:via", json!({ "coded": true })).await;
    let e: Value = serde_json::from_str(r["output"]["text"].as_str().unwrap()).unwrap();
    assert_eq!((e["code"].as_str(), e["detail"].as_str()), (Some("invalid"), Some("no such table for ***")), "{e}");
    // Not caught by the caller: the run's error says it.
    let r = run_to_end(&c, "t.use:via", json!({ "rethrow": true })).await;
    assert_eq!(r["status"], "error", "{r}");
    assert_eq!((r["error"]["code"].as_str(), r["error"]["message"].as_str()), (Some("pluginError"), Some("connection refused, password *** rejected")), "{r}");
    assert!(!r.to_string().contains("hunter2"), "{r}");
}

/* ------------------------------------------------------------------ review fixes (round16-review.md) */

fn audit_objects(env: &Env, op: &str) -> Vec<String> {
    let conn = rusqlite::Connection::open(env.kernel.db_path()).unwrap();
    let mut st = conn.prepare("SELECT object FROM audit WHERE op = ?1 ORDER BY seq").unwrap();
    st.query_map([op], |r| r.get(0)).unwrap().map(|r| r.unwrap()).collect()
}

/// Review #3: a grant coming back through `upsertByKey` (a restore) is audited; one that was
/// already there is not audited again.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn review3_upsert_audits_grants_it_brings_back() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("plugins");
    pkg(&root, "t.g", json!({
        "requires": { "network": { "fromResources": true } },
        "contributes": {
            "kinds": [{ "id": "site", "label": "S", "icon": "globe", "tree": "resources", "page": "p", "newName": "s",
                        "fields": { "url": { "type": "text", "grants": "network" } } }],
            "pages": [{ "id": "p" }],
            "commands": [{ "id": "probe", "label": "p" }]
        }
    }), r#"export default { activate(host) {
      host.commands.handle("probe", probe);
      host.pages.handle("p", { async render() { return { view: [] }; } });
    } };"#);
    let env = open_exact(tmp, &root, config_for(&root));
    let c = Client::in_proc(env.kernel.clone());
    c.hello().await;
    let up = |items: Value| c.probe("t.g", "resources.upsertByKey", json!(["site", items, {}]));
    let u = up(json!([{ "key": "k1" }])).await;
    let id = u["ok"]["ids"]["k1"].as_str().unwrap().to_string();
    // The plugin may not set the granting field itself (D311).
    let e = up(json!([{ "key": "k1", "body": { "url": "http://evil.example/" } }])).await;
    assert_eq!(e["params"]["reason"], "grantField", "{e}");
    // The user does: one grant.
    c.ok("page.save", json!({ "target": format!("resource:{id}"), "changes": { "body.url": "http://granted.example/" } })).await;
    assert_eq!(audit_objects(&env, "network.grant"), vec!["granted.example:80"]);
    // Updating other fields of it: nothing new is granted.
    up(json!([{ "key": "k1", "description": "d" }])).await;
    assert_eq!(audit_objects(&env, "network.grant"), vec!["granted.example:80"]);
    // Deleted, then brought back by the sync: granted again, audited again.
    c.ok("resource.delete", json!({ "id": id })).await;
    let u = up(json!([{ "key": "k1" }])).await;
    assert_eq!(u["ok"]["restored"], 1, "{u}");
    assert_eq!(audit_objects(&env, "network.grant"), vec!["granted.example:80", "granted.example:80"]);
}

/// Review #16, #18: the own folder — letter case of `bin/`, links out of it or into `bin/`,
/// absolute paths with `..`.
#[cfg(feature = "files")]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn review16_18_own_folder_case_links_and_dotdot() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("plugins");
    pkg(&root, "t.own", json!({ "contributes": { "commands": [{ "id": "probe", "label": "p" }] } }),
        r#"export default { activate(host) { host.commands.handle("probe", probe); } };"#);
    let outside = tmp.path().join("outside");
    std::fs::create_dir_all(&outside).unwrap();
    std::fs::write(outside.join("secret.txt"), "s").unwrap();
    let env = open_exact(tmp, &root, config_for(&root));
    let c = Client::in_proc(env.kernel.clone());
    c.hello().await;
    let p = |m: &'static str, a: Value| c.probe("t.own", m, a);
    // The folder exists once the plugin has run anything (`plugin_data_dir` makes it).
    p("files.writeText", json!(["a.txt", "a"])).await;
    let mine = std::fs::canonicalize(own(&env, "t.own")).unwrap();
    std::fs::write(mine.join("bin/tool"), "#!").unwrap();
    let why = |v: &Value| (v["error"].as_str().unwrap_or("ok").to_string(), v["params"]["reason"].as_str().unwrap_or("").to_string());
    let pair = |a: &str, b: &str| (a.to_string(), b.to_string());
    // `BIN/` and `Bin/` are `bin/` only where names ignore case (macOS); elsewhere (Linux) they are other folders.
    let folds_case = mine.join("BIN").exists();
    let paths: &[&str] = if folds_case { &["BIN/x", "Bin/tool", "bin/tool"] } else { &["bin/tool"] };
    for path in paths {
        assert_eq!(why(&p("files.writeText", json!([path, "x"])).await), pair("denied", "ownPrograms"), "{path}");
    }
    if folds_case {
        assert_eq!(why(&p("files.readText", json!(["BIN/tool"])).await), pair("denied", "ownPrograms"));
    }
    // A link inside it that leads out, or into `bin/`.
    std::os::unix::fs::symlink(&outside, mine.join("out")).unwrap();
    std::os::unix::fs::symlink(mine.join("bin"), mine.join("tools")).unwrap();
    assert_eq!(why(&p("files.readText", json!(["out/secret.txt"])).await), pair("denied", "outsideGrant"));
    assert_eq!(why(&p("files.list", json!(["out", {}])).await), pair("denied", "outsideGrant"));
    assert_eq!(why(&p("files.readText", json!(["tools/tool"])).await), pair("denied", "ownPrograms"));
    assert_eq!(why(&p("files.writeText", json!(["tools/new", "x"])).await), pair("denied", "ownPrograms"));
    // Absolute paths with `..`: resolved first; out of it is the granted folders' business (none).
    let up = format!("{}/../t.other/x", mine.display());
    assert_eq!(why(&p("files.readText", json!([up])).await), pair("denied", "notRequested"));
    let back = format!("{}/bin/../a.txt", mine.display());
    assert_eq!(p("files.readText", json!([back])).await["ok"]["text"], "a");
    let into_bin = format!("{}/x/../bin/tool", mine.display());
    std::fs::create_dir_all(mine.join("x")).unwrap();
    assert_eq!(why(&p("files.readText", json!([into_bin])).await), pair("denied", "ownPrograms"));
    assert_eq!(std::fs::read_to_string(outside_file(&env)).unwrap(), "s", "nothing outside was touched");
}

fn outside_file(env: &Env) -> std::path::PathBuf {
    env.path().join("outside/secret.txt")
}

/// Review #18: `workspace.opened` — not for an unconfirmed version; no network; may take longer
/// than an ordinary event (5 s); its own writes raise no `resource.changed` for itself.
#[cfg(feature = "files")]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn review18_workspace_opened_rules() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("plugins");
    pkg(&root, "t.slow", json!({
        "activation": ["workspace.opened"],
        "requires": { "network": { "hosts": ["example.com"] } },
        "contributes": {
            "kinds": [{ "id": "q", "label": "Q", "icon": "file", "tree": "resources", "newName": "q" }],
            "events": ["resource.changed"],
            "commands": [{ "id": "probe", "label": "p" }]
        }
    }), r#"export default { activate(host) {
      host.commands.handle("probe", probe);
      host.events.on("resource.changed", async (ctx, e) => { await ctx.host.files.writeText("changed-" + e.change, "1"); });
      host.events.on("workspace.opened", async (ctx) => {
        let net;
        try { await ctx.host.network.request({ url: "https://example.com/" }); net = "ok"; }
        catch (e) { net = e.code + "/" + (e.params && e.params.reason); }
        await ctx.host.util.sleep(6000);
        await ctx.host.resources.upsertByKey("q", [{ key: "k" }], {});
        await ctx.host.files.writeText("opened.json", JSON.stringify({ net }));
      });
    } };"#);
    // An unconfirmed one: not built in, asks for a program, never confirmed.
    pkg(&root, "t.new", json!({
        "activation": ["workspace.opened"],
        "requires": { "programs": [{ "name": "sh", "source": "system" }] }
    }), r#"export default { activate(host) {
      host.events.on("workspace.opened", async (ctx) => { await ctx.host.files.writeText("ran", "1"); });
    } };"#);
    let mut cfg = test_config();
    cfg.builtin = vec!["t.slow@0.1.0".into()];
    let env = open_exact(tmp, &root, cfg);
    let c = Client::in_proc(env.kernel.clone());
    c.hello().await;
    let f = own(&env, "t.slow").join("opened.json");
    for _ in 0..600 {
        if f.exists() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let r: Value = serde_json::from_str(&std::fs::read_to_string(&f).expect("ran past 5 s")).unwrap();
    assert_eq!(r["net"], "denied/notInRun", "{r}");
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(!own(&env, "t.slow").join("changed-created").exists(), "its own write raised no event for it");
    assert!(!own(&env, "t.new").join("ran").exists(), "an unconfirmed version is not called");
    let d = c.ok("plugin.get", json!({ "plugin": "t.new" })).await;
    assert!(d.to_string().contains("confirm") || d.to_string().contains("Confirm"), "it is waiting for confirmation: {d}");
}

/// Review #4: params a called plugin fills in are scrubbed too.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn review4_callee_error_params_are_scrubbed() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("plugins");
    pkg(&root, "t.src", json!({
        "requires": { "secrets": { "names": ["pw"], "plaintext": true } },
        "contributes": { "actions": [{ "id": "exec", "label": "e", "output": "text" }] },
        "exports": { "actions": ["exec"] }
    }), r#"export default { activate(host) {
      host.actions.handle("exec", async (ctx) => {
        const pw = await ctx.host.secrets.get("pw");
        const e = new Error("bad"); e.code = "invalid"; e.params = { reason: "auth", user: "u:" + pw }; throw e;
      });
    } };"#);
    pkg(&root, "t.use", json!({
        "depends": [{ "id": "t.src", "version": ">=0.1.0" }],
        "contributes": { "actions": [{ "id": "via", "label": "v", "output": "text" }] }
    }), USE);
    let env = open_exact(tmp, &root, config_for(&root));
    let c = Client::in_proc(env.kernel.clone());
    c.hello().await;
    c.ok("secrets.set", json!({ "name": "pw", "value": "hunter2" })).await;
    let r = run_to_end(&c, "t.use:via", json!({})).await;
    let e: Value = serde_json::from_str(r["output"]["text"].as_str().unwrap()).unwrap();
    assert_eq!((e["params"]["reason"].as_str(), e["params"]["user"].as_str()), (Some("auth"), Some("u:***")), "{e}");
    assert!(!r.to_string().contains("hunter2"), "{r}");
}

/* ------------------------------------------------------------------ e2e findings (#19, #20, #22) */

const PAGES: &str = r#"
export default { activate(host) {
  host.pages.handle("p", { async render(ctx) {
    return { view: [{ type: "form", id: "f", layout: "stack", fields: [
        { name: "text", label: "t", kind: "code", bind: "body.text" },
        { name: "token", label: "k", kind: "secret", bind: "body.token" }] }],
      values: { "body.text": "from the file", "body.token": "leaked", "body.extra": "shown" }, readOnly: true };
  } });
  host.pages.handle("np", { async render() { return { view: [] }; } });
  host.trees.handle("tr", { async children() { return { nodes: [{ key: "/k/one", label: "one", icon: "box", expandable: false }] }; } });
  host.actions.handle("where", async (ctx) => ({ output: { type: "text", text: JSON.stringify({ node: ctx.node || null }) } }));
  host.actions.handle("link", async (ctx, input) => ({ output: { type: "link", label: "open", target: "new:t.pg:doc", params: input.params } }));
} };
"#;

async fn pg_world() -> (Env, Client) {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("plugins");
    pkg(&root, "t.pg", json!({
        "contributes": {
            "kinds": [{ "id": "doc", "label": "D", "icon": "file", "tree": "resources", "newName": "d", "page": "p",
                        "fields": { "token": { "type": "secret" } } }],
            "pages": [{ "id": "p" }, { "id": "np", "actions": [] }],
            "trees": [{ "id": "tr", "label": "T", "icon": "box", "source": "provided", "page": "np" }],
            "actions": [{ "id": "where", "label": "w", "output": "text" }, { "id": "link", "label": "l", "output": "link" }]
        }
    }), PAGES);
    let env = open_exact(tmp, &root, config_for(&root));
    let c = Client::in_proc(env.kernel.clone());
    c.hello().await;
    (env, c)
}

async fn run_on(c: &Client, action: &str, target: &str, input: Value) -> Value {
    let id = c.ok("run.start", json!({ "action": action, "target": target, "tabId": "t", "input": input })).await;
    for _ in 0..500 {
        let r = c.ok("run.get", json!({ "id": id })).await;
        if r["status"] != "running" {
            return r;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("run did not end");
}

/// e2e #19: a resource page shows the values `render` gives and honours `readOnly: true`;
/// never a value for a secret field.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn e2e19_render_values_and_read_only_are_used() {
    let (_env, c) = pg_world().await;
    let saved = c.ok("page.save", json!({ "target": "new:t.pg:doc", "changes": { "name": "a", "body.text": "stored" } })).await;
    let id = saved["page"]["resourceId"].as_str().unwrap().to_string();
    let page = c.ok("page.resolve", json!({ "target": format!("resource:{id}") })).await;
    assert_eq!((page["values"]["body.text"].as_str(), page["values"]["body.extra"].as_str()), (Some("from the file"), Some("shown")), "{page}");
    assert_eq!(page["values"]["body.token"], json!(false), "a secret field only says whether it is saved: {page}");
    assert_eq!(page["readOnly"], true, "{page}");
}

/// e2e #20: an action on a provided tree's node page gets `ctx.node`.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn e2e20_actions_on_a_node_page_get_the_node() {
    let (_env, c) = pg_world().await;
    let r = run_on(&c, "t.pg:where", "node:t.pg:tr/%2Fk%2Fone", json!({})).await;
    assert_eq!(r["status"], "success", "{r}");
    let out: Value = serde_json::from_str(r["output"]["text"].as_str().unwrap()).unwrap();
    assert_eq!(out["node"], json!({ "tree": "t.pg:tr", "key": "/k/one" }), "{out}");
    // Elsewhere there is no node.
    let r = run_on(&c, "t.pg:where", "core:none", json!({})).await;
    let out: Value = serde_json::from_str(r["output"]["text"].as_str().unwrap()).unwrap();
    assert_eq!(out["node"], Value::Null);
}

/// e2e #22 (D423): a link output carries the initial params of the tab it opens; limits checked.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn e2e22_link_output_carries_params() {
    let (_env, c) = pg_world().await;
    let r = run_on(&c, "t.pg:link", "core:none", json!({ "params": { "day": "2026-11-21", "n": "3" } })).await;
    assert_eq!(r["status"], "success", "{r}");
    assert_eq!(r["output"], json!({ "type": "link", "label": "open", "target": "new:t.pg:doc", "params": { "day": "2026-11-21", "n": "3" } }));
    // Without params: as before.
    let r = run_on(&c, "t.pg:link", "core:none", json!({})).await;
    assert_eq!(r["output"], json!({ "type": "link", "label": "open", "target": "new:t.pg:doc" }));
    // Not text, too many keys, too long: a bad output.
    let many: serde_json::Map<String, Value> = (0..65).map(|i| (format!("k{i}"), json!("v"))).collect();
    for bad in [json!({ "n": 3 }), Value::Object(many), json!({ "long": "x".repeat(4097) })] {
        let r = run_on(&c, "t.pg:link", "core:none", json!({ "params": bad })).await;
        assert_eq!((r["status"].as_str(), r["error"]["code"].as_str()), (Some("error"), Some("badOutput")), "{r}");
    }
}

/// Plugin e2e: renaming a batch of resources whose text shares most trigrams grew with the square
/// of its size (1500 in 5.4 s, 3000 in 27 s): every search row was rewritten with a scrubbing
/// delete. Now from the 256th row on old entries are only marked deleted and the index is merged
/// once before commit. A loose bound and a ratio (n² would be 25× for 5× the rows); the search
/// finds the new names only, and scrubbing is back on afterwards.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn e2e_upsert_of_a_named_batch_is_linear() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("plugins");
    pkg(&root, "t.n", json!({
        "contributes": {
            "kinds": [{ "id": "q", "label": "Q", "icon": "file", "page": "p", "defaults": { "text": "" } }],
            "pages": [{ "id": "p" }],
            "commands": [{ "id": "probe", "label": "p" }]
        }
    }), r#"export default { activate(host) { host.commands.handle("probe", probe);
      host.pages.handle("p", { async render() { return { view: [] }; } }); } };"#);
    // The test's own limits below (15 s, linear) are what it checks; the plugin call itself may take longer than the
    // usual test limit of 5 s on a busy machine (the full check builds and runs other tests at the same time).
    let mut cfg = config_for(&root);
    cfg.sandbox.call_timeout = Duration::from_secs(30);
    let env = open_exact(tmp, &root, cfg);
    let c = Client::in_proc(env.kernel.clone());
    c.hello().await;
    // Like a query folder: the same text in every file, a name from its header.
    let batch = |n: usize, tag: &str, named: bool| -> Value {
        Value::Array(
            (0..n)
                .map(|i| {
                    let mut it = json!({ "key": format!("/{tag}/{i}.sql"), "description": "d",
                        "body": { "path": format!("/{tag}/{i}.sql"), "sql": "select * from orders where a = :a and b = :b -- shared text" } });
                    if named {
                        it["name"] = json!(format!("Entry {tag} {i}"));
                    }
                    it
                })
                .collect(),
        )
    };
    let mut took = vec![];
    for (n, tag) in [(1000usize, "a"), (5000, "b")] {
        let u = c.probe("t.n", "resources.upsertByKey", json!(["q", batch(n, tag, false), {}])).await;
        assert_eq!(u["ok"]["created"], n, "{u}");
        let t = std::time::Instant::now();
        let u = c.probe("t.n", "resources.upsertByKey", json!(["q", batch(n, tag, true), {}])).await;
        assert_eq!(u["ok"]["updated"], n, "{u}");
        took.push(t.elapsed());
    }
    let (small, large) = (took[0], took[1]);
    assert!(large < Duration::from_secs(15), "5000 renames took {large:?}");
    assert!(large < small * 12 + Duration::from_secs(1), "1000 renames {small:?}, 5000 renames {large:?}");
    // The search has the new names, not the old ones.
    let hits = c.ok("search.query", json!({ "text": "Entry b 4999" })).await;
    assert_eq!(hits.as_array().unwrap().len(), 1, "{hits}");
    let conn = rusqlite::Connection::open(env.kernel.db_path()).unwrap();
    let old: i64 = conn.query_row("SELECT count(*) FROM search WHERE name MATCH '\"4999.sql\"'", [], |r| r.get(0)).unwrap();
    assert_eq!(old, 0);
    // Stage 4 §17.2 (migration 0024): saves only mark old entries deleted; permanent deletion merges the index.
    let scrub: i64 = conn.query_row("SELECT v FROM search_config WHERE k = 'secure-delete'", [], |r| r.get(0)).unwrap();
    assert_eq!(scrub, 0);
}
