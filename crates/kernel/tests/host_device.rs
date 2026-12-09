//! D650 (voucher numbers §6): `host.device()` → `{ id, name }` — which copy of the workspace this is (its writer,
//! 本库号) and this computer's name. A read: no permission beyond reading resources, and pure calls (a page being
//! drawn) may make it. Two workspaces differ; the same one opened again does not.

mod common;

use std::path::Path;

use common::*;
use onedesk_protocol::PROTOCOL_VERSION;
use serde_json::{json, Value};

const SHOWER: &str = r#"
export default { activate(host) {
  host.trees.handle("things", { children: async () => ({ nodes: [] }), path: async (ctx, key) => [key] });
  host.pages.handle("p", { async render(ctx) {
    let got;
    try { got = await ctx.host.device(); } catch (e) { got = { error: e.code, params: e.params }; }
    return { view: [{ type: "text", id: "got", text: JSON.stringify(got) }] };
  } });
} };
"#;

fn package(root: &Path, id: &str, resources: bool) {
    let dir = root.join(id).join("0.1.0");
    std::fs::create_dir_all(&dir).unwrap();
    let m = json!({ "id": id, "version": "0.1.0", "apiVersion": "2", "name": id, "icon": "box", "main": "main.js",
                    "requires": { "resources": resources },
                    "contributes": { "trees": [{ "id": "things", "label": "t", "icon": "box", "source": "provided", "page": "p" }], "pages": [{ "id": "p" }] } });
    std::fs::write(dir.join("manifest.json"), serde_json::to_vec_pretty(&m).unwrap()).unwrap();
    std::fs::write(dir.join("main.js"), SHOWER).unwrap();
}

async fn device(env: &Env, plugin: &str) -> Value {
    let c = Client::in_proc(env.kernel.clone());
    c.ok("hello", json!({ "protocol": PROTOCOL_VERSION })).await;
    let page = c.ok("page.resolve", json!({ "target": format!("node:{plugin}:things/a") })).await;
    serde_json::from_str(page["view"][0]["text"].as_str().unwrap()).unwrap()
}

fn plugins(tmp: &Path) -> std::path::PathBuf {
    let root = tmp.join("plugins");
    package(&root, "t.reader", true);
    package(&root, "t.blind", false);
    root
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn each_copy_has_its_own_id_kept_across_openings_and_a_page_may_read_it() {
    let (a, b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (pa, pb) = (plugins(a.path()), plugins(b.path()));
    let ea = open_with(a, &pa, test_config());
    let eb = open_with(b, &pb, test_config());
    let da = device(&ea, "t.reader").await;
    let db = device(&eb, "t.reader").await;
    let ida = da["id"].as_str().unwrap_or_default().to_string();
    assert!(!ida.is_empty(), "a pure call (a page being drawn) reads it: {da}");
    assert_ne!(Some(ida.as_str()), db["id"].as_str(), "two workspaces are two copies");
    // No person here: no name (the plugin shows its own word for "this computer").
    assert!(da["name"].is_null(), "{da}");
    assert_eq!(da.as_object().unwrap().len(), 2, "only id and name: {da}");
    // A plugin that does not read resources does not get it.
    let blind = device(&ea, "t.blind").await;
    assert_eq!(blind["params"]["reason"], "notRequested", "{blind}");

    // The same workspace opened again is the same copy.
    let tmp = ea.tmp;
    ea.kernel.shutdown();
    drop(ea.kernel);
    let again = open_with(tmp, &pa, test_config());
    assert_eq!(device(&again, "t.reader").await["id"].as_str(), Some(ida.as_str()));
}
