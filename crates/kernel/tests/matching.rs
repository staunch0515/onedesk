#![cfg(all(feature = "letters", feature = "sync"))]
//! Stage 6.5 §16: calls and answers at random. Ann calls; Bo, Cy and Di are in her contacts; Ed is a stranger to her
//! (he has her card, she does not have his); Fay is in her contacts and blocked from the start. Calls go through a
//! shared mailbox that is sometimes out of reach and shows files late, or into Ann's release place (a folder whose
//! list she signs, read by everyone); each answers signed or anonymously, again and again, as the call allows — any
//! number, or one each by ballot.
//!
//! In the end, after the mailbox behaves and everyone has looked a few times: each call has exactly the answers that
//! went (a signed one replaces the same person's earlier one; every anonymous one is its own); a call taking one
//! answer each has at most one per person on its list; nothing signed by Fay was taken and she got no ballot; nothing
//! Ann keeps of an anonymous answer (the reply, the ballot's mark, the audit of its use) names who gave it; Ann's slot
//! is empty.
//!
//! Six seeds of 100 steps in `pnpm check` (about 25 s; `MATCH_SEEDS=10 MATCH_STEPS=500` is the design's 10 × 500,
//! about 3 minutes); the long run is
//! `cargo test --test matching -- --ignored` (100 × 2,000). A failure prints its seed; `MATCH_SEED=<n>` runs that one.
//! Temporary folders and in-memory keychains only; generic test plugins (the kernel knows no survey or strategy).

#![allow(clippy::unwrap_used)]

mod common;

use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use common::*;
use onedesk_kernel::sync::{BoxStore, Fut};
use onedesk_protocol::ErrorCode;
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
            "requires": { "resources": true, "files": true, "letters": { "file": true, "receive": true }, "packages": { "listing": true } },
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

/* ------------------------------------------------------------------ randomness */

struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Rng {
        Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
    fn chance(&mut self, percent: u64) -> bool {
        self.next() % 100 < percent
    }
}

/* ------------------------------------------------------------------ a mailbox that misbehaves a little */

#[derive(Default)]
struct Faults {
    down: bool,
    /// Written, not listed yet: ticks left.
    late: HashMap<String, u32>,
}

struct Mailbox {
    dir: PathBuf,
    f: Mutex<Faults>,
}

fn unreachable() -> onedesk_protocol::ProtocolError {
    onedesk_kernel::util::err_p(ErrorCode::Internal, &[("reason", "unreachable")])
}

impl Mailbox {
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
    fn slot(&self, root: &str) -> Vec<String> {
        self.all().into_iter().filter(|n| n.starts_with(&format!("to/{root}/")) && n.ends_with(".odletter")).collect()
    }
    fn tick(&self) {
        self.f.lock().unwrap().late.retain(|_, n| {
            *n -= 1;
            *n > 0
        });
    }
    fn set_down(&self, down: bool) {
        let mut f = self.f.lock().unwrap();
        f.down = down;
        if !down {
            f.late.clear();
        }
    }
    fn up(&self) -> Result<(), onedesk_protocol::ProtocolError> {
        if self.f.lock().unwrap().down {
            return Err(unreachable());
        }
        Ok(())
    }
}

impl BoxStore for Mailbox {
    fn list<'a>(&'a self, prefix: &'a str) -> Fut<'a, Vec<String>> {
        Box::pin(async move {
            self.up()?;
            let late = self.f.lock().unwrap().late.clone();
            Ok(self.all().into_iter().filter(|n| n.starts_with(prefix) && !late.contains_key(n)).collect())
        })
    }
    fn read<'a>(&'a self, name: &'a str) -> Fut<'a, Option<Vec<u8>>> {
        Box::pin(async move {
            self.up()?;
            Ok(std::fs::read(self.dir.join(name)).ok())
        })
    }
    fn write<'a>(&'a self, name: &'a str, bytes: Vec<u8>) -> Fut<'a, bool> {
        Box::pin(async move {
            self.up()?;
            let path = self.dir.join(name);
            if path.exists() {
                return Ok(false);
            }
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, &bytes).unwrap();
            // A letter shows a little later, as on a cloud drive.
            if name.ends_with(".odletter") {
                let n = (bytes.len() % 3) as u32;
                if n > 0 {
                    self.f.lock().unwrap().late.insert(name.to_string(), n);
                }
            }
            Ok(true)
        })
    }
    fn replace<'a>(&'a self, name: &'a str, bytes: Vec<u8>) -> Fut<'a, ()> {
        Box::pin(async move {
            self.up()?;
            let path = self.dir.join(name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, &bytes).unwrap();
            Ok(())
        })
    }
    fn remove<'a>(&'a self, name: &'a str) -> Fut<'a, ()> {
        Box::pin(async move {
            self.up()?;
            let _ = std::fs::remove_file(self.dir.join(name));
            Ok(())
        })
    }
}

/* ------------------------------------------------------------------ people */

struct P {
    env: Env,
    c: Client,
    name: String,
    root: String,
    fp: String,
    mailbox: String,
    out: PathBuf,
}

impl P {
    async fn round(&self, f: &Mailbox) -> Value {
        self.env.kernel.post_round(f, &self.mailbox).await.unwrap_or(Value::Null)
    }
    async fn probe(&self, method: &str, args: Value) -> Value {
        self.c.probe("test.mail", method, args).await
    }
    async fn act(&self, method: &str, args: Value) -> Value {
        let run = self.c.ok("run.start", json!({ "action": "test.mail:act", "target": "core:none", "tabId": "t", "input": { "method": method, "args": args } })).await;
        for _ in 0..1000 {
            let r = self.c.ok("run.get", json!({ "id": run })).await;
            if r["status"] != "running" {
                return serde_json::from_str(r["output"]["text"].as_str().unwrap_or_else(|| panic!("no text output: {r}"))).unwrap();
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        panic!("run did not end");
    }
    async fn contact(&self, fp: &str) -> Option<String> {
        let all = self.probe("letters.contacts", json!([])).await["ok"].clone();
        all.as_array().unwrap().iter().find(|c| c["fingerprint"].as_str() == Some(fp)).and_then(|c| c["id"].as_str().map(String::from))
    }
}

async fn person(root: &Path, name: &str, f: &Mailbox) -> P {
    let env = open_with(tempfile::tempdir().unwrap(), root, config_for(root));
    let c = Client::in_proc(env.kernel.clone());
    c.hello().await;
    c.ok("app.identityCreate", json!({ "name": name })).await;
    let fp = c.ok("identity.get", json!({})).await["person"]["fingerprint"].as_str().unwrap().to_string();
    let mailbox = c.ok("page.save", json!({ "target": "new:test.keeper:mailbox", "changes": { "name": "Shared" } })).await["page"]["resourceId"].as_str().unwrap().to_string();
    env.kernel.post_setup(f, &mailbox).await.unwrap();
    c.ok("page.save", json!({ "target": "new:test.mail:box", "changes": { "name": "Inbox" } })).await;
    let out = env.path().join("out");
    std::fs::create_dir_all(&out).unwrap();
    c.ok("plugin.grantFolder", json!({ "plugin": "test.mail", "path": out.display().to_string() })).await;
    P { env, c, name: name.to_string(), root: fp.split_whitespace().collect::<String>().to_lowercase(), fp, mailbox, out }
}

async fn make(c: &Client, kind: &str, name: &str) -> String {
    c.ok("page.save", json!({ "target": format!("new:test.mail:{kind}"), "changes": { "name": name } })).await["page"]["resourceId"].as_str().unwrap().to_string()
}

/* ------------------------------------------------------------------ the model */

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Way {
    No,
    Open,
    Ballot,
}

struct Call {
    sent: String,
    /// The letter's own id (what the received copies carry).
    lid: String,
    way: Way,
    /// For a ballot: the people on its list.
    list: BTreeSet<usize>,
    /// The release file, for one in the release place.
    file: Option<String>,
    withdrawn: bool,
    /// What each answerer received (their letter id), once they took it.
    got: HashMap<usize, String>,
    /// Signed answers that went (by person), anonymous ones that went, and ones waiting for a ballot.
    signed: BTreeSet<usize>,
    anonymous: usize,
    waiting: HashMap<usize, bool>,
    /// A ballot used, by person.
    used: BTreeSet<usize>,
}

const NAMES: [&str; 5] = ["Bo", "Cy", "Di", "Ed", "Fay"];
const ED: usize = 3;
const FAY: usize = 4;

async fn run(seed: u64, steps: usize) {
    let mut rng = Rng::new(seed);
    let ptmp = tempfile::tempdir().unwrap();
    let root = plugins(ptmp.path());
    let ftmp = tempfile::tempdir().unwrap();
    let f = Arc::new(Mailbox { dir: ftmp.path().join("box"), f: Mutex::new(Faults::default()) });
    std::fs::create_dir_all(&f.dir).unwrap();
    let ann = person(&root, "Ann", &f).await;
    let mut people = Vec::new();
    for n in NAMES {
        people.push(person(&root, n, &f).await);
    }
    // Everyone has Ann's card; Ann has everyone's but Ed's; Fay is blocked from the start.
    let mut to_id: HashMap<usize, String> = HashMap::new();
    for (i, p) in people.iter().enumerate() {
        if i != ED {
            ann.env.kernel.post_add_card(&*f, &p.fp, false).await.unwrap();
            to_id.insert(i, ann.contact(&p.fp).await.unwrap_or_else(|| panic!("seed {seed}: no card of {}", p.name)));
        }
        p.env.kernel.post_add_card(&*f, &ann.fp, false).await.unwrap();
        assert!(p.contact(&ann.fp).await.is_some(), "seed {seed}");
    }
    ann.c.ok("contact.block", json!({ "id": to_id[&FAY], "blocked": true })).await;
    // Ann's release place, granted to everyone (they read it as a shared folder).
    let place = ann.out.join("place");
    std::fs::create_dir_all(&place).unwrap();
    for p in &people {
        p.c.ok("plugin.grantFolder", json!({ "plugin": "test.mail", "path": place.display().to_string() })).await;
    }
    let mut calls: Vec<Call> = Vec::new();
    let mut withdrawn: Vec<Value> = Vec::new();

    for step in 0..steps {
        f.tick();
        if rng.chance(5) {
            f.set_down(true);
        } else if rng.chance(40) {
            f.set_down(false);
        }
        match rng.below(10) {
            // Ann sends a call: through the mailbox to some of her contacts, or into her release place.
            0 => {
                let page = make(&ann.c, "page", "Questions").await;
                let sent = make(&ann.c, "sent", &format!("Call {step}")).await;
                if rng.chance(50) {
                    let mut to: Vec<usize> = (0..5).filter(|i| *i != ED && rng.chance(70)).collect();
                    if to.is_empty() {
                        to.push(0);
                    }
                    let way = [Way::No, Way::Open, Way::Ballot][rng.below(3)];
                    let mut list: BTreeSet<usize> = if way == Way::Ballot { to.iter().copied().filter(|_| rng.chance(80)).collect() } else { BTreeSet::new() };
                    if way == Way::Ballot && list.is_empty() {
                        // An empty list is refused (callList); a ballot call names at least one person.
                        list.insert(to[0]);
                    }
                    let call = match way {
                        Way::Ballot => json!({ "who": { "kind": "list", "list": list.iter().map(|i| to_id[i].clone()).collect::<Vec<_>>() }, "answer": { "signed": true, "anonymous": "ballot" } }),
                        Way::Open => json!({ "who": { "kind": "anyone" }, "answer": { "signed": true, "anonymous": "open" } }),
                        Way::No => json!({ "who": { "kind": "anyone" }, "answer": { "signed": true, "anonymous": "no" } }),
                    };
                    let ids: Vec<String> = to.iter().map(|i| to_id[i].clone()).collect();
                    let w = ann.probe("letters.write", json!([sent, { "pages": [page], "to": ids, "subject": "Call", "rootKind": "letter", "call": call, "route": { "post": ann.mailbox } }])).await;
                    assert!(w["ok"]["path"].is_string(), "seed {seed} step {step}: {w}");
                    let lid = w["ok"]["letter"].as_str().unwrap().to_string();
                    calls.push(Call { sent, lid, way, list, file: None, withdrawn: false, got: HashMap::new(), signed: BTreeSet::new(), anonymous: 0, waiting: HashMap::new(), used: BTreeSet::new() });
                } else {
                    let way = if rng.chance(50) { Way::Open } else { Way::No };
                    let call = json!({ "who": { "kind": "anyone" }, "answer": { "signed": true, "anonymous": if way == Way::Open { "open" } else { "no" } } });
                    let file = format!("call-{step}.odletter");
                    let path = place.join(&file).display().to_string();
                    let w = ann.probe("letters.write", json!([sent, { "pages": [page], "subject": "Call", "rootKind": "letter", "call": call, "route": { "file": path } }])).await;
                    assert!(w["ok"]["path"].is_string(), "seed {seed} step {step}: {w}");
                    let lid = w["ok"]["letter"].as_str().unwrap().to_string();
                    let l = ann.act("listing.write", json!([{ "folder": place.display().to_string(), "title": "Ann", "withdrawn": withdrawn }])).await;
                    assert!(l["ok"]["serial"].is_number(), "seed {seed} step {step}: {l}");
                    calls.push(Call { sent, lid, way, list: BTreeSet::new(), file: Some(file), withdrawn: false, got: HashMap::new(), signed: BTreeSet::new(), anonymous: 0, waiting: HashMap::new(), used: BTreeSet::new() });
                }
            }
            // Someone looks at the mailbox; Ann more often (she gives ballots and takes answers).
            1..=3 => {
                if rng.chance(40) {
                    ann.round(&f).await;
                } else {
                    people[rng.below(5)].round(&f).await;
                }
            }
            // A reader checks the release place: takes what the list names that it has not taken (not what was withdrawn).
            4 => {
                let i = rng.below(5);
                take_listed(&people[i], i, &place, &ann.fp, &mut calls, seed).await;
            }
            // Someone answers a call they have, as the call allows.
            5..=7 => {
                let i = rng.below(5);
                let mine: Vec<usize> = (0..calls.len()).filter(|c| calls[*c].got.contains_key(&i)).collect();
                if mine.is_empty() {
                    continue;
                }
                let ci = mine[rng.below(mine.len())];
                let anon = calls[ci].way != Way::No && rng.chance(50);
                answer(&people[i], i, &mut calls[ci], anon, seed, step).await;
            }
            // Ann withdraws a call in her release place.
            8 => {
                if let Some(c) = calls.iter_mut().find(|c| c.file.is_some() && !c.withdrawn && c.got.is_empty()) {
                    c.withdrawn = true;
                    withdrawn.push(json!({ "file": c.file.clone().unwrap(), "reason": "wrong", "at": 1 }));
                    let l = ann.act("listing.write", json!([{ "folder": place.display().to_string(), "title": "Ann", "withdrawn": withdrawn }])).await;
                    assert!(l["ok"]["serial"].is_number(), "seed {seed} step {step}: {l}");
                }
            }
            // Mailbox calls arrive: whoever looked took them; note what each received.
            _ => {
                for (i, p) in people.iter().enumerate() {
                    note_received(p, i, &mut calls).await;
                }
            }
        }
    }

    // The mailbox behaves; everyone looks a few times (ballots asked, given, used; answers that waited go).
    f.set_down(false);
    for _ in 0..6 {
        f.tick();
        ann.round(&f).await;
        for p in &people {
            p.round(&f).await;
        }
        f.tick();
        ann.round(&f).await;
    }
    for (i, p) in people.iter().enumerate() {
        note_received(p, i, &mut calls).await;
    }
    // What waited for a ballot went once it came (not Fay's: she is blocked; nor anyone not on the list).
    for c in calls.iter_mut() {
        let waiting: Vec<(usize, bool)> = c.waiting.drain().collect();
        for (i, anon) in waiting {
            if i == FAY || !c.list.contains(&i) {
                continue;
            }
            c.used.insert(i);
            if anon {
                c.anonymous += 1;
            } else {
                c.signed.insert(i);
            }
        }
    }

    // Each call has exactly the answers that went.
    for c in &calls {
        let info = ann.probe("letters.info", json!([c.sent])).await["ok"].clone();
        let replies = info["replies"].as_array().cloned().unwrap_or_default();
        let anon = replies.iter().filter(|r| r["from"]["anonymous"] == json!(true)).count();
        let named: BTreeSet<String> = replies.iter().filter_map(|r| r["from"]["name"].as_str().map(String::from)).collect();
        let want: BTreeSet<String> = c.signed.iter().filter(|i| **i != FAY).map(|i| NAMES[*i].to_string()).collect();
        assert_eq!(named, want, "seed {seed}: signed answers to {:?} call {}: {info}", c.way, c.sent);
        assert_eq!(anon, c.anonymous, "seed {seed}: anonymous answers to {:?} call {}: {info}", c.way, c.sent);
        if c.way == Way::Ballot {
            let issued = info["ballots"]["issued"].as_u64().unwrap_or(0) as usize;
            let used = info["ballots"]["used"].as_u64().unwrap_or(0) as usize;
            assert!(used <= issued && issued <= c.list.iter().filter(|i| **i != FAY).count(), "seed {seed}: ballots {info}");
            assert!(replies.len() <= c.list.len(), "seed {seed}: at most one each: {info}");
        }
    }
    // Ann's slot is empty: everything for her was taken (or dropped, Fay's).
    assert!(f.slot(&ann.root).is_empty(), "seed {seed}: left for Ann: {:?}", f.slot(&ann.root));
    // Nothing Ann keeps of an anonymous answer names who gave it; Fay got no ballot.
    let db = rusqlite::Connection::open(ann.env.kernel.db_path()).unwrap();
    let mut texts: Vec<String> = db.prepare("SELECT from_key || from_name || payload FROM letter_replies WHERE from_name = ''").unwrap().query_map([], |r| r.get(0)).unwrap().map(Result::unwrap).collect();
    texts.extend(db.prepare("SELECT letter || mark FROM ballots_used").unwrap().query_map([], |r| r.get::<_, String>(0)).unwrap().map(Result::unwrap));
    texts.extend(db.prepare("SELECT COALESCE(summary, '') FROM audit WHERE op = 'ballot.use'").unwrap().query_map([], |r| r.get::<_, String>(0)).unwrap().map(Result::unwrap));
    for t in &texts {
        for p in &people {
            for who in [p.root.as_str(), p.fp.as_str()] {
                assert!(!t.contains(who), "seed {seed}: {} in {t}", p.name);
            }
        }
    }
    let issued: Vec<String> = db.prepare("SELECT person FROM ballots_issued").unwrap().query_map([], |r| r.get(0)).unwrap().map(Result::unwrap).collect();
    let fay = &people[FAY];
    assert!(!issued.iter().any(|p| onedesk_kernel::identity::same(p, &fay.fp)), "seed {seed}: Fay got a ballot");
    let _ = &ann.env;
}

/// What a person received through the mailbox: matched to Ann's calls by the letter's id.
async fn note_received(p: &P, i: usize, calls: &mut [Call]) {
    let rows = p.c.ok("tree.children", json!({ "tree": "resources", "parent": null })).await;
    let mut stack: Vec<Value> = rows.as_array().cloned().unwrap_or_default();
    let mut letters = Vec::new();
    while let Some(r) = stack.pop() {
        if let Some(id) = r["id"].as_str() {
            let info = p.probe("letters.info", json!([id])).await["ok"].clone();
            if info["dir"] == "in" && info["call"].is_object() {
                letters.push((id.to_string(), info["id"].as_str().unwrap_or_default().to_string()));
            }
            let kids = p.c.ok("tree.children", json!({ "tree": "resources", "parent": id })).await;
            stack.extend(kids.as_array().cloned().unwrap_or_default());
        }
    }
    for c in calls.iter_mut() {
        if c.got.contains_key(&i) {
            continue;
        }
        if let Some((res, _)) = letters.iter().find(|(_, l)| *l == c.lid) {
            c.got.insert(i, res.clone());
        }
    }
}

/// A reader checks the release place: each call the list names (signed by Ann, not withdrawn), taken once.
async fn take_listed(p: &P, i: usize, place: &Path, ann_fp: &str, calls: &mut [Call], seed: u64) {
    let read = p.probe("listing.read", json!([{ "path": place.join("releases.json").display().to_string(), "root": ann_fp }])).await;
    let Some(items) = read["ok"]["list"]["items"].as_array().cloned() else { return };
    for item in items.iter().filter(|x| x["type"] == "letter") {
        let file = item["file"].as_str().unwrap().to_string();
        let Some(c) = calls.iter_mut().find(|c| c.file.as_deref() == Some(file.as_str())) else { continue };
        assert!(!c.withdrawn, "seed {seed}: a withdrawn call is listed: {file}");
        if c.got.contains_key(&i) {
            continue;
        }
        let r = p.act("letters.receive", json!([{ "path": place.join(&file).display().to_string(), "publisher": ann_fp }])).await;
        let res = r["ok"]["resource"].as_str().unwrap_or_else(|| panic!("seed {seed}: {} took {file}: {r}", p.name)).to_string();
        c.got.insert(i, res);
        // Taken again: refused, nothing new.
        let again = p.act("letters.receive", json!([{ "path": place.join(&file).display().to_string(), "publisher": ann_fp }])).await;
        assert_eq!(again["params"]["reason"], "alreadyReceived", "seed {seed}: {again}");
    }
}

/// `p` answers the call, signed or not; the model notes what goes.
async fn answer(p: &P, i: usize, c: &mut Call, anon: bool, seed: u64, step: usize) {
    // Waiting for a ballot already: nothing more until it comes.
    if c.waiting.contains_key(&i) {
        return;
    }
    let got = c.got[&i].clone();
    let mut opts = json!({ "reply": { "pages": [], "response": { "step": step } }, "route": { "post": p.mailbox } });
    if anon {
        opts["anonymous"] = json!({ "when": "now" });
    }
    let w = p.probe("letters.write", json!([got, opts])).await;
    match c.way {
        Way::Ballot => {
            if c.used.contains(&i) {
                // One each: a second answer is refused.
                assert!(w["ok"]["path"].is_null(), "seed {seed} step {step}: a second answer went: {w}");
                return;
            }
            if w["ok"] == json!({ "waiting": "ballot" }) {
                c.waiting.insert(i, anon);
                return;
            }
            if w["ok"]["path"].is_string() {
                // A ballot was already here (asked before): it went.
                c.used.insert(i);
                if anon {
                    c.anonymous += 1;
                } else {
                    c.signed.insert(i);
                }
                return;
            }
            // Refused (not on the list, or the ballot refused): nothing goes.
            assert!(!c.list.contains(&i) || i == FAY, "seed {seed} step {step}: {} refused: {w}", NAMES[i]);
        }
        Way::Open | Way::No => {
            assert!(w["ok"]["path"].is_string(), "seed {seed} step {step}: {} could not answer: {w}", NAMES[i]);
            if anon {
                c.anonymous += 1;
            } else if i != FAY {
                c.signed.insert(i);
            }
        }
    }
}

fn env_num(name: &str, default: u64) -> u64 {
    std::env::var(name).ok().and_then(|v| v.parse().ok()).unwrap_or(default)
}

#[tokio::test(flavor = "multi_thread")]
async fn calls_and_answers_at_random_through_a_mailbox_and_a_release_place() {
    if let Ok(s) = std::env::var("MATCH_SEED") {
        run(s.parse().unwrap(), env_num("MATCH_STEPS", 100) as usize).await;
        return;
    }
    seeds(1..=env_num("MATCH_SEEDS", 6), env_num("MATCH_STEPS", 100) as usize).await;
}

async fn seeds(range: std::ops::RangeInclusive<u64>, steps: usize) {
    let all: Vec<_> = range.map(|seed| tokio::spawn(run(seed, steps))).collect();
    for h in all {
        if let Err(e) = h.await {
            std::panic::resume_unwind(e.into_panic());
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "the long run: 100 seeds × 2,000 steps"]
async fn the_long_run() {
    for start in (1..=100).step_by(10) {
        seeds(start..=start + 9, 2000).await;
    }
}
