#![cfg_attr(not(feature = "network"), allow(dead_code, unused_imports))]
//! Stage 4.5b step 3 (D564): a page shows another system's data through the plugin that holds the connection — the
//! interface call made while the page is drawn may use the network (and still writes nothing) — and a plugin that
//! uses an interface may point at the tree of a plugin that implements it (a to-do list opens the item where its
//! source keeps it).

mod common;

use std::path::Path;

use common::*;
use onedesk_protocol::PROTOCOL_VERSION;
use serde_json::{json, Value};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

const HOLDER: &str = r#"
export default { activate(host) {
  host.actions.handle("get", async (ctx, input) => {
    const r = await ctx.host.network.request({ method: "GET", url: input.url });
    let wrote = "no";
    try { await ctx.host.storage.set("x", "1"); wrote = "yes"; } catch (e) { wrote = e.params && e.params.reason; }
    return { data: { status: r.status, body: r.body, wrote } };
  });
  host.trees.handle("things", { children: async () => ({ nodes: [{ key: "a", label: "A", expandable: false }] }), path: async (ctx, key) => [key] });
  host.pages.handle("thing", { async render() { return { view: [] }; } });
} };
"#;

const SHOWER: &str = r#"
export default { activate(host) {
  host.pages.handle("p", { async render(ctx) {
    if (!ctx.params["view.url"]) return { view: [] };
    const r = await ctx.host.interfaces.call("t.conn/1", "get", { url: ctx.params["view.url"] }, { plugin: "t.holder" });
    return { view: [
      { type: "text", id: "got", text: JSON.stringify(r.data) },
      { type: "table", id: "t", columns: [{ key: "a", label: "A" }], rows: [["a"], ["b"]], rowTargets: ["node:t.holder:things/a", "node:t.other:things/a"] }
    ] };
  } });
} };
"#;

fn package(root: &Path, id: &str, manifest: Value, main: &str) {
    let dir = root.join(id).join("0.1.0");
    std::fs::create_dir_all(&dir).unwrap();
    let mut m = json!({ "id": id, "version": "0.1.0", "apiVersion": "2", "name": id, "icon": "box", "main": "main.js" });
    m.as_object_mut().unwrap().extend(manifest.as_object().unwrap().clone());
    std::fs::write(dir.join("manifest.json"), serde_json::to_vec_pretty(&m).unwrap()).unwrap();
    std::fs::write(dir.join("main.js"), main).unwrap();
}

async fn tiny_server() -> u16 {
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = l.local_addr().unwrap().port();
    tokio::spawn(async move {
        loop {
            let Ok((mut s, _)) = l.accept().await else { break };
            tokio::spawn(async move {
                let mut buf = vec![0u8; 4096];
                let _ = s.read(&mut buf).await;
                let body = "hello from the other system";
                let _ = s.write_all(format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).as_bytes()).await;
            });
        }
    });
    port
}

#[cfg(feature = "network")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_page_shows_another_systems_data_through_the_plugin_that_holds_the_connection() {
    let port = tiny_server().await;
    let tmp = tempfile::tempdir().unwrap();
    let plugins = tmp.path().join("plugins");
    let tree = json!({ "trees": [{ "id": "things", "label": "t", "icon": "box", "source": "provided", "page": "thing" }], "pages": [{ "id": "thing" }] });
    let mut holder = json!({
        "requires": { "network": { "hosts": [format!("127.0.0.1:{port}")] } },
        "implements": { "t.conn/1": { "actions": ["get"] } },
        "exports": { "actions": ["get"] },
        "contributes": tree.clone()
    });
    holder["contributes"]["actions"] = json!([{ "id": "get", "label": "g", "output": "none" }]);
    package(&plugins, "t.holder", holder, HOLDER);
    // another plugin with a tree, implementing nothing the shower uses
    package(&plugins, "t.other", json!({ "contributes": tree }), HOLDER);
    package(
        &plugins,
        "t.shower",
        json!({ "uses": ["t.conn/1"], "contributes": {
            "kinds": [{ "id": "k", "label": "k", "icon": "box", "tree": "resources", "page": "p", "newName": "k" }],
            "pages": [{ "id": "p", "recompute": true }] } }),
        SHOWER,
    );
    let env = open_with(tmp, &plugins, test_config());
    let c = Client::in_proc(env.kernel.clone());
    c.ok("hello", json!({ "protocol": PROTOCOL_VERSION })).await;
    let id = c.ok("page.save", json!({ "target": "new:t.shower:k", "changes": { "name": "Shows" } })).await["page"]["resourceId"].as_str().unwrap().to_string();
    let url = format!("http://127.0.0.1:{port}/x");
    let page = c.ok("page.resolve", json!({ "target": format!("resource:{id}"), "context": { "params": { "view.url": url } } })).await;
    let got: Value = serde_json::from_str(page["view"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(got["status"], 200, "{got}");
    assert_eq!(got["body"], "hello from the other system");
    assert_eq!(got["wrote"], "pureCall", "a page call still writes nothing: {got}");
    // the implementer's tree may be pointed at; another plugin's may not
    assert_eq!(page["view"][1]["rowTargets"], json!(["node:t.holder:things/a", null]));
}

// A connector calls the connection that holds its sign-in; the connection asks the connector back how to sign in.
const CONNECTOR: &str = r#"
export default { activate(host) {
  host.actions.handle("describe", async (ctx) => {
    let wrote = "no";
    try { await ctx.host.storage.set("x", "1"); wrote = "yes"; } catch (e) { wrote = e.params && e.params.reason; }
    return { data: { header: "x-token", wrote } };
  });
  const ask = async (ctx) => (await ctx.host.interfaces.call("t.conn/1", "send", {}, { plugin: "t.conn" })).data;
  host.actions.handle("go", async (ctx) => ({ output: { type: "text", text: JSON.stringify(await ask(ctx)) } }));
  host.pages.handle("p", { async render(ctx) { return { view: [{ type: "text", id: "got", text: JSON.stringify(await ask(ctx)) }] }; } });
  host.trees.handle("things", { children: async () => ({ nodes: [] }), path: async (ctx, key) => [key] });
} };
"#;

const CONN: &str = r#"
export default { activate(host) {
  host.actions.handle("send", async (ctx) => {
    const d = await ctx.host.interfaces.call("t.connector/1", "describe", {}, { plugin: ctx.caller });
    return { data: d.data };
  });
} };
"#;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_call_back_into_a_plugin_on_the_chain_only_computes_and_a_node_page_is_asked_again() {
    let tmp = tempfile::tempdir().unwrap();
    let plugins = tmp.path().join("plugins");
    package(
        &plugins,
        "t.conn",
        json!({ "uses": ["t.connector/1"], "implements": { "t.conn/1": { "actions": ["send"] } }, "exports": { "actions": ["send"] },
                "contributes": { "actions": [{ "id": "send", "label": "s", "output": "none" }] } }),
        CONN,
    );
    package(
        &plugins,
        "t.connector",
        json!({ "uses": ["t.conn/1"], "implements": { "t.connector/1": { "actions": ["describe"] } }, "exports": { "actions": ["describe"] },
                "contributes": {
                    "actions": [{ "id": "describe", "label": "d", "output": "none" }, { "id": "go", "label": "g", "output": "text" }],
                    "trees": [{ "id": "things", "label": "t", "icon": "box", "source": "provided", "page": "p" }],
                    "pages": [{ "id": "p", "recompute": true }] } }),
        CONNECTOR,
    );
    let env = open_with(tmp, &plugins, test_config());
    let c = Client::in_proc(env.kernel.clone());
    c.ok("hello", json!({ "protocol": PROTOCOL_VERSION })).await;

    // drawing a page: connector → connection → connector again, which may read but not write
    let page = c.ok("page.resolve", json!({ "target": "node:t.connector:things/a" })).await;
    assert_eq!(page["recompute"], true, "a node page whose manifest asks to be recomputed is: {page}");
    let got: Value = serde_json::from_str(page["view"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(got, json!({ "header": "x-token", "wrote": "pureCall" }));

    // in a run the call back is a pure call too: the cycle writes nothing
    let id = c.ok("run.start", json!({ "action": "t.connector:go", "target": "core:none", "tabId": "t", "input": {} })).await;
    let mut r = Value::Null;
    for _ in 0..500 {
        r = c.ok("run.get", json!({ "id": id })).await;
        if r["status"] != "running" {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    assert_eq!(r["status"], "success", "{r}");
    let text = r["output"]["text"].as_str().unwrap_or_default();
    assert!(text.contains("pureCall"), "{r}");
}

// D565: one tree page drawing several sorts of node.
const DRAWER: &str = r#"
export default { activate(host) {
  host.trees.handle("t", {
    children: async () => ({ nodes: [
      { key: "list", label: "List", icon: "table", expandable: false },
      { key: "old", label: "Old page", icon: "external-link", expandable: false, external: "https://old.example.com/admin/x" },
      { key: "bad", label: "Bad", icon: "external-link", expandable: false, external: "javascript:alert(1)" }
    ] }),
    path: async (ctx, key) => [key],
  });
  host.pages.handle("p", {
    async render(ctx) { return { view: [], actions: ctx.node.key === "list" ? ["b"] : [] }; },
    async onEvent(ctx, event) {
      await ctx.host.ui.open("node:t.drawer:t/form", { params: { note: "from the row" } });
      return undefined;
    },
  });
  host.actions.handle("a", async () => ({ output: { type: "none" } }));
  host.actions.handle("b", async () => ({ output: { type: "none" } }));
} };
"#;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_node_opens_an_old_admin_page_shows_its_own_buttons_and_opens_a_form_filled_in() {
    let tmp = tempfile::tempdir().unwrap();
    let plugins = tmp.path().join("plugins");
    package(
        &plugins,
        "t.drawer",
        json!({ "contributes": {
            "trees": [{ "id": "t", "label": "t", "icon": "box", "source": "provided", "page": "p" }],
            "pages": [{ "id": "p", "actions": [
                { "id": "a", "role": "run", "action": "a", "label": "a", "icon": "box" },
                { "id": "b", "role": "run", "action": "b", "label": "b", "icon": "box" },
                { "id": "go", "role": "event", "label": "go", "icon": "box" }] }],
            "actions": [{ "id": "a", "label": "a", "output": "none" }, { "id": "b", "label": "b", "output": "none" }] } }),
        DRAWER,
    );
    let env = open_with(tmp, &plugins, test_config());
    let c = Client::in_proc(env.kernel.clone());
    c.ok("hello", json!({ "protocol": PROTOCOL_VERSION })).await;

    let kids = c.ok("tree.children", json!({ "tree": "t.drawer:t" })).await;
    let nodes = kids["nodes"].as_array().unwrap();
    assert_eq!(nodes[1]["external"], "https://old.example.com/admin/x");
    assert!(nodes[1].get("target").is_none() && nodes[1]["menu"] == json!([]), "a node with an address opens nothing else: {}", nodes[1]);
    assert!(nodes[2].get("external").is_none(), "only http(s): {}", nodes[2]);
    assert!(nodes[0].get("external").is_none() && nodes[0]["target"].is_string());

    let page = c.ok("page.resolve", json!({ "target": "node:t.drawer:t/list" })).await;
    let ids: Vec<&str> = page["actions"].as_array().unwrap().iter().map(|a| a["id"].as_str().unwrap()).collect();
    assert_eq!(ids, ["b"], "only the buttons this node shows: {page}");

    c.ok("page.event", json!({ "target": "node:t.drawer:t/list", "event": "go" })).await;
    let e = c.event(|e| e.topic == "ui" && e.payload.as_ref().is_some_and(|p| p["type"] == "open")).await;
    let p = e.payload.unwrap();
    assert_eq!(p["target"], "node:t.drawer:t/form");
    assert_eq!(p["params"], json!({ "note": "from the row" }));
}

// D576: D565 widened to resource pages — a page shows the buttons that fit its state, picked among its manifest's.
const FORMER: &str = r#"
export default { activate(host) {
  host.pages.handle("p", {
    async render(ctx) {
      if (ctx.params["view.all"]) return { view: [] };
      return { view: [], actions: ctx.params["view.open"] ? ["submit", "cancel", "made-up"] : ["open"] };
    },
  });
  host.actions.handle("submit", async () => ({ output: { type: "none" } }));
} };
"#;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_resource_page_shows_the_buttons_that_fit_its_state_and_only_its_own() {
    let tmp = tempfile::tempdir().unwrap();
    let plugins = tmp.path().join("plugins");
    package(
        &plugins,
        "t.former",
        json!({ "contributes": {
            "kinds": [{ "id": "k", "label": "k", "icon": "box", "tree": "resources", "page": "p", "fields": {} }],
            "pages": [{ "id": "p", "actions": [
                { "id": "open", "role": "event", "label": "open", "icon": "box" },
                { "id": "submit", "role": "save-run", "action": "submit", "label": "submit", "icon": "box" },
                { "id": "cancel", "role": "event", "label": "cancel", "icon": "box" },
                { "id": "save", "role": "save", "label": "save", "icon": "save" }] }],
            "actions": [{ "id": "submit", "label": "submit", "output": "none", "kinds": ["k"] }] } }),
        FORMER,
    );
    let env = open_with(tmp, &plugins, test_config());
    let c = Client::in_proc(env.kernel.clone());
    c.ok("hello", json!({ "protocol": PROTOCOL_VERSION })).await;
    let ids = |page: &Value| page["actions"].as_array().unwrap().iter().map(|a| a["id"].as_str().unwrap().to_string()).collect::<Vec<_>>();

    // Not saved yet: the same choice.
    let fresh = c.ok("page.resolve", json!({ "target": "new:t.former:k" })).await;
    assert_eq!(ids(&fresh), ["open"], "{fresh}");

    let saved = c.ok("page.save", json!({ "target": "new:t.former:k", "changes": { "name": "x" } })).await;
    let target = format!("resource:{}", saved["page"]["resourceId"].as_str().unwrap());
    let closed = c.ok("page.resolve", json!({ "target": target })).await;
    assert_eq!(ids(&closed), ["open"], "{closed}");
    let open = c.ok("page.resolve", json!({ "target": target, "context": { "params": { "view.open": "1" } } })).await;
    assert_eq!(ids(&open), ["submit", "cancel"], "an id the manifest does not declare shows nothing: {open}");
    // No `actions` from render: every button, as before.
    let all = c.ok("page.resolve", json!({ "target": target, "context": { "params": { "view.all": "1" } } })).await;
    assert_eq!(ids(&all), ["open", "submit", "cancel", "save"], "{all}");
}

// D795: an interface called directly from a page event the person clicked may keep notes in its own storage; nothing
// else, and nothing further down.
const CLERK: &str = r#"
export default { activate(host) {
  host.actions.handle("note", async (ctx) => {
    const tryIt = async (f) => { try { await f(); return "yes"; } catch (e) { return e.params && e.params.reason; } };
    const wrote = await tryIt(() => ctx.host.storage.set("entry", "kept"));
    const removed = await tryIt(() => ctx.host.storage.remove("nothing"));
    const created = await tryIt(() => ctx.host.resources.create({ kind: "t.asker:k", name: "x" }));
    const deeper = (await ctx.host.interfaces.call("t.deep/1", "deep", {}, { plugin: "t.deep" })).data;
    return { data: { wrote, removed, created, deeper, kept: await ctx.host.storage.get("entry") } };
  });
} };
"#;

const DEEP: &str = r#"
export default { activate(host) {
  host.actions.handle("deep", async (ctx) => {
    try { await ctx.host.storage.set("x", "1"); return { data: "yes" }; } catch (e) { return { data: e.params && e.params.reason }; }
  });
} };
"#;

const ASKER: &str = r#"
const note = async (ctx) => JSON.stringify((await ctx.host.interfaces.call("t.clerk/1", "note", {}, { plugin: "t.clerk" })).data);
export default { activate(host) {
  host.pages.handle("p", {
    async render(ctx) { return { view: [{ type: "text", id: "got", text: await note(ctx) }] }; },
    async onEvent(ctx) { return { message: await note(ctx) }; },
  });
} };
"#;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_interface_called_from_a_clicked_page_event_keeps_notes_in_its_own_storage_only() {
    let tmp = tempfile::tempdir().unwrap();
    let plugins = tmp.path().join("plugins");
    let action = |id: &str| json!([{ "id": id, "label": id, "output": "none" }]);
    package(&plugins, "t.deep", json!({ "implements": { "t.deep/1": { "actions": ["deep"] } }, "exports": { "actions": ["deep"] }, "contributes": { "actions": action("deep") } }), DEEP);
    package(
        &plugins,
        "t.clerk",
        json!({ "uses": ["t.deep/1"], "implements": { "t.clerk/1": { "actions": ["note"] } }, "exports": { "actions": ["note"] }, "contributes": { "actions": action("note") } }),
        CLERK,
    );
    package(
        &plugins,
        "t.asker",
        json!({ "uses": ["t.clerk/1"], "contributes": {
            "kinds": [{ "id": "k", "label": "k", "icon": "box", "tree": "resources", "page": "p", "newName": "k" }],
            "pages": [{ "id": "p" }] } }),
        ASKER,
    );
    let env = open_with(tmp, &plugins, test_config());
    let c = Client::in_proc(env.kernel.clone());
    c.ok("hello", json!({ "protocol": PROTOCOL_VERSION })).await;
    let id = c.ok("page.save", json!({ "target": "new:t.asker:k", "changes": { "name": "Asks" } })).await["page"]["resourceId"].as_str().unwrap().to_string();
    let target = format!("resource:{id}");

    // Drawing the page: only looking, so nothing is written.
    let page = c.ok("page.resolve", json!({ "target": target })).await;
    let drawn: Value = serde_json::from_str(page["view"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(drawn, json!({ "wrote": "pureCall", "removed": "pureCall", "created": "pureCall", "deeper": "pureCall", "kept": null }), "{page}");

    // Clicked: the clerk keeps its note; it still creates no resource; what it calls further down stays pure.
    let r = c.ok("page.event", json!({ "target": target, "event": "go" })).await;
    let clicked: Value = serde_json::from_str(r["message"].as_str().unwrap()).unwrap();
    assert_eq!(clicked, json!({ "wrote": "yes", "removed": "yes", "created": "pureCall", "deeper": "pureCall", "kept": "kept" }), "{r}");

    // Drawn again afterwards: the note reads back, and looking still writes nothing.
    let page = c.ok("page.resolve", json!({ "target": target })).await;
    let drawn: Value = serde_json::from_str(page["view"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(drawn["kept"], "kept");
    assert_eq!(drawn["wrote"], "pureCall");
}
