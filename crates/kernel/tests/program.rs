//! D487 §37 (docs/redesign/book.md, K20, K21): a set of files checked as a plugin and built into a signed package, and a
//! set of files run in an empty sandbox — through the host interface, by a generic test plugin (the kernel knows no
//! program book). Temporary folders and an in-memory keychain only.
#![cfg(feature = "plugin-dev")]

mod common;

use std::path::{Path, PathBuf};

use common::*;
use onedesk_kernel::pluginbuild;
use serde_json::{json, Value};

const MAIN: &str = r#"
async function probe(ctx, context) {
  const a = (context && context.args) || {};
  const [cap, op] = String(a.method).split(".");
  try {
    const r = await ctx.host[cap][op](...(a.args || []));
    return [{ type: "copy", text: JSON.stringify({ ok: r === undefined ? null : r }) }];
  } catch (e) {
    return [{ type: "copy", text: JSON.stringify({ error: e.code || String(e), params: e.params || {} }) }];
  }
}
export default { activate(host) { host.commands.handle("probe", probe); } };
"#;

/// Two plugins: `test.prog` may run code and write files; `test.plain` asked for neither.
fn plugins(dir: &Path) -> PathBuf {
    let root = plugins_with(dir, &[]);
    for (id, requires) in [("test.prog", json!({ "files": true, "code": true })), ("test.plain", json!({}))] {
        let pkg = root.join(id).join("0.1.0");
        std::fs::create_dir_all(&pkg).unwrap();
        let m = json!({ "id": id, "version": "0.1.0", "apiVersion": "2", "name": "n", "icon": "box", "main": "main.js", "requires": requires,
            "contributes": { "commands": [{ "id": "probe", "label": "probe", "icon": "box" }] } });
        std::fs::write(pkg.join("manifest.json"), serde_json::to_vec_pretty(&m).unwrap()).unwrap();
        std::fs::write(pkg.join("main.js"), MAIN).unwrap();
    }
    root
}

fn files() -> Value {
    json!({
        "manifest.json": serde_json::to_string_pretty(&json!({ "id": "org.example.convert", "version": "0.1.0", "apiVersion": "2", "name": "plugin.name", "icon": "ruler", "main": "main.js",
            "contributes": { "locales": { "en-US": "locales/en-US.json", "zh-CN": "locales/zh-CN.json" } } })).unwrap(),
        "main.js": "import { convert } from './lib/convert.js';\nexport default { activate() {} };\nexport const cm = (m) => convert(m);\n",
        "lib/convert.js": "export const convert = (m) => m * 100;\n",
        "locales/en-US.json": "{\"plugin.name\":\"Convert\"}",
        "locales/zh-CN.json": "{\"plugin.name\":\"单位换算\"}",
    })
}

#[tokio::test]
async fn files_checked_as_a_plugin_and_built_into_a_signed_reproducible_package() {
    let tmp = tempfile::tempdir().unwrap();
    let root = plugins(tmp.path());
    let env = open_with(tempfile::tempdir().unwrap(), &root, config_for(&root));
    let c = Client::in_proc(env.kernel.clone());
    c.hello().await;
    let out = env.path().join("out");
    std::fs::create_dir_all(&out).unwrap();
    c.ok("plugin.grantFolder", json!({ "plugin": "test.prog", "path": out.display().to_string() })).await;

    // The check: what installing says, plus the files' own (anyone may ask; it only computes).
    let r = c.probe("test.plain", "plugins.check", json!([files()])).await;
    assert_eq!(r["ok"], json!({ "ok": true, "id": "org.example.convert", "version": "0.1.0", "problems": [] }), "{r}");
    let mut bad = files();
    bad["manifest.json"] = json!(bad["manifest.json"].as_str().unwrap().replace("\"0.1.0\"", "\"one\""));
    bad.as_object_mut().unwrap().remove("main.js");
    let r = c.probe("test.plain", "plugins.check", json!([bad])).await;
    assert_eq!(r["ok"]["problems"][0]["code"], "badVersion", "the same reason code as installing: {r}");
    let mut missing = files();
    missing["locales/zh-CN.json"] = json!("{}");
    let r = c.probe("test.plain", "plugins.check", json!([missing])).await;
    assert_eq!(r["ok"]["problems"], json!([{ "file": "locales/zh-CN.json", "field": "plugin.name", "code": "missingKey" }]));

    // Building: not without an identity; not for a plugin that did not ask for files; not outside its folders.
    let path = out.join("org.example.convert-0.1.0.odplugin").display().to_string();
    let r = c.probe("test.prog", "plugins.build", json!([files(), { "path": path }])).await;
    assert_eq!(r["params"]["reason"], "noIdentity", "{r}");
    c.ok("app.identityCreate", json!({ "name": "Zhang" })).await;
    let r = c.probe("test.plain", "plugins.build", json!([files(), { "path": path }])).await;
    assert_eq!(r["params"]["reason"], "notRequested", "{r}");
    let elsewhere = env.path().join("x.odplugin").display().to_string();
    let r = c.probe("test.prog", "plugins.build", json!([files(), { "path": elsewhere }])).await;
    assert!(r["error"].is_string(), "outside the granted folders: {r}");
    let r = c.probe("test.prog", "plugins.build", json!([missing, { "path": path }])).await;
    assert_eq!(r["params"]["reason"], "badPlugin", "{r}");

    let r = c.probe("test.prog", "plugins.build", json!([files(), { "path": path }])).await;
    assert_eq!(r["ok"]["id"], "org.example.convert", "{r}");
    let first = std::fs::read(&path).unwrap();
    assert_eq!(r["ok"]["bytes"], first.len());
    // The same files give the same files (stage 2: the signature says when it was signed, so it alone differs).
    let again = out.join("again.odplugin").display().to_string();
    c.probe("test.prog", "plugins.build", json!([files(), { "path": again }])).await;
    let strip = |b: &[u8]| -> Vec<(String, Vec<u8>)> {
        onedesk_formats::zip::read(b, &onedesk_formats::zip::Limits::plugin(1 << 20)).unwrap().into_iter().filter(|e| e.name != "signature.json").map(|e| (e.name, e.data)).collect()
    };
    assert_eq!(strip(&std::fs::read(&again).unwrap()), strip(&first));

    // Inside: the files in order and the signature, which checks against the publisher's key.
    let entries: Vec<(String, Vec<u8>)> = onedesk_formats::zip::read(&first, &onedesk_formats::zip::Limits::plugin(1 << 20)).unwrap().into_iter().map(|e| (e.name, e.data)).collect();
    let names: Vec<&str> = entries.iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(names, ["lib/convert.js", "locales/en-US.json", "locales/zh-CN.json", "main.js", "manifest.json", "signature.json"]);
    let sig: Value = serde_json::from_slice(&entries[5].1).unwrap();
    assert_eq!((sig["publisher"].as_str(), sig["format"].as_u64()), (Some("Zhang"), Some(2)));
    // Stage 2: signed by this device for its person; the publisher is the person's root.
    let me = c.ok("app.identity", json!({})).await;
    let signing = onedesk_formats::plugin::verify_files(&entries);
    assert!(matches!(&signing, onedesk_formats::Signing::Valid { fingerprint, by: Some(_), .. } if fingerprint.as_str() == me["person"]["fingerprint"].as_str().unwrap()), "{signing:?}");
    let mut changed = entries.clone();
    changed[3].1 = b"changed".to_vec();
    assert!(!matches!(onedesk_formats::plugin::verify_files(&changed), onedesk_formats::Signing::Valid { .. }));

    // The package installs like any (the main process unpacks it; here: the same check on its files).
    let (idv, problems) = pluginbuild::check_files(&entries.iter().map(|(n, b)| (n.clone(), String::from_utf8(b.clone()).unwrap())).collect());
    assert_eq!((idv.unwrap().0, problems), ("org.example.convert".to_string(), vec![]));
}

#[tokio::test]
async fn files_run_in_an_empty_sandbox_only_for_a_plugin_that_asked() {
    let tmp = tempfile::tempdir().unwrap();
    let root = plugins(tmp.path());
    let env = open_with(tempfile::tempdir().unwrap(), &root, config_for(&root));
    let c = Client::in_proc(env.kernel.clone());
    c.hello().await;
    let mut f = files();
    f.as_object_mut().unwrap().retain(|k, _| k.ends_with(".js"));
    f["entry.js"] = json!("import { cm } from './main.js';\nexport function run(x) { return { cm: cm(x.m), host: typeof host, console: typeof console }; }\nexport function bad() {\n  null.x;\n}\n");
    let r = c.probe("test.prog", "code.run", json!([{ "files": f, "entry": "entry.js", "call": "run", "input": { "m": 3 } }])).await;
    assert_eq!(r["ok"], json!({ "ok": true, "value": { "cm": 300, "host": "undefined", "console": "undefined" } }), "{r}");
    let r = c.probe("test.prog", "code.run", json!([{ "files": f, "entry": "entry.js", "call": "bad" }])).await;
    assert_eq!((r["ok"]["ok"].clone(), r["ok"]["error"]["file"].clone(), r["ok"]["error"]["line"].clone()), (json!(false), json!("entry.js"), json!(4)), "{r}");
    let r = c.probe("test.plain", "code.run", json!([{ "files": f, "entry": "entry.js", "call": "run" }])).await;
    assert_eq!(r["params"]["reason"], "notRequested", "{r}");
    let r = c.probe("test.prog", "code.run", json!([{ "files": { "../x.js": "" }, "entry": "../x.js", "call": "run" }])).await;
    assert_eq!(r["error"], "invalidParams", "{r}");
    // The permission is listed for the user.
    let d = c.ok("plugin.get", json!({ "plugin": "test.prog" })).await;
    assert!(d["permissions"].as_array().unwrap().iter().any(|p| p["id"] == "code"), "{d}");
}
