#![cfg(all(feature = "post", feature = "sync"))]
//! Stage 6.5 through a shared mailbox. §8.6 (D699, D700): A and B have each other's cards; C has A's but A does not
//! have C's. C's letters to A wait for A (only their outside read), or are not taken at all; a person A blocks gets
//! nothing taken; replies are never held. §9.10 (D702): anonymous replies to a call that takes them, by a one-time key,
//! sealed for the caller only, named `anon-`, going later.

#![allow(clippy::unwrap_used)]

mod common;

use std::path::{Path, PathBuf};
use std::sync::Arc;

use common::*;
use onedesk_kernel::sync::{BoxStore, Fut};
use serde_json::{json, Value};

const MAIL: &str = r#"
const call = async (ctx, a) => {
  const [cap, op] = String(a.method).split(".");
  try { const r = await ctx.host[cap][op](...(a.args || [])); return { ok: r === undefined ? null : r }; }
  catch (e) { return { error: e.code || String(e), params: e.params || {} }; }
};
export default { activate(host) {
  host.commands.handle("probe", async (ctx, context) => [{ type: "copy", text: JSON.stringify(await call(ctx, (context && context.args) || {})) }]);
  host.actions.handle("act", async (ctx, input) => ({ output: { type: "text", text: JSON.stringify(await call(ctx, input)) } }));
} };
"#;

const KEEPER: &str = r#"
const none = () => ({ output: { type: "none" }, data: {} });
export default { activate(host) { for (const a of ["list", "read", "write", "replace", "remove"]) host.actions.handle(a, none); } };
"#;

fn plugins(dir: &Path) -> PathBuf {
    let root = plugins_with(dir, &[]);
    let k = |id: &str, extra: Value| {
        let mut v = json!({ "id": id, "label": id, "icon": "box", "tree": "resources", "draggable": true, "accepts": ["*"] });
        v.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        v
    };
    let write = |id: &str, m: Value, main: &str| {
        let pkg = root.join(id).join("0.1.0");
        std::fs::create_dir_all(&pkg).unwrap();
        std::fs::write(pkg.join("manifest.json"), serde_json::to_vec_pretty(&m).unwrap()).unwrap();
        std::fs::write(pkg.join("main.js"), main).unwrap();
    };
    write(
        "test.mail",
        json!({ "id": "test.mail", "version": "0.1.0", "apiVersion": "2", "name": "n", "icon": "box", "main": "main.js",
            "requires": { "resources": true, "files": true, "letters": true },
            "contributes": {
                "kinds": [k("box", json!({ "letters": true })), k("sent", json!({})), k("letter", json!({})), k("page", json!({ "fields": { "text": { "type": "longtext" } } }))],
                "commands": [{ "id": "probe", "label": "probe", "icon": "box" }],
                "actions": [{ "id": "act", "label": "act", "output": "text" }]
            } }),
        MAIL,
    );
    let acts = ["list", "read", "write", "replace", "remove"];
    write(
        "test.keeper",
        json!({ "id": "test.keeper", "version": "0.1.0", "apiVersion": "2", "name": "n", "icon": "box", "main": "main.js",
            "implements": { "onedesk.store/1": { "actions": acts, "kind": "sbox", "kinds": ["mailbox"] } },
            "exports": { "actions": acts },
            "contributes": {
                "kinds": [k("sbox", json!({})), k("mailbox", json!({ "defaults": { "receiveOn": "", "auto": false } }))],
                "actions": acts.iter().map(|a| json!({ "id": a, "label": a, "output": "none", "kinds": ["sbox", "mailbox"] })).collect::<Vec<_>>()
            } }),
        KEEPER,
    );
    root
}

/// A mailbox in a plain folder.
struct Folder(PathBuf);

impl Folder {
    fn all(&self) -> Vec<String> {
        fn walk(root: &Path, dir: &Path, out: &mut Vec<String>) {
            for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
                let p = e.path();
                if p.is_dir() {
                    walk(root, &p, out);
                } else {
                    out.push(p.strip_prefix(root).unwrap().to_string_lossy().replace('\\', "/"));
                }
            }
        }
        let mut v = Vec::new();
        walk(&self.0, &self.0, &mut v);
        v.sort();
        v
    }

    fn slot(&self, root: &str) -> Vec<String> {
        self.all().into_iter().filter(|n| n.starts_with(&format!("to/{root}/")) && n.ends_with(".odletter")).collect()
    }

    fn took(&self, root: &str) -> String {
        String::from_utf8(std::fs::read(self.0.join(format!("took/{root}"))).unwrap_or_default()).unwrap()
    }
}

impl BoxStore for Folder {
    fn list<'a>(&'a self, prefix: &'a str) -> Fut<'a, Vec<String>> {
        Box::pin(async move { Ok(self.all().into_iter().filter(|n| n.starts_with(prefix)).collect()) })
    }
    fn read<'a>(&'a self, name: &'a str) -> Fut<'a, Option<Vec<u8>>> {
        Box::pin(async move { Ok(std::fs::read(self.0.join(name)).ok()) })
    }
    fn write<'a>(&'a self, name: &'a str, bytes: Vec<u8>) -> Fut<'a, bool> {
        Box::pin(async move {
            let path = self.0.join(name);
            if path.exists() {
                return Ok(false);
            }
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, &bytes).unwrap();
            Ok(true)
        })
    }
    fn replace<'a>(&'a self, name: &'a str, bytes: Vec<u8>) -> Fut<'a, ()> {
        Box::pin(async move {
            let path = self.0.join(name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, &bytes).unwrap();
            Ok(())
        })
    }
    fn remove<'a>(&'a self, name: &'a str) -> Fut<'a, ()> {
        Box::pin(async move {
            let _ = std::fs::remove_file(self.0.join(name));
            Ok(())
        })
    }
}

struct W {
    env: Env,
    c: Client,
    root: String,
    fp: String,
    mailbox: String,
}

impl W {
    async fn round(&self, f: &Folder) -> Value {
        self.env.kernel.post_round(f, &self.mailbox).await.unwrap()
    }

    async fn probe(&self, method: &str, args: Value) -> Value {
        self.c.probe("test.mail", method, args).await
    }

    /// A host call in an action the user took (a run).
    async fn act(&self, method: &str, args: Value) -> Value {
        let run = self.c.ok("run.start", json!({ "action": "test.mail:act", "target": "core:none", "tabId": "t", "input": { "method": method, "args": args } })).await;
        for _ in 0..500 {
            let r = self.c.ok("run.get", json!({ "id": run })).await;
            if r["status"] != "running" {
                return serde_json::from_str(r["output"]["text"].as_str().unwrap_or_else(|| panic!("no text output: {r}"))).unwrap();
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        panic!("run did not end");
    }

    async fn contact(&self, fp: &str) -> Option<Value> {
        let all = self.probe("letters.contacts", json!([])).await["ok"].clone();
        all.as_array().unwrap().iter().find(|c| c["fingerprint"].as_str() == Some(fp)).cloned()
    }

    /// Writes a letter with one page to `to` (a contact id) through the mailbox; the round puts it in their slot.
    async fn send(&self, f: &Folder, to: &str, subject: &str) -> String {
        let page = make(&self.c, "page", "Form", json!({ "text": "a secret page" })).await;
        let sent = make(&self.c, "sent", subject, json!({})).await;
        let w = self.probe("letters.write", json!([sent, { "pages": [page], "to": [to], "subject": subject, "rootKind": "letter", "route": { "post": self.mailbox } }])).await;
        assert!(w["ok"]["path"].is_string(), "{w}");
        assert_eq!(self.round(f).await["sent"], 1);
        sent
    }

    async fn has_named(&self, name: &str) -> bool {
        let rows = self.c.ok("tree.children", json!({ "tree": "resources", "parent": null })).await;
        let mut stack: Vec<Value> = rows.as_array().cloned().unwrap_or_default();
        while let Some(r) = stack.pop() {
            if r["label"].as_str() == Some(name) || r["name"].as_str() == Some(name) {
                return true;
            }
            if let Some(id) = r["id"].as_str() {
                let kids = self.c.ok("tree.children", json!({ "tree": "resources", "parent": id })).await;
                stack.extend(kids.as_array().cloned().unwrap_or_default());
            }
        }
        false
    }
}

async fn person(root: &Path, name: &str, f: &Folder) -> W {
    let env = open_with(tempfile::tempdir().unwrap(), root, config_for(root));
    let c = Client::in_proc(env.kernel.clone());
    c.hello().await;
    c.ok("app.identityCreate", json!({ "name": name })).await;
    let fp = c.ok("identity.get", json!({})).await["person"]["fingerprint"].as_str().unwrap().to_string();
    let mailbox = c.ok("page.save", json!({ "target": "new:test.keeper:mailbox", "changes": { "name": "Shared" } })).await["page"]["resourceId"].as_str().unwrap().to_string();
    env.kernel.post_setup(f, &mailbox).await.unwrap();
    c.ok("page.save", json!({ "target": "new:test.mail:box", "changes": { "name": "Inbox" } })).await;
    W { env, c, root: fp.split_whitespace().collect::<String>().to_lowercase(), fp, mailbox }
}

async fn make(c: &Client, kind: &str, name: &str, body: Value) -> String {
    let mut changes = json!({ "name": name });
    for (k, v) in body.as_object().unwrap() {
        changes[format!("body.{k}")] = v.clone();
    }
    c.ok("page.save", json!({ "target": format!("new:test.mail:{kind}"), "changes": changes })).await["page"]["resourceId"].as_str().unwrap().to_string()
}

/// `who` adds the card `whose` put into the mailbox.
async fn add_card(who: &W, whose: &W, f: &Folder) -> String {
    who.env.kernel.post_add_card(f, &whose.fp, false).await.unwrap();
    who.contact(&whose.fp).await.unwrap_or_else(|| panic!("no contact"))["id"].as_str().unwrap().to_string()
}

fn notices(r: &Value) -> Vec<String> {
    r["notices"].as_array().unwrap().iter().map(|n| n["code"].as_str().unwrap_or_default().to_string()).collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_strangers_letter_waits_is_refused_or_taken_and_a_blocked_person_gets_nothing_in() {
    let ptmp = tempfile::tempdir().unwrap();
    let root = plugins(ptmp.path());
    let ftmp = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(ftmp.path().join("box")).unwrap();
    let f = Arc::new(Folder(ftmp.path().join("box")));
    let a = person(&root, "Teacher", &f).await;
    let b = person(&root, "Student", &f).await;
    let c = person(&root, "Stranger", &f).await;
    let a_to_b = add_card(&a, &b, &f).await;
    let b_to_a = add_card(&b, &a, &f).await;
    let c_to_a = add_card(&c, &a, &f).await;
    assert!(a.contact(&c.fp).await.is_none(), "C is not in A's contacts");

    // C writes to A: A's round holds it, reading only its outside; the file leaves the mailbox.
    c.send(&f, &c_to_a, "Work from home survey").await;
    let r = a.round(&f).await;
    assert_eq!((r["received"].clone(), notices(&r)), (json!([]), vec!["strangerPending".to_string()]), "{r}");
    let file = f.slot(&a.root);
    assert_eq!(file.len(), 1);
    assert!(f.took(&a.root).contains(file[0].rsplit('/').next().unwrap()), "taken off the mailbox");
    assert_eq!(c.round(&f).await["removed"], 1);
    let p = a.probe("letters.pending", json!([])).await["ok"].clone();
    assert_eq!(p.as_array().unwrap().len(), 1, "{p}");
    assert_eq!((p[0]["from"]["name"].as_str(), p[0]["from"]["fingerprint"].as_str(), p[0]["subject"].as_str(), p[0]["tasks"].as_u64()), (Some("Stranger"), Some(c.fp.as_str()), Some("Work from home survey"), Some(0)), "{p}");
    assert_eq!(p[0]["from"]["code"].as_str().map(str::len), Some(14), "a check code in three groups: {p}");
    assert!(!a.has_named("Form").await && !a.has_named("Work from home survey").await, "nothing of it taken");
    assert!(a.contact(&c.fp).await.is_none(), "nor its sender");

    // Only in an action the user took.
    assert_eq!(a.probe("letters.accept", json!([p[0]["id"]])).await["error"], "denied");

    // Declined: forgotten; the next one waits again.
    assert_eq!(a.act("letters.decline", json!([p[0]["id"]])).await["ok"], Value::Null);
    assert_eq!(a.probe("letters.pending", json!([])).await["ok"], json!([]));
    c.send(&f, &c_to_a, "Second try").await;
    a.round(&f).await;
    let p = a.probe("letters.pending", json!([])).await["ok"].clone();
    assert_eq!(p[0]["subject"], "Second try", "{p}");

    // Taken: as any other letter, its sender now a contact (not checked).
    let got = a.act("letters.accept", json!([p[0]["id"]])).await;
    let letter = got["ok"]["resource"].as_str().unwrap_or_else(|| panic!("{got}")).to_string();
    assert_eq!(a.c.ok("resource.get", json!({ "id": letter })).await["name"], "Second try");
    assert_eq!(a.probe("letters.pending", json!([])).await["ok"], json!([]));
    let cc = a.contact(&c.fp).await.unwrap();
    assert_eq!(cc["checked"], false, "{cc}");
    assert_eq!(c.round(&f).await["removed"], 1);

    // Refusing strangers: D's letter is taken off the mailbox and nothing of it is kept here.
    let d = person(&root, "Another stranger", &f).await;
    let d_to_a = add_card(&d, &a, &f).await;
    a.c.ok("workspace.setConfig", json!({ "name": "letters.strangers", "value": "refuse" })).await;
    d.send(&f, &d_to_a, "Unwanted").await;
    let r = a.round(&f).await;
    assert_eq!((r["received"].clone(), notices(&r)), (json!([]), vec!["strangerRefused".to_string()]), "{r}");
    assert_eq!(r["notices"][0]["name"], "Another stranger");
    assert!(f.took(&a.root).contains(f.slot(&a.root)[0].rsplit('/').next().unwrap()));
    assert_eq!(a.probe("letters.pending", json!([])).await["ok"], json!([]));
    assert!(a.contact(&d.fp).await.is_none());
    // A contact's letters are taken whatever the setting.
    d.round(&f).await;
    b.send(&f, &b_to_a, "From a contact").await;
    let r = a.round(&f).await;
    assert_eq!(r["received"].as_array().unwrap().len(), 1, "{r}");
    a.c.ok("workspace.setConfig", json!({ "name": "letters.strangers", "value": "ask" })).await;

    // A blocks B: B's letters and replies are taken off the mailbox and nothing is kept.
    let to_b = a.send(&f, &a_to_b, "Homework").await;
    let r = b.round(&f).await;
    let b_letter = r["received"][0].as_str().unwrap().to_string();
    a.round(&f).await;
    a.c.ok("contact.block", json!({ "id": a.contact(&b.fp).await.unwrap()["id"], "blocked": true })).await;
    let blocked = a.c.ok("resource.get", json!({ "id": a.contact(&b.fp).await.unwrap()["id"] })).await;
    assert_eq!(blocked["body"]["blocked"], true);
    b.send(&f, &b_to_a, "While blocked").await;
    let w = b.probe("letters.write", json!([b_letter, { "reply": { "pages": [], "response": { "done": true } }, "route": { "post": b.mailbox } }])).await;
    assert!(w["ok"]["path"].is_string(), "{w}");
    b.round(&f).await;
    assert_eq!(f.slot(&a.root).len(), 2);
    let r = a.round(&f).await;
    assert_eq!((r["received"].clone(), r["notices"].clone()), (json!([]), json!([])), "{r}");
    assert_eq!(b.round(&f).await["removed"], 2, "both taken off the mailbox");
    assert!(!a.has_named("While blocked").await);
    let info = a.probe("letters.info", json!([to_b])).await["ok"].clone();
    assert_eq!(info["replies"], json!([]), "{info}");
    // Unblocked: what B sends next is taken.
    a.c.ok("contact.block", json!({ "id": a.contact(&b.fp).await.unwrap()["id"], "blocked": false })).await;
    b.send(&f, &b_to_a, "After").await;
    assert_eq!(a.round(&f).await["received"].as_array().unwrap().len(), 1);

    // A reply is never held, even from someone no longer in the contacts.
    let to_b2 = a.send(&f, &a_to_b, "Homework two").await;
    let r = b.round(&f).await;
    let b_letter2 = r["received"][0].as_str().unwrap().to_string();
    a.round(&f).await;
    a.c.ok("resource.delete", json!({ "id": a.contact(&b.fp).await.unwrap()["id"] })).await;
    b.probe("letters.write", json!([b_letter2, { "reply": { "pages": [], "response": { "done": true } }, "route": { "post": b.mailbox } }])).await;
    b.round(&f).await;
    let r = a.round(&f).await;
    assert_eq!(notices(&r), Vec::<String>::new(), "{r}");
    let info = a.probe("letters.info", json!([to_b2])).await["ok"].clone();
    assert_eq!(info["replies"][0]["response"]["done"], true, "{info}");

    // Blocking a stranger waiting: their letters are forgotten and they become a blocked contact.
    let e = person(&root, "Spammer", &f).await;
    let e_to_a = add_card(&e, &a, &f).await;
    e.send(&f, &e_to_a, "Buy now").await;
    a.round(&f).await;
    assert_eq!(a.probe("letters.pending", json!([])).await["ok"].as_array().unwrap().len(), 1);
    assert_eq!(a.act("letters.block", json!([e.fp, true])).await["ok"], Value::Null);
    assert_eq!(a.probe("letters.pending", json!([])).await["ok"], json!([]));
    let ec = a.contact(&e.fp).await.unwrap();
    assert_eq!(a.c.ok("resource.get", json!({ "id": ec["id"] })).await["body"]["blocked"], true);
    e.round(&f).await;
    e.send(&f, &e_to_a, "Buy now again").await;
    let r = a.round(&f).await;
    assert_eq!((r["received"].clone(), r["notices"].clone()), (json!([]), json!([])), "{r}");
    assert_eq!(a.probe("letters.pending", json!([])).await["ok"], json!([]));
    let _ = (&b.env, &c.env, &d.env, &e.env);
}

fn call_open() -> Value {
    json!({ "for": { "text": "work from home" }, "who": { "kind": "anyone" }, "answer": { "signed": true, "anonymous": "open" } })
}

/// A sends B a letter carrying `call` (through the mailbox); B takes it: (A's sent letter, B's received letter).
async fn a_call(a: &W, b: &W, f: &Folder, a_to_b: &str, call: Value) -> (String, String) {
    let page = make(&a.c, "page", "Questions", json!({ "text": "how many days" })).await;
    let sent = make(&a.c, "sent", "Survey", json!({})).await;
    let w = a.probe("letters.write", json!([sent, { "pages": [page], "to": [a_to_b], "subject": "Survey", "rootKind": "letter", "call": call, "route": { "post": a.mailbox } }])).await;
    assert!(w["ok"]["path"].is_string(), "{w}");
    a.round(f).await;
    let r = b.round(f).await;
    let got = r["received"][0].as_str().unwrap_or_else(|| panic!("{r}")).to_string();
    a.round(f).await;
    (sent, got)
}

#[tokio::test(flavor = "multi_thread")]
async fn an_anonymous_reply_goes_later_sealed_for_the_caller_only_and_is_taken_as_nobody() {
    let ptmp = tempfile::tempdir().unwrap();
    let root = plugins(ptmp.path());
    let ftmp = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(ftmp.path().join("box")).unwrap();
    let f = Arc::new(Folder(ftmp.path().join("box")));
    let a = person(&root, "Caller", &f).await;
    let b = person(&root, "Answerer", &f).await;
    let a_to_b = add_card(&a, &b, &f).await;
    add_card(&b, &a, &f).await;

    let (sent, got) = a_call(&a, &b, &f, &a_to_b, call_open()).await;
    let info = b.probe("letters.info", json!([got])).await["ok"].clone();
    assert_eq!(info["call"]["answer"]["anonymous"], "open", "{info}");

    // Anonymous, the default way: it waits (1 to 24 hours) before it goes into the mailbox.
    let w = b.probe("letters.write", json!([got, { "reply": { "pages": [], "response": { "days": 3 } }, "anonymous": true, "route": { "post": b.mailbox } }])).await;
    assert!(w["ok"]["path"].is_string(), "{w}");
    assert_eq!(b.round(&f).await["sent"], 0, "not yet");
    assert!(f.slot(&a.root).is_empty());

    // Anonymous, now: named `anon-…`, sealed for A's devices only (B cannot open it), nothing of B in its name.
    let w = b.probe("letters.write", json!([got, { "reply": { "pages": [], "response": { "days": 2 } }, "anonymous": { "when": "now" }, "route": { "post": b.mailbox } }])).await;
    assert!(w["ok"]["path"].is_string(), "{w}");
    assert_eq!(b.round(&f).await["sent"], 1);
    let slot = f.slot(&a.root);
    assert_eq!(slot.len(), 1, "{slot:?}");
    assert!(slot[0].starts_with(&format!("to/{}/anon-", a.root)) && !slot[0].contains(&b.root), "{slot:?}");
    let bytes = std::fs::read(f.0.join(&slot[0])).unwrap();
    let (h, _) = onedesk_formats::envelope::header(&bytes).unwrap();
    assert!(!h.to.is_empty() && h.to.iter().all(|t| onedesk_kernel::identity::same(&t.root, &a.fp)), "only the caller's devices");
    let path = f.0.join(&slot[0]).display().to_string();
    let seen = b.c.ok("letter.inspect", json!({ "path": path })).await;
    assert_eq!(seen["refused"], "notForYou", "{seen}");
    for text in [b.root.as_str(), b.fp.as_str(), "Answerer"] {
        assert!(!String::from_utf8_lossy(&bytes).contains(text), "{text}");
    }

    // A takes it: from nobody, its answer there.
    let r = a.round(&f).await;
    assert_eq!(r["received"].as_array().unwrap().len(), 1, "{r}");
    let info = a.probe("letters.info", json!([sent])).await["ok"].clone();
    assert_eq!(info["replies"].as_array().unwrap().len(), 1, "{info}");
    assert_eq!(info["replies"][0]["from"], json!({ "anonymous": true }), "{info}");
    assert_eq!(info["replies"][0]["response"]["days"], 2);
    // Nothing kept with it says who: not the name, not the root, not a device.
    let db = rusqlite::Connection::open(a.env.kernel.db_path()).unwrap();
    let (key, name, payload): (String, String, String) = db.query_row("SELECT from_key, from_name, payload FROM letter_replies", [], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).unwrap();
    assert_eq!(name, "");
    assert!(!onedesk_kernel::identity::same(&onedesk_formats::keys::fingerprint(&key).unwrap(), &b.fp));
    assert!(!payload.contains(&b.root) && !payload.contains("Answerer"));
    // B removes it once A took it; the one waiting still waits.
    assert_eq!(b.round(&f).await["removed"], 1);
    assert!(f.slot(&a.root).is_empty());

    // Each anonymous reply is another (no one to replace).
    b.probe("letters.write", json!([got, { "reply": { "pages": [], "response": { "days": 5 } }, "anonymous": { "when": "now" }, "route": { "post": b.mailbox } }])).await;
    b.round(&f).await;
    a.round(&f).await;
    let info = a.probe("letters.info", json!([sent])).await["ok"].clone();
    assert_eq!(info["replies"].as_array().unwrap().len(), 2, "{info}");

    // Signed, as before: B by name.
    b.probe("letters.write", json!([got, { "reply": { "pages": [], "response": { "days": 1 } }, "route": { "post": b.mailbox } }])).await;
    b.round(&f).await;
    a.round(&f).await;
    let info = a.probe("letters.info", json!([sent])).await["ok"].clone();
    let named: Vec<&Value> = info["replies"].as_array().unwrap().iter().filter(|r| r["from"]["name"] == "Answerer").collect();
    assert_eq!(named.len(), 1, "{info}");

    // A call not taking anonymous answers, and one taking only anonymous ones.
    let (_, got2) = a_call(&a, &b, &f, &a_to_b, json!({ "who": { "kind": "anyone" }, "answer": { "signed": true, "anonymous": "no" } })).await;
    let w = b.probe("letters.write", json!([got2, { "reply": { "pages": [], "response": {} }, "anonymous": true, "route": { "post": b.mailbox } }])).await;
    assert_eq!(w["params"]["reason"], "anonymousNotAllowed", "{w}");
    let (_, got3) = a_call(&a, &b, &f, &a_to_b, json!({ "who": { "kind": "anyone" }, "answer": { "signed": false, "anonymous": "open" } })).await;
    let w = b.probe("letters.write", json!([got3, { "reply": { "pages": [], "response": {} }, "route": { "post": b.mailbox } }])).await;
    assert_eq!(w["params"]["reason"], "signedNotAllowed", "{w}");
    // A letter with no call: no anonymous reply.
    let b_to_a = add_card_id(&b, &a).await;
    b.send(&f, &b_to_a, "Plain").await;
    let r = a.round(&f).await;
    let a_got = r["received"][0].as_str().unwrap().to_string();
    let w = a.probe("letters.write", json!([a_got, { "reply": { "pages": [], "response": {} }, "anonymous": true, "route": { "post": a.mailbox } }])).await;
    assert_eq!(w["params"]["reason"], "anonymousNotAllowed", "{w}");
    let _ = (&a.env, &b.env);
}

async fn letter_id(w: &W, sent: &str) -> String {
    let info = w.probe("letters.info", json!([sent])).await["ok"].clone();
    info["id"].as_str().unwrap_or_else(|| panic!("{info}")).to_string()
}

async fn add_card_id(who: &W, whose: &W) -> String {
    who.contact(&whose.fp).await.unwrap()["id"].as_str().unwrap().to_string()
}

/// What the caller's side holds to by itself, whatever wrote the file: an anonymous reply only where the call takes
/// one, signed by the key it names.
#[tokio::test(flavor = "multi_thread")]
async fn an_anonymous_reply_is_refused_unless_the_call_takes_it_and_its_key_signed_it() {
    use onedesk_formats::keys::Signer;
    let ptmp = tempfile::tempdir().unwrap();
    let root = plugins(ptmp.path());
    let ftmp = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(ftmp.path().join("box")).unwrap();
    let f = Arc::new(Folder(ftmp.path().join("box")));
    let a = person(&root, "Caller", &f).await;
    let b = person(&root, "Answerer", &f).await;
    let a_to_b = add_card(&a, &b, &f).await;
    add_card(&b, &a, &f).await;
    let (_, _) = a_call(&a, &b, &f, &a_to_b, call_open()).await;
    let no = a_call(&a, &b, &f, &a_to_b, json!({ "who": { "kind": "anyone" }, "answer": { "signed": true, "anonymous": "no" } })).await;
    let open = a_call(&a, &b, &f, &a_to_b, call_open()).await;
    let (no_id, open_id) = (letter_id(&a, &no.0).await, letter_id(&a, &open.0).await);

    let key = |seed: u8| onedesk_kernel::person::SeedSigner::new([seed; 32], "");
    let reply = |letter: &str, k: &str| onedesk_formats::package::PackageFile {
        format: onedesk_formats::package::WRITE_FORMAT,
        publisher: "anonymous".into(),
        publisher_name: String::new(),
        root: letter.into(),
        title: "Survey".into(),
        edition: 1,
        printing: 1,
        variant: "reply".into(),
        published_at: 1,
        resources: vec![],
        sealed: vec![],
        publisher_key: None,
        targets: Default::default(),
        signature: None,
        letter: Some(onedesk_formats::package::LetterMeta { id: format!("r-{}", &k[..8]), in_reply_to: Some(letter.into()), reply: Some(json!({ "pages": [], "response": {} })), anonymous: Some(json!({ "key": k })), ..Default::default() }),
        requires: vec![],
        starter: false,
        changed: None,
    };
    let dir = tempfile::tempdir().unwrap();
    let take = |name: &str, bytes: Vec<u8>| {
        let p = dir.path().join(name);
        std::fs::write(&p, bytes).unwrap();
        p.display().to_string()
    };
    // Taken by hand: one the call takes, signed by its key.
    let k1 = key(1);
    let p = take("ok.odletter", onedesk_formats::package::write_anonymous(&reply(&open_id, &k1.public_key()), &[], &k1).unwrap());
    let r = a.c.call("letter.receive", json!({ "path": p })).await;
    assert!(r.is_ok(), "{r:?}");
    // Signed by another key than the one it names.
    let (k2, k3) = (key(2), key(3));
    let p = take("other.odletter", onedesk_formats::package::write_anonymous(&reply(&open_id, &k2.public_key()), &[], &k3).unwrap());
    let e = a.c.call("letter.receive", json!({ "path": p })).await.unwrap_err();
    assert_eq!(e.params.get("reason").map(String::as_str), Some("badSignature"), "{e:?}");
    // To a call taking no anonymous answers.
    let k4 = key(4);
    let p = take("no.odletter", onedesk_formats::package::write_anonymous(&reply(&no_id, &k4.public_key()), &[], &k4).unwrap());
    let e = a.c.call("letter.receive", json!({ "path": p })).await.unwrap_err();
    assert_eq!(e.params.get("reason").map(String::as_str), Some("anonymousNotAllowed"), "{e:?}");
    let _ = &b.env;
}

/// §9.10 (D703, D711): one answer each. A asks B and C (a list), D is not on it. Ballots are asked for and given by
/// the two OneDesks themselves; an answer waits for its ballot and then goes; a second ballot, a ballot used twice, a
/// changed ballot and someone not on the list are refused; the caller cannot tell whose ballot an anonymous answer used.
#[tokio::test(flavor = "multi_thread")]
async fn one_answer_each_with_a_ballot_given_by_itself() {
    use onedesk_formats::keys::Signer;
    let ptmp = tempfile::tempdir().unwrap();
    let root = plugins(ptmp.path());
    let ftmp = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(ftmp.path().join("box")).unwrap();
    let f = Arc::new(Folder(ftmp.path().join("box")));
    let a = person(&root, "Caller", &f).await;
    let b = person(&root, "Bai", &f).await;
    let c = person(&root, "Chen", &f).await;
    let d = person(&root, "Ding", &f).await;
    let (a_b, a_c, a_d) = (add_card(&a, &b, &f).await, add_card(&a, &c, &f).await, add_card(&a, &d, &f).await);
    for w in [&b, &c, &d] {
        add_card(w, &a, &f).await;
    }

    // The call: to B, C and D; answered once each by B and C, signed or not.
    let page = make(&a.c, "page", "Questions", json!({ "text": "how many days" })).await;
    let sent = make(&a.c, "sent", "Survey", json!({})).await;
    let call = json!({ "for": { "text": "the team" }, "who": { "kind": "list", "list": [a_b, a_c] }, "answer": { "signed": true, "anonymous": "ballot" } });
    let w = a.probe("letters.write", json!([sent, { "pages": [page], "to": [a_b, a_c, a_d], "subject": "Survey", "rootKind": "letter", "call": call, "route": { "post": a.mailbox } }])).await;
    assert!(w["ok"]["path"].is_string(), "{w}");
    let lid = letter_id(&a, &sent).await;
    a.round(&f).await;
    let got = |w: &W| {
        let f = f.clone();
        let mailbox = w.mailbox.clone();
        let kernel = w.env.kernel.clone();
        async move { kernel.post_round(&*f, &mailbox).await.unwrap()["received"][0].as_str().unwrap().to_string() }
    };
    let (b_got, c_got, d_got) = (got(&b).await, got(&c).await, got(&d).await);
    a.round(&f).await;

    // B answers anonymously: the answer waits; a request for a ballot goes, signed.
    let w = b.probe("letters.write", json!([b_got, { "reply": { "pages": [], "response": { "days": 3 } }, "anonymous": { "when": "now" }, "route": { "post": b.mailbox } }])).await;
    assert_eq!(w["ok"], json!({ "waiting": "ballot" }), "{w}");
    assert_eq!(b.probe("letters.ballot", json!([b_got])).await["ok"]["state"], "asked");
    b.round(&f).await;
    // A's OneDesk gives one by itself; B's takes it and sends the answer that waited.
    let r = a.round(&f).await;
    assert_eq!(r["received"], json!([]), "a request is no reply: {r}");
    a.round(&f).await;
    b.round(&f).await;
    assert_eq!(b.probe("letters.ballot", json!([b_got])).await["ok"]["state"], "used");
    b.round(&f).await;
    let slot = f.slot(&a.root);
    assert_eq!(slot.len(), 1, "{slot:?}");
    let copy = std::fs::read(f.0.join(&slot[0])).unwrap();
    a.round(&f).await;
    let info = a.probe("letters.info", json!([sent])).await["ok"].clone();
    assert_eq!(info["ballots"], json!({ "issued": 1, "used": 1 }), "{info}");
    let from = info["replies"][0]["from"].clone();
    assert_eq!((from["anonymous"].clone(), from["ballot"].as_str().map(str::len)), (json!(true), Some(4)), "{info}");
    assert_eq!(info["replies"][0]["response"]["days"], 3);

    // The same ballot again: not taken.
    let dir = tempfile::tempdir().unwrap();
    let again = dir.path().join("again.odletter");
    std::fs::write(&again, &copy).unwrap();
    let e = a.c.call("letter.receive", json!({ "path": again.display().to_string() })).await.unwrap_err();
    assert_eq!(e.params.get("reason").map(String::as_str), Some("ballotUsed"), "{e:?}");
    // B has used it; asking B's OneDesk to answer again is refused there.
    let w = b.probe("letters.write", json!([b_got, { "reply": { "pages": [], "response": {} }, "anonymous": true, "route": { "post": b.mailbox } }])).await;
    assert_eq!(w["params"]["reason"], "ballotUsed", "{w}");
    // Asking for a second one (B's OneDesk forgot it had one): A's gives none.
    rusqlite::Connection::open(b.env.kernel.db_path()).unwrap().execute("DELETE FROM ballot_mine", []).unwrap();
    assert_eq!(b.act("letters.ballot", json!([b_got, { "post": b.mailbox }])).await["ok"]["state"], "asked");
    b.round(&f).await;
    a.round(&f).await;
    a.round(&f).await;
    b.round(&f).await;
    let st = b.probe("letters.ballot", json!([b_got])).await["ok"].clone();
    assert_eq!((st["state"].as_str(), st["refused"].as_str()), (Some("refused"), Some("alreadyIssued")), "{st}");

    // D is not on the list.
    let w = d.probe("letters.write", json!([d_got, { "reply": { "pages": [], "response": {} }, "route": { "post": d.mailbox } }])).await;
    assert_eq!(w["ok"], json!({ "waiting": "ballot" }), "a signed answer needs one too: {w}");
    d.round(&f).await;
    a.round(&f).await;
    a.round(&f).await;
    d.round(&f).await;
    let st = d.probe("letters.ballot", json!([d_got])).await["ok"].clone();
    assert_eq!((st["state"].as_str(), st["refused"].as_str()), (Some("refused"), Some("notInRange")), "{st}");
    let w = d.probe("letters.write", json!([d_got, { "reply": { "pages": [], "response": {} }, "route": { "post": d.mailbox } }])).await;
    assert_eq!((w["params"]["reason"].as_str(), w["params"]["why"].as_str()), (Some("ballotRefused"), Some("notInRange")), "{w}");

    // C asks first, then answers signed, with its ballot.
    assert_eq!(c.act("letters.ballot", json!([c_got, { "post": c.mailbox }])).await["ok"]["state"], "asked");
    c.round(&f).await;
    a.round(&f).await;
    a.round(&f).await;
    c.round(&f).await;
    assert_eq!(c.probe("letters.ballot", json!([c_got])).await["ok"]["state"], "ready");
    let sig: String = rusqlite::Connection::open(c.env.kernel.db_path()).unwrap().query_row("SELECT sig FROM ballot_mine", [], |r| r.get(0)).unwrap();
    // A ballot changed by one character, with another key: not taken.
    let k = onedesk_kernel::person::SeedSigner::new([9; 32], "");
    let mut bad = sig.clone().into_bytes();
    let n = bad.len() - 5;
    bad[n] = if bad[n] == b'A' { b'B' } else { b'A' };
    let forged = onedesk_formats::package::PackageFile {
        format: onedesk_formats::package::WRITE_FORMAT,
        publisher: "anonymous".into(),
        publisher_name: String::new(),
        root: lid.clone(),
        title: "Survey".into(),
        edition: 1,
        printing: 1,
        variant: "reply".into(),
        published_at: 1,
        resources: vec![],
        sealed: vec![],
        publisher_key: None,
        targets: Default::default(),
        signature: None,
        letter: Some(onedesk_formats::package::LetterMeta {
            id: "forged".into(),
            in_reply_to: Some(lid.clone()),
            reply: Some(json!({ "pages": [], "response": {} })),
            anonymous: Some(json!({ "key": k.public_key() })),
            ballot: Some(json!({ "key": k.public_key(), "sig": String::from_utf8(bad).unwrap() })),
            ..Default::default()
        }),
        requires: vec![],
        starter: false,
        changed: None,
    };
    let p = dir.path().join("forged.odletter");
    std::fs::write(&p, onedesk_formats::package::write_anonymous(&forged, &[], &k).unwrap()).unwrap();
    let e = a.c.call("letter.receive", json!({ "path": p.display().to_string() })).await.unwrap_err();
    assert_eq!(e.params.get("reason").map(String::as_str), Some("badBallot"), "{e:?}");
    // C's signed answer, with its ballot: taken, by name.
    let w = c.probe("letters.write", json!([c_got, { "reply": { "pages": [], "response": { "days": 1 } }, "route": { "post": c.mailbox } }])).await;
    assert!(w["ok"]["path"].is_string(), "{w}");
    c.round(&f).await;
    a.round(&f).await;
    let info = a.probe("letters.info", json!([sent])).await["ok"].clone();
    assert_eq!(info["ballots"], json!({ "issued": 2, "used": 2 }), "{info}");
    assert!(info["replies"].as_array().unwrap().iter().any(|r| r["from"]["name"] == "Chen"), "{info}");

    // What A keeps of the anonymous answer says nothing of B: the reply, its ballot mark, the audit of its taking.
    let db = rusqlite::Connection::open(a.env.kernel.db_path()).unwrap();
    let issued: Vec<String> = db.prepare("SELECT person FROM ballots_issued ORDER BY person").unwrap().query_map([], |r| r.get(0)).unwrap().map(Result::unwrap).collect();
    assert_eq!(issued.len(), 2, "whom ballots were given is kept: {issued:?}");
    let anon: (String, String, String) = db.query_row("SELECT from_key, from_name, payload FROM letter_replies WHERE from_name = ''", [], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).unwrap();
    let used: Vec<String> = db.prepare("SELECT letter || mark FROM ballots_used").unwrap().query_map([], |r| r.get(0)).unwrap().map(Result::unwrap).collect();
    let audit: Vec<String> = db.prepare("SELECT COALESCE(summary, '') FROM audit WHERE op IN ('ballot.use', 'letter.replied')").unwrap().query_map([], |r| r.get(0)).unwrap().map(Result::unwrap).collect();
    for text in [anon.0.clone(), anon.1.clone(), anon.2.clone()].iter().chain(used.iter()).chain(audit.iter()) {
        for who in [b.root.as_str(), b.fp.as_str(), "Bai"] {
            assert!(!text.contains(who), "{who} in {text}");
        }
    }
    let _ = (&c.env, &d.env);
}
