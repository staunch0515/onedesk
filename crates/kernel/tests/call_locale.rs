//! Stage 6 (D591): what a plugin says is in the interface language even when it was not asked by a page directly — a
//! plugin called by another one (`interfaces.call`) gets the caller's language, and an event handler (nobody's page)
//! gets the workspace's `ui.language`, so the pages it makes unasked (a new book's cover) are named in it.

mod common;

use std::path::Path;
use std::time::Duration;

use common::*;
use onedesk_protocol::PROTOCOL_VERSION;
use serde_json::{json, Value};

const TELLER: &str = r#"
export default { activate(host) {
  host.actions.handle("say", async (ctx) => ({ data: { locale: ctx.locale || null, word: ctx.t("leaf.new")[ctx.locale] } }));
  host.pages.handle("p", { async render() { return { view: [] }; } });
  host.events.on("resource.changed", async (ctx, e) => {
    if (e && e.change === "created" && e.kind === "t.teller:box") await ctx.host.resources.create({ kind: "leaf", parent: e.id });
  });
} };
"#;

const ASKER: &str = r#"
export default { activate(host) {
  host.pages.handle("p", { async render(ctx) {
    const r = await ctx.host.interfaces.call("t.say/1", "say", {}, { plugin: "t.teller" });
    return { view: [{ type: "text", id: "got", text: JSON.stringify(r.data) }] };
  } });
} };
"#;

fn package(root: &Path, id: &str, manifest: Value, main: &str, locales: &[(&str, Value)]) {
    let dir = root.join(id).join("0.1.0");
    std::fs::create_dir_all(dir.join("locales")).unwrap();
    let mut m = json!({ "id": id, "version": "0.1.0", "apiVersion": "2", "name": id, "icon": "box", "main": "main.js" });
    m.as_object_mut().unwrap().extend(manifest.as_object().unwrap().clone());
    if !locales.is_empty() {
        m["contributes"]["locales"] = locales.iter().map(|(l, _)| (l.to_string(), json!(format!("locales/{l}.json")))).collect::<serde_json::Map<_, _>>().into();
        for (l, t) in locales {
            std::fs::write(dir.join("locales").join(format!("{l}.json")), serde_json::to_vec(t).unwrap()).unwrap();
        }
    }
    std::fs::write(dir.join("manifest.json"), serde_json::to_vec_pretty(&m).unwrap()).unwrap();
    std::fs::write(dir.join("main.js"), main).unwrap();
}

fn world(tmp: &Path) -> std::path::PathBuf {
    let plugins = tmp.join("plugins");
    package(
        &plugins,
        "t.teller",
        json!({
            "implements": { "t.say/1": { "actions": ["say"] } },
            "exports": { "actions": ["say"] },
            "contributes": {
                "actions": [{ "id": "say", "label": "say", "output": "none" }],
                "kinds": [
                    { "id": "box", "label": "box", "icon": "box", "tree": "resources", "page": "p", "accepts": ["leaf"] },
                    { "id": "leaf", "label": "leaf", "icon": "box", "tree": "resources", "page": "p", "newName": "leaf.new" }
                ],
                "pages": [{ "id": "p" }],
                "events": ["resource.changed"]
            }
        }),
        TELLER,
        &[("en-US", json!({ "leaf.new": "Leaf" })), ("zh-CN", json!({ "leaf.new": "叶子" })), ("ja-JP", json!({ "leaf.new": "葉" }))],
    );
    package(
        &plugins,
        "t.asker",
        json!({ "uses": ["t.say/1"], "contributes": {
            "kinds": [{ "id": "k", "label": "k", "icon": "box", "tree": "resources", "page": "p", "newName": "k" }],
            "pages": [{ "id": "p", "recompute": true }] } }),
        ASKER,
        &[],
    );
    plugins
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_called_plugin_speaks_the_callers_language_and_an_event_handler_the_workspaces() {
    let tmp = tempfile::tempdir().unwrap();
    let plugins = world(tmp.path());
    let env = open_with(tmp, &plugins, test_config());
    let c = Client::in_proc(env.kernel.clone());
    c.ok("hello", json!({ "protocol": PROTOCOL_VERSION })).await;
    let id = c.ok("page.save", json!({ "target": "new:t.asker:k", "changes": { "name": "Asks" } })).await["page"]["resourceId"].as_str().unwrap().to_string();
    let got = |page: Value| -> Value { serde_json::from_str(page["view"][0]["text"].as_str().unwrap()).unwrap() };

    // The page is drawn in Chinese: the plugin it asks answers in Chinese.
    let page = c.ok("page.resolve", json!({ "target": format!("resource:{id}"), "context": { "locale": "zh-CN" } })).await;
    assert_eq!(got(page), json!({ "locale": "zh-CN", "word": "叶子" }));

    // No language with the call: the workspace's.
    c.ok("workspace.setConfig", json!({ "name": "ui.language", "value": "ja-JP" })).await;
    let page = c.ok("page.resolve", json!({ "target": format!("resource:{id}") })).await;
    assert_eq!(got(page)["locale"], "ja-JP");

    // An event handler makes a page without a name: it is named in the workspace's language.
    c.ok("workspace.setConfig", json!({ "name": "ui.language", "value": "zh-CN" })).await;
    let bx = c.ok("page.save", json!({ "target": "new:t.teller:box", "changes": { "name": "B" } })).await["page"]["resourceId"].as_str().unwrap().to_string();
    let mut names = vec![];
    for _ in 0..100 {
        names = c.ok("tree.children", json!({ "tree": "resources", "parent": bx })).await["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|n| n["label"].as_str().unwrap().to_string())
            .collect::<Vec<_>>();
        if !names.is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(names, vec!["叶子".to_string()]);
}
