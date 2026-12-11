#![cfg(feature = "letters")]
//! D487 §35 (docs/redesign/book.md, K19): letters and replies between workspaces — signed, addressed, put under a kind
//! that takes letters with ids of their own, answered only by a recipient and only to the letter sent. Temporary folders
//! and an in-memory keychain only; a generic test plugin (the kernel knows no homework, no memo).

mod common;

use std::path::{Path, PathBuf};

use common::*;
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
export default {
  activate(host) {
    host.commands.handle("probe", probe);
    // The same as an action, started from a window (a run: what makes a readable letter, D595).
    host.actions.handle("call", async (ctx, input) => {
      const [cap, op] = String(input.method).split(".");
      let out;
      try { const r = await ctx.host[cap][op](...(input.args || [])); out = { ok: r === undefined ? null : r }; }
      catch (e) { out = { error: e.code || String(e), params: e.params || {} }; }
      return { output: { type: "text", text: JSON.stringify(out) } };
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

fn plugins(dir: &Path) -> PathBuf {
    let root = plugins_with(dir, &[]);
    let pkg = root.join("test.mail").join("0.1.0");
    std::fs::create_dir_all(&pkg).unwrap();
    let k = |id: &str, extra: Value| {
        let mut v = json!({ "id": id, "label": id, "icon": "box", "tree": "resources", "draggable": true, "accepts": ["*"] });
        v.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        v
    };
    let m = json!({ "id": "test.mail", "version": "0.1.0", "apiVersion": "2", "name": "n", "icon": "box", "main": "main.js",
        "requires": { "resources": true, "files": true },
        "contributes": {
            "kinds": [k("box", json!({ "letters": true })), k("sent", json!({})), k("letter", json!({})),
                      k("page", json!({ "fields": { "text": { "type": "longtext" } } })),
                      k("doc", json!({ "fields": { "text": { "type": "longtext", "refs": true } } }))],
            "events": ["letter.received", "letter.replied", "letter.reply"],
            "commands": [{ "id": "probe", "label": "probe", "icon": "box" }],
            "actions": [{ "id": "call", "label": "call", "output": "text" }]
        } });
    std::fs::write(pkg.join("manifest.json"), serde_json::to_vec_pretty(&m).unwrap()).unwrap();
    std::fs::write(pkg.join("main.js"), MAIN).unwrap();
    root
}

struct W {
    env: Env,
    c: Client,
    out: PathBuf,
}

async fn side(root: &Path, name: &str) -> W {
    let env = open_with(tempfile::tempdir().unwrap(), root, config_for(root));
    let c = Client::in_proc(env.kernel.clone());
    c.hello().await;
    let out = env.path().join("out");
    std::fs::create_dir_all(&out).unwrap();
    c.ok("plugin.grantFolder", json!({ "plugin": "test.mail", "path": out.display().to_string() })).await;
    c.ok("app.identityCreate", json!({ "name": name })).await;
    W { env, c, out }
}

async fn make(c: &Client, kind: &str, parent: Option<&str>, name: &str, body: Value) -> String {
    let target = match parent {
        Some(p) => format!("new:test.mail:{kind}?parent={p}"),
        None => format!("new:test.mail:{kind}"),
    };
    let mut changes = json!({ "name": name });
    for (k, v) in body.as_object().unwrap() {
        changes[format!("body.{k}")] = v.clone();
    }
    c.ok("page.save", json!({ "target": target, "changes": changes })).await["page"]["resourceId"].as_str().unwrap().to_string()
}

/// B's card into A's contacts: the contact id.
async fn know(a: &W, b: &W) -> String {
    let card = b.out.join("card.odid");
    b.c.ok("app.identityExportCard", json!({ "path": card.display().to_string() })).await;
    a.c.ok("contact.importCard", json!({ "path": card.display().to_string() })).await["id"].as_str().unwrap().to_string()
}

fn reason(v: &Value) -> String {
    v["params"]["reason"].as_str().unwrap_or_default().to_string()
}

async fn events(c: &Client) -> Vec<Value> {
    for _ in 0..100 {
        let r = c.probe("test.mail", "storage.get", json!(["events"])).await;
        if let Some(s) = r["ok"].as_str() {
            let v: Vec<Value> = serde_json::from_str(s).unwrap();
            if !v.is_empty() {
                return v;
            }
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    vec![]
}

#[tokio::test(flavor = "multi_thread")]
async fn a_letter_goes_to_its_recipient_and_the_reply_comes_back_to_it() {
    let ptmp = tempfile::tempdir().unwrap();
    let root = plugins(ptmp.path());
    let a = side(&root, "Teacher").await;
    let b = side(&root, "Student").await;
    let c3 = side(&root, "Stranger").await;
    let to_b = know(&a, &b).await;
    let page = make(&a.c, "page", None, "Quiz", json!({ "text": "2+2" })).await;
    let sent = make(&a.c, "sent", None, "Homework 1", json!({})).await;
    let path = a.out.join("hw.odletter").display().to_string();
    let w = a.c.probe("test.mail", "letters.write", json!([sent, { "pages": [page], "to": [to_b], "subject": "Homework 1", "comment": "by Friday", "due": "2026-12-01",
        "tasks": [{ "page": page, "task": "answer", "label": "Answer" }], "rootKind": "letter", "path": path }])).await;
    assert!(w["ok"]["letter"].is_string(), "{w}");
    // Nothing to send without an identity... (B has one; a fresh workspace has none.)
    // The recipient: who, what, where it may go.
    let i = b.c.ok("letter.inspect", json!({ "path": path })).await;
    assert_eq!((i["kind"].as_str(), i["subject"].as_str(), i["due"].as_str(), i["pages"].clone(), i["refused"].clone()), (Some("letter"), Some("Homework 1"), Some("2026-12-01"), json!(1), json!("noInbox")), "{i}");
    assert_eq!(i["from"]["name"], "Teacher");
    assert_eq!(i["from"]["known"], "unknown");
    // No inbox yet.
    assert_eq!(i["places"], json!([]));
    let e = b.c.call("letter.receive", json!({ "path": path })).await.unwrap_err();
    assert_eq!(e.params.get("reason").map(String::as_str), Some("noInbox"));
    let inbox = make(&b.c, "box", None, "Inbox", json!({})).await;
    let r = b.c.ok("letter.receive", json!({ "path": path })).await;
    let letter = r["resource"].as_str().unwrap().to_string();
    let got = b.c.ok("resource.get", json!({ "id": letter })).await;
    assert_eq!((got["kind"].as_str(), got["parentId"].as_str(), got["readOnly"].clone()), (Some("test.mail:letter"), Some(inbox.as_str()), json!(false)));
    let kids = b.c.ok("tree.children", json!({ "tree": "resources", "parent": letter })).await;
    let copy = kids["nodes"][0]["key"].as_str().unwrap().to_string();
    assert_ne!(copy, page, "the letter's ids are its own");
    let cp = b.c.ok("resource.get", json!({ "id": copy })).await;
    assert_eq!((cp["readOnly"].clone(), cp["body"]["text"].as_str()), (json!(true), Some("2+2")));
    // The letters plugin knows what it is: from whom, which page was which.
    let info = b.c.probe("test.mail", "letters.info", json!([copy])).await["ok"].clone();
    assert_eq!((info["dir"].as_str(), info["subject"].as_str(), info["from"]["name"].as_str()), (Some("in"), Some("Homework 1"), Some("Teacher")));
    assert_eq!(info["pages"][0]["id"], copy.as_str());
    assert_eq!(info["tasks"][0]["page"], copy.as_str(), "tasks name the pages as the recipient has them");
    // It was told; the sender is in the contacts now.
    let ev = events(&b.c).await;
    assert_eq!((ev[0]["name"].as_str(), ev[0]["e"]["letter"].as_str()), (Some("letter.received"), Some(letter.as_str())));
    assert_eq!(b.c.ok("tree.children", json!({ "tree": "contacts" })).await["nodes"][0]["label"], "Teacher");
    // Once.
    assert_eq!(b.c.ok("letter.inspect", json!({ "path": path })).await["refused"], "alreadyReceived");
    // Not for anyone else; not for the sender.
    make(&c3.c, "box", None, "Inbox", json!({})).await;
    assert_eq!(c3.c.ok("letter.inspect", json!({ "path": path })).await["refused"], "notForYou");
    assert_eq!(a.c.ok("letter.inspect", json!({ "path": path })).await["refused"], "ownPackage");
    // Sealed (stage 6 §6.2): nothing of what it says can be read in the file; a stranger sees only that.
    let mut bytes = std::fs::read(&path).unwrap();
    for word in ["by Friday", "Homework", "2+2", "Quiz"] {
        assert!(!String::from_utf8_lossy(&bytes).contains(word), "{word} in the file");
    }
    let i = c3.c.ok("letter.inspect", json!({ "path": path })).await;
    assert_eq!((i["sealed"].clone(), i["subject"].as_str(), i["from"].clone()), (json!(true), Some(""), Value::Null), "{i}");
    let e = c3.c.call("letter.receive", json!({ "path": path })).await.unwrap_err();
    assert_eq!(e.params.get("reason").map(String::as_str), Some("notForYou"));
    // Changed on the way: not taken.
    let at = bytes.len() * 3 / 4;
    bytes[at] ^= 1;
    let bad = b.out.join("bad.odletter");
    std::fs::write(&bad, &bytes).unwrap();
    let r = b.c.call("letter.inspect", json!({ "path": bad.display().to_string() })).await;
    assert!(r.is_err() || r.as_ref().unwrap()["refused"] != Value::Null, "{r:?}");

    // The reply: what was done for each page, and the response; only back to the letter sent.
    let rpath = b.out.join("hw-reply.odletter").display().to_string();
    let w = b.c.probe("test.mail", "letters.write", json!([letter, { "reply": { "pages": [{ "page": copy, "task": "answer", "data": { "score": 8, "total": 10 }, "summary": "8/10" }], "response": { "agree": true, "comment": "done" } }, "path": rpath }])).await;
    assert!(w["ok"]["path"].is_string(), "{w}");
    let i = a.c.ok("letter.inspect", json!({ "path": rpath })).await;
    assert_eq!((i["kind"].as_str(), i["inReplyTo"].as_str(), i["from"]["name"].as_str(), i["refused"].clone()), (Some("reply"), Some("Homework 1"), Some("Student"), Value::Null));
    assert_eq!(i["sealed"], true, "a reply is sealed too");
    assert_eq!(c3.c.ok("letter.inspect", json!({ "path": rpath })).await["refused"], "notForYou");
    a.c.ok("letter.receive", json!({ "path": rpath })).await;
    let info = a.c.probe("test.mail", "letters.info", json!([sent])).await["ok"].clone();
    assert_eq!(info["replies"].as_array().unwrap().len(), 1);
    assert_eq!((info["replies"][0]["from"]["name"].as_str(), info["replies"][0]["from"]["known"].as_str()), (Some("Student"), Some("unchecked")));
    assert_eq!(info["replies"][0]["pages"][0]["page"], page.as_str(), "the page as the sender has it");
    assert_eq!(info["replies"][0]["response"]["comment"], "done");
    // The page's role and the letter's are told.
    let mut ev = events(&a.c).await;
    for _ in 0..100 {
        if ev.iter().any(|x| x["name"] == "letter.reply") && ev.iter().any(|x| x["name"] == "letter.replied") {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        ev = events(&a.c).await;
    }
    let reply = ev.iter().find(|x| x["name"] == "letter.reply").unwrap();
    assert_eq!((reply["e"]["page"].as_str(), reply["e"]["data"]["score"].clone(), reply["e"]["from"]["name"].as_str()), (Some(page.as_str()), json!(8), Some("Student")));
    assert!(ev.iter().any(|x| x["name"] == "letter.replied" && x["e"]["letter"] == sent.as_str()));
    // Replying again replaces the first.
    let rpath2 = b.out.join("hw-reply-2.odletter").display().to_string();
    let w = b.c.probe("test.mail", "letters.write", json!([letter, { "reply": { "pages": [], "response": { "agree": false } }, "path": rpath2 }])).await;
    assert!(w["ok"].is_object(), "{w}");
    // A file is never written over.
    let e = b.c.probe("test.mail", "letters.write", json!([letter, { "reply": { "pages": [] }, "path": rpath2 }])).await;
    assert!(e["error"].is_string(), "{e}");
    a.c.ok("letter.receive", json!({ "path": rpath2 })).await;
    let info = a.c.probe("test.mail", "letters.info", json!([sent])).await["ok"].clone();
    assert_eq!((info["replies"].as_array().unwrap().len(), info["replies"][0]["response"]["agree"].clone()), (1, json!(false)));
    // Audited.
    assert_eq!(a.c.ok("audit.list", json!({ "operation": "letter.send" })).await.as_array().unwrap().len(), 1);
    let _ = (&a.env, &b.env, &c3.env);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_letter_to_anyone_and_what_cannot_be_sent() {
    let ptmp = tempfile::tempdir().unwrap();
    let root = plugins(ptmp.path());
    let a = side(&root, "Teacher").await;
    let b = side(&root, "Student").await;
    let page = make(&a.c, "page", None, "Notice", json!({ "text": "Sports day" })).await;
    let sent = make(&a.c, "sent", None, "To all", json!({})).await;
    let path = a.out.join("all.odletter").display().to_string();
    // No pages, too many pages, a foreign root: refused.
    let e = a.c.probe("test.mail", "letters.write", json!([sent, { "pages": [], "path": path }])).await;
    assert_eq!(e["error"], "invalidParams", "{e}");
    // To anyone.
    // Several pages: what was signed checks out every time (it is written out again in the same order).
    let more: Vec<String> = {
        let mut v = vec![page.clone()];
        for i in 0..6 {
            v.push(make(&a.c, "page", None, &format!("P{i}"), json!({ "text": i.to_string() })).await);
        }
        v
    };
    a.c.probe("test.mail", "letters.write", json!([sent, { "pages": more, "subject": "Sports day", "path": path }])).await;
    make(&b.c, "box", None, "Inbox", json!({})).await;
    for _ in 0..8 {
        assert_eq!(b.c.ok("letter.inspect", json!({ "path": path })).await["refused"], Value::Null);
    }
    b.c.ok("letter.receive", json!({ "path": path })).await;
    // Without an identity nothing is sent.
    a.c.ok("app.identityDelete", json!({})).await;
    let e = a.c.probe("test.mail", "letters.write", json!([sent, { "pages": [page], "path": path }])).await;
    assert_eq!(reason(&e), "noIdentity", "{e}");
}

/// Stage 1 §3.9: a letter of format 1 (as sent before stage 1) is received; the reply to it is format 2.
#[tokio::test(flavor = "multi_thread")]
async fn a_letter_of_format_1_is_received_and_answered_in_format_2() {
    let ptmp = tempfile::tempdir().unwrap();
    let root = plugins(ptmp.path());
    let (env, keys) = open_keeping_keys(tempfile::tempdir().unwrap(), &root);
    let c = Client::in_proc(env.kernel.clone());
    c.hello().await;
    let out = env.path().join("out");
    std::fs::create_dir_all(&out).unwrap();
    c.ok("plugin.grantFolder", json!({ "plugin": "test.mail", "path": out.display().to_string() })).await;
    c.ok("app.identityCreate", json!({ "name": "Teacher" })).await;
    let a = W { env, c, out };
    let b = side(&root, "Student").await;
    let to_b = know(&a, &b).await;
    let page = make(&a.c, "page", None, "Quiz", json!({ "text": "2+2" })).await;
    let sent = make(&a.c, "sent", None, "Homework", json!({})).await;
    let path = a.out.join("hw.odletter").display().to_string();
    // To anyone: format 1 letters were never sealed.
    let w = a.c.probe("test.mail", "letters.write", json!([sent, { "pages": [page], "to": [], "subject": "Homework", "rootKind": "letter", "path": path }])).await;
    assert!(w["ok"]["letter"].is_string(), "{w}");
    let _ = to_b;
    let format = |p: &str| onedesk_formats::package::read(&std::fs::read(p).unwrap()).unwrap().format;
    assert_eq!(format(&path), 2);
    let old = a.out.join("hw-v1.odletter").display().to_string();
    std::fs::write(&old, as_format_1(&std::fs::read(&path).unwrap(), Some(identity_seed(&keys)))).unwrap();
    assert_eq!(format(&old), 1);
    make(&b.c, "box", None, "Inbox", json!({})).await;
    let i = b.c.ok("letter.inspect", json!({ "path": old })).await;
    assert_eq!((i["from"]["name"].as_str(), i["refused"].clone()), (Some("Teacher"), Value::Null), "{i}");
    let letter = b.c.ok("letter.receive", json!({ "path": old })).await["resource"].as_str().unwrap().to_string();
    // Unsigned, format 1: refused like a wrong signature.
    let unsigned = a.out.join("hw-v1-unsigned.odletter").display().to_string();
    std::fs::write(&unsigned, as_format_1(&std::fs::read(&path).unwrap(), None)).unwrap();
    assert_eq!(b.c.ok("letter.inspect", json!({ "path": unsigned })).await["refused"], "badSignature");
    // A format 1 signature carries no card: the reply is sealed only once A's card is here.
    let rpath = b.out.join("reply.odletter").display().to_string();
    let e = b.c.probe("test.mail", "letters.write", json!([letter, { "reply": { "pages": [], "response": { "agree": true } }, "path": rpath }])).await;
    assert_eq!((reason(&e).as_str(), e["params"]["name"].as_str()), ("noCard", Some("Teacher")), "{e}");
    know(&b, &a).await;
    let w = b.c.probe("test.mail", "letters.write", json!([letter, { "reply": { "pages": [], "response": { "agree": true } }, "path": rpath }])).await;
    assert!(w["ok"]["path"].is_string(), "{w}");
    assert!(onedesk_formats::envelope::header(&std::fs::read(&rpath).unwrap()).is_ok(), "sealed");
    a.c.ok("letter.receive", json!({ "path": rpath })).await;
    let info = a.c.probe("test.mail", "letters.info", json!([sent])).await["ok"].clone();
    assert_eq!(info["replies"][0]["response"]["agree"], true);
}

/// Stage 6 §6.2: no card, no letter; the card a letter carries is kept, so the answer can be sealed; the sender's own
/// devices can read what it sent.
#[tokio::test(flavor = "multi_thread")]
async fn a_letter_is_sealed_only_for_people_whose_card_is_here() {
    let ptmp = tempfile::tempdir().unwrap();
    let root = plugins(ptmp.path());
    let a = side(&root, "Teacher").await;
    let b = side(&root, "Student").await;
    let page = make(&a.c, "page", None, "Quiz", json!({ "text": "2+2" })).await;
    let sent = make(&a.c, "sent", None, "Homework", json!({})).await;
    let path = a.out.join("hw.odletter").display().to_string();
    // A fingerprint with no card here: refused, saying whose card is needed.
    let stranger = "aaaa bbbb cccc dddd eeee ffff 0000 1111";
    let e = a.c.probe("test.mail", "letters.write", json!([sent, { "pages": [page], "to": [stranger], "subject": "Homework", "path": path }])).await;
    assert_eq!((reason(&e).as_str(), e["params"]["name"].as_str()), ("noCard", Some(stranger)), "{e}");
    assert!(!std::path::Path::new(&path).exists(), "nothing written");
    // With the card: sealed; the contact says it can be.
    let to_b = know(&a, &b).await;
    let contacts = a.c.probe("test.mail", "letters.contacts", json!([])).await["ok"].clone();
    assert_eq!(contacts[0]["canEncrypt"], true, "{contacts}");
    a.c.probe("test.mail", "letters.write", json!([sent, { "pages": [page], "to": [to_b], "subject": "Homework", "path": path }])).await;
    assert!(onedesk_formats::envelope::header(&std::fs::read(&path).unwrap()).is_ok());
    // The sender opens its own (another of its computers would too).
    assert_eq!(a.c.ok("letter.inspect", json!({ "path": path })).await["refused"], "ownPackage");
    // B keeps A's card from the letter: A can be answered, sealed, without exchanging cards first.
    make(&b.c, "box", None, "Inbox", json!({})).await;
    let letter = b.c.ok("letter.receive", json!({ "path": path })).await["resource"].as_str().unwrap().to_string();
    let contacts = b.c.probe("test.mail", "letters.contacts", json!([])).await["ok"].clone();
    assert_eq!((contacts[0]["name"].as_str(), contacts[0]["canEncrypt"].clone()), (Some("Teacher"), json!(true)), "{contacts}");
    let rpath = b.out.join("reply.odletter").display().to_string();
    let w = b.c.probe("test.mail", "letters.write", json!([letter, { "reply": { "pages": [], "response": { "agree": true } }, "path": rpath }])).await;
    assert!(w["ok"]["path"].is_string(), "{w}");
    a.c.ok("letter.receive", json!({ "path": rpath })).await;
    let _ = (&a.env, &b.env);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_slip_to_keep_carries_the_issuers_stamp_and_what_it_is_and_may_be_filed() {
    // Stage 6 §7 (D573): the issuer stamps the slip, sends it to keep (its facts and readable text, a receipt asked);
    // the recipient sees the issuer's stamp valid, files the page in a folder of its own (still a read-only copy, still
    // the letter's); a stamp that does not check is shown invalid.
    let ptmp = tempfile::tempdir().unwrap();
    let root = plugins(ptmp.path());
    let a = side(&root, "Shop").await;
    let b = side(&root, "Customer").await;
    let to_b = know(&a, &b).await;
    let slip = make(&a.c, "page", None, "Slip CK-003", json!({ "text": "Paper 2 × 640" })).await;
    let s = a.c.probe("test.mail", "resources.stamp", json!([slip, { "label": "Posted", "signer": "Shop" }])).await;
    assert!(s["ok"]["stamps"][0].is_object(), "{s}");
    let sent = make(&a.c, "sent", None, "Slip", json!({})).await;
    let path = a.out.join("slip.odletter").display().to_string();
    let kept = json!([{ "page": slip, "facts": { "issuer": "Shop", "number": "CK-003", "amount": "1280.00", "nothing": 3 }, "text": "# Slip CK-003\n\n| Paper | 2 |" }]);
    let w = a.c.probe("test.mail", "letters.write", json!([sent, { "pages": [slip], "to": [to_b], "subject": "Slip", "tasks": [{ "page": slip, "task": "keep", "label": "Keep" }],
        "kept": kept, "receipt": true, "rootKind": "letter", "path": path }])).await;
    assert!(w["ok"]["letter"].is_string(), "{w}");
    // A page not in the letter, or text too long: refused.
    let e = a.c.probe("test.mail", "letters.write", json!([sent, { "pages": [slip], "kept": [{ "page": sent, "text": "" }], "path": a.out.join("x.odletter").display().to_string() }])).await;
    assert_eq!(e["error"], "invalidParams", "{e}");

    let inbox = make(&b.c, "box", None, "Inbox", json!({})).await;
    let letter = b.c.ok("letter.receive", json!({ "path": path })).await["resource"].as_str().unwrap().to_string();
    let copy = b.c.ok("tree.children", json!({ "tree": "resources", "parent": letter })).await["nodes"][0]["key"].as_str().unwrap().to_string();
    let info = b.c.probe("test.mail", "letters.info", json!([copy])).await["ok"].clone();
    assert_eq!(info["receipt"], json!(true));
    assert_eq!(info["kept"], json!([{ "page": copy, "facts": { "issuer": "Shop", "number": "CK-003", "amount": "1280.00" }, "text": "# Slip CK-003\n\n| Paper | 2 |" }]));
    assert_eq!(info["stamps"][0]["page"], copy.as_str());
    assert_eq!((info["stamps"][0]["stamps"][0]["label"].as_str(), info["stamps"][0]["stamps"][0]["verified"].as_str()), (Some("Posted"), Some("valid")), "{info}");
    let got = b.c.ok("resource.get", json!({ "id": copy })).await;
    assert_eq!((got["stamps"][0]["verified"].as_str(), got["stamps"][0]["signedBy"]["name"].as_str()), (Some("valid"), Some("Shop")), "{got}");

    // Filed in a folder of the recipient's own: moved, still a read-only copy, still the letter's; not into another copy.
    let folder = make(&b.c, "box", None, "Receipts", json!({})).await;
    b.c.ok("tree.move", json!({ "tree": "resources", "key": copy, "target": folder, "position": "inside" })).await;
    let got = b.c.ok("resource.get", json!({ "id": copy })).await;
    assert_eq!((got["parentId"].as_str(), got["readOnly"].clone(), got["stamps"][0]["verified"].as_str()), (Some(folder.as_str()), json!(true), Some("valid")));
    assert_eq!(b.c.probe("test.mail", "letters.info", json!([copy])).await["ok"]["subject"], "Slip");
    let e = b.c.call("page.save", json!({ "target": format!("resource:{copy}"), "changes": { "body.text": "Paper 3" } })).await;
    assert!(e.is_err());
    let other = make(&b.c, "box", None, "Other", json!({})).await;
    let e = b.c.call("tree.move", json!({ "tree": "resources", "key": other, "target": copy, "position": "inside" })).await.unwrap_err();
    assert_eq!(e.params.get("reason").map(String::as_str), Some("readOnlyCopy"));
    // The letters plugin files it for the user (a rule of theirs): only pages of its own letters, only into a resource.
    let ledger = make(&b.c, "box", None, "Ledger of receipts", json!({})).await;
    let p = b.c.probe("test.mail", "letters.place", json!([copy, ledger])).await;
    assert!(p.get("error").is_none(), "{p}");
    // The place may be another plugin's, which it cannot read: its name comes back to say where the page went.
    assert_eq!(p["ok"]["name"], "Ledger of receipts", "{p}");
    assert_eq!(b.c.ok("resource.get", json!({ "id": copy })).await["parentId"], ledger.as_str());
    assert_eq!(b.c.probe("test.mail", "letters.place", json!([ledger, folder])).await["error"], "invalid");
    assert_eq!(b.c.probe("test.mail", "letters.place", json!([copy, "nowhere"])).await["error"], "notFound");
    // The letter deleted: the filed page stays.
    b.c.ok("resource.delete", json!({ "id": letter })).await;
    assert!(b.c.ok("resource.get", json!({ "id": copy })).await["deletedAt"].is_null());
    let _ = inbox;

    // A stamp that does not check (here: its signature changed where it is kept) shows invalid.
    fn find(d: &Path) -> Option<PathBuf> {
        for e in std::fs::read_dir(d).ok()?.flatten() {
            let p = e.path();
            if p.file_name().is_some_and(|n| n == "workspace.db") {
                return Some(p);
            }
            if p.is_dir() {
                if let Some(f) = find(&p) {
                    return Some(f);
                }
            }
        }
        None
    }
    let conn = rusqlite::Connection::open(find(&b.env.path()).expect("workspace.db")).unwrap();
    let extra: String = conn.query_row("SELECT extra_json FROM letters WHERE dir = 'in'", [], |r| r.get(0)).unwrap();
    let mut x: Value = serde_json::from_str(&extra).unwrap();
    x["stamps"][0]["contentHash"] = json!("00");
    conn.execute("UPDATE letters SET extra_json = ?1 WHERE dir = 'in'", [x.to_string()]).unwrap();
    drop(conn);
    let got = b.c.ok("resource.get", json!({ "id": copy })).await;
    assert_eq!(got["stamps"][0]["verified"].as_str(), Some("invalid"), "{got}");
}

/// 7-0 §4.5 (D599): a letter signed, or an envelope sealed, in a way this OneDesk does not know yet is answered "update
/// OneDesk" (`tooNew`, `what: alg`, the algorithm's name) — not "the signature is wrong" — and is not taken.
#[tokio::test(flavor = "multi_thread")]
async fn a_letter_signed_or_sealed_in_a_newer_way_says_update_not_bad_signature() {
    let ptmp = tempfile::tempdir().unwrap();
    let root = plugins(ptmp.path());
    let b = side(&root, "Student").await;
    make(&b.c, "box", None, "Inbox", json!({})).await;
    let data = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../formats/tests/data");
    for (file, name) in [("alg-letter.odletter", "test-dup"), ("alg-envelope.odenv", "test-dup-kem-hkdf-sha256-chacha20poly1305")] {
        let path = b.out.join(file);
        std::fs::copy(data.join(file), &path).unwrap();
        let path = path.display().to_string();
        for m in ["letter.inspect", "letter.receive"] {
            let e = b.c.call(m, json!({ "path": path })).await.unwrap_err();
            let p = |k: &str| e.params.get(k).map(String::as_str);
            assert_eq!((p("reason"), p("what"), p("name")), (Some("tooNew"), Some("alg"), Some(name)), "{m} {file}: {e:?}");
        }
    }
    let _ = &b.env;
}

/// 7-0 §6 (D600): what was sent and received is kept as its signed bytes, unchanged — the sender's stub, the
/// recipient's original (after the envelope) — and stays when the letter is deleted and the trash emptied; checked
/// again, it is what it was.
#[tokio::test(flavor = "multi_thread")]
async fn the_originals_of_a_letter_and_its_reply_stay_after_the_trash_is_emptied() {
    let ptmp = tempfile::tempdir().unwrap();
    let root = plugins(ptmp.path());
    let a = side(&root, "Teacher").await;
    let b = side(&root, "Student").await;
    let to_b = know(&a, &b).await;
    let page = make(&a.c, "page", None, "Quiz", json!({ "text": "2+2" })).await;
    let sent = make(&a.c, "sent", None, "Homework", json!({})).await;
    let path = a.out.join("hw.odletter").display().to_string();
    a.c.probe("test.mail", "letters.write", json!([sent, { "pages": [page], "to": [to_b], "subject": "Homework", "path": path }])).await;
    make(&b.c, "box", None, "Inbox", json!({})).await;
    let letter = b.c.ok("letter.receive", json!({ "path": path })).await["resource"].as_str().unwrap().to_string();
    let rpath = b.out.join("reply.odletter").display().to_string();
    b.c.probe("test.mail", "letters.write", json!([letter, { "reply": { "pages": [], "response": { "agree": true } }, "path": rpath }])).await;
    a.c.ok("letter.receive", json!({ "path": rpath })).await;
    // The cards that came in (D830) are originals of their contacts, not of the letter.
    let whats = |v: &Value| -> Vec<String> { let mut w: Vec<String> = v.as_array().unwrap().iter().map(|o| o["what"].as_str().unwrap().to_string()).filter(|w| w != "card").collect(); w.sort(); w };
    let mine = a.c.ok("original.list", json!({})).await;
    assert_eq!(whats(&mine), ["letter-out", "reply-in"], "{mine}");
    let theirs = b.c.ok("original.list", json!({ "resource": letter })).await;
    assert_eq!(whats(&theirs), ["letter-in", "reply-out"], "{theirs}");
    // The same letter on both sides: the sender's stub is the very bytes the recipient took out of the envelope.
    let digest = |v: &Value, w: &str| v.as_array().unwrap().iter().find(|o| o["what"] == w).unwrap()["digest"].as_str().unwrap().to_string();
    assert_eq!(digest(&mine, "letter-out"), digest(&theirs, "letter-in"));
    assert_eq!(digest(&mine, "reply-in"), digest(&theirs, "reply-out"));
    assert!(onedesk_formats::envelope::header(&std::fs::read(&path).unwrap()).is_ok(), "the file went sealed");
    // Deleted, the trash emptied: the original is still there, and checks as before.
    let d = digest(&theirs, "letter-in");
    let before = b.c.ok("original.check", json!({ "digest": d })).await;
    assert_eq!((before["signing"]["status"].as_str(), before["signing"]["name"].as_str()), (Some("valid"), Some("Teacher")), "{before}");
    b.c.ok("resource.delete", json!({ "id": letter })).await;
    b.c.ok("resource.purge", json!({ "id": letter })).await;
    let gone = b.c.call("resource.get", json!({ "id": letter })).await;
    assert!(gone.as_ref().map_or(true, |v| v.is_null()), "{gone:?}");
    let left = b.c.ok("original.list", json!({})).await;
    assert_eq!(whats(&left), ["letter-in", "reply-out"], "{left}");
    assert!(left.as_array().unwrap().iter().all(|o| o["here"] == true), "{left}");
    assert_eq!(b.c.ok("original.check", json!({ "digest": d })).await, before);
    // Files nobody uses go after a day; an original is not one of them.
    b.env.kernel.execute_for_test(onedesk_kernel::pipeline::Actor::User, onedesk_kernel::pipeline::Command::BlobPut {
        info: onedesk_protocol::BlobInfo { blob: "0".repeat(64), r#type: "image/png".into(), size: 1, width: None, height: None }, cutoff: i64::MAX }).await.unwrap();
    assert_eq!(b.c.ok("original.check", json!({ "digest": d })).await, before);
    // One not kept here.
    let e = b.c.call("original.check", json!({ "digest": "f".repeat(64) })).await.unwrap_err();
    assert_eq!(e.code, onedesk_protocol::ErrorCode::NotFound);
    let _ = &a.env;
}

/* ------------------------------------------------------------------ readable letters (D594, D595) */

/// A request from a window (`w`), as the main process passes it on.
async fn from_window(c: &Client, w: &str, method: &str, params: Value) -> Result<Value, onedesk_protocol::ProtocolError> {
    static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(2_000_000);
    let id = N.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    let req = onedesk_protocol::Request { id, method: method.into(), params, client: Some(w.into()), actor: None, address: None };
    let r = c.raw(serde_json::to_string(&req).unwrap(), id).await;
    match r.error {
        Some(e) => Err(e),
        None => Ok(r.result.unwrap_or(Value::Null)),
    }
}

/// `ctx.host.<method>(...args)` in a run started from window `w1`: the run's id.
async fn start_call(c: &Client, method: &str, args: Value) -> String {
    let id = from_window(c, "w1", "run.start", json!({ "action": "test.mail:call", "target": "core:none", "tabId": "t", "input": { "method": method, "args": args } })).await.unwrap();
    id.as_str().unwrap().to_string()
}

async fn finish(c: &Client, id: &str) -> Value {
    for _ in 0..1500 {
        let r = c.ok("run.get", json!({ "id": id })).await;
        if r["status"] != "running" {
            assert_eq!(r["status"], "success", "{r}");
            return serde_json::from_str(r["output"]["text"].as_str().unwrap()).unwrap();
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    panic!("run did not end");
}

/// One page, as a window's `createPDF` would give (a cross-reference table).
fn a_pdf(text: &str) -> Vec<u8> {
    let objects = [
        "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_string(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] /Contents 4 0 R >>".to_string(),
        {
            let c = format!("BT /F1 12 Tf 50 760 Td ({text}) Tj ET");
            format!("<< /Length {} >>\nstream\n{c}\nendstream", c.len())
        },
    ];
    let mut out = b"%PDF-1.4\n".to_vec();
    let mut at = vec![];
    for (i, o) in objects.iter().enumerate() {
        at.push(out.len());
        out.extend_from_slice(format!("{} 0 obj\n{o}\nendobj\n", i + 1).as_bytes());
    }
    let x = out.len();
    out.extend_from_slice(format!("xref\n0 {}\n0000000000 65535 f\r\n", objects.len() + 1).as_bytes());
    for a in at {
        out.extend_from_slice(format!("{a:010} 00000 n\r\n").as_bytes());
    }
    out.extend_from_slice(format!("trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{x}\n%%EOF\n", objects.len() + 1).as_bytes());
    out
}

fn b64(bytes: &[u8]) -> String {
    const A: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for c in bytes.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        for i in 0..4 {
            out.push(if i <= c.len() { A[(n >> (18 - 6 * i) & 63) as usize] as char } else { '=' });
        }
    }
    out
}

#[tokio::test(flavor = "multi_thread")]
async fn a_readable_letter_is_laid_out_by_the_window_embedded_checked_and_taken_by_anyone() {
    let ptmp = tempfile::tempdir().unwrap();
    let root = plugins(ptmp.path());
    let a = side(&root, "Shop").await;
    let b = side(&root, "Buyer").await;
    let page = make(&a.c, "page", None, "CK-1", json!({ "text": "Steel pipe 8" })).await;
    let sent = make(&a.c, "sent", None, "Issue note", json!({})).await;
    let path = a.out.join("CK-1.pdf").display().to_string();
    let kept = json!([{ "page": page, "facts": { "number": "CK-1", "amount": "12.50", "currency": "CNY" }, "text": "Total 12.50" }]);
    let args = json!([sent, { "pages": [page], "subject": "Issue note CK-1", "tasks": [{ "page": page, "task": "keep", "label": "Keep" }], "kept": kept, "route": { "readable": true, "file": path } }]);
    let run = start_call(&a.c, "letters.write", args.clone()).await;
    // The window that started it is asked to lay out what the letter says: all of it from the signed letter.
    let e = a.c.event(|e| e.topic == "letter.layoutReadable").await;
    assert_eq!(e.client.as_deref(), Some("w1"));
    let layout = e.payload.unwrap();
    assert_eq!(layout["subject"], "Issue note CK-1");
    assert_eq!(layout["signer"]["name"], "Shop");
    assert_eq!(layout["pages"][0]["name"], "CK-1");
    assert_eq!(layout["pages"][0]["facts"]["amount"], "12.50");
    assert_eq!(layout["pages"][0]["text"], "Total 12.50");
    let code = layout["code"].as_str().unwrap().to_string();
    assert_eq!(code.len(), 14);
    // Another window may not answer for it.
    let id = layout["id"].as_str().unwrap();
    let pdf = a_pdf("Issue note CK-1 Total 12.50");
    let e = from_window(&a.c, "w2", "letter.readablePdf", json!({ "id": id, "pdf": b64(&pdf) })).await.unwrap_err();
    assert_eq!(e.params.get("reason").map(String::as_str), Some("notYourAsk"));
    from_window(&a.c, "w1", "letter.readablePdf", json!({ "id": id, "pdf": b64(&pdf) })).await.unwrap();
    let out = finish(&a.c, &run).await;
    assert_eq!(out["ok"]["path"], path, "{out}");
    assert_eq!(out["ok"]["code"], code.as_str());
    // The PDF people read is there unchanged, the letter after it.
    let bytes = std::fs::read(&path).unwrap();
    assert_eq!(&bytes[..pdf.len()], &pdf[..]);
    // Anyone checks it (nothing kept), looks into it and takes it as a letter.
    let c = b.c.ok("letter.checkFile", json!({ "path": path })).await;
    assert_eq!(c["ok"], true, "{c}");
    assert_eq!(c["layout"]["code"], code.as_str());
    assert_eq!(c["layout"]["pages"][0]["facts"]["amount"], "12.50");
    assert_eq!(c["checked"], false);
    make(&b.c, "box", None, "Inbox", json!({})).await;
    let i = b.c.ok("letter.inspect", json!({ "path": path })).await;
    assert_eq!(i["readable"], true, "{i}");
    assert_eq!(i["refused"], Value::Null, "{i}");
    b.c.ok("letter.receive", json!({ "path": path })).await;
    // A PDF without a letter, and the same letter as a letter file: what checking says.
    let plain = b.out.join("plain.pdf");
    std::fs::write(&plain, a_pdf("Total 12.50")).unwrap();
    let c = b.c.ok("letter.checkFile", json!({ "path": plain.display().to_string() })).await;
    assert_eq!((c["ok"].clone(), c["reason"].clone()), (json!(false), json!("noLetter")));
    // The web version cannot lay out a PDF: the run is told so.
    let run = start_call(&a.c, "letters.write", args.clone()).await;
    let id = a.c.event(|e| e.topic == "letter.layoutReadable").await.payload.unwrap()["id"].as_str().unwrap().to_string();
    from_window(&a.c, "w1", "letter.readablePdf", json!({ "id": id, "error": "notHere" })).await.unwrap();
    let out = finish(&a.c, &run).await;
    assert_eq!(out["params"]["reason"], "notHere", "{out}");
    // A letter to someone is not a readable letter; and a command has no window to lay it out.
    let contact = know(&a, &b).await;
    let fp = a.c.ok("resource.get", json!({ "id": contact })).await["body"]["fingerprint"].clone();
    let mut to = args.clone();
    to[1]["to"] = json!([fp]);
    let out = finish(&a.c, &start_call(&a.c, "letters.write", to).await).await;
    assert_eq!(out["params"]["reason"], "notReadable", "{out}");
    let e = a.c.probe("test.mail", "letters.write", args).await;
    assert_eq!(reason(&e), "notInRun", "{e}");
}

/// D822, D825: a letter's references go with it — to a page sent along, the page as the letter has it; to one left
/// behind, waiting and saying what it was, never a namesake of the recipient's.
#[tokio::test(flavor = "multi_thread")]
async fn a_letters_references_point_to_its_own_pages_and_wait_for_the_rest() {
    let ptmp = tempfile::tempdir().unwrap();
    let root = plugins(ptmp.path());
    let a = side(&root, "Teacher").await;
    let b = side(&root, "Student").await;
    let to_b = know(&a, &b).await;
    let quiz = make(&a.c, "page", None, "Quiz", json!({ "text": "2+2" })).await;
    make(&a.c, "doc", None, "Rules", json!({ "text": "no phones" })).await;
    let notes = make(&a.c, "doc", None, "Notes", json!({ "text": "see [[Quiz]] and [[Rules]]" })).await;
    let sent = make(&a.c, "sent", None, "Homework 2", json!({})).await;
    let path = a.out.join("hw2.odletter").display().to_string();
    let w = a.c.probe("test.mail", "letters.write", json!([sent, { "pages": [quiz, notes], "to": [to_b], "subject": "Homework 2", "rootKind": "letter", "path": path }])).await;
    assert!(w["ok"]["letter"].is_string(), "{w}");
    make(&b.c, "box", None, "Inbox", json!({})).await;
    let namesake = make(&b.c, "doc", None, "Rules", json!({ "text": "mine" })).await;
    let letter = b.c.ok("letter.receive", json!({ "path": path })).await["resource"].as_str().unwrap().to_string();
    let kids = b.c.ok("tree.children", json!({ "tree": "resources", "parent": letter })).await;
    let id_of = |name: &str| kids["nodes"].as_array().unwrap().iter().find(|n| n["label"] == name).unwrap()["key"].as_str().unwrap().to_string();
    let (their_quiz, their_notes) = (id_of("Quiz"), id_of("Notes"));
    let out = b.c.ok("refs.outgoing", json!({ "id": their_notes })).await;
    let by = |text: &str| out.as_array().unwrap().iter().find(|r| r["text"] == text).unwrap().clone();
    assert_eq!(by("Quiz")["target"]["id"], json!(their_quiz), "{out}");
    let rules = by("Rules");
    assert_eq!((rules["state"].clone(), rules["away"]["name"].clone(), rules["away"]["title"].clone()), (json!("missing"), json!("Rules"), json!("Rules")), "{out}");
    assert_ne!(rules["target"]["id"], json!(namesake));
}

/// 8-0 §8.5: one side whose only computer here is "old" (its certificate lists no receiving key of the new lock; the
/// person's other computer, a bare identity folder, holds the root and has the new lock).
async fn side_with_an_old_computer(root: &Path, name: &str, only_old: bool) -> (W, tempfile::TempDir) {
    use onedesk_formats::doc::Doc;
    use onedesk_formats::identity::{PairRequest, PAIR};
    use onedesk_kernel::person::Store;
    let env = open_with(tempfile::tempdir().unwrap(), root, config_for(root));
    let c = Client::in_proc(env.kernel.clone());
    c.hello().await;
    let out = env.path().join("out");
    std::fs::create_dir_all(&out).unwrap();
    c.ok("plugin.grantFolder", json!({ "plugin": "test.mail", "path": out.display().to_string() })).await;
    let desk_dir = tempfile::tempdir().unwrap();
    let desk = Store::new(desk_dir.path().join("identity"), onedesk_kernel::secrets::SecretStoreHandle::memory().0);
    desk.create(name, "", "Desk", None, &[]).unwrap();
    let here = Store::new(env.tmp.path().join("identity"), env.kernel.secrets_for_test());
    let (req, check) = here.pair_request("K7Q2M4XH", "Old laptop").unwrap();
    let mut r: PairRequest = req.body().unwrap();
    r.box_keys.clear();
    let req = Doc::make(&r, PAIR, &here.device_signer().unwrap()).unwrap();
    here.join_with_card(&desk.admit(&req, &check).unwrap()).unwrap();
    if only_old {
        // The desk is lost: revoked from the laptop with the recovery code; only the old computer is left.
        let code = desk.recovery_code(None).unwrap().join(" ");
        let desk_id = desk.device_file().unwrap().device;
        here.revoke(&desk_id, 0, "lost", Some(&code)).unwrap();
    }
    (W { env, c, out }, desk_dir)
}

/// 8-0 §8.5 (D862, D863, D867): every computer gets the newest lock it has; an old one the old lock, said in `weak`;
/// with the old lock stopped early it is left out (`skipped`). A letter opened in the old lock after it was retired is
/// marked so; its signature still counts.
#[tokio::test(flavor = "multi_thread")]
async fn a_letter_to_new_and_old_computers_says_which_got_the_old_lock() {
    use onedesk_formats::envelope::{self, SUITE, XWING};
    let ptmp = tempfile::tempdir().unwrap();
    let root = plugins(ptmp.path());
    let a = side(&root, "Jia").await;
    let b = side(&root, "Yi").await;
    let (c, _desk) = side_with_an_old_computer(&root, "Bing", false).await;
    let (d, _desk2) = side_with_an_old_computer(&root, "Ding", true).await;
    let page = make(&a.c, "page", None, "Quiz", json!({ "text": "2+2" })).await;
    let sent = make(&a.c, "sent", None, "Homework", json!({})).await;
    let to_b = know(&a, &b).await;
    let to_c = know(&a, &c).await;
    let to_d = know(&a, &d).await;
    let path = a.out.join("one.odletter").display().to_string();
    let w = a.c.probe("test.mail", "letters.write", json!([sent, { "pages": [page], "to": [to_b, to_c], "subject": "Homework", "path": path }])).await;
    let weak: Vec<&str> = w["ok"]["weak"].as_array().unwrap().iter().map(|d| d["deviceName"].as_str().unwrap()).collect();
    assert_eq!(weak, vec!["Old laptop"], "{w}");
    assert!(w["ok"].get("skipped").is_none(), "{w}");
    let (h, _) = envelope::header(&std::fs::read(&path).unwrap()).unwrap();
    let suites: Vec<&str> = h.to.iter().map(|t| h.suite_of(t)).collect();
    // A's own computer, B's, C's desk: the new lock; C's old laptop: the old one.
    assert_eq!(suites.iter().filter(|s| **s == SUITE).count(), 1, "{suites:?}");
    assert_eq!(suites.iter().filter(|s| **s == XWING).count(), 3, "{suites:?}");
    assert_eq!(b.c.ok("letter.inspect", json!({ "path": path })).await["suite"], XWING);
    let seen = c.c.ok("letter.inspect", json!({ "path": path })).await;
    assert_eq!((seen["suite"].as_str(), seen.get("weakSuite")), (Some(SUITE), None), "{seen}");
    // C's computer retires the old lock from a day already past: what it opens in it is marked; the signature counts.
    c.c.ok("app.algorithmsTighten", json!({ "name": SUITE, "status": "retired", "since": 1 })).await;
    let seen = c.c.ok("letter.inspect", json!({ "path": path })).await;
    // Opened (no inbox here is another matter), the signature checked.
    assert_eq!((seen["weakSuite"].as_bool(), seen["refused"].as_str(), seen["from"]["name"].as_str()), (Some(true), Some("noInbox"), Some("Jia")), "{seen}");

    // A stops the old lock early: the old laptop is left out, said so.
    a.c.ok("app.algorithmsTighten", json!({ "name": SUITE, "status": "verifyOnly" })).await;
    let path = a.out.join("two.odletter").display().to_string();
    let w = a.c.probe("test.mail", "letters.write", json!([sent, { "pages": [page], "to": [to_b, to_c], "subject": "Homework", "path": path }])).await;
    let skipped: Vec<&str> = w["ok"]["skipped"].as_array().unwrap().iter().map(|d| d["deviceName"].as_str().unwrap()).collect();
    assert_eq!(skipped, vec!["Old laptop"], "{w}");
    let (h, _) = envelope::header(&std::fs::read(&path).unwrap()).unwrap();
    assert_eq!(h.to.len(), 3);
    assert!(h.to.iter().all(|t| h.suite_of(t) == XWING));
    assert_eq!(c.c.ok("letter.inspect", json!({ "path": path })).await["refused"], "notForYou");
    // Ding has only the old computer: not sent, said whose (D867).
    let path = a.out.join("three.odletter").display().to_string();
    let e = a.c.probe("test.mail", "letters.write", json!([sent, { "pages": [page], "to": [to_b, to_d], "subject": "Homework", "path": path }])).await;
    assert_eq!((reason(&e).as_str(), e["params"]["name"].as_str()), ("noModernDevice", Some("Ding")), "{e}");
    assert!(!std::path::Path::new(&path).exists(), "nothing written");
}
