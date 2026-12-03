#![cfg(feature = "letters")]
//! Stage 6 §9 (D577): a reader proposes changes to a book they hold as a read-only copy and mails them to the
//! publisher; the publisher reviews them as any proposal and the answer comes back. Temporary folders and an in-memory
//! keychain only; a generic test plugin (the kernel knows no book).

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
    host.pages.handle("page", {
      render(ctx) {
        return { view: [{ type: "form", id: "f", layout: "stack", fields: [
          { name: "text", label: "Text", kind: "longtext", bind: "body.text" },
          { name: "n", label: "N", kind: "number", bind: "body.n" },
        ] }] };
      },
    });
  },
};
"#;

fn plugins(dir: &Path) -> PathBuf {
    let root = plugins_with(dir, &[]);
    let pkg = root.join("t.book").join("0.1.0");
    std::fs::create_dir_all(&pkg).unwrap();
    let m = json!({ "id": "t.book", "version": "0.1.0", "apiVersion": "2", "name": "n", "icon": "box", "main": "main.js",
        "requires": { "resources": true, "files": true },
        "contributes": {
            "kinds": [
                { "id": "shelf", "label": "shelf", "icon": "box", "tree": "resources", "draggable": true, "accepts": ["*"] },
                { "id": "page", "label": "page", "icon": "box", "tree": "resources", "draggable": true, "page": "page",
                  "fields": { "text": { "type": "longtext" }, "n": { "type": "number" } } }
            ],
            "pages": [{ "id": "page" }],
            "commands": [{ "id": "probe", "label": "probe", "icon": "box" }]
        } });
    std::fs::write(pkg.join("manifest.json"), serde_json::to_vec_pretty(&m).unwrap()).unwrap();
    std::fs::write(pkg.join("main.js"), MAIN).unwrap();
    root
}

struct W {
    /// Holds the workspace (and its temporary folder) for the test's length.
    _env: Env,
    c: Client,
    out: PathBuf,
}

async fn side(root: &Path, name: &str) -> W {
    let env = open_with(tempfile::tempdir().unwrap(), root, config_for(root));
    let c = Client::in_proc(env.kernel.clone());
    c.hello().await;
    let out = env.path().join("out");
    std::fs::create_dir_all(&out).unwrap();
    c.ok("plugin.grantFolder", json!({ "plugin": "t.book", "path": out.display().to_string() })).await;
    c.ok("app.identityCreate", json!({ "name": name })).await;
    W { _env: env, c, out }
}

async fn create(c: &Client, kind: &str, parent: Option<&str>, changes: Value) -> String {
    let target = match parent {
        Some(p) => format!("new:t.book:{kind}?parent={p}"),
        None => format!("new:t.book:{kind}"),
    };
    c.ok("page.save", json!({ "target": target, "changes": changes })).await["page"]["resourceId"].as_str().unwrap().to_string()
}

fn path(w: &W, name: &str) -> String {
    w.out.join(name).display().to_string()
}

fn reason(e: &onedesk_protocol::ProtocolError) -> String {
    e.params.get("reason").cloned().unwrap_or_default()
}

/// A publishes a book of two pages; B imports it: (book, page 1, page 2).
async fn published(a: &W, b: &W) -> (String, String, String) {
    let book = create(&a.c, "shelf", None, json!({ "name": "Grammar" })).await;
    let p1 = create(&a.c, "page", Some(&book), json!({ "name": "Verbs", "body.text": "A verb is a word that does.", "body.n": 1 })).await;
    let p2 = create(&a.c, "page", Some(&book), json!({ "name": "Nouns", "body.text": "A noun names a thing.", "body.n": 2 })).await;
    let file = path(a, "grammar.odpack");
    let r = a.c.probe("t.book", "packages.publish", json!([book, { "edition": 2, "printing": 1, "variant": "student", "path": file }])).await;
    assert!(r.get("ok").is_some(), "{r}");
    std::fs::copy(&file, b.out.join("grammar.odpack")).unwrap();
    b.c.ok("package.import", json!({ "path": path(b, "grammar.odpack") })).await;
    (book, p1, p2)
}

async fn page(c: &Client, id: &str) -> Value {
    c.ok("page.resolve", json!({ "target": format!("resource:{id}") })).await
}

fn field<'a>(page: &'a Value, name: &str) -> &'a Value {
    page["view"][0]["fields"].as_array().unwrap().iter().find(|f| f["name"] == name).unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_reader_proposes_changes_to_a_copy_and_the_publisher_answers() {
    let ptmp = tempfile::tempdir().unwrap();
    let root = plugins(ptmp.path());
    let a = side(&root, "Author").await;
    let b = side(&root, "Reader").await;
    let (book, p1, p2) = published(&a, &b).await;

    // Not proposing: the copy is as it was, and saving into it is refused as before.
    let before = page(&b.c, &p1).await;
    assert!(before.get("proposing").is_none(), "{before}");
    let e = b.c.call("page.save", json!({ "target": format!("resource:{p1}"), "changes": { "body.text": "x" } })).await.unwrap_err();
    assert_eq!(reason(&e), "readOnlyCopy");
    // Only a copy can be proposed to.
    let own = create(&b.c, "page", None, json!({ "name": "Mine" })).await;
    assert_eq!(reason(&b.c.call("proposal.start", json!({ "resourceId": own })).await.unwrap_err()), "notCopy");

    // Proposing: the whole copy's text fields become editable; numbers do not.
    let started = b.c.ok("proposal.start", json!({ "resourceId": p1 })).await;
    let draft = started["id"].as_str().unwrap().to_string();
    assert_eq!(started["count"], 0);
    assert_eq!(b.c.ok("proposal.start", json!({ "resourceId": p2 })).await["id"], json!(draft), "one per copy");
    let p = page(&b.c, &p2).await;
    assert_eq!(p["proposing"]["proposal"], json!(draft));
    assert_eq!(p["proposing"]["title"], "Grammar");
    assert!(field(&p, "text").get("readOnly").is_none(), "{p}");
    assert_eq!(field(&p, "n")["readOnly"], true);

    // Saving goes into the proposal, not the copy; the same place twice is one change; back to the old text, none.
    let r = b.c.ok("proposal.draftEdit", json!({ "resourceId": p1, "changes": { "body.text": "A verb is a word that does somthing." } })).await;
    assert_eq!(r["count"], 1);
    let r = b.c.ok("proposal.draftEdit", json!({ "resourceId": p1, "changes": { "body.text": "A verb is a word that does something." } })).await;
    assert_eq!(r["count"], 1);
    b.c.ok("proposal.draftEdit", json!({ "resourceId": p2, "changes": { "body.text": "A noun names a person or a thing." } })).await;
    let r = b.c.ok("proposal.draftEdit", json!({ "resourceId": p2, "changes": { "body.text": "A noun names a thing." } })).await;
    assert_eq!(r["count"], 1, "taken back");
    let r = b.c.ok("proposal.draftEdit", json!({ "resourceId": p2, "changes": { "body.text": "A noun names a thing, a place or a person." } })).await;
    assert_eq!(r["count"], 2);
    let e = b.c.call("proposal.draftEdit", json!({ "resourceId": p2, "changes": { "body.n": 5 } })).await.unwrap_err();
    assert_eq!(reason(&e), "proposalField");
    let shown = page(&b.c, &p1).await;
    assert_eq!(shown["values"]["body.text"], "A verb is a word that does something.");
    assert_eq!(b.c.ok("resource.get", json!({ "id": p1 })).await["body"]["text"], "A verb is a word that does.", "the copy is unchanged");
    // It is in the group “sent by me”, not among the proposals to review.
    assert_eq!(b.c.ok("proposal.count", json!({})).await["pending"], 0);
    let top = b.c.ok("tree.children", json!({ "tree": "proposals" })).await;
    assert_eq!(top["nodes"][0]["label"], "core:proposals.sent", "{top}");

    // Sent: into a file for the publisher (sealed).
    let file = path(&b, "proposal.odletter");
    b.c.ok("proposal.send", json!({ "id": draft, "comment": "Two small things.", "route": { "file": file } })).await;
    let sent = b.c.ok("proposal.get", json!({ "id": draft })).await;
    assert_eq!(sent["status"], "sent");
    assert_eq!(sent["comment"], "Two small things.");
    assert_eq!(sent["outgoing"]["copyTitle"], "Grammar");
    assert_eq!(sent["outgoing"]["edition"], 2);
    assert!(sent["outgoing"]["sentAt"].is_i64());
    assert!(page(&b.c, &p1).await.get("proposing").is_none(), "no longer proposing");
    let raw = std::fs::read(&file).unwrap();
    assert!(!String::from_utf8_lossy(&raw).contains("something"), "sealed");

    // The publisher takes it: an ordinary proposal by the reader, each item against what is there now.
    std::fs::copy(&file, a.out.join("proposal.odletter")).unwrap();
    let info = a.c.ok("letter.inspect", json!({ "path": path(&a, "proposal.odletter") })).await;
    assert_eq!(info["kind"], "proposal");
    assert!(info["refused"].is_null(), "{info}");
    // Meanwhile the author changed the second page: the item shows it.
    a.c.ok("page.save", json!({ "target": format!("resource:{p2}"), "changes": { "body.text": "A noun names things." } })).await;
    let got = a.c.ok("letter.receive", json!({ "path": path(&a, "proposal.odletter") })).await;
    let pid = got["resource"].as_str().unwrap().to_string();
    let view = a.c.ok("proposal.get", json!({ "id": pid })).await;
    assert!(view["proposer"].as_str().unwrap().starts_with("person:"), "{view}");
    assert_eq!(view["status"], "pending");
    assert_eq!(view["incoming"]["from"]["name"], "Reader");
    assert_eq!(view["incoming"]["edition"], 2);
    assert_eq!(view["incoming"]["reply"], "auto");
    assert_eq!(view["items"].as_array().unwrap().len(), 2);
    assert_eq!(a.c.ok("proposal.count", json!({})).await["pending"], 1);
    let again = a.c.call("letter.receive", json!({ "path": path(&a, "proposal.odletter") })).await.unwrap_err();
    assert_eq!(reason(&again), "alreadyReceived");

    // Reviewed: the first accepted, the second (changed here since) rejected with a word.
    let (i1, i2) = {
        let items = view["items"].as_array().unwrap();
        let i = |id: &str| items.iter().find(|x| x["resourceId"] == id).unwrap()["index"].clone();
        (i(&p1), i(&p2))
    };
    assert_eq!(view["items"][i2.as_u64().unwrap() as usize]["stale"], true);
    a.c.ok("proposal.review", json!({ "id": pid, "comment": "Thanks; the second is rewritten already.",
        "items": [{ "index": i1, "decision": "accept" }, { "index": i2, "decision": "reject" }] })).await;
    assert_eq!(a.c.ok("resource.get", json!({ "id": p1 })).await["body"]["text"], "A verb is a word that does something.");
    // It came from a file: the answer goes when the user sends it.
    let reviewed = a.c.ok("proposal.get", json!({ "id": pid })).await;
    assert!(reviewed["incoming"].get("repliedAt").is_none(), "{reviewed}");
    let answer = path(&a, "answer.odletter");
    a.c.ok("proposal.reply", json!({ "id": pid, "route": { "file": answer } })).await;
    assert!(a.c.ok("proposal.get", json!({ "id": pid })).await["incoming"]["repliedAt"].is_i64());

    // The reader takes the answer: which were accepted, and what the publisher said.
    std::fs::copy(&answer, b.out.join("answer.odletter")).unwrap();
    b.c.ok("letter.receive", json!({ "path": path(&b, "answer.odletter") })).await;
    let done = b.c.ok("proposal.get", json!({ "id": draft })).await;
    assert_eq!(done["status"], "partial");
    assert_eq!(done["outgoing"]["answer"]["accepted"], 1);
    assert_eq!(done["outgoing"]["answer"]["rejected"], 1);
    assert_eq!(done["outgoing"]["answer"]["comment"], "Thanks; the second is rewritten already.");
    let _ = book;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_proposal_about_what_is_not_the_publishers_or_from_whom_they_take_none_is_refused() {
    let ptmp = tempfile::tempdir().unwrap();
    let root = plugins(ptmp.path());
    let a = side(&root, "Author").await;
    let b = side(&root, "Reader").await;
    let (_, p1, _) = published(&a, &b).await;
    b.c.ok("proposal.start", json!({ "resourceId": p1 })).await;
    let draft = b.c.ok("proposal.draftEdit", json!({ "resourceId": p1, "changes": { "body.text": "Better." } })).await["id"].as_str().unwrap().to_string();
    let e = b.c.call("proposal.send", json!({ "id": draft, "route": {} })).await.unwrap_err();
    assert_eq!(reason(&e), "");
    let file = path(&b, "p.odletter");
    b.c.ok("proposal.send", json!({ "id": draft, "route": { "file": file } })).await;
    let e = b.c.call("proposal.send", json!({ "id": draft, "route": { "file": file } })).await.unwrap_err();
    assert_eq!(reason(&e), "proposalClosed", "sent once");
    std::fs::copy(&file, a.out.join("p.odletter")).unwrap();

    // The publisher takes proposals from nobody.
    a.c.ok("workspace.setConfig", json!({ "name": "proposals.from", "value": "nobody" })).await;
    let info = a.c.ok("letter.inspect", json!({ "path": path(&a, "p.odletter") })).await;
    assert_eq!(info["refused"], "proposalsOff");
    // From people in the contacts: the reader is not one yet.
    a.c.ok("workspace.setConfig", json!({ "name": "proposals.from", "value": "contacts" })).await;
    assert_eq!(a.c.ok("letter.inspect", json!({ "path": path(&a, "p.odletter") })).await["refused"], "proposalsOff");
    a.c.ok("workspace.setConfig", json!({ "name": "proposals.from", "value": "anyone" })).await;

    // The page it is about is not the publisher's own any more (deleted here): not theirs.
    a.c.ok("resource.delete", json!({ "id": p1 })).await;
    let info = a.c.ok("letter.inspect", json!({ "path": path(&a, "p.odletter") })).await;
    assert_eq!(info["refused"], "notYours");

    // Someone else (not the publisher it was sealed for) cannot open it at all.
    let c3 = side(&root, "Stranger").await;
    std::fs::copy(&file, c3.out.join("p.odletter")).unwrap();
    let e = c3.c.call("letter.receive", json!({ "path": path(&c3, "p.odletter") })).await.unwrap_err();
    assert_eq!(reason(&e), "notForYou");

    // Discarding: only an unsent one.
    let e = b.c.call("proposal.discard", json!({ "id": draft })).await.unwrap_err();
    assert_eq!(reason(&e), "proposalClosed");
    let again = b.c.ok("proposal.start", json!({ "resourceId": p1 })).await["id"].as_str().unwrap().to_string();
    assert_ne!(again, draft, "a new one after sending");
    b.c.ok("proposal.discard", json!({ "id": again })).await;
    assert!(page(&b.c, &p1).await.get("proposing").is_none());
}
