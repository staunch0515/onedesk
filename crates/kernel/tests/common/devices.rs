//! Several copies of one workspace in one process (stage 4 §21): the first is made, then its folder is copied for the
//! others, each with a writer of its own. Entries go from one to another through `journal_export` / `apply_journal`.
//!
//! Used with `#[path = "common/devices.rs"] mod devices;` next to `mod common;`.
#![allow(dead_code)]

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::Arc;

use onedesk_kernel::Kernel;
use rusqlite::Connection;
use serde_json::{json, Value};

use crate::common::{config_for, copy_dir, open_with, plugins_with, Client, Env};

pub const SHELF: &str = r#"
export default { activate(host) {
  // Stage 7 §14.2: posting an audited slip: the stock never goes below nothing; the number is the book's next.
  host.actions.handle("post", async (ctx) => {
    const r = ctx.resource;
    const no = (code, en) => ({ refuse: { code, message: { "en-US": en } }, output: { type: "text", text: code } });
    if (r.body.posted) return no("posted", "Posted already.");
    if (!r.body.audited) return no("notAudited", "Not audited.");
    const item = await ctx.host.resources.get(r.body.item);
    if (!item) return no("noItem", "No such item.");
    const have = item.body.stock || 0, after = have + (r.body.qty || 0);
    if (after < 0) return no("short", "Short: " + have + " left, " + (-r.body.qty) + " wanted.");
    let book = r.parentId ? await ctx.host.resources.get(r.parentId) : null;
    while (book && book.kind !== "test.shelf:book") book = book.parentId ? await ctx.host.resources.get(book.parentId) : null;
    const n = book ? (book.body.next || 1) : 0;
    await ctx.host.resources.update(item.id, { "body.stock": after });
    if (book) await ctx.host.resources.update(book.id, { "body.next": n + 1 });
    await ctx.host.resources.update(r.id, { "body.posted": true, "body.no": n, "body.poster": (ctx.actor && ctx.actor.person) || "" });
    return { output: { type: "text", text: "posted " + n } };
  });
  host.pages.handle("p", {
    async render() { return { view: [] }; },
    async onEvent(ctx, event) {
      try {
        // Stage 7 §14.2: a slip is audited by somebody else than its maker.
        if (event === "audit" && ctx.resource.kind === "test.shelf:slip") {
          const me = ctx.actor && ctx.actor.person;
          if (me && me === ctx.resource.body.maker) return { refuse: { code: "selfAudit", message: { "en-US": "You made it; somebody else audits it." } } };
          if (ctx.resource.body.audited) return { refuse: { code: "audited", message: { "en-US": "Audited already." } } };
          await ctx.host.resources.update(ctx.resource.id, { "body.audited": me || "-" });
          return {};
        }
        if (event === "sign") await ctx.host.resources.stamp(ctx.resource.id, { label: "Signed", signer: "A" });
        if (event === "unsign") await ctx.host.resources.unstamp(ctx.resource.id, { reason: "again" });
        // Stage 7 (D742): not one's own — by who is doing it.
        if (event === "audit") {
          const me = ctx.actor && ctx.actor.person;
          if (me && me === ctx.resource.body.maker) return { refuse: { code: "selfAudit", message: { "en-US": "You made it; somebody else audits it." } } };
          await ctx.host.resources.update(ctx.resource.id, { "body.audited": me || "" });
        }
        return { message: { "en-US": "ok" } };
      } catch (e) {
        return { message: { "en-US": e.code + "/" + ((e.params || {}).reason || "") } };
      }
    },
  });
} };
"#;

/// A test plugin: a book (`unit: true`) and a page, both taking anything, with text and number keys in the body.
pub fn shelf() -> Value {
    json!({
        "pages": [{ "id": "p", "actions": [
            { "id": "sign", "role": "event", "label": "sign", "icon": "box" },
            { "id": "unsign", "role": "event", "label": "unsign", "icon": "box" },
            { "id": "audit", "role": "event", "label": "audit", "icon": "box" }
        ] }],
        "kinds": [
            { "id": "book", "label": "Book", "icon": "book", "tree": "resources", "page": "p", "accepts": ["*"], "draggable": true, "unit": true },
            { "id": "page", "label": "Page", "icon": "file", "tree": "resources", "page": "p", "accepts": ["*"], "draggable": true,
              "defaults": { "text": "", "n": 0 }, "fields": { "text": { "type": "longtext", "refs": true } },
              "acts": [{ "name": "audit", "label": "audit", "event": "audit" }] },
            { "id": "item", "label": "Item", "icon": "box", "tree": "resources", "page": "p", "draggable": true, "defaults": { "stock": 0 } },
            { "id": "slip", "label": "Slip", "icon": "file", "tree": "resources", "page": "p", "draggable": true,
              "defaults": { "qty": 0 },
              "acts": [{ "name": "audit", "label": "audit", "event": "audit" }, { "name": "post", "label": "post", "action": "post" }] }
        ],
        "actions": [{ "id": "post", "label": "post", "output": "text", "kinds": ["slip"] }]
    })
}

pub struct Device {
    pub env: Env,
    pub c: Client,
    pub name: String,
}

impl Device {
    pub fn kernel(&self) -> &Arc<Kernel> {
        &self.env.kernel
    }

    pub fn db(&self) -> Connection {
        Connection::open(self.env.kernel.db_path()).unwrap()
    }

    pub fn digests(&self) -> BTreeMap<String, String> {
        self.env.kernel.digests().unwrap()
    }

    pub fn progress(&self) -> HashMap<(String, String), i64> {
        self.env.kernel.journal_progress().unwrap()
    }

    /// Everything `self` has that `other` has not.
    pub fn news_for(&self, other: &Device) -> Vec<Value> {
        self.env.kernel.journal_export(&other.progress()).unwrap()
    }

    pub async fn take(&self, entries: Vec<Value>) -> Value {
        self.env.kernel.apply_journal(entries).await.unwrap()
    }

    pub fn waiting(&self) -> i64 {
        self.db().query_row("SELECT count(*) FROM journal_waiting", [], |r| r.get(0)).unwrap()
    }
}

/// `n` copies of one new workspace.
pub async fn devices(n: usize) -> (Vec<Device>, PathBuf) {
    devices_with(n, &[], None).await
}

/// `devices` with more test plugins (`plugins_with`) and, when given, the clock every copy goes by.
pub async fn devices_with(n: usize, extra: &[(&str, Value, &str)], clock: Option<onedesk_kernel::wakes::Clock>) -> (Vec<Device>, PathBuf) {
    let cfg = |plugins: &std::path::Path| {
        let mut c = config_for(plugins);
        if let Some(k) = &clock {
            c.clock = k.clone();
        }
        c
    };
    let first = tempfile::tempdir().unwrap();
    let plugins = plugins_with(first.path(), extra);
    // Like `plugins_with`, and it may stamp (stage 4 §12.9).
    let pkg = plugins.join("test.shelf").join("0.1.0");
    std::fs::create_dir_all(&pkg).unwrap();
    let m = json!({ "id": "test.shelf", "version": "0.1.0", "apiVersion": "2", "name": "n", "icon": "box", "main": "main.js",
                    "requires": { "resources": true }, "contributes": shelf() });
    std::fs::write(pkg.join("manifest.json"), serde_json::to_vec_pretty(&m).unwrap()).unwrap();
    std::fs::write(pkg.join("main.js"), SHELF).unwrap();
    // Made once, closed, then copied.
    {
        let env = open_with(tempfile::TempDir::new_in(first.path()).unwrap(), &plugins, cfg(&plugins));
        let c = Client::in_proc(env.kernel.clone());
        c.hello().await;
        let ws = env.kernel.db_path().parent().unwrap().to_path_buf();
        drop(c);
        let Env { tmp, kernel } = env;
        drop(kernel);
        copy_dir(&ws, &first.path().join("ws-template"));
        drop(tmp);
    }
    let mut out = Vec::new();
    for i in 0..n {
        let tmp = tempfile::tempdir().unwrap();
        copy_dir(&first.path().join("ws-template"), &tmp.path().join("ws"));
        // A copy of the folder is another copy of the workspace: its own writer (§6.3; the main process notices
        // copied folders, this harness says so directly).
        {
            let c = Connection::open(tmp.path().join("ws/workspace.db")).unwrap();
            c.execute("DELETE FROM meta WHERE key = 'journal.writer'", []).unwrap();
        }
        let env = open_with(tmp, &plugins, cfg(&plugins));
        let c = Client::in_proc(env.kernel.clone());
        c.hello().await;
        out.push(Device { env, c, name: format!("d{i}") });
    }
    // Keep the plugins folder alive for the whole test.
    std::mem::forget(first);
    (out, plugins)
}

/// Exchanges everything between all copies until nothing new comes.
pub async fn settle_all(ds: &[Device]) {
    for _ in 0..50 {
        let mut moved = 0;
        for a in ds {
            for b in ds {
                if a.name == b.name {
                    continue;
                }
                let news = a.news_for(b);
                if !news.is_empty() {
                    moved += news.len();
                    b.take(news).await;
                }
            }
        }
        if moved == 0 {
            return;
        }
    }
    panic!("the copies never settled");
}

pub async fn make(c: &Client, kind: &str, name: &str, parent: Option<&str>) -> String {
    let target = match parent {
        Some(p) => format!("new:test.shelf:{kind}?parent={p}"),
        None => format!("new:test.shelf:{kind}"),
    };
    let r = c.ok("page.save", json!({ "target": target, "changes": { "name": name } })).await;
    r["page"]["resourceId"].as_str().unwrap().to_string()
}

/// Panics with what differs when the copies' digests are not the same.
pub fn assert_same(ds: &[Device]) {
    for d in &ds[1..] {
        assert_pair(&ds[0], d);
    }
}

pub fn assert_pair(a: &Device, d: &Device) {
    let first = a.digests();
    let other = d.digests();
    if other == first {
        return;
    }
    for (u, h) in first.iter().chain(other.iter()) {
        if first.get(u) != Some(h) || other.get(u) != Some(h) {
            let pa = onedesk_kernel::digest::parts(&a.db(), u).unwrap();
            let pb = onedesk_kernel::digest::parts(&d.db(), u).unwrap();
            let only_a: Vec<&String> = pa.iter().filter(|x| !pb.contains(x)).collect();
            let only_b: Vec<&String> = pb.iter().filter(|x| !pa.contains(x)).collect();
            panic!("unit {u} differs between {} and {}:\n only in the first: {only_a:#?}\n only in the other: {only_b:#?}", a.name, d.name);
        }
    }
}
