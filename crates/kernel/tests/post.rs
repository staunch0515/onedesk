#![cfg(feature = "post")]
//! Stage 6 §6.3–§6.9 (共-14, 共-14a, D572): letters between people through a shared mailbox. The mailbox here is a
//! folder the test reads and writes itself, behaving like a cloud drive (conflict copies, `._` files, files half
//! written beside the real ones); the app's goes through a plugin (`onedesk.store/1`). Temporary folders and an
//! in-memory keychain only; generic test plugins.

mod common;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use common::*;
use onedesk_kernel::sync::{BoxStore, Fut};
use serde_json::{json, Value};

const MAIL: &str = r#"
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
// Stage 6 §11.3 (D581): a routing goes on by itself when a reply comes (to whom `route` in storage says).
async function onReplied(ctx, e) {
  const r = await ctx.host.storage.get("route");
  if (!r) return;
  const info = await ctx.host.letters.info(e.letter);
  const sent = (info.chain && info.chain.sent) || [];
  const next = r.force || r.order.find((fp) => !sent.includes(fp));
  if (!next) return;
  let out;
  try {
    out = await ctx.host.letters.write(e.letter, { pages: r.pages, to: [next], subject: r.subject, rootKind: "letter", chain: { order: r.order }, route: r.file ? { file: r.file } : { post: r.mailbox } });
  } catch (err) {
    out = { error: err.code, params: err.params || {} };
  }
  const log = (await ctx.host.storage.get("log")) || [];
  log.push(out);
  await ctx.host.storage.set("log", log);
}
export default { activate(host) { host.commands.handle("probe", probe); host.events.on("letter.replied", onReplied); } };
"#;

/// A plugin that keeps files: its sync box kind and a mailbox kind. Its actions are never called here (the test hands
/// the kernel a folder of its own); they are there so the kinds are what the app's are.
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
            "requires": { "resources": true, "files": true },
            "contributes": {
                "kinds": [k("box", json!({ "letters": true })), k("sent", json!({})), k("letter", json!({})), k("page", json!({ "fields": { "text": { "type": "longtext" } } }))],
                "commands": [{ "id": "probe", "label": "probe", "icon": "box" }],
                "events": ["letter.replied"]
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

/* ------------------------------------------------------------------ a mailbox in a folder, like a cloud drive's */

struct Folder {
    dir: PathBuf,
    litter: Mutex<bool>,
}

impl Folder {
    fn new(dir: &Path) -> Arc<Folder> {
        std::fs::create_dir_all(dir).unwrap();
        Arc::new(Folder { dir: dir.to_path_buf(), litter: Mutex::new(true) })
    }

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
        walk(&self.dir, &self.dir, &mut v);
        v.sort();
        v
    }

    fn bytes(&self) -> BTreeMap<String, Vec<u8>> {
        self.all().into_iter().map(|n| (n.clone(), std::fs::read(self.dir.join(&n)).unwrap())).collect()
    }

    fn letters_in(&self, slot: &str) -> Vec<String> {
        self.all().into_iter().filter(|n| n.starts_with(&format!("to/{slot}/")) && n.ends_with(".odletter") && !n.contains("/._")).collect()
    }
}

impl BoxStore for Folder {
    fn list<'a>(&'a self, prefix: &'a str) -> Fut<'a, Vec<String>> {
        Box::pin(async move { Ok(self.all().into_iter().filter(|n| n.starts_with(prefix)).collect()) })
    }

    fn read<'a>(&'a self, name: &'a str) -> Fut<'a, Option<Vec<u8>>> {
        Box::pin(async move { Ok(std::fs::read(self.dir.join(name)).ok()) })
    }

    fn write<'a>(&'a self, name: &'a str, bytes: Vec<u8>) -> Fut<'a, bool> {
        Box::pin(async move {
            let path = self.dir.join(name);
            if path.exists() {
                return Ok(false);
            }
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, &bytes).unwrap();
            if *self.litter.lock().unwrap() {
                let base = path.file_name().unwrap().to_string_lossy().to_string();
                std::fs::write(path.with_file_name(format!("{base} (conflicted copy)")), b"conflict copy").unwrap();
                std::fs::write(path.with_file_name(format!("._{base}")), b"apple double").unwrap();
                std::fs::write(path.with_file_name(".tmp-half"), &bytes[..bytes.len() / 2]).unwrap();
            }
            Ok(true)
        })
    }

    fn replace<'a>(&'a self, name: &'a str, bytes: Vec<u8>) -> Fut<'a, ()> {
        Box::pin(async move {
            let path = self.dir.join(name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, &bytes).unwrap();
            Ok(())
        })
    }

    fn remove<'a>(&'a self, name: &'a str) -> Fut<'a, ()> {
        Box::pin(async move {
            let _ = std::fs::remove_file(self.dir.join(name));
            Ok(())
        })
    }
}

/* ------------------------------------------------------------------ people */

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
}

async fn person(root: &Path, name: &str, f: &Folder) -> W {
    let env = open_with(tempfile::tempdir().unwrap(), root, config_for(root));
    let c = Client::in_proc(env.kernel.clone());
    c.hello().await;
    c.ok("app.identityCreate", json!({ "name": name })).await;
    let me = c.ok("identity.get", json!({})).await;
    let fp = me["person"]["fingerprint"].as_str().unwrap().to_string();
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

async fn probe(c: &Client, method: &str, args: Value) -> Value {
    c.probe("test.mail", method, args).await
}

#[tokio::test(flavor = "multi_thread")]
async fn two_people_write_to_each_other_through_a_shared_folder() {
    let ptmp = tempfile::tempdir().unwrap();
    let root = plugins(ptmp.path());
    let ftmp = tempfile::tempdir().unwrap();
    let f = Folder::new(&ftmp.path().join("mailbox"));
    let a = person(&root, "Teacher", &f).await;
    let b = person(&root, "Student", &f).await;

    // The place is a mailbox; each put a card; litter of the cloud drive beside them.
    let names = f.all();
    assert!(names.contains(&"post.json".to_string()), "{names:?}");
    assert!(names.contains(&format!("cards/{}.odid", a.root)) && names.contains(&format!("cards/{}.odid", b.root)), "{names:?}");
    // A folder holding something else is not made a mailbox.
    let other = Folder::new(&ftmp.path().join("other"));
    std::fs::write(other.dir.join("notes.txt"), b"x").unwrap();
    let e = a.env.kernel.post_setup(&*other, &a.mailbox).await.unwrap_err();
    assert_eq!(e.params.get("reason").map(String::as_str), Some("notEmpty"));

    // First: each sees the other's card and adds it (B compared the fingerprint on the phone).
    let cards = a.env.kernel.post_cards(&*f).await.unwrap();
    assert_eq!((cards.as_array().unwrap().len(), cards[0]["name"].as_str()), (1, Some("Student")), "{cards}");
    a.env.kernel.post_add_card(&*f, cards[0]["fingerprint"].as_str().unwrap(), false).await.unwrap();
    let cards = b.env.kernel.post_cards(&*f).await.unwrap();
    b.env.kernel.post_add_card(&*f, cards[0]["fingerprint"].as_str().unwrap(), true).await.unwrap();
    assert_eq!(a.env.kernel.post_cards(&*f).await.unwrap(), json!([]), "known now");
    let contacts = probe(&b.c, "letters.contacts", json!([])).await["ok"].clone();
    assert_eq!((contacts[0]["name"].as_str(), contacts[0]["checked"].clone(), contacts[0]["canEncrypt"].clone()), (Some("Teacher"), json!(true), json!(true)));
    let to_b = probe(&a.c, "letters.contacts", json!([])).await["ok"][0]["id"].as_str().unwrap().to_string();
    // The mailbox is offered to letters.
    assert_eq!(probe(&a.c, "letters.mailboxes", json!([])).await["ok"], json!([{ "id": a.mailbox, "name": "Shared" }]));

    // A sends through the mailbox: kept until the round writes it into B's slot.
    let page = make(&a.c, "page", "Quiz", json!({ "text": "Seven times eight" })).await;
    let sent = make(&a.c, "sent", "Homework 1", json!({})).await;
    let w = probe(&a.c, "letters.write", json!([sent, { "pages": [page], "to": [to_b], "subject": "Homework one", "comment": "by Friday please", "rootKind": "letter", "route": { "post": a.mailbox } }])).await;
    assert_eq!(w["ok"]["path"], format!("post:{}", a.mailbox), "{w}");
    assert!(f.letters_in(&b.root).is_empty());
    let r = a.round(&f).await;
    assert_eq!(r["sent"], 1, "{r}");
    let slot = f.letters_in(&b.root);
    assert_eq!(slot.len(), 1, "{slot:?}");
    assert!(slot[0].starts_with(&format!("to/{}/{}-", b.root, a.root)), "{slot:?}");
    // Nothing of what it says can be read in the folder.
    for (name, bytes) in f.bytes() {
        let text = String::from_utf8_lossy(&bytes);
        for word in ["Seven times eight", "Homework one", "by Friday please", "Quiz"] {
            assert!(!text.contains(word), "{word} in {name}");
        }
    }

    // B takes it (B's device takes this mailbox's letters); says so in `took`; once.
    let r = b.round(&f).await;
    assert_eq!(r["received"].as_array().unwrap().len(), 1, "{r}");
    assert!(r["notices"].as_array().unwrap().is_empty(), "the litter is not touched: {r}");
    let took = String::from_utf8(std::fs::read(f.dir.join(format!("took/{}", b.root))).unwrap()).unwrap();
    assert!(took.contains(slot[0].rsplit('/').next().unwrap()), "{took}");
    let letter = r["received"][0].as_str().unwrap().to_string();
    assert_eq!(b.c.ok("resource.get", json!({ "id": letter })).await["kind"], "test.mail:letter");
    assert_eq!(b.round(&f).await["received"], json!([]));
    // A sees it taken and removes it.
    let r = a.round(&f).await;
    assert_eq!(r["removed"], 1, "{r}");
    assert!(f.letters_in(&b.root).is_empty());
    // B's `took` forgets it once it is gone.
    b.round(&f).await;
    assert_eq!(std::fs::read(f.dir.join(format!("took/{}", b.root))).unwrap(), b"");

    // B answers through the mailbox; A takes the reply.
    let w = probe(&b.c, "letters.write", json!([letter, { "reply": { "pages": [], "response": { "agree": true } }, "route": { "post": b.mailbox } }])).await;
    assert!(w["ok"]["path"].is_string(), "{w}");
    b.round(&f).await;
    assert_eq!(f.letters_in(&a.root).len(), 1);
    let r = a.round(&f).await;
    assert_eq!(r["received"].as_array().unwrap().len(), 1, "{r}");
    let info = probe(&a.c, "letters.info", json!([sent])).await["ok"].clone();
    assert_eq!(info["replies"][0]["response"]["agree"], true, "{info}");

    // A letter to anyone has no slot.
    let w = probe(&a.c, "letters.write", json!([sent, { "pages": [page], "to": [], "subject": "All", "route": { "post": a.mailbox } }])).await;
    assert_eq!(w["params"]["reason"], "noRecipient", "{w}");
    let _ = (&a.env, &b.env);
}

#[tokio::test(flavor = "multi_thread")]
async fn what_is_not_for_one_is_left_and_a_letter_not_taken_is_told() {
    let ptmp = tempfile::tempdir().unwrap();
    let root = plugins(ptmp.path());
    let ftmp = tempfile::tempdir().unwrap();
    let f = Folder::new(&ftmp.path().join("mailbox"));
    let a = person(&root, "Teacher", &f).await;
    let b = person(&root, "Student", &f).await;
    let c = person(&root, "Stranger", &f).await;
    for (x, y) in [(&a, &b), (&b, &a), (&c, &b)] {
        let name = y.c.ok("identity.get", json!({})).await["person"]["name"].clone();
        let fp = x.env.kernel.post_cards(&*f).await.unwrap().as_array().unwrap().iter().find(|v| v["name"] == name).unwrap()["fingerprint"].as_str().unwrap().to_string();
        x.env.kernel.post_add_card(&*f, &fp, false).await.unwrap();
    }
    let to_b = probe(&a.c, "letters.contacts", json!([])).await["ok"][0]["id"].as_str().unwrap().to_string();
    let page = make(&a.c, "page", "Quiz", json!({ "text": "x" })).await;
    let sent = make(&a.c, "sent", "Homework", json!({})).await;
    probe(&a.c, "letters.write", json!([sent, { "pages": [page], "to": [to_b], "subject": "Homework", "rootKind": "letter", "route": { "post": a.mailbox } }])).await;
    a.round(&f).await;
    let file = f.letters_in(&b.root)[0].clone();
    let bytes = std::fs::read(f.dir.join(&file)).unwrap();

    // Moved into the stranger's slot: not for them — left there, told, not taken.
    let in_c = format!("to/{}/{}-0000000000000001.odletter", c.root, a.root);
    std::fs::create_dir_all(f.dir.join(format!("to/{}", c.root))).unwrap();
    std::fs::write(f.dir.join(&in_c), &bytes).unwrap();
    let r = c.round(&f).await;
    assert_eq!((r["received"].clone(), r["notices"][0]["reason"].as_str()), (json!([]), Some("notForYou")), "{r}");
    assert!(f.dir.join(&in_c).exists());
    // A name saying it is from someone else (the stranger), or a byte changed: not taken.
    let renamed = format!("to/{}/{}-0000000000000002.odletter", b.root, c.root);
    std::fs::write(f.dir.join(&renamed), &bytes).unwrap();
    let mut bad = bytes.clone();
    let at = bad.len() * 3 / 4;
    bad[at] ^= 1;
    let changed = format!("to/{}/{}-0000000000000003.odletter", b.root, a.root);
    std::fs::write(f.dir.join(&changed), &bad).unwrap();
    // A name OneDesk never writes: not even looked at.
    std::fs::write(f.dir.join(format!("to/{}/{}-x y.odletter", b.root, a.root)), &bytes).unwrap();
    let r = b.round(&f).await;
    assert_eq!(r["received"].as_array().unwrap().len(), 1, "only the real one: {r}");
    let reasons: Vec<&str> = r["notices"].as_array().unwrap().iter().filter_map(|n| n["reason"].as_str()).collect();
    assert!(reasons.contains(&"badSender") && reasons.len() == 2, "{r}");
    let took = String::from_utf8(std::fs::read(f.dir.join(format!("took/{}", b.root))).unwrap()).unwrap();
    assert_eq!(took.lines().count(), 1, "{took}");

    // Only the device the mailbox names takes its letters (another of B's computers only sends).
    let w2 = probe(&a.c, "letters.write", json!([sent, { "pages": [page], "to": [to_b], "subject": "Homework", "rootKind": "letter", "route": { "post": a.mailbox } }])).await;
    assert!(w2["ok"].is_object(), "{w2}");
    a.round(&f).await;
    b.c.ok("page.save", json!({ "target": format!("resource:{}", b.mailbox), "changes": { "body.receiveOn": "someotherdevice" } })).await;
    assert_eq!(b.round(&f).await["received"], json!([]));

    // Not taken for a week: the sender is told once; the letter stays.
    let db = rusqlite::Connection::open(a.env.kernel.db_path()).unwrap();
    db.execute("UPDATE post_sent SET at = at - 8 * 24 * 3600 * 1000 WHERE taken IS NULL", []).unwrap();
    let r = a.round(&f).await;
    assert_eq!((r["notices"][0]["code"].as_str(), r["notices"][0]["name"].as_str()), (Some("notTaken"), Some("Student")), "{r}");
    assert_eq!(a.round(&f).await["notices"], json!([]), "once");
    assert!(f.letters_in(&b.root).iter().any(|n| n.contains(&a.root)));
    let _ = (&a.env, &b.env, &c.env);
}

/* ------------------------------------------------------------------ a routing (stage 6 §11, D581) */

async fn log_of(a: &W, n: usize) -> Value {
    for _ in 0..200 {
        let log = probe(&a.c, "storage.get", json!(["log"])).await["ok"].clone();
        if log.as_array().is_some_and(|l| l.len() >= n) {
            return log;
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    panic!("the handler never wrote {n} entries");
}

async fn reply(w: &W, f: &Folder, letter: &str, response: Value) {
    let r = probe(&w.c, "letters.write", json!([letter, { "reply": { "pages": [], "response": response }, "route": { "post": w.mailbox } }])).await;
    assert!(r["ok"].is_object(), "{r}");
    w.round(f).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_routing_goes_from_one_to_the_next_with_the_replies_before_checked() {
    let ptmp = tempfile::tempdir().unwrap();
    let root = plugins(ptmp.path());
    let ftmp = tempfile::tempdir().unwrap();
    let f = Folder::new(&ftmp.path().join("mailbox"));
    let a = person(&root, "Ann", &f).await;
    let b = person(&root, "Bo", &f).await;
    let c = person(&root, "Cy", &f).await;
    let d = person(&root, "Di", &f).await;
    // A knows all three; each knows A.
    for x in [&b, &c, &d] {
        let name = x.c.ok("identity.get", json!({})).await["person"]["name"].clone();
        let fp = a.env.kernel.post_cards(&*f).await.unwrap().as_array().unwrap().iter().find(|v| v["name"] == name).unwrap()["fingerprint"].as_str().unwrap().to_string();
        a.env.kernel.post_add_card(&*f, &fp, true).await.unwrap();
        let fp = x.env.kernel.post_cards(&*f).await.unwrap().as_array().unwrap().iter().find(|v| v["name"] == "Ann").unwrap()["fingerprint"].as_str().unwrap().to_string();
        x.env.kernel.post_add_card(&*f, &fp, true).await.unwrap();
    }
    let order = json!([b.fp, c.fp, d.fp]);
    let page = make(&a.c, "page", "Purchase request", json!({ "text": "Twelve chairs" })).await;
    let sent = make(&a.c, "sent", "Sign-off", json!({})).await;
    probe(&a.c, "storage.set", json!(["route", { "order": order, "pages": [page], "subject": "Sign-off", "mailbox": a.mailbox }])).await;

    // Not someone of the order, or more than one: refused. The first step goes to B only.
    let w = probe(&a.c, "letters.write", json!([sent, { "pages": [page], "to": [c.fp, b.fp], "subject": "Sign-off", "rootKind": "letter", "chain": { "order": order }, "route": { "post": a.mailbox } }])).await;
    assert_eq!(w["error"], "invalidParams", "{w}");
    // Not before the ones before it have answered.
    let w = probe(&a.c, "letters.write", json!([sent, { "pages": [page], "to": [c.fp], "subject": "Sign-off", "rootKind": "letter", "chain": { "order": order }, "route": { "post": a.mailbox } }])).await;
    assert_eq!(w["params"]["reason"], "chainNotAnswered", "{w}");
    let w = probe(&a.c, "letters.write", json!([sent, { "pages": [page], "to": [b.fp], "subject": "Sign-off", "rootKind": "letter", "chain": { "order": order }, "route": { "post": a.mailbox } }])).await;
    assert!(w["ok"].is_object(), "{w}");
    let info = probe(&a.c, "letters.info", json!([sent])).await["ok"].clone();
    assert_eq!((info["chain"]["order"].clone(), info["chain"]["sent"].clone(), info["to"].as_array().unwrap().len()), (order.clone(), json!([b.fp]), 3), "{info}");
    a.round(&f).await;
    assert!(f.letters_in(&c.root).is_empty() && f.letters_in(&d.root).is_empty());

    // B: step 1 of 3, nobody before. B agrees.
    let lb = b.round(&f).await["received"][0].as_str().unwrap().to_string();
    let ib = probe(&b.c, "letters.info", json!([lb])).await["ok"].clone();
    assert_eq!((ib["chain"]["step"].clone(), ib["chain"]["ofTotal"].clone(), ib["chain"]["before"].clone()), (json!(1), json!(3), json!([])), "{ib}");
    reply(&b, &f, &lb, json!({ "agree": "agree", "comment": "Fine by me" })).await;
    // Meanwhile a record was written under the request (as a review leaves one): the pages have grown inside, and
    // that does not stop it (stage 6 §11.3).
    a.c.ok("page.save", json!({ "target": format!("new:test.mail:page?parent={page}"), "changes": { "name": "Bo: Agree", "body.text": "Agree" } })).await;

    // A takes it; the handler passes it on to C by itself (through the mailbox).
    a.round(&f).await;
    let log = log_of(&a, 1).await;
    assert!(log[0]["path"].is_string(), "{log}");
    a.round(&f).await;
    let lc = c.round(&f).await["received"][0].as_str().unwrap().to_string();
    let ic = probe(&c.c, "letters.info", json!([lc])).await["ok"].clone();
    let before = &ic["chain"]["before"];
    assert_eq!((ic["chain"]["step"].clone(), before.as_array().unwrap().len()), (json!(2), 1), "{ic}");
    assert_eq!((before[0]["name"].as_str(), before[0]["verified"].clone(), before[0]["response"]["comment"].as_str()), (Some("Bo"), json!(true), Some("Fine by me")), "{ic}");
    assert_eq!(before[0]["from"]["fingerprint"], b.fp, "{ic}");

    // Before C answers, A's copy of B's answer is changed by a word: D sees B's signature not hold; C's does.
    let db = rusqlite::Connection::open(a.env.kernel.db_path()).unwrap();
    assert_eq!(db.execute("UPDATE letter_replies SET payload = replace(payload, 'Fine', 'Fiine') WHERE payload LIKE '%Fine by me%'", []).unwrap(), 1);
    reply(&c, &f, &lc, json!({ "agree": "agree", "comment": "Agreed" })).await;
    a.round(&f).await;
    log_of(&a, 2).await;
    a.round(&f).await;
    let ld = d.round(&f).await["received"][0].as_str().unwrap().to_string();
    let id = probe(&d.c, "letters.info", json!([ld])).await["ok"].clone();
    let before = &id["chain"]["before"];
    assert_eq!(id["chain"]["step"], 3, "{id}");
    assert_eq!((before[0]["verified"].clone(), before[1]["verified"].clone()), (json!(false), json!(true)), "{id}");
    // What B signed is shown, not what the list was changed to.
    assert_eq!(before[0]["response"]["comment"], "Fine by me", "{id}");

    // D reads; A has all three; nobody is left to send to.
    reply(&d, &f, &ld, json!({ "read": true })).await;
    a.round(&f).await;
    let info = probe(&a.c, "letters.info", json!([sent])).await["ok"].clone();
    assert_eq!((info["replies"].as_array().unwrap().len(), info["chain"]["sent"].clone()), (3, order.clone()), "{info}");

    // In the handler it goes on only as the user sent it: to someone sent it already, by a file, in another order, or
    // with something else in it — refused.
    let other = make(&a.c, "page", "Something else", json!({ "text": "Not this" })).await;
    for route in [json!({ "order": order, "pages": [page], "subject": "Sign-off", "mailbox": a.mailbox, "force": b.fp }),
                  json!({ "order": order, "pages": [page], "subject": "Sign-off", "file": "x.odletter", "force": d.fp }),
                  json!({ "order": [c.fp, b.fp, d.fp], "pages": [page], "subject": "Sign-off", "mailbox": a.mailbox, "force": d.fp }),
                  // A page from elsewhere put in: refused too.
                  json!({ "order": order, "pages": [page, other], "subject": "Sign-off", "mailbox": a.mailbox, "force": d.fp })] {
        let n = probe(&a.c, "storage.get", json!(["log"])).await["ok"].as_array().unwrap().len();
        probe(&a.c, "storage.set", json!(["route", route])).await;
        reply(&d, &f, &ld, json!({ "read": true, "comment": "again" })).await;
        a.round(&f).await;
        let log = log_of(&a, n + 1).await;
        assert_eq!(log[n]["error"], "denied", "{log}");
    }
    let _ = (&a.env, &b.env, &c.env, &d.env);
}


#[tokio::test(flavor = "multi_thread")]
async fn a_letter_seen_half_written_is_taken_once_it_is_whole() {
    // Found by the two-people random test (stage 6 §16): a cloud drive may show a file before all of it is down. It is
    // refused then (not a letter yet), and looked at again once its length changed; the same bad file is not.
    let ptmp = tempfile::tempdir().unwrap();
    let root = plugins(ptmp.path());
    let ftmp = tempfile::tempdir().unwrap();
    let f = Folder::new(&ftmp.path().join("mailbox"));
    *f.litter.lock().unwrap() = false;
    let a = person(&root, "Teacher", &f).await;
    let b = person(&root, "Student", &f).await;
    for (x, y) in [(&a, &b), (&b, &a)] {
        let name = y.c.ok("identity.get", json!({})).await["person"]["name"].clone();
        let fp = x.env.kernel.post_cards(&*f).await.unwrap().as_array().unwrap().iter().find(|v| v["name"] == name).unwrap()["fingerprint"].as_str().unwrap().to_string();
        x.env.kernel.post_add_card(&*f, &fp, true).await.unwrap();
    }
    let to_b = probe(&a.c, "letters.contacts", json!([])).await["ok"][0]["id"].as_str().unwrap().to_string();
    let page = make(&a.c, "page", "Quiz", json!({ "text": "x" })).await;
    let sent = make(&a.c, "sent", "Homework", json!({})).await;
    probe(&a.c, "letters.write", json!([sent, { "pages": [page], "to": [to_b], "subject": "Homework", "rootKind": "letter", "route": { "post": a.mailbox } }])).await;
    a.round(&f).await;
    let file = f.letters_in(&b.root)[0].clone();
    let whole = std::fs::read(f.dir.join(&file)).unwrap();
    std::fs::write(f.dir.join(&file), &whole[..whole.len() / 2]).unwrap();
    let r = b.round(&f).await;
    assert_eq!((r["received"].clone(), r["notices"][0]["code"].as_str()), (json!([]), Some("refused")), "{r}");
    // Still half: not looked at again, not told again.
    let r = b.round(&f).await;
    assert_eq!((r["received"].clone(), r["notices"].clone()), (json!([]), json!([])), "{r}");
    // Whole now: taken.
    std::fs::write(f.dir.join(&file), &whole).unwrap();
    let r = b.round(&f).await;
    assert_eq!(r["received"].as_array().unwrap().len(), 1, "{r}");
    let _ = (&a.env, &b.env);
}

#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn measure_an_empty_round_and_a_fifty_page_letter() {
    // Stage 6 §16 performance targets, run by hand (`cargo test -p onedesk-kernel --features post --test post --release
    // -- --ignored --nocapture measure`): a round that finds nothing within 50 ms; a 50-page letter taken within 2 s.
    // The folder is local here; a cloud drive's own delay is not the kernel's and is not counted.
    let ptmp = tempfile::tempdir().unwrap();
    let root = plugins(ptmp.path());
    let ftmp = tempfile::tempdir().unwrap();
    let f = Folder::new(&ftmp.path().join("mailbox"));
    *f.litter.lock().unwrap() = false;
    let a = person(&root, "Teacher", &f).await;
    let b = person(&root, "Student", &f).await;
    for (x, y) in [(&a, &b), (&b, &a)] {
        let name = y.c.ok("identity.get", json!({})).await["person"]["name"].clone();
        let fp = x.env.kernel.post_cards(&*f).await.unwrap().as_array().unwrap().iter().find(|v| v["name"] == name).unwrap()["fingerprint"].as_str().unwrap().to_string();
        x.env.kernel.post_add_card(&*f, &fp, true).await.unwrap();
    }
    let median = |mut v: Vec<f64>| {
        v.sort_by(|x, y| x.partial_cmp(y).unwrap());
        v[v.len() / 2]
    };
    b.round(&f).await;
    let mut empty = Vec::new();
    for _ in 0..21 {
        let t = std::time::Instant::now();
        b.round(&f).await;
        empty.push(t.elapsed().as_secs_f64() * 1000.0);
    }
    let to_b = probe(&a.c, "letters.contacts", json!([])).await["ok"][0]["id"].as_str().unwrap().to_string();
    let mut took = Vec::new();
    let mut size = 0;
    for n in 0..5 {
        // 50 pages of about 3,000 characters (the baseline's average page).
        let text = "Seven times eight is fifty-six; nine times nine is eighty-one. ".repeat(48);
        let mut pages = Vec::new();
        for i in 0..50 {
            pages.push(make(&a.c, "page", &format!("Page {n}-{i}"), json!({ "text": text })).await);
        }
        let sent = make(&a.c, "sent", &format!("Fifty {n}"), json!({})).await;
        let w = probe(&a.c, "letters.write", json!([sent, { "pages": pages, "to": [to_b], "subject": "Fifty pages", "rootKind": "letter", "route": { "post": a.mailbox } }])).await;
        assert!(w["ok"].is_object(), "{w}");
        a.round(&f).await;
        let file = f.letters_in(&b.root)[0].clone();
        size = std::fs::metadata(f.dir.join(&file)).unwrap().len();
        let t = std::time::Instant::now();
        let r = b.round(&f).await;
        took.push(t.elapsed().as_secs_f64() * 1000.0);
        assert_eq!(r["received"].as_array().unwrap().len(), 1, "{r}");
    }
    let (e, l) = (median(empty), median(took));
    println!("empty round: median {e:.1} ms (target < 50); a 50-page letter ({size} bytes, sealed) taken: median {l:.0} ms (target < 2000)");
    let _ = (&a.env, &b.env);
}
