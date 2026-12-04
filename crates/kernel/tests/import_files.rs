#![cfg(feature = "files")]
//! Stage 6 §13 (D585, D586): what a plugin that builds something from a folder may do.
//! - `host.files.importBlob(path)`: a file in a granted folder stored; the plugin gets its number, never its content;
//!   nothing outside the granted folders; nothing the kernel does not take as an image or a document; only in a run.
//! - `host.resources.create({ kind: "core:group", parent })`: a group only inside a resource of the plugin's own kind
//!   (or inside a group that is), never inside another plugin's.
//!
//! Two generic test plugins (the kernel knows no book and no import). Temporary folders only.

mod common;

use std::path::{Path, PathBuf};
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
    host.actions.handle("call", async (ctx, input) => ({ output: { type: "text", text: JSON.stringify(await call(ctx, input.method, input.args)) } }));
    host.commands.handle("probe", async (ctx, context) => {
      const a = (context && context.args) || {};
      return [{ type: "copy", text: JSON.stringify(await call(ctx, a.method, a.args || [])) }];
    });
  },
};
"#;

/// A PNG's start: the signature and its header (3 × 2 pixels), enough for the kernel to know it.
fn png() -> Vec<u8> {
    let mut b = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR".to_vec();
    b.extend_from_slice(&3u32.to_be_bytes());
    b.extend_from_slice(&2u32.to_be_bytes());
    b.extend_from_slice(&[8, 6, 0, 0, 0, 0, 0, 0, 0]);
    b
}

fn plugin(root: &Path, id: &str, requires: Value) {
    let pkg = root.join(id).join("0.1.0");
    std::fs::create_dir_all(&pkg).unwrap();
    let k = |kid: &str, extra: Value| {
        let mut v = json!({ "id": kid, "label": kid, "icon": "box", "tree": "resources", "draggable": true, "accepts": ["*"] });
        v.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        v
    };
    let m = json!({ "id": id, "version": "0.1.0", "apiVersion": "2", "name": "n", "icon": "box", "main": "main.js",
        "requires": requires,
        "contributes": {
            "kinds": [k("shelf", json!({})), k("page", json!({ "accepts": [], "defaults": { "text": "" }, "fields": { "text": { "type": "longtext", "refs": true } } }))],
            "actions": [{ "id": "call", "label": "c", "output": "text" }],
            "commands": [{ "id": "probe", "label": "probe", "icon": "box" }]
        } });
    std::fs::write(pkg.join("manifest.json"), serde_json::to_vec_pretty(&m).unwrap()).unwrap();
    std::fs::write(pkg.join("main.js"), MAIN).unwrap();
}

struct World {
    _env: Env,
    c: Client,
    grant: PathBuf,
    outside: PathBuf,
}

async fn world() -> World {
    let tmp = tempfile::tempdir().unwrap();
    let base = std::fs::canonicalize(tmp.path()).unwrap();
    let root = plugins_with(&base, &[]);
    plugin(&root, "test.imp", json!({ "files": true, "contents": true, "resources": true }));
    plugin(&root, "test.other", json!({ "resources": true }));
    let grant = base.join("grant");
    let outside = base.join("outside");
    std::fs::create_dir_all(&grant).unwrap();
    std::fs::create_dir_all(&outside).unwrap();
    let mut cfg = config_for(&root);
    cfg.action_timeout = Duration::from_secs(20);
    let env = open_with(tmp, &root, cfg);
    let c = Client::in_proc(env.kernel.clone());
    c.hello().await;
    c.ok("plugin.grantFolder", json!({ "plugin": "test.imp", "path": grant.display().to_string() })).await;
    World { _env: env, c, grant, outside }
}

impl World {
    /// `method(args)` called in a run of `plugin`'s action.
    async fn call(&self, plugin: &str, method: &str, args: Value) -> Value {
        let p = json!({ "action": format!("{plugin}:call"), "target": "core:none", "tabId": "t", "input": { "method": method, "args": args } });
        let id = self.c.ok("run.start", p).await;
        for _ in 0..500 {
            let r = self.c.ok("run.get", json!({ "id": id })).await;
            if r["status"] != "running" {
                assert_eq!(r["status"], "success", "{r}");
                return serde_json::from_str(r["output"]["text"].as_str().unwrap()).unwrap();
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        panic!("run did not end");
    }

    async fn save(&self, target: &str, changes: Value) -> String {
        self.c.ok("page.save", json!({ "target": target, "changes": changes })).await["page"]["resourceId"].as_str().unwrap().to_string()
    }
}

fn reason(v: &Value) -> (Option<&str>, Option<&str>) {
    (v["error"].as_str(), v["params"]["reason"].as_str())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_file_in_a_granted_folder_is_stored_and_only_its_number_comes_back() {
    let w = world().await;
    let pic = w.grant.join("map.png");
    std::fs::write(&pic, png()).unwrap();

    let got = w.call("test.imp", "files.importBlob", json!([pic.display().to_string()])).await;
    let info = got["ok"].clone();
    let blob = info["blob"].as_str().unwrap_or_else(|| panic!("{got}")).to_string();
    assert_eq!(blob.len(), 64);
    assert_eq!((info["type"].as_str(), info["width"].as_u64(), info["height"].as_u64()), (Some("image/png"), Some(3), Some(2)));
    assert_eq!(info["size"].as_u64(), Some(png().len() as u64));
    // Number, type, size and pixels: nothing of the content.
    let mut keys: Vec<&str> = info.as_object().unwrap().keys().map(String::as_str).collect();
    keys.sort();
    assert_eq!(keys, ["blob", "height", "size", "type", "width"]);

    // The number goes into a page; the page then uses the stored file.
    let shelf = w.save("new:test.imp:shelf", json!({ "name": "Notes" })).await;
    let page = w
        .call("test.imp", "resources.create", json!([{ "kind": "page", "parent": shelf, "name": "Map", "body": { "text": format!("![map](blob:{blob})") } }]))
        .await;
    assert!(page["ok"]["id"].is_string(), "{page}");
    let read = w.c.ok("blob.read", json!({ "blob": blob, "resource": page["ok"]["id"] })).await;
    assert!(read.is_object() || read.is_string(), "{read}");

    // The same file again: the same number.
    let again = w.call("test.imp", "files.importBlob", json!([pic.display().to_string()])).await;
    assert_eq!(again["ok"]["blob"].as_str(), Some(blob.as_str()));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn outside_the_granted_folders_an_unknown_type_or_outside_a_run_is_refused() {
    let w = world().await;
    // Outside every granted folder (and through `..`).
    let out = w.outside.join("secret.png");
    std::fs::write(&out, png()).unwrap();
    let no = w.call("test.imp", "files.importBlob", json!([out.display().to_string()])).await;
    assert_eq!(no["error"], "denied", "{no}");
    let sneaky = format!("{}/../outside/secret.png", w.grant.display());
    let no = w.call("test.imp", "files.importBlob", json!([sneaky])).await;
    assert_eq!(no["error"], "denied", "{no}");

    // A type the kernel does not take (a program, an HTML page): refused, nothing stored.
    let exe = w.grant.join("tool.bin");
    std::fs::write(&exe, b"\x7fELF\x02\x01\x01\0\0\0binary").unwrap();
    let no = w.call("test.imp", "files.importBlob", json!([exe.display().to_string()])).await;
    assert_eq!(reason(&no), (Some("invalid"), Some("notAnImage")), "{no}");
    let html = w.grant.join("page.html");
    std::fs::write(&html, "<html><script>x()</script></html>").unwrap();
    let no = w.call("test.imp", "files.importBlob", json!([html.display().to_string()])).await;
    assert_eq!(reason(&no), (Some("invalid"), Some("notAnImage")), "{no}");

    // Not in a run (a command): refused.
    let pic = w.grant.join("ok.png");
    std::fs::write(&pic, png()).unwrap();
    let r = w.c.ok("command.execute", json!({ "id": "test.imp:probe", "context": { "args": { "method": "files.importBlob", "args": [pic.display().to_string()] } } })).await;
    let text = r.as_array().and_then(|a| a.iter().find(|x| x["type"] == "copy")).and_then(|x| x["text"].as_str()).unwrap().to_string();
    let no: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(reason(&no), (Some("denied"), Some("notInRun")), "{no}");

    // A plugin without `files` and `contents`: refused.
    let no = w.call("test.other", "files.importBlob", json!([pic.display().to_string()])).await;
    assert_eq!(reason(&no), (Some("denied"), Some("notRequested")), "{no}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_group_only_inside_a_resource_of_the_plugins_own_kind() {
    let w = world().await;
    let mine = w.save("new:test.imp:shelf", json!({ "name": "Mine" })).await;
    let theirs = w.save("new:test.other:shelf", json!({ "name": "Theirs" })).await;

    // Inside its own: a chapter, and a chapter in that chapter, and a page in it.
    let ch = w.call("test.imp", "resources.create", json!([{ "kind": "core:group", "parent": mine, "name": "Chapter 1" }])).await;
    let ch = ch["ok"]["id"].as_str().unwrap_or_else(|| panic!("{ch}")).to_string();
    let sub = w.call("test.imp", "resources.create", json!([{ "kind": "core:group", "parent": ch, "name": "Part a" }])).await;
    let sub = sub["ok"]["id"].as_str().unwrap_or_else(|| panic!("{sub}")).to_string();
    let page = w.call("test.imp", "resources.create", json!([{ "kind": "page", "parent": sub, "name": "P" }])).await;
    assert!(page["ok"]["id"].is_string(), "{page}");
    let tree = w.call("test.imp", "resources.tree", json!([mine])).await;
    let names: Vec<&str> = tree["ok"]["nodes"].as_array().unwrap().iter().map(|n| n["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["Chapter 1", "Part a", "P"]);

    // Inside another plugin's resource, or a group of the user's at the top, or nowhere: refused.
    let no = w.call("test.imp", "resources.create", json!([{ "kind": "core:group", "parent": theirs, "name": "X" }])).await;
    assert_eq!(reason(&no), (Some("denied"), Some("foreignKind")), "{no}");
    let users = w.c.ok("tree.createGroup", json!({ "tree": "resources", "name": "Mine too" })).await;
    let users = users["key"].as_str().or(users["id"].as_str()).unwrap().to_string();
    let no = w.call("test.imp", "resources.create", json!([{ "kind": "core:group", "parent": users, "name": "X" }])).await;
    assert_eq!(reason(&no), (Some("denied"), Some("foreignKind")), "{no}");
    let no = w.call("test.imp", "resources.create", json!([{ "kind": "core:group", "name": "X" }])).await;
    assert_eq!(reason(&no), (Some("denied"), Some("foreignKind")), "{no}");
    // The other plugin cannot put one in this plugin's resource either.
    let no = w.call("test.other", "resources.create", json!([{ "kind": "core:group", "parent": ch, "name": "X" }])).await;
    assert_eq!(reason(&no), (Some("denied"), Some("foreignKind")), "{no}");

    // Its own resource goes to the recycle bin with the groups in it (a half-made book taken back), and the other
    // plugin cannot remove those groups by themselves.
    let no = w.call("test.other", "resources.remove", json!([ch])).await;
    assert_eq!(no["error"], "denied", "{no}");
    let gone = w.call("test.imp", "resources.remove", json!([mine])).await;
    assert!(gone.get("error").is_none(), "{gone}");
    let left = w.call("test.imp", "resources.get", json!([sub])).await;
    assert!(left["ok"].is_null() || left["ok"]["deletedAt"].is_number(), "{left}");
}
