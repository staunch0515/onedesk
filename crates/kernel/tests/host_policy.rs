#![cfg_attr(not(feature = "desktop"), allow(dead_code, unused_imports, unused_variables))]
//! Stage 4.5 §7.3: the policy of a multi-person host, given to the worker at its start. With it a plugin cannot run
//! programs, its one folder is the person's files folder, and nobody can grant it another one.

mod common;

use std::path::Path;
use std::time::Duration;

use common::*;
use onedesk_kernel::HostPolicy;
use serde_json::{json, Value};

const MAIN: &str = r#"
export default { activate(host) {
  host.pages.handle("p", { async render() { return { view: [] }; } });
  host.actions.handle("call", async (ctx, input) => {
    const [cap, op] = String(input.method).split(".");
    let out;
    try { const r = await ctx.host[cap][op](...(input.args || [])); out = { ok: r === undefined ? null : r }; }
    catch (e) { out = { error: e.code || String(e), params: e.params || {} }; }
    return { output: { type: "text", text: JSON.stringify(out) } };
  });
} };
"#;

fn manifest() -> Value {
    json!({
        "requires": { "files": true, "programs": [{ "name": "echo", "source": "system" }] },
        "contributes": {
            "kinds": [{ "id": "k", "label": "k", "icon": "box", "tree": "resources", "page": "p", "newName": "k" }],
            "pages": [{ "id": "p" }],
            "actions": [{ "id": "call", "label": "a", "output": "text" }]
        }
    })
}

fn package(root: &Path) {
    let dir = root.join("test.pol").join("0.1.0");
    std::fs::create_dir_all(&dir).unwrap();
    let mut m = json!({ "id": "test.pol", "version": "0.1.0", "apiVersion": "2", "name": "n", "icon": "box", "main": "main.js" });
    for (k, v) in manifest().as_object().unwrap() {
        m[k] = v.clone();
    }
    std::fs::write(dir.join("manifest.json"), serde_json::to_vec_pretty(&m).unwrap()).unwrap();
    std::fs::write(dir.join("main.js"), MAIN).unwrap();
}

async fn call(c: &Client, method: &str, args: Value) -> Value {
    let id = c.ok("run.start", json!({ "action": "test.pol:call", "target": "core:none", "tabId": "t", "input": { "method": method, "args": args } })).await;
    let id = id.as_str().unwrap().to_string();
    for _ in 0..500 {
        let r = c.ok("run.get", json!({ "id": id })).await;
        if r["status"] != "running" {
            assert_eq!(r["status"], "success", "{r}");
            return serde_json::from_str(r["output"]["text"].as_str().unwrap()).unwrap();
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("run did not end");
}

#[cfg(all(feature = "process", feature = "files"))]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn on_a_host_plugins_run_no_programs_and_use_only_the_files_folder() {
    let tmp = tempfile::tempdir().unwrap();
    let plugins = tmp.path().join("plugins");
    package(&plugins);
    let files = tmp.path().join("person-files");
    let elsewhere = tmp.path().join("elsewhere");
    std::fs::create_dir_all(&files).unwrap();
    std::fs::create_dir_all(&elsewhere).unwrap();
    let files = std::fs::canonicalize(&files).unwrap();
    let elsewhere = std::fs::canonicalize(&elsewhere).unwrap();
    let mut cfg = test_config();
    cfg.policy = HostPolicy { no_process: true, files_only: Some(files.clone()), ..HostPolicy::default() };
    let env = open_with(tmp, &plugins, cfg);
    let c = Client::in_proc(env.kernel.clone());
    c.hello().await;

    // No programs, even a declared one.
    let r = call(&c, "process.run", json!([{ "program": "echo", "args": ["hi"] }])).await;
    assert_eq!(r["error"], "unsupported", "{r}");
    let r = call(&c, "transfer.capture", json!([{ "program": "echo", "args": ["hi"], "to": "out.txt" }])).await;
    assert_eq!(r["error"], "unsupported", "{r}");
    // The files folder is the one folder, without anyone granting it.
    let roots = call(&c, "files.roots", json!([])).await;
    assert!(roots["ok"].to_string().contains(&files.display().to_string()), "{roots}");
    let inside = files.join("a.txt").display().to_string();
    let w = call(&c, "files.writeText", json!([inside, "hello"])).await;
    assert!(w.get("error").is_none(), "{w}");
    assert_eq!(std::fs::read_to_string(files.join("a.txt")).unwrap(), "hello");
    let outside = call(&c, "files.writeText", json!([elsewhere.join("x.txt").display().to_string(), "no"])).await;
    assert_eq!(outside["error"], "denied", "{outside}");
    assert!(!elsewhere.join("x.txt").exists());
    // Nobody can give it another folder: not the person, not the plugin.
    let e = c.call("plugin.grantFolder", json!({ "plugin": "test.pol", "path": elsewhere.display().to_string() })).await.unwrap_err();
    assert_eq!(serde_json::to_value(e.code).unwrap(), "denied", "{e:?}");
    let r = call(&c, "files.addRoot", json!([elsewhere.display().to_string()])).await;
    assert_eq!((r["error"].as_str(), r["params"]["reason"].as_str()), (Some("denied"), Some("hostPolicy")), "{r}");
}

#[cfg(all(feature = "process", feature = "files"))]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn without_the_policy_nothing_changes() {
    let tmp = tempfile::tempdir().unwrap();
    let plugins = tmp.path().join("plugins");
    package(&plugins);
    let other = tmp.path().join("other");
    std::fs::create_dir_all(&other).unwrap();
    let other = std::fs::canonicalize(&other).unwrap();
    let env = open_with(tmp, &plugins, test_config());
    let c = Client::in_proc(env.kernel.clone());
    c.hello().await;
    let r = call(&c, "process.run", json!([{ "program": "echo", "args": ["hi"] }])).await;
    assert_eq!(r["ok"]["stdout"], "hi\n", "{r}");
    c.ok("plugin.grantFolder", json!({ "plugin": "test.pol", "path": other.display().to_string() })).await;
    assert!(call(&c, "files.roots", json!([])).await["ok"].to_string().contains(&other.display().to_string()));
}
