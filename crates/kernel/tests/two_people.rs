#![cfg(feature = "post")]
//! Stage 6 §16: people writing to each other at random through a shared folder that misbehaves like a cloud drive —
//! files that show up late, files half written for a while, conflict copies and `._` files beside them, the folder
//! out of reach. Ann, Bo and Cy each have a computer; Bo has two (the first takes his letters, the second only
//! sends), and half-way the second is revoked (lost). They send, answer, and look at the mailbox in any order.
//!
//! In the end, after the folder behaves and everyone has looked a few times: every letter was taken exactly once, by
//! the person it was for, and nobody else opened it; every answer came back exactly once; nothing is left in anyone's
//! slot; nothing anyone wrote can be read in the mailbox's files; and Bo's revoked computer cannot open a letter written after the writer had heard of the revocation (it can
//! open the ones written before, so the check means something).
//!
//! Ten seeds of 500 steps (`POST_SEEDS` / `POST_STEPS` change that); the long run is
//! `cargo test --test two_people -- --ignored` (100 × 2,000). A failure prints its seed; `POST_SEED=<n>` runs that one.
//! Temporary folders and in-memory keychains only; generic test plugins.

mod common;

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use common::*;
use onedesk_kernel::person::Store as People;
use onedesk_kernel::secrets::SecretStoreHandle;
use onedesk_kernel::sync::{BoxStore, Fut};
use onedesk_protocol::ErrorCode;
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
export default { activate(host) { host.commands.handle("probe", probe); } };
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
            "requires": { "resources": true, "files": true },
            "contributes": {
                "kinds": [k("box", json!({ "letters": true })), k("sent", json!({})), k("letter", json!({})), k("page", json!({ "fields": { "text": { "type": "longtext" } } }))],
                "commands": [{ "id": "probe", "label": "probe", "icon": "box" }]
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

/// A small, fixed random number generator (xorshift64*), so a seed always does the same.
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

/* ------------------------------------------------------------------ a mailbox that misbehaves */

#[derive(Default)]
struct Faults {
    /// Out of reach: every call fails.
    down: bool,
    /// Misbehave at all (off for the last rounds).
    on: bool,
    /// Written, not listed yet: ticks left.
    late: HashMap<String, u32>,
    /// Half written: the whole bytes and ticks left.
    half: HashMap<String, (Vec<u8>, u32)>,
    rng: u64,
    /// Every letter file written into a slot, whole (to try opening it elsewhere afterwards).
    written: BTreeMap<String, Vec<u8>>,
}

struct Mailbox {
    dir: PathBuf,
    f: Mutex<Faults>,
}

fn unreachable() -> onedesk_protocol::ProtocolError {
    onedesk_kernel::util::err_p(ErrorCode::Internal, &[("reason", "unreachable")])
}

impl Mailbox {
    fn new(dir: &Path, seed: u64) -> Arc<Mailbox> {
        std::fs::create_dir_all(dir).unwrap();
        Arc::new(Mailbox { dir: dir.to_path_buf(), f: Mutex::new(Faults { rng: seed | 1, ..Default::default() }) })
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

    /// Letter files OneDesk wrote that are still in a slot (not the litter beside them).
    fn letters_left(&self) -> Vec<String> {
        self.all().into_iter().filter(|n| n.starts_with("to/") && n.ends_with(".odletter") && !n.contains("/._") && !n.contains(" (")).collect()
    }

    /// Time passes: late files show, half-written ones are finished.
    fn tick(&self) {
        let mut f = self.f.lock().unwrap();
        f.late.retain(|_, n| {
            *n -= 1;
            *n > 0
        });
        let mut done = Vec::new();
        for (name, (_, n)) in f.half.iter_mut() {
            *n -= 1;
            if *n == 0 {
                done.push(name.clone());
            }
        }
        for name in done {
            let (bytes, _) = f.half.remove(&name).unwrap();
            std::fs::write(self.dir.join(&name), bytes).unwrap();
        }
    }

    fn set(&self, on: bool, down: bool) {
        let mut f = self.f.lock().unwrap();
        f.on = on;
        f.down = down;
    }

    fn written(&self) -> BTreeMap<String, Vec<u8>> {
        self.f.lock().unwrap().written.clone()
    }
}

impl BoxStore for Mailbox {
    fn list<'a>(&'a self, prefix: &'a str) -> Fut<'a, Vec<String>> {
        Box::pin(async move {
            let f = self.f.lock().unwrap();
            if f.down {
                return Err(unreachable());
            }
            Ok(self.all().into_iter().filter(|n| n.starts_with(prefix) && !f.late.contains_key(n)).collect())
        })
    }

    fn read<'a>(&'a self, name: &'a str) -> Fut<'a, Option<Vec<u8>>> {
        Box::pin(async move {
            let f = self.f.lock().unwrap();
            if f.down {
                return Err(unreachable());
            }
            if f.late.contains_key(name) {
                return Ok(None);
            }
            Ok(std::fs::read(self.dir.join(name)).ok())
        })
    }

    fn write<'a>(&'a self, name: &'a str, bytes: Vec<u8>) -> Fut<'a, bool> {
        Box::pin(async move {
            let mut f = self.f.lock().unwrap();
            if f.down {
                return Err(unreachable());
            }
            let path = self.dir.join(name);
            if path.exists() {
                return Ok(false);
            }
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            if name.starts_with("to/") && name.ends_with(".odletter") {
                f.written.insert(name.to_string(), bytes.clone());
            }
            let mut r = Rng(f.rng);
            let roll = r.below(100);
            let ticks = 1 + r.below(3) as u32;
            f.rng = r.0;
            if f.on && roll < 25 {
                // Half written for a while (a cloud drive still bringing it down).
                std::fs::write(&path, &bytes[..bytes.len() / 2]).unwrap();
                f.half.insert(name.to_string(), (bytes.clone(), ticks));
            } else {
                std::fs::write(&path, &bytes).unwrap();
                if f.on && roll < 50 {
                    // Not seen on the other computers yet.
                    f.late.insert(name.to_string(), ticks);
                }
            }
            if f.on {
                let base = path.file_name().unwrap().to_string_lossy().to_string();
                std::fs::write(path.with_file_name(format!("{base} (conflicted copy)")), b"conflict copy").unwrap();
                std::fs::write(path.with_file_name(format!("._{base}")), b"apple double").unwrap();
            }
            Ok(true)
        })
    }

    fn replace<'a>(&'a self, name: &'a str, bytes: Vec<u8>) -> Fut<'a, ()> {
        Box::pin(async move {
            if self.f.lock().unwrap().down {
                return Err(unreachable());
            }
            let path = self.dir.join(name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, &bytes).unwrap();
            Ok(())
        })
    }

    fn remove<'a>(&'a self, name: &'a str) -> Fut<'a, ()> {
        Box::pin(async move {
            let mut f = self.f.lock().unwrap();
            if f.down {
                return Err(unreachable());
            }
            f.half.remove(name);
            f.late.remove(name);
            let _ = std::fs::remove_file(self.dir.join(name));
            Ok(())
        })
    }
}

/// A plain folder (to try opening a letter on one computer, apart from the shared mailbox).
fn plain(dir: &Path) -> Arc<Mailbox> {
    Mailbox::new(dir, 1)
}

/* ------------------------------------------------------------------ people and their computers */

struct Pc {
    env: Env,
    c: Client,
    person: usize,
    mailbox: String,
    /// The person's other people's contact ids, by person.
    contacts: HashMap<usize, String>,
}

const NAMES: [&str; 3] = ["Ann", "Bo", "Cy"];

async fn probe(c: &Client, method: &str, args: Value) -> Value {
    c.probe("test.mail", method, args).await
}

async fn make(c: &Client, kind: &str, name: &str, body: Value) -> String {
    let mut changes = json!({ "name": name });
    for (k, v) in body.as_object().unwrap() {
        changes[format!("body.{k}")] = v.clone();
    }
    c.ok("page.save", json!({ "target": format!("new:test.mail:{kind}"), "changes": changes })).await["page"]["resourceId"].as_str().unwrap().to_string()
}

fn identity_dir(pc: &Pc) -> PathBuf {
    pc.env.tmp.path().join("identity")
}

async fn computer(root: &Path, person: usize, tmp: tempfile::TempDir, cfg: onedesk_kernel::KernelConfig, create: bool) -> Pc {
    let env = open_with(tmp, root, cfg);
    let c = Client::in_proc(env.kernel.clone());
    c.hello().await;
    if create {
        c.ok("app.identityCreate", json!({ "name": NAMES[person] })).await;
    }
    let mailbox = c.ok("page.save", json!({ "target": "new:test.keeper:mailbox", "changes": { "name": "Shared" } })).await["page"]["resourceId"].as_str().unwrap().to_string();
    c.ok("page.save", json!({ "target": "new:test.mail:box", "changes": { "name": "Inbox" } })).await;
    Pc { env, c, person, mailbox, contacts: HashMap::new() }
}

/// What was sent, and what should have come of it.
struct Sent {
    from: usize,
    to: usize,
    subject: String,
    /// The sending computer's resource of the letter (to read its answers).
    res: String,
    /// The letter's id (to find its file).
    letter: String,
    /// For Bo: written before his second computer was revoked (0), after (1), after the writer had heard of it (2).
    when: u8,
    answered: bool,
}

/// The letter's id from the sending computer's record of it.
fn letter_id(pc: &Pc, res: &str) -> String {
    let db = rusqlite::Connection::open(pc.env.kernel.db_path()).unwrap();
    db.query_row("SELECT id FROM letters WHERE resource_id = ?1 AND dir = 'out' ORDER BY at DESC LIMIT 1", [res], |r| r.get(0)).unwrap()
}

fn count(pc: &Pc, subject: &str) -> i64 {
    let db = rusqlite::Connection::open(pc.env.kernel.db_path()).unwrap();
    db.query_row("SELECT COUNT(*) FROM resources WHERE kind = 'test.mail:letter' AND name = ?1 AND deleted_at IS NULL", [subject], |r| r.get(0)).unwrap()
}

async fn round(pc: &Pc, m: &Mailbox) -> bool {
    pc.env.kernel.post_round(m, &pc.mailbox).await.is_ok()
}

async fn run(seed: u64, steps: usize) {
    let mut rng = Rng::new(seed);
    let ptmp = tempfile::tempdir().unwrap();
    let root = plugins(ptmp.path());
    let ftmp = tempfile::tempdir().unwrap();
    let m = Mailbox::new(&ftmp.path().join("mailbox"), seed);

    // Ann, Bo (his first computer), Cy; then Bo's second computer, admitted with Bo's recovery code.
    let mut pcs = Vec::new();
    for p in 0..3 {
        pcs.push(computer(&root, p, tempfile::tempdir().unwrap(), config_for(&root), true).await);
    }
    let (b1_dir, b1_secrets) = (identity_dir(&pcs[1]), pcs[1].env.kernel.secrets_for_test());
    let b2_tmp = tempfile::tempdir().unwrap();
    let (h, _) = SecretStoreHandle::memory();
    {
        let first = People::new(b1_dir.clone(), b1_secrets.clone());
        let code = first.recovery_code(None).unwrap().join(" ");
        let card = first.me().unwrap();
        let joined = People::new(b2_tmp.path().join("identity"), h.clone()).recovery_join(&code, Some(&card), false, "second").unwrap();
        first.merge_own(&joined).unwrap();
    }
    let mut cfg = config_for(&root);
    cfg.secrets = h.clone();
    pcs.push(computer(&root, 1, b2_tmp, cfg, false).await);
    let b2_device = People::new(identity_dir(&pcs[3]), h.clone()).current().unwrap().device.device;
    let b1_device = People::new(b1_dir.clone(), b1_secrets.clone()).current().unwrap().device.device;
    People::new(identity_dir(&pcs[3]), h.clone()).merge_own(&People::new(b1_dir.clone(), b1_secrets.clone()).me().unwrap()).unwrap();

    // Everyone puts the mailbox up; Bo's letters are taken on his first computer only.
    for pc in &pcs {
        pc.env.kernel.post_setup(&*m, &pc.mailbox).await.unwrap();
    }
    pcs[3].c.ok("page.save", json!({ "target": format!("resource:{}", pcs[3].mailbox), "changes": { "body.receiveOn": b1_device } })).await;
    pcs[1].c.ok("page.save", json!({ "target": format!("resource:{}", pcs[1].mailbox), "changes": { "body.receiveOn": b1_device } })).await;
    // Each adds the others' cards (they compared fingerprints on the phone).
    for i in 0..pcs.len() {
        let cards = pcs[i].env.kernel.post_cards(&*m).await.unwrap();
        for card in cards.as_array().unwrap() {
            pcs[i].env.kernel.post_add_card(&*m, card["fingerprint"].as_str().unwrap(), true).await.unwrap();
        }
        let list = probe(&pcs[i].c, "letters.contacts", json!([])).await["ok"].clone();
        for x in list.as_array().unwrap() {
            let p = NAMES.iter().position(|n| x["name"] == *n).unwrap();
            pcs[i].contacts.insert(p, x["id"].as_str().unwrap().to_string());
        }
        assert_eq!(pcs[i].contacts.len(), 2, "seed {seed}: {} knows the other two", NAMES[pcs[i].person]);
    }

    let takes = |p: usize| [0usize, 1, 2][p];
    let mut sent: Vec<Sent> = Vec::new();
    let mut revoked = false;
    let mut published = false;
    let mut knows = [false; 4];
    let revoke_at = steps / 2;

    for step in 0..steps {
        m.tick();
        m.set(true, rng.chance(10));
        if step == revoke_at {
            // Bo's second computer is lost. First everything in flight arrives (what it sent before is ordinary).
            settle(&pcs, &m).await;
            People::new(b1_dir.clone(), b1_secrets.clone()).revoke(&b2_device, 0, "lost", None).unwrap();
            revoked = true;
            continue;
        }
        let roll = rng.below(100);
        if roll < 35 {
            // Someone writes to someone else (not the lost computer, once it is lost).
            let mut by = rng.below(4);
            if revoked && by == 3 {
                by = 1;
            }
            let from = pcs[by].person;
            let to = (from + 1 + rng.below(2)) % 3;
            let n = sent.len();
            let subject = format!("Letter number {n}");
            let page = make(&pcs[by].c, "page", &format!("P{n}"), json!({ "text": format!("secret words {n}") })).await;
            let res = make(&pcs[by].c, "sent", &subject, json!({})).await;
            let w = probe(&pcs[by].c, "letters.write", json!([res, { "pages": [page], "to": [pcs[by].contacts[&to]], "subject": subject, "rootKind": "letter", "route": { "post": pcs[by].mailbox } }])).await;
            assert!(w["ok"].is_object(), "seed {seed} step {step}: {w}");
            let letter = letter_id(&pcs[by], &res);
            let when = if !revoked { 0 } else if knows[by] { 2 } else { 1 };
            sent.push(Sent { from: by, to, subject, res, letter, when, answered: false });
        } else if roll < 50 {
            // Someone answers a letter they took (only to the computer that sent it, which keeps the letter).
            let open: Vec<usize> = (0..sent.len()).filter(|&i| !sent[i].answered && sent[i].from != 3 && count(&pcs[takes(sent[i].to)], &sent[i].subject) == 1).collect();
            if open.is_empty() {
                continue;
            }
            let i = open[rng.below(open.len())];
            let pc = &pcs[takes(sent[i].to)];
            let db = rusqlite::Connection::open(pc.env.kernel.db_path()).unwrap();
            let got: String = db.query_row("SELECT id FROM resources WHERE kind = 'test.mail:letter' AND name = ?1 AND deleted_at IS NULL", [&sent[i].subject], |r| r.get(0)).unwrap();
            let w = probe(&pc.c, "letters.write", json!([got, { "reply": { "pages": [], "response": { "seen": sent[i].subject } }, "route": { "post": pc.mailbox } }])).await;
            assert!(w["ok"].is_object(), "seed {seed} step {step}: {w}");
            sent[i].answered = true;
        } else {
            // Someone looks at the mailbox.
            let mut who = rng.below(4);
            if revoked && who == 3 {
                who = rng.below(3);
            }
            let ok = round(&pcs[who], &m).await;
            if ok && revoked && who == 1 {
                published = true;
            } else if ok && published {
                knows[who] = true;
            }
        }
    }

    // The folder behaves; everyone looks until nothing moves.
    settle(&pcs, &m).await;

    // Every letter: taken once, by the person it was for, on the computer that takes their letters; nobody else has it.
    for s in &sent {
        for (i, pc) in pcs.iter().enumerate() {
            let want = if i == takes(s.to) { 1 } else { 0 };
            assert_eq!(count(pc, &s.subject), want, "seed {seed}: {} on {}'s computer {i} (from {} to {})", s.subject, NAMES[pc.person], NAMES[s.from], NAMES[s.to]);
        }
        if s.answered {
            let info = probe(&pcs[s.from].c, "letters.info", json!([s.res])).await["ok"].clone();
            assert_eq!(info["replies"].as_array().map(Vec::len), Some(1), "seed {seed}: the answer to {} came back once: {info}", s.subject);
        }
    }
    assert_eq!(m.letters_left(), Vec::<String>::new(), "seed {seed}: everything taken was removed");
    // Nothing anyone wrote can be read in the mailbox: not the pages' words, not the subjects.
    for (name, bytes) in m.written() {
        let text = String::from_utf8_lossy(&bytes);
        assert!(!text.contains("secret words") && !text.contains("Letter number "), "seed {seed}: readable in {name}");
    }

    // Bo's lost computer: try each letter written to Bo on it, apart from the shared mailbox.
    let files = m.written();
    let mut tried = [0; 3];
    for s in sent.iter().filter(|s| s.to == 1) {
        let db = rusqlite::Connection::open(pcs[s.from].env.kernel.db_path()).unwrap();
        let name: Option<String> = db.query_row("SELECT name FROM post_sent WHERE letter = ?1", [&s.letter], |r| r.get(0)).ok();
        let Some(bytes) = name.and_then(|n| files.get(&n).cloned()) else { continue };
        let dir = tempfile::tempdir().unwrap();
        let alone = plain(&dir.path().join("m"));
        let lost = &pcs[3];
        lost.env.kernel.post_setup(&*alone, &lost.mailbox).await.unwrap_or(());
        lost.c.ok("page.save", json!({ "target": format!("resource:{}", lost.mailbox), "changes": { "body.receiveOn": b2_device } })).await;
        let slot = files.keys().find(|n| bytes == files[*n]).unwrap().clone();
        std::fs::create_dir_all(alone.dir.join(Path::new(&slot).parent().unwrap())).unwrap();
        std::fs::write(alone.dir.join(&slot), &bytes).unwrap();
        let r = lost.env.kernel.post_round(&*alone, &lost.mailbox).await.unwrap();
        let opened = r["received"].as_array().is_some_and(|v| !v.is_empty());
        match s.when {
            0 => assert!(opened, "seed {seed}: Bo's second computer could open {}, written before it was lost: {r}", s.subject),
            2 => assert!(!opened, "seed {seed}: Bo's lost computer opened {}, written after the revocation was known: {r}", s.subject),
            _ => {}
        }
        tried[s.when as usize] += 1;
        lost.c.ok("page.save", json!({ "target": format!("resource:{}", lost.mailbox), "changes": { "body.receiveOn": b1_device } })).await;
    }
    eprintln!("seed {seed}: {} letters, {} answered, Bo's second computer tried on {tried:?} (before / after / after it was known)", sent.len(), sent.iter().filter(|s| s.answered).count());
    // The check meant something: letters of both kinds were tried.
    assert!(steps < 100 || (tried[0] > 0 && tried[2] > 0), "seed {seed}: tried {tried:?}");
    let _ = (&ptmp, &ftmp);
}

/// The folder behaves; time passes; everyone looks, until the mailbox holds no letter and nothing more arrives.
async fn settle(pcs: &[Pc], m: &Mailbox) {
    m.set(false, false);
    for _ in 0..12 {
        for _ in 0..4 {
            m.tick();
        }
        for pc in pcs {
            let _ = pc.env.kernel.post_round(m, &pc.mailbox).await;
        }
    }
}

fn env_num(name: &str, default: u64) -> u64 {
    std::env::var(name).ok().and_then(|v| v.parse().ok()).unwrap_or(default)
}

#[tokio::test(flavor = "multi_thread")]
async fn people_write_to_each_other_through_a_misbehaving_mailbox() {
    if let Ok(s) = std::env::var("POST_SEED") {
        run(s.parse().unwrap(), env_num("POST_STEPS", 500) as usize).await;
        return;
    }
    seeds(1..=env_num("POST_SEEDS", 10), env_num("POST_STEPS", 500) as usize).await;
}

/// The seeds side by side (each its own people and mailbox); the first failure is reported.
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
