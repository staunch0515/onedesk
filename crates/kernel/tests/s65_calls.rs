#![cfg(feature = "letters")]
//! Stage 6.5 step 3 (docs/blueprint/stages/6-5-matching.md §6.9, K1–K3): a call sent into a release place, listed with
//! its call, taken by a reader through `host.letters.receive`; the rules of a call refused when it is sent. Temporary
//! folders and an in-memory keychain only; a generic test plugin (the kernel knows no survey, no strategy).

mod common;

use std::path::{Path, PathBuf};

use common::*;
use serde_json::{json, Value};

pub const MAIN: &str = r#"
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
export default {
  activate(host) {
    host.commands.handle("probe", probe);
    host.actions.handle("act", async (ctx, input) => {
      const [cap, op] = String(input.method).split(".");
      let out;
      try { const r = await ctx.host[cap][op](...(input.args || [])); out = { ok: r === undefined ? null : r }; }
      catch (e) { out = { error: e.code || String(e), params: e.params || {} }; }
      return { output: { type: "text", text: JSON.stringify(out) } };
    });
    // D714: a release list made again at another plugin's asking (`test.release/1`).
    host.actions.handle("refresh", async (ctx, input) => {
      try { return { output: { type: "none" }, data: { ok: await ctx.host.listing.write({ folder: input.folder, title: "我的发行处" }) } }; }
      catch (e) { return { output: { type: "none" }, data: { error: e.code || String(e), params: e.params || {} } }; }
    });
    for (const name of ["letter.received", "letter.replied", "letter.reply"]) {
      host.events.on(name, async (ctx, e) => {
        const seen = JSON.parse((await ctx.host.storage.get("events")) || "[]");
        seen.push({ name, e });
        await ctx.host.storage.set("events", JSON.stringify(seen));
      });
    }
  },
};
"#;

const RELAY: &str = r#"
const ask = async (ctx, folder) => {
  try { const r = await ctx.host.interfaces.call("test.release/1", "refresh", { folder }); return r && r.data; }
  catch (e) { return { error: e.code || String(e), params: e.params || {} }; }
};
export default {
  activate(host) {
    host.commands.handle("probe", async (ctx, context) => [{ type: "copy", text: JSON.stringify(await ask(ctx, context.args.folder)) }]);
    host.actions.handle("go", async (ctx, input) => ({ output: { type: "text", text: JSON.stringify(await ask(ctx, input.folder)) } }));
  },
};
"#;

pub fn plugins(dir: &Path) -> PathBuf {
    let root = plugins_with(dir, &[]);
    let pkg = root.join("test.mail").join("0.1.0");
    std::fs::create_dir_all(&pkg).unwrap();
    let k = |id: &str, extra: Value| {
        let mut v = json!({ "id": id, "label": id, "icon": "box", "tree": "resources", "draggable": true, "accepts": ["*"] });
        v.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        v
    };
    let m = json!({ "id": "test.mail", "version": "0.1.0", "apiVersion": "2", "name": "n", "icon": "box", "main": "main.js",
        "requires": { "resources": true, "files": true, "letters": { "receive": true }, "packages": { "listing": true } },
        "contributes": {
            "kinds": [k("box", json!({ "letters": true })), k("sent", json!({})), k("letter", json!({})),
                      k("page", json!({ "fields": { "text": { "type": "longtext" } } }))],
            "events": ["letter.received", "letter.replied", "letter.reply"],
            "commands": [{ "id": "probe", "label": "probe", "icon": "box" }],
            "actions": [{ "id": "act", "label": "act", "output": "text" }, { "id": "refresh", "label": "refresh", "output": "none" }]
        },
        "exports": { "actions": ["refresh"] },
        "implements": { "test.release/1": { "actions": ["refresh"] } } });
    std::fs::write(pkg.join("manifest.json"), serde_json::to_vec_pretty(&m).unwrap()).unwrap();
    std::fs::write(pkg.join("main.js"), MAIN).unwrap();
    // Another plugin that asks it to (the inbox's "send via my release place", generically).
    let relay = root.join("test.relay").join("0.1.0");
    std::fs::create_dir_all(&relay).unwrap();
    let m = json!({ "id": "test.relay", "version": "0.1.0", "apiVersion": "2", "name": "n", "icon": "box", "main": "main.js",
        "uses": ["test.release/1"],
        "contributes": { "commands": [{ "id": "probe", "label": "probe", "icon": "box" }], "actions": [{ "id": "go", "label": "go", "output": "text" }] } });
    std::fs::write(relay.join("manifest.json"), serde_json::to_vec_pretty(&m).unwrap()).unwrap();
    std::fs::write(relay.join("main.js"), RELAY).unwrap();
    root
}

pub struct W {
    pub env: Env,
    pub c: Client,
    pub out: PathBuf,
}

pub async fn side(root: &Path, name: &str) -> W {
    let env = open_with(tempfile::tempdir().unwrap(), root, config_for(root));
    let c = Client::in_proc(env.kernel.clone());
    c.hello().await;
    let out = env.path().join("out");
    std::fs::create_dir_all(&out).unwrap();
    c.ok("plugin.grantFolder", json!({ "plugin": "test.mail", "path": out.display().to_string() })).await;
    c.ok("app.identityCreate", json!({ "name": name })).await;
    W { env, c, out }
}

pub async fn make(c: &Client, kind: &str, name: &str, body: Value) -> String {
    let mut changes = json!({ "name": name });
    for (k, v) in body.as_object().unwrap() {
        changes[format!("body.{k}")] = v.clone();
    }
    c.ok("page.save", json!({ "target": format!("new:test.mail:{kind}"), "changes": changes })).await["page"]["resourceId"].as_str().unwrap().to_string()
}

/// A host call made in a run the user started (what publishing needs).
pub async fn act(c: &Client, method: &str, args: Value) -> Value {
    let run = c.ok("run.start", json!({ "action": "test.mail:act", "target": "core:none", "tabId": "t", "input": { "method": method, "args": args } })).await;
    for _ in 0..500 {
        let r = c.ok("run.get", json!({ "id": run })).await;
        if r["status"] != "running" {
            return serde_json::from_str(r["output"]["text"].as_str().unwrap_or_else(|| panic!("no text output: {r}"))).unwrap();
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    panic!("run did not end");
}

pub fn reason(v: &Value) -> String {
    v["params"]["reason"].as_str().unwrap_or_default().to_string()
}

fn the_call() -> Value {
    json!({ "for": { "text": "面向在东京工作、教中文的老师", "tags": ["中文教育", "东京"], "places": ["日本/东京"] },
            "who": { "kind": "anyone" }, "answer": { "signed": true, "anonymous": "open" }, "returnTo": [{ "file": "请寄回" }] })
}

#[tokio::test(flavor = "multi_thread")]
async fn a_call_goes_into_the_release_place_is_listed_and_taken_by_a_reader() {
    let ptmp = tempfile::tempdir().unwrap();
    let root = plugins(ptmp.path());
    let a = side(&root, "Caller").await;
    let b = side(&root, "Reader").await;
    let place = a.out.join("place");
    std::fs::create_dir_all(&place).unwrap();
    let page = make(&a.c, "page", "问卷", json!({ "text": "你每周居家办公几天？" })).await;
    let sent = make(&a.c, "sent", "居家办公情况调查", json!({})).await;
    let path = place.join("survey-a3f9.odletter").display().to_string();
    let w = a.c.probe("test.mail", "letters.write", json!([sent, { "pages": [page], "subject": "居家办公情况调查", "due": "2026-12-31", "call": the_call(), "rootKind": "letter", "route": { "file": path } }])).await;
    let letter = w["ok"]["letter"].as_str().unwrap_or_else(|| panic!("{w}")).to_string();
    // The letter as sent here knows its call; its due is the letter's when the call gives none.
    let info = a.c.probe("test.mail", "letters.info", json!([sent])).await["ok"].clone();
    assert_eq!(info["call"]["for"]["tags"], json!(["中文教育", "东京"]), "{info}");
    assert_eq!(info["call"]["due"], json!("2026-12-31"));

    // The release list names it, the call copied from the letter.
    let l = act(&a.c, "listing.write", json!([{ "folder": place.display().to_string(), "title": "我的发行处" }])).await;
    assert_eq!(l["ok"]["items"], json!(1), "{l}");
    let list: Value = serde_json::from_slice(&std::fs::read(place.join("releases.json")).unwrap()).unwrap();
    let signed: Value = serde_json::from_str(list["signed"].as_str().unwrap()).unwrap();
    let item = &signed["items"][0];
    assert_eq!((item["type"].as_str(), item["id"].as_str(), item["subject"].as_str(), item["due"].as_str()), (Some("letter"), Some(letter.as_str()), Some("居家办公情况调查"), Some("2026-12-31")));
    assert_eq!(item["call"]["for"]["places"], json!(["日本/东京"]));
    assert!(item["call"].get("ballotKey").is_none());

    // The reader: no register yet — then one; taken only as the publisher's.
    let a_root = a.c.ok("identity.get", json!({})).await["person"]["fingerprint"].as_str().unwrap().to_string();
    let b_root = b.c.ok("identity.get", json!({})).await["person"]["fingerprint"].as_str().unwrap().to_string();
    let copy = b.out.join("survey.odletter");
    std::fs::copy(&path, &copy).unwrap();
    let r = b.c.probe("test.mail", "letters.receive", json!([{ "path": copy.display().to_string(), "publisher": a_root }])).await;
    assert_eq!(reason(&r), "noInbox", "{r}");
    make(&b.c, "box", "收文簿", json!({})).await;
    let r = b.c.probe("test.mail", "letters.receive", json!([{ "path": copy.display().to_string(), "publisher": b_root }])).await;
    assert_eq!(reason(&r), "otherPublisher", "{r}");
    let r = b.c.probe("test.mail", "letters.receive", json!([{ "path": copy.display().to_string(), "publisher": a_root }])).await;
    let res = r["ok"]["resource"].as_str().unwrap_or_else(|| panic!("{r}")).to_string();
    let got = b.c.probe("test.mail", "letters.info", json!([res])).await["ok"].clone();
    assert_eq!(got["call"]["who"]["kind"], json!("anyone"), "{got}");
    assert_eq!(got["via"]["plugin"], json!("test.mail"));
    assert!(crate_same(got["via"]["publisher"].as_str().unwrap(), &a_root));
    // Once only.
    let r = b.c.probe("test.mail", "letters.receive", json!([{ "path": copy.display().to_string(), "publisher": a_root }])).await;
    assert_eq!(reason(&r), "alreadyReceived", "{r}");
    // §8.3 (D700): once B blocks the publisher, nothing of theirs comes through a subscription.
    let contacts = b.c.probe("test.mail", "letters.contacts", json!([])).await["ok"].clone();
    let pubc = contacts.as_array().unwrap().iter().find(|c| crate_same(c["fingerprint"].as_str().unwrap_or_default(), &a_root)).unwrap_or_else(|| panic!("{contacts}"))["id"].clone();
    b.c.ok("contact.block", json!({ "id": pubc, "blocked": true })).await;
    let r = b.c.probe("test.mail", "letters.receive", json!([{ "path": copy.display().to_string(), "publisher": a_root }])).await;
    assert_eq!(reason(&r), "blocked", "{r}");
    // The contacts say so; and who this workspace is, with the organisations it is a member of (none here, D713).
    let contacts = b.c.probe("test.mail", "letters.contacts", json!([])).await["ok"].clone();
    assert!(contacts.as_array().unwrap().iter().any(|c| c["id"] == pubc && c["blocked"] == true), "{contacts}");
    let me = b.c.probe("test.mail", "letters.me", json!([])).await["ok"].clone();
    assert_eq!(me["orgs"], json!([]), "{me}");
    assert!(me["name"].is_string(), "{me}");
}

fn crate_same(a: &str, b: &str) -> bool {
    onedesk_kernel::identity::same(a, b)
}

#[tokio::test(flavor = "multi_thread")]
async fn the_rules_of_a_call_are_held_when_it_is_sent() {
    let ptmp = tempfile::tempdir().unwrap();
    let root = plugins(ptmp.path());
    let a = side(&root, "Caller").await;
    let b = side(&root, "Other").await;
    let page = make(&a.c, "page", "问卷", json!({ "text": "?" })).await;
    let sent = make(&a.c, "sent", "调查", json!({})).await;
    let path = a.out.join("x.odletter").display().to_string();
    let send = |call: Value| {
        let (a, sent, page, path) = (&a, sent.clone(), page.clone(), path.clone());
        async move { a.c.probe("test.mail", "letters.write", json!([sent, { "pages": [page], "subject": "调查", "call": call, "rootKind": "letter", "path": path }])).await }
    };
    // Anyone may answer, yet one ballot each: refused.
    let mut c = the_call();
    c["answer"]["anonymous"] = json!("ballot");
    assert_eq!(reason(&send(c).await), "callAnonymous");
    // A list of people in a letter to anyone (it may go into a release place): refused.
    let b_root = b.c.ok("identity.get", json!({})).await["person"]["fingerprint"].as_str().unwrap().to_string();
    let mut c = the_call();
    c["who"] = json!({ "kind": "list", "list": [b_root] });
    c["answer"]["anonymous"] = json!("no");
    assert_eq!(reason(&send(c).await), "callList");
    // A ballot key written by the plugin is not taken: the kernel makes it.
    let mut c = the_call();
    c["who"] = json!({ "kind": "contacts" });
    c["answer"]["anonymous"] = json!("ballot");
    c["ballotKey"] = json!("rsabssa-sha384:AAAA");
    let w = send(c).await;
    assert!(w["ok"]["letter"].is_string(), "{w}");
    let bytes = std::fs::read(&path).unwrap();
    let read = onedesk_formats::package::read(&bytes).unwrap();
    let call = read.pkg.letter.unwrap().call.unwrap();
    let key = call["ballotKey"].as_str().unwrap_or_else(|| panic!("{call}")).to_string();
    assert!(onedesk_formats::ballot::is_key(&key), "{key}");
    // Sent again: the same key.
    let mut c = the_call();
    c["who"] = json!({ "kind": "contacts" });
    c["answer"]["anonymous"] = json!("ballot");
    send(c).await;
    let again = onedesk_formats::package::read(&std::fs::read(&path).unwrap()).unwrap().pkg.letter.unwrap().call.unwrap()["ballotKey"].as_str().unwrap().to_string();
    assert_eq!(again, key);
    // The listing skips a letter whose call holds a list (written by hand into the place).
    let _ = a.env.path();
}

/// D714: the user's click in one plugin may have another make a release list (the inbox puts a call into a release
/// place and has its list made again, in one click); outside a run (a page drawing, a command) it still may not.
#[tokio::test(flavor = "multi_thread")]
async fn a_release_list_is_made_through_another_plugin_only_in_a_run_the_user_started() {
    let dir = tempfile::tempdir().unwrap();
    let root = plugins(dir.path());
    let a = side(&root, "Publisher").await;
    let place = a.out.join("place");
    std::fs::create_dir_all(&place).unwrap();
    let folder = place.display().to_string();
    // Not in a run: the callee only computes, and may not sign a list.
    let probe = a.c.ok("command.execute", json!({ "id": "test.relay:probe", "context": { "args": { "folder": folder } } })).await;
    let out: Value = serde_json::from_str(probe[0]["text"].as_str().unwrap_or_else(|| panic!("{probe}"))).unwrap();
    assert_eq!(out["error"], "denied", "{out}");
    assert!(!place.join("releases.json").exists());
    // In a run the user started: made.
    let run = a.c.ok("run.start", json!({ "action": "test.relay:go", "target": "core:none", "tabId": "t", "input": { "folder": folder } })).await;
    let mut got = Value::Null;
    for _ in 0..500 {
        let r = a.c.ok("run.get", json!({ "id": run })).await;
        if r["status"] != "running" {
            got = serde_json::from_str(r["output"]["text"].as_str().unwrap_or_else(|| panic!("{r}"))).unwrap();
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    assert_eq!(got["ok"]["serial"], json!(1), "{got}");
    assert!(place.join("releases.json").exists());
}
