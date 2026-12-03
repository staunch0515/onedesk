#![cfg(feature = "letters")]
//! Stage 6 §8.2–§8.4 (D574): what a plugin fetched from another system, filed into the user's register of letters
//! received — a filing nobody signed, saying where it came from, its pages read-only copies with their originals kept
//! as stored files; filed again with the same reference it is refreshed and the old stays in the history; what a run
//! showed as “not kept” never goes in. Documents (PDF, a spreadsheet, JSON, XML) are stored files too, saved where the
//! user chooses. Two generic test plugins: a register (the kernel knows no inbox) and a fetcher (it knows no system).
//! Temporary folders and an in-memory keychain only.

mod common;

use std::path::Path;
use std::time::Duration;

use common::*;
use serde_json::{json, Value};

const REG: &str = r#"
export default {
  activate(host) {
    host.commands.handle("probe", async (ctx, context) => {
      const a = (context && context.args) || {};
      const [cap, op] = String(a.method).split(".");
      try {
        const r = await ctx.host[cap][op](...(a.args || []));
        return [{ type: "copy", text: JSON.stringify({ ok: r === undefined ? null : r }) }];
      } catch (e) {
        return [{ type: "copy", text: JSON.stringify({ error: e.code || String(e), params: e.params || {} }) }];
      }
    });
    host.events.on("letter.received", async (ctx, e) => {
      const seen = JSON.parse((await ctx.host.storage.get("events")) || "[]");
      seen.push(e);
      await ctx.host.storage.set("events", JSON.stringify(seen));
    });
  },
};
"#;

const FETCH: &str = r#"
export default {
  activate(host) {
    host.actions.handle("fetch", async (ctx, input) => {
      try {
        const r = await ctx.host.letters.file(input.filing);
        return { output: { type: "text", text: JSON.stringify({ ok: r }) } };
      } catch (e) {
        return { output: { type: "text", text: JSON.stringify({ error: e.code || String(e), params: e.params || {} }) } };
      }
    });
    // What it fetched and showed as not to be kept, filed by the same plugin (the value never passes through a run's input).
    host.actions.handle("file-shown", async (ctx) => {
      try {
        await ctx.host.letters.file({ subject: "People", source: { system: "erp" }, pages: [{ name: "Who", body: { who: "Zhang Wei " + "13800138000" } }] });
        return { output: { type: "text", text: JSON.stringify({ ok: true }) } };
      } catch (e) {
        return { output: { type: "text", text: JSON.stringify({ error: e.code || String(e), params: e.params || {} }) } };
      }
    });
    host.actions.handle("reveal", async () => ({
      output: { type: "table", columns: [{ key: "who", label: "Who" }], rows: [["Zhang Wei 13800138000"]] },
      ephemeral: true,
    }));
    host.commands.handle("probe", async (ctx, context) => {
      try {
        await ctx.host.letters.file(context.args);
        return [{ type: "copy", text: JSON.stringify({ ok: true }) }];
      } catch (e) {
        return [{ type: "copy", text: JSON.stringify({ error: e.code || String(e), params: e.params || {} }) }];
      }
    });
  },
};
"#;

/// A tiny PDF (only its first bytes matter to the kernel).
const PDF: &[u8] = b"%PDF-1.4\n1 0 obj << /Type /Catalog >> endobj\ntrailer << /Root 1 0 R >>\n%%EOF\n";

fn plugins(dir: &Path) -> std::path::PathBuf {
    let root = plugins_with(dir, &[]);
    let write = |id: &str, m: Value, main: &str| {
        let pkg = root.join(id).join("0.1.0");
        std::fs::create_dir_all(&pkg).unwrap();
        std::fs::write(pkg.join("manifest.json"), serde_json::to_vec_pretty(&m).unwrap()).unwrap();
        std::fs::write(pkg.join("main.js"), main).unwrap();
    };
    let k = |id: &str, extra: Value| {
        let mut v = json!({ "id": id, "label": id, "icon": "box", "tree": "resources", "draggable": true, "accepts": ["*"] });
        v.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        v
    };
    write(
        "test.reg",
        json!({ "id": "test.reg", "version": "0.1.0", "apiVersion": "2", "name": "n", "icon": "box", "main": "main.js",
            "requires": { "resources": true },
            "contributes": {
                "kinds": [
                    k("box", json!({ "letters": true })),
                    k("filing", json!({ "filed": "letter" })),
                    k("slip", json!({ "filed": "page", "fields": { "original": { "type": "attachment", "accept": ["file"] }, "number": { "type": "text" } } })),
                    k("pic", json!({ "fields": { "image": { "type": "attachment", "accept": ["image"] } } }))
                ],
                "events": ["letter.received"],
                "commands": [{ "id": "probe", "label": "probe", "icon": "box" }]
            } }),
        REG,
    );
    write(
        "test.fetch",
        json!({ "id": "test.fetch", "version": "0.1.0", "apiVersion": "2", "name": "n", "icon": "box", "main": "main.js",
            "requires": { "letters": true, "files": true },
            "contributes": {
                "actions": [{ "id": "fetch", "label": "f", "output": "text" }, { "id": "reveal", "label": "r", "output": "table" }, { "id": "file-shown", "label": "s", "output": "text" }],
                "commands": [{ "id": "probe", "label": "probe", "icon": "box" }]
            } }),
        FETCH,
    );
    root
}

async fn run(c: &Client, action: &str, input: Value) -> Value {
    let id = c.ok("run.start", json!({ "action": format!("test.fetch:{action}"), "target": "core:none", "tabId": "t", "input": input })).await;
    for _ in 0..500 {
        let r = c.ok("run.get", json!({ "id": id })).await;
        if r["status"] != "running" {
            return r;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("run did not end");
}

async fn file(c: &Client, filing: Value) -> Value {
    let r = run(c, "fetch", json!({ "filing": filing })).await;
    assert_eq!(r["status"], "success", "{r}");
    serde_json::from_str(r["output"]["text"].as_str().unwrap()).unwrap()
}

async fn probe(c: &Client, plugin: &str, args: Value) -> Value {
    let r = c.ok("command.execute", json!({ "id": format!("{plugin}:probe"), "context": { "args": args } })).await;
    let text = r.as_array().and_then(|a| a.iter().find(|x| x["type"] == "copy")).and_then(|x| x["text"].as_str()).map(String::from).unwrap_or_else(|| r.to_string());
    serde_json::from_str(&text).unwrap_or(Value::Null)
}

fn b64(b: &[u8]) -> String {
    onedesk_kernel::secrets::base64(b)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn what_was_fetched_is_filed_unsigned_refreshed_by_its_reference_and_never_what_was_not_to_be_kept() {
    let tmp = tempfile::tempdir().unwrap();
    let root = plugins(tmp.path());
    let env = open_with(tempfile::tempdir().unwrap(), &root, config_for(&root));
    let c = Client::in_proc(env.kernel.clone());
    c.hello().await;
    let out = env.path().join("fetched");
    std::fs::create_dir_all(&out).unwrap();
    c.ok("plugin.grantFolder", json!({ "plugin": "test.fetch", "path": out.display().to_string() })).await;
    let pdf = out.join("report-2026-11.pdf");
    std::fs::write(&pdf, PDF).unwrap();

    // No register yet.
    let filing = |amount: &str| {
        json!({ "subject": "Monthly report 2026-11", "source": { "system": "erp", "ref": "R-2026-11" },
                "pages": [{ "name": "Report 2026-11", "body": { "number": "R-2026-11", "amount": amount }, "files": [{ "path": pdf.display().to_string() }] }] })
    };
    assert_eq!(file(&c, filing("100")).await["error"], "invalid");
    let reg = c.ok("page.save", json!({ "target": "new:test.reg:box", "changes": { "name": "Letters received" } })).await["page"]["resourceId"].as_str().unwrap().to_string();

    // Filed: under the register, unsigned, from erp by the fetching plugin; the page a read-only copy with its original.
    let got = file(&c, filing("100")).await;
    let letter = got["ok"]["letter"].as_str().unwrap_or_else(|| panic!("{got}")).to_string();
    assert_eq!(got["ok"]["refreshed"], false);
    let root_row = c.ok("resource.get", json!({ "id": letter })).await;
    assert_eq!((root_row["kind"].as_str(), root_row["parentId"].as_str(), root_row["name"].as_str()), (Some("test.reg:filing"), Some(reg.as_str()), Some("Monthly report 2026-11")), "{root_row}");
    let info = probe(&c, "test.reg", json!({ "method": "letters.info", "args": [letter] })).await["ok"].clone();
    assert_eq!(info["dir"], "in");
    assert!(info["from"].is_null(), "nobody signed it: {info}");
    assert_eq!(info["filed"], true);
    assert_eq!(info["source"]["system"], "erp");
    assert_eq!(info["source"]["by"], "test.fetch");
    assert_eq!(info["source"]["ref"], "R-2026-11");
    assert!(info["source"]["fetchedAt"].as_i64().unwrap() > 0);
    assert_eq!(info["tasks"][0]["task"], "keep");
    let page_id = info["pages"][0]["id"].as_str().unwrap().to_string();
    assert_eq!(info["pages"][0]["name"], "Report 2026-11");
    let page = c.ok("resource.get", json!({ "id": page_id })).await;
    assert_eq!(page["kind"], "test.reg:slip");
    assert_eq!(page["origin"], "subscribed");
    assert_eq!(page["readOnly"], true, "{page}");
    let original = &page["body"]["original"][0];
    assert_eq!((original["type"].as_str(), original["name"].as_str()), (Some("application/pdf"), Some("report-2026-11.pdf")), "{page}");
    let blob = original["blob"].as_str().unwrap().to_string();
    let e = c.call("page.save", json!({ "target": format!("resource:{page_id}"), "changes": { "body.number": "X" } })).await.unwrap_err();
    assert_eq!(e.params.get("reason").map(String::as_str), Some("readOnlyCopy"), "{e:?}");
    // The register's plugin heard of it as of a letter received.
    let seen = probe(&c, "test.reg", json!({ "method": "storage.get", "args": ["events"] })).await;
    let seen: Value = serde_json::from_str(seen["ok"].as_str().unwrap_or("[]")).unwrap();
    assert_eq!(seen[0]["letter"], letter.as_str(), "{seen}");
    assert_eq!(seen[0]["filed"], true);

    // The original: read for the page that uses it, saved where the user chooses (never over a file).
    let d = c.call_as(Some("x"), "blob.read", json!({ "blob": blob, "resource": page_id })).await.unwrap();
    assert_eq!(d["type"], "application/pdf");
    let to = env.path().join("saved.pdf");
    c.ok("blob.save", json!({ "blob": blob, "resource": page_id, "path": to.display().to_string() })).await;
    assert_eq!(std::fs::read(&to).unwrap(), PDF);
    let e = c.call("blob.save", json!({ "blob": blob, "resource": page_id, "path": to.display().to_string() })).await.unwrap_err();
    assert_eq!(e.params.get("reason").map(String::as_str), Some("exists"));
    let e = c.call("blob.save", json!({ "blob": blob, "resource": reg, "path": env.path().join("no.pdf").display().to_string() })).await.unwrap_err();
    assert_eq!(e.code, onedesk_protocol::ErrorCode::NotFound, "only for a resource that uses it");

    // Filed again with the same reference: refreshed — the same filing and page, the new content, the old in history.
    let again = file(&c, filing("120")).await;
    assert_eq!(again["ok"], json!({ "letter": letter, "refreshed": true }));
    let page2 = c.ok("resource.get", json!({ "id": page_id })).await;
    assert_eq!(page2["body"]["amount"], "120");
    assert!(c.ok("resource.history", json!({ "id": page_id })).await.as_array().unwrap().len() >= 2);
    let kids = c.ok("tree.children", json!({ "tree": "resources", "parent": reg })).await["nodes"].as_array().unwrap().len();
    assert_eq!(kids, 1, "still one filing");
    // Another reference is another filing; a filing without files is fine.
    let other = file(&c, json!({ "subject": "Statement", "source": { "system": "bank" }, "pages": [{ "name": "Statement 11", "body": { "number": "S-11" } }] })).await;
    assert_eq!(other["ok"]["refreshed"], false, "{other}");

    // What a run showed as “not kept” does not go in.
    let shown = run(&c, "reveal", json!({})).await;
    assert_eq!(shown["summary"]["ephemeral"], true, "{shown}");
    let r = run(&c, "file-shown", json!({})).await;
    let refused: Value = serde_json::from_str(r["output"]["text"].as_str().unwrap()).unwrap();
    assert_eq!((refused["error"].as_str(), refused["params"]["reason"].as_str()), (Some("denied"), Some("notKept")), "{refused}");
    let hits = files_containing(&env.path(), "13800138000");
    assert!(hits.is_empty(), "{hits:?}");

    // Only in a run, only with `requires.letters`.
    let r = probe(&c, "test.fetch", filing("1")).await;
    assert_eq!((r["error"].as_str(), r["params"]["reason"].as_str()), (Some("denied"), Some("notInRun")), "{r}");
    let r = probe(&c, "test.reg", json!({ "method": "letters.file", "args": [filing("1")] })).await;
    assert_eq!(r["error"], "denied", "{r}");
}

fn files_containing(dir: &Path, needle: &str) -> Vec<String> {
    let mut hits = Vec::new();
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let p = e.path();
        if p.is_dir() {
            hits.extend(files_containing(&p, needle));
        } else if std::fs::read(&p).is_ok_and(|b| String::from_utf8_lossy(&b).contains(needle)) {
            hits.push(p.display().to_string());
        }
    }
    hits
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn documents_are_stored_files_too_but_an_image_field_takes_only_images() {
    let tmp = tempfile::tempdir().unwrap();
    let root = plugins(tmp.path());
    let env = open_with(tempfile::tempdir().unwrap(), &root, config_for(&root));
    let c = Client::in_proc(env.kernel.clone());
    c.hello().await;
    let put = |data: &[u8], name: Option<&str>| {
        let mut p = json!({ "data": b64(data) });
        if let Some(n) = name {
            p["name"] = json!(n);
        }
        p
    };
    let pdf = c.call_as(Some("one"), "blob.put", put(PDF, None)).await.unwrap();
    assert_eq!(pdf["type"], "application/pdf");
    assert_eq!(c.call_as(Some("one"), "blob.put", put(br#"{"no":"R-1","amount":100}"#, None)).await.unwrap()["type"], "application/json");
    assert_eq!(c.call_as(Some("one"), "blob.put", put(b"<?xml version=\"1.0\"?><bill><no>1</no></bill>", None)).await.unwrap()["type"], "application/xml");
    assert_eq!(c.call_as(Some("one"), "blob.put", put(b"no,amount\n1,100\n", Some("bill.csv"))).await.unwrap()["type"], "text/csv");
    // Text without a name saying what it is, SVG and HTML are not taken.
    for bad in [&b"no,amount\n1,100\n"[..], b"<?xml version=\"1.0\"?><svg xmlns='http://www.w3.org/2000/svg'/>", b"<html><script>x</script></html>"] {
        let e = c.call_as(Some("one"), "blob.put", put(bad, None)).await.unwrap_err();
        assert_eq!(e.params.get("reason").map(String::as_str), Some("notAnImage"), "{e:?}");
    }
    // A field for images refuses a PDF; one for files takes it.
    let e = c
        .call("page.save", json!({ "target": "new:test.reg:pic", "changes": { "name": "P", "body.image": { "blob": pdf["blob"], "type": "application/pdf", "size": pdf["size"] } } }))
        .await
        .unwrap_err();
    assert_eq!(e.params.get("reason").map(String::as_str), Some("notAnImage"), "{e:?}");
}
