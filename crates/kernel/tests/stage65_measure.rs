//! Stage 6.5 step 1 (docs/blueprint/stages/6-5-matching.md §14): two measurements, run by hand
//! (`cargo test -p onedesk-kernel --test stage65_measure -- --ignored --nocapture`):
//! 1. a subscription with 1000 calls asks the user's strategy about each, one after another, through an interface
//!    (`t.match/1`, implemented by another plugin, as `onedesk.match/1` will be);
//! 2. a tally page reads 1000 responses below its book and counts every question.
//!
//! Lines: 1000 matches in 5 s, a tally of 1000 in 2 s. Temporary folders only; the plugins are generic test packages.

mod common;

use std::path::{Path, PathBuf};
use std::time::Instant;

use common::*;
use serde_json::{json, Value};

const STRATEGY: &str = r#"
export default {
  activate(host) {
    host.actions.handle("match", (ctx, input) => {
      const call = (input && input.call) || {};
      const tags = (call.for && call.for.tags) || [];
      const want = ["中文教育", "东京"];
      const hit = tags.filter((t) => want.includes(t));
      return { data: hit.length ? { result: "yes", why: "对上了：标签“" + hit[0] + "”" } : { result: "no", why: "没对上" } };
    });
  },
};
"#;

const ASKER: &str = r#"
export default {
  activate(host) {
    host.commands.handle("probe", async (ctx) => {
      const list = await ctx.host.interfaces.list("t.match/1");
      const t0 = Date.now();
      let yes = 0;
      for (let i = 0; i < 1000; i++) {
        const call = { for: { text: "第 " + i + " 份", tags: i % 10 === 0 ? ["中文教育"] : ["大阪", "其他" + i], places: ["日本/大阪"] }, who: { kind: "anyone" }, answer: { signed: true, anonymous: "open" } };
        const r = await ctx.host.interfaces.call("t.match/1", "match", { call, subject: "问卷 " + i, from: { name: "A", fingerprint: "X", known: true }, via: { listing: "L" } }, { plugin: list[0].plugin });
        if (r.data.result === "yes") yes++;
      }
      return [{ type: "copy", text: JSON.stringify({ calls: 1000, yes, ms: Date.now() - t0 }) }];
    });
    host.commands.handle("tally", async (ctx) => {
      const t0 = Date.now();
      const all = await ctx.host.resources.list({ kind: "response" });
      const t1 = Date.now();
      const counts = {};
      for (const r of all) {
        for (const a of r.body.answers || []) {
          const c = (counts[a.q] = counts[a.q] || { n: 0, values: {}, sum: 0, texts: [] });
          c.n++;
          if (a.type === "score") c.sum += Number(a.value) || 0;
          else if (a.type === "long") c.texts.push(a.value);
          else for (const v of [].concat(a.value)) c.values[v] = (c.values[v] || 0) + 1;
        }
      }
      return [{ type: "copy", text: JSON.stringify({ responses: all.length, questions: Object.keys(counts).length, readMs: t1 - t0, ms: Date.now() - t0 }) }];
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
    write_pkg(
        &root,
        "test.strategy",
        json!({ "implements": { "t.match/1": { "actions": ["match"] } }, "exports": { "actions": ["match"] },
            "contributes": { "actions": [{ "id": "match", "label": "match", "output": "none" }] } }),
        STRATEGY,
    );
    write_pkg(
        &root,
        "test.asker",
        json!({ "uses": ["t.match/1"], "requires": { "resources": true },
            "contributes": { "kinds": [{ "id": "response", "label": "r", "icon": "file-text", "tree": "resources" }],
            "commands": [{ "id": "probe", "label": "p", "icon": "box" }, { "id": "tally", "label": "t", "icon": "box" }] } }),
        ASKER,
    );
    root
}

#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn measure_matching_and_tally() {
    let tmp = tempfile::tempdir().unwrap();
    let root = plugins(tmp.path());
    let env = open_with(tmp, &root, config_for(&root));
    let c = Client::in_proc(env.kernel.clone());
    c.hello().await;

    // 1. 1000 calls through a strategy.
    let effects = c.ok("command.execute", json!({ "id": "test.asker:probe", "context": {} })).await;
    let r: Value = serde_json::from_str(effects[0]["text"].as_str().unwrap()).unwrap();
    println!("STAGE65 matching: {r}");
    assert_eq!(r["yes"], json!(100));

    // 2. 1000 responses of six questions each (two choices, a score, a short and a long text, a comments table).
    let long = "居家办公的时候，网络和会议都还可以，就是跟同事沟通慢一点。".repeat(4);
    for i in 0..1000 {
        let days = ["0", "1-2", "3-4", "5"][i % 4];
        let answers = json!([
            { "q": "你每周居家办公几天？", "type": "single", "options": ["0", "1-2", "3-4", "5"], "value": days },
            { "q": "用哪些工具？", "type": "multi", "options": ["会议", "文档", "聊天"], "value": ["会议", "聊天"] },
            { "q": "满意吗？", "type": "score", "value": (i % 5) + 1 },
            { "q": "部门", "type": "short", "value": format!("部门{}", i % 7) },
            { "q": "建议", "type": "long", "value": long },
            { "q": "意见", "type": "comments", "rows": [{ "where": "第三条", "text": "原文", "comment": "意见", "reason": "理由" }] },
        ]);
        c.ok("page.save", json!({ "target": "new:test.asker:response", "changes": { "name": format!("答卷 {}", i + 1), "body.answers": answers } })).await;
    }
    let t0 = Instant::now();
    let effects = c.ok("command.execute", json!({ "id": "test.asker:tally", "context": {} })).await;
    let whole = t0.elapsed().as_millis();
    let r: Value = serde_json::from_str(effects[0]["text"].as_str().unwrap()).unwrap();
    println!("STAGE65 tally: {r}; the whole command {whole} ms");
    assert_eq!(r["responses"], json!(1000));
}
