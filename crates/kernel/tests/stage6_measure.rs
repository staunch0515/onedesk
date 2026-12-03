//! Stage 6 step 1 (docs/blueprint/stages/6-two-people.md §14, §17): two measurements, run by hand
//! (`cargo test -p onedesk-kernel --test stage6_measure -- --ignored --nocapture`):
//! 1. printing a whole book expands every page: 500 `resource.embed` calls, each of which embeds another page;
//! 2. a schedule asks every to-do source for what is due: 30 plugins implementing an interface, each answering 100
//!    items, asked one after another from one command.
//!
//! Temporary folders only; the plugins are generic test packages.

mod common;

use std::path::{Path, PathBuf};
use std::time::Instant;

use common::*;
use serde_json::{json, Value};

const DOCS: &str = r###"
export default {
  activate(host) {
    host.kinds.handle("doc", {
      async embed(ctx) {
        return { view: [{ type: "text", id: "e", text: String(ctx.resource.body.text || ""), format: "markdown" }] };
      },
    });
  },
};
"###;

const SOURCE: &str = r#"
export default {
  activate(host) {
    host.actions.handle("list", () => ({ data: { label: "src", tasks: Array.from({ length: 100 }, (_, i) => ({ id: "t" + i, title: "Task " + i, due: "2026-12-2" + (i % 10) })) } }));
  },
};
"#;

const ASKER: &str = r#"
export default {
  activate(host) {
    host.commands.handle("probe", async (ctx) => {
      const list = await ctx.host.interfaces.list("t.src/1");
      const t0 = Date.now();
      let n = 0;
      for (const s of list) {
        const r = await ctx.host.interfaces.call("t.src/1", "list", {}, { plugin: s.plugin });
        n += r.data.tasks.length;
      }
      return [{ type: "copy", text: JSON.stringify({ sources: list.length, items: n, ms: Date.now() - t0 }) }];
    });
  },
};
"#;

fn write_pkg(root: &Path, id: &str, extra: Value, main: &str) {
    let pkg = root.join(id).join("0.1.0");
    std::fs::create_dir_all(&pkg).unwrap();
    let mut m = json!({ "id": id, "version": "0.1.0", "apiVersion": "2", "name": "n", "icon": "box", "main": "main.js" });
    for (k, v) in extra.as_object().unwrap() {
        m[k] = v.clone();
    }
    std::fs::write(pkg.join("manifest.json"), serde_json::to_vec_pretty(&m).unwrap()).unwrap();
    std::fs::write(pkg.join("main.js"), main).unwrap();
}

fn plugins(dir: &Path) -> PathBuf {
    let root = plugins_with(dir, &[]);
    let text = json!({ "text": { "type": "longtext", "refs": true } });
    write_pkg(
        &root,
        "test.docs",
        json!({ "contributes": { "kinds": [{ "id": "doc", "label": "doc", "icon": "file-text", "tree": "resources", "fields": text, "embed": true }] } }),
        DOCS,
    );
    for i in 0..30 {
        write_pkg(
            &root,
            &format!("test.src{i}"),
            json!({ "implements": { "t.src/1": { "actions": ["list"] } }, "exports": { "actions": ["list"] },
                "contributes": { "actions": [{ "id": "list", "label": "list", "output": "none" }] } }),
            SOURCE,
        );
    }
    write_pkg(
        &root,
        "test.asker",
        json!({ "uses": ["t.src/1"], "contributes": { "commands": [{ "id": "probe", "label": "p", "icon": "box" }] } }),
        ASKER,
    );
    root
}

#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn measure_print_expansion_and_due_sources() {
    let tmp = tempfile::tempdir().unwrap();
    let root = plugins(tmp.path());
    let env = open_with(tmp, &root, config_for(&root));
    let c = Client::in_proc(env.kernel.clone());
    c.hello().await;

    // 1. A 500-page book: each page is ~2 KB of text and embeds the page before it.
    let para = "这是一段正文，用来量打印整本书时展开每一页要多久。".repeat(30);
    let mut ids = Vec::new();
    for i in 0..500 {
        let text = if i == 0 { format!("# P0\n\n{para}") } else { format!("# P{i}\n\n{para}\n\n![[P{}]]\n", i - 1) };
        let r = c.ok("page.save", json!({ "target": "new:test.docs:doc", "changes": { "name": format!("P{i}"), "body.text": text } })).await;
        ids.push(r["page"]["resourceId"].as_str().unwrap().to_string());
    }
    let t0 = Instant::now();
    for id in &ids {
        let e = c.ok("resource.embed", json!({ "id": id })).await;
        assert!(e["view"][0]["text"].as_str().unwrap().len() > 100);
    }
    let pages_ms = t0.elapsed().as_millis();
    // The embedded page of each page, too (one level of `![[…]]` inside).
    let t1 = Instant::now();
    for id in &ids[1..] {
        let out = c.ok("refs.outgoing", json!({ "id": id })).await;
        let target = out[0]["target"]["id"].as_str().unwrap().to_string();
        c.ok("resource.embed", json!({ "id": target })).await;
    }
    let nested_ms = t1.elapsed().as_millis();
    println!("STAGE6 print: 500 pages embedded in {pages_ms} ms; their 499 inner embeds (+ refs lookup) in {nested_ms} ms");

    // 2. 30 sources × 100 items.
    let effects = c.ok("command.execute", json!({ "id": "test.asker:probe", "context": {} })).await;
    let r: Value = serde_json::from_str(effects[0]["text"].as_str().unwrap()).unwrap();
    println!("STAGE6 due sources: {r}");
    assert_eq!(r["sources"], json!(30));
}
