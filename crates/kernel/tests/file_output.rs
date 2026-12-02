//! Stage 4.5c (D567): a run's output can be a file (an export, a report, an issued document). The kernel checks its
//! name, its media type against the content and its size, keeps it beside the run (or, “not kept”, in memory only),
//! records it in the audit log, and writes it out as it is with `run.export` (`format: "file"`).
// The test plugin writes its files with `host.files` (not in a build without it).
#![cfg(feature = "files")]

mod common;

use std::path::Path;
use std::time::Duration;

use common::*;
use onedesk_protocol::PROTOCOL_VERSION;
use serde_json::{json, Value};

const MAIN: &str = r#"
const make = (name, text) => async (ctx) => { await ctx.host.files.writeText(name, text); return name; };
export default { activate(host) {
  host.actions.handle("pdf", async (ctx) => ({ output: { type: "file", file: await make("a.pdf", "%PDF-1.4 the report")(ctx), name: "Report.pdf", mediaType: "application/pdf" }, summary: { message: "issued" } }));
  host.actions.handle("held", async (ctx) => ({ output: { type: "file", file: await make("b.csv", "name\npersonal-" + "value\n")(ctx), name: "people.csv", mediaType: "text/csv" }, ephemeral: true }));
  host.actions.handle("liar", async (ctx) => ({ output: { type: "file", file: await make("c.pdf", "<html>not a " + "pdf</html>")(ctx), name: "c.pdf", mediaType: "application/pdf" } }));
  host.actions.handle("html", async (ctx) => ({ output: { type: "file", file: await make("d.html", "<html></html>")(ctx), name: "d.html", mediaType: "text/html" } }));
  host.actions.handle("path", async (ctx) => ({ output: { type: "file", file: await make("e.pdf", "%PDF-1.4")(ctx), name: "../e.pdf", mediaType: "application/pdf" } }));
  host.actions.handle("ending", async (ctx) => ({ output: { type: "file", file: await make("f.pdf", "%PDF-1.4")(ctx), name: "f.exe", mediaType: "application/pdf" } }));
  host.actions.handle("nofile", async () => ({ output: { type: "file", name: "g.pdf", mediaType: "application/pdf", bytes: 3 } }));
} };
"#;

fn package(root: &Path) {
    let dir = root.join("test.fo").join("0.1.0");
    std::fs::create_dir_all(&dir).unwrap();
    let actions: Vec<Value> = ["pdf", "held", "liar", "html", "path", "ending", "nofile"].iter().map(|a| json!({ "id": a, "label": a, "output": "file" })).collect();
    let m = json!({ "id": "test.fo", "version": "0.1.0", "apiVersion": "2", "name": "FO", "icon": "box", "main": "main.js", "contributes": { "actions": actions } });
    std::fs::write(dir.join("manifest.json"), serde_json::to_vec_pretty(&m).unwrap()).unwrap();
    std::fs::write(dir.join("main.js"), MAIN).unwrap();
}

async fn run(c: &Client, action: &str) -> Value {
    let id = c.ok("run.start", json!({ "action": format!("test.fo:{action}"), "target": "core:none", "tabId": "t", "input": {} })).await;
    for _ in 0..500 {
        let r = c.ok("run.get", json!({ "id": id })).await;
        if r["status"] != "running" {
            return r;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("run did not end");
}

fn find(dir: &Path, name: &str) -> Option<std::path::PathBuf> {
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let p = e.path();
        if p.is_dir() {
            if let Some(f) = find(&p, name) {
                return Some(f);
            }
        } else if p.file_name().is_some_and(|n| n == name) {
            return Some(p);
        }
    }
    None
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
async fn a_file_output_is_checked_kept_audited_and_saved_as_it_is() {
    let tmp = tempfile::tempdir().unwrap();
    let plugins = tmp.path().join("plugins");
    package(&plugins);
    let env = open_with(tmp, &plugins, test_config());
    let c = Client::in_proc(env.kernel.clone());
    c.ok("hello", json!({ "protocol": PROTOCOL_VERSION })).await;

    // Kept: beside the run, the plugin's own copy handed over (gone from its folder), and in the audit log.
    let r = run(&c, "pdf").await;
    assert_eq!(r["status"], "success", "{r}");
    assert_eq!(r["output"], json!({ "type": "file", "name": "Report.pdf", "mediaType": "application/pdf", "bytes": 19 }));
    let id = r["id"].as_str().unwrap().to_string();
    let kept = find(&env.path(), &format!("{id}.file")).expect("kept beside the run");
    assert!(kept.parent().unwrap().ends_with("run-files"), "{}", kept.display());
    assert_eq!(files_containing(&env.path().join("plugin-data"), "the report"), Vec::<String>::new());
    let au = c.ok("audit.list", json!({ "operation": "run.file" })).await.to_string();
    assert!(au.contains("Report.pdf") && au.contains("application/pdf"), "{au}");

    // Checked: a type that is not allowed, content that is not what it says, a name with a folder or the wrong ending,
    // and a file output that names no file are all refused (and nothing is left behind).
    for bad in ["liar", "html", "path", "ending", "nofile"] {
        let r = run(&c, bad).await;
        assert_eq!(r["status"], "error", "{bad}: {r}");
        assert_eq!(r["error"]["code"], "badOutput", "{bad}: {r}");
    }
    assert_eq!(files_containing(&env.path(), "not a pdf"), Vec::<String>::new());

    #[cfg(feature = "transfer")]
    {
        let out = tempfile::tempdir().unwrap();
        let to = out.path().join("Report.pdf");
        let done = c.ok("run.export", json!({ "run": id, "path": to.display().to_string(), "format": "file" })).await;
        assert!(done["path"].as_str().unwrap().ends_with("Report.pdf"), "{done}");
        assert_eq!(std::fs::read_to_string(&to).unwrap(), "%PDF-1.4 the report");
        // A file is not a table, and a table format is not a file.
        let e = c.call("run.export", json!({ "run": id, "path": out.path().join("x.csv").display().to_string(), "format": "csv" })).await.unwrap_err();
        assert_eq!(e.params["reason"], "notTable");
        let au = c.ok("audit.list", json!({ "operation": "run.export" })).await.to_string();
        assert!(au.contains("Report.pdf"), "{au}");
    }

    // “Not kept”: held in memory only — saved from there, never written into the data folder.
    let h = run(&c, "held").await;
    assert_eq!(h["status"], "success", "{h}");
    assert_eq!(h["summary"]["ephemeral"], true);
    assert_eq!(h["output"]["name"], "people.csv");
    #[cfg(feature = "transfer")]
    {
        let out = tempfile::tempdir().unwrap();
        let to = out.path().join("people.csv");
        c.ok("run.export", json!({ "run": h["id"], "path": to.display().to_string(), "format": "file" })).await;
        assert!(std::fs::read_to_string(&to).unwrap().contains("personal-value"));
    }
    assert_eq!(files_containing(&env.path(), "personal-value"), Vec::<String>::new());

    // The kept file goes with its run (like a table's data file: when the run is deleted or pruned).
    c.ok("run.setKept", json!({ "id": id, "kept": true })).await;
    c.ok("command.execute", json!({ "id": "run.delete", "context": { "args": { "run": id, "confirmed": true } } })).await;
    assert!(!kept.exists(), "{}", kept.display());
}
