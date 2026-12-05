//! The write-ahead log (`workspace.db-wal`) after writing a lot at once (原-35; `docs/handoff/todo.md`).
//!
//! Before: building the baseline workspace left a WAL of 197–374 MB behind and the next opening took 30 times as
//! long. Two causes (see `crates/kernel/src/pipeline.rs`, `checkpointer`): (1) while the writer commits without a
//! pause the checkpointer's passive checkpoint never catches up with it, and the WAL only starts over once it has,
//! so it grew for as long as the writing went on; (2) at closing the last connection to go was the read-only reader,
//! which may not checkpoint, so the WAL was left with every frame in it and the next opening read it all again.
//!
//! These tests hold the three promises: the WAL stays under a bound while writing without pause (with readers
//! reading all the while), closing leaves no WAL behind and the next opening is quick, and a writer killed in the
//! middle (SIGKILL, no closing at all) loses nothing it answered for and leaves a sound database.

mod common;

use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use common::*;
use onedesk_kernel::Kernel;
use serde_json::{json, Value};

/// How large the WAL may get while writing without pause: the kernel lets it reach
/// [`onedesk_kernel::workspace::WAL_HIGH_WATER`] (32 MB) before the writer folds it in itself; one command's frames
/// and the frames of the commits made while that runs come on top.
const WAL_BOUND: u64 = 48 * 1024 * 1024;
/// Saves in the bulk test: without the fix the WAL grew to about 270 MB with these (990 MB with 1,500).
const SAVES: usize = 400;
/// Answered saves before the writing child is killed (without the fix its WAL was about 170 MB by then).
const KILL_AFTER: usize = 300;
/// A page's text: enough that each save writes several pages of the database.
const TEXT_BYTES: usize = 12_000;

const MAIN_JS: &str = r#"
export default {
  activate(host) {
    host.pages.handle("editor", {
      async render(ctx) {
        return { view: [{ type: "form", id: "main", layout: "stack",
          fields: [{ name: "text", label: "Text", kind: "longtext", bind: "body.text", fill: true }] }] };
      },
    });
  },
};
"#;

fn plugins(dir: &Path) -> PathBuf {
    plugins_with(
        dir,
        &[(
            "test.base",
            json!({
                "kinds": [
                    { "id": "page", "label": "page", "icon": "box", "tree": "resources", "page": "editor",
                      "defaults": { "text": "" }, "fields": { "text": { "type": "longtext" } } }
                ],
                "pages": [ { "id": "editor", "actions": [ { "id": "save", "role": "save", "label": "save", "icon": "save", "primary": true } ] } ],
                "menus": { "new": ["page"] }
            }),
            MAIN_JS,
        )],
    )
}

/// Text that does not repeat (a fixed seed): every save really changes the pages it writes.
fn text(seed: u64, bytes: usize) -> String {
    let mut x = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
    let mut out = String::with_capacity(bytes + 16);
    while out.len() < bytes {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        let len = 3 + (x % 7) as usize;
        for i in 0..len {
            out.push((b'a' + ((x >> (i * 5)) % 26) as u8) as char);
        }
        out.push(' ');
    }
    out
}

fn wal_of(db: &Path) -> PathBuf {
    let mut p = db.as_os_str().to_owned();
    p.push("-wal");
    PathBuf::from(p)
}

fn wal_len(db: &Path) -> u64 {
    std::fs::metadata(wal_of(db)).map(|m| m.len()).unwrap_or(0)
}

fn open_kernel(home: &Path) -> Arc<Kernel> {
    let root = home.join("plugins");
    let mut cfg = config_for(&root);
    cfg.identity_dir = Some(home.join("identity"));
    Arc::new(Kernel::open(&home.join("ws"), &root, cfg).unwrap())
}

async fn new_page(c: &Client, name: &str, body: &str) -> String {
    let r = c.ok("page.save", json!({ "target": "new:test.base:page", "changes": { "name": name, "body.text": body } })).await;
    r["page"]["resourceId"].as_str().unwrap().to_string()
}

/// What a page's text is, as a reader on its own connection sees it (no kernel).
fn stored(db: &Path) -> std::collections::HashMap<String, String> {
    let conn = rusqlite::Connection::open(db).unwrap();
    let mut q = conn.prepare("SELECT id, json_extract(body, '$.text') FROM resources WHERE kind = 'test.base:page'").unwrap();
    q.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?.unwrap_or_default()))).unwrap().flatten().collect()
}

fn integrity(db: &Path) -> String {
    let conn = rusqlite::Connection::open(db).unwrap();
    conn.query_row("PRAGMA integrity_check", [], |r| r.get(0)).unwrap()
}

/// Opens the kernel once more and answers how long that took (the median of three, closing in between).
async fn opening_ms(home: &Path) -> f64 {
    let mut t = Vec::new();
    for _ in 0..3 {
        let started = Instant::now();
        let k = open_kernel(home);
        let c = Client::in_proc(k.clone());
        c.hello().await;
        t.push(started.elapsed().as_secs_f64() * 1000.0);
        k.shutdown();
        drop(c);
        drop(k);
    }
    t.sort_by(|a, b| a.partial_cmp(b).unwrap());
    t[1]
}

#[tokio::test(flavor = "multi_thread")]
async fn writing_without_pause_keeps_the_wal_bounded_and_closing_leaves_none() {
    let tmp = tempfile::tempdir().unwrap();
    let home = std::fs::canonicalize(tmp.path()).unwrap();
    plugins(&home);
    let kernel = open_kernel(&home);
    let db = kernel.db_path();
    let c = Client::in_proc(kernel.clone());
    c.hello().await;
    let small = opening_ms_before(&home, kernel, c).await;

    let kernel = open_kernel(&home);
    let c = Client::in_proc(kernel.clone());
    c.hello().await;
    let ids: Vec<String> = {
        let mut v = Vec::new();
        for i in 0..20 {
            v.push(new_page(&c, &format!("p{i}"), &text(i, TEXT_BYTES)).await);
        }
        v
    };
    for (m, p) in [("resource.get", json!({ "id": ids[0] })), ("search.query", json!({ "text": "abc" })), ("tree.children", json!({ "tree": "resources" }))] {
        assert!(c.call(m, p).await.is_ok(), "{m} does not answer: the readers below would read nothing");
    }
    // Readers read all the while, as the window does (trees, pages, search): each read holds a snapshot of the WAL.
    let stop = Arc::new(AtomicBool::new(false));
    let mut readers = Vec::new();
    for r in 0..3 {
        let (c, stop, ids) = (Client::in_proc(kernel.clone()), stop.clone(), ids.clone());
        readers.push(tokio::spawn(async move {
            let mut n = 0usize;
            while !stop.load(Ordering::Relaxed) {
                let id = &ids[(n + r) % ids.len()];
                let _ = c.call("resource.get", json!({ "id": id })).await;
                let _ = c.call("search.query", json!({ "text": "abc" })).await;
                let _ = c.call("tree.children", json!({ "tree": "resources" })).await;
                n += 1;
            }
            n
        }));
    }
    let mut most = 0u64;
    let mut expect = std::collections::HashMap::new();
    let started = Instant::now();
    for i in 0..SAVES {
        let id = &ids[i % ids.len()];
        let body = text(1000 + i as u64, TEXT_BYTES);
        c.ok("page.save", json!({ "target": format!("resource:{id}"), "changes": { "body.text": body } })).await;
        expect.insert(id.clone(), body);
        most = most.max(wal_len(&db));
    }
    let writing = started.elapsed();
    stop.store(true, Ordering::Relaxed);
    let mut reads = 0;
    for r in readers {
        reads += r.await.unwrap();
    }
    eprintln!("wal_size: {SAVES} saves in {writing:?}, {reads} read rounds; largest WAL {:.1} MB (bound {} MB)", most as f64 / 1e6, WAL_BOUND >> 20);
    assert!(most <= WAL_BOUND, "the WAL grew to {most} bytes while writing (bound {WAL_BOUND})");

    // Ordinary use again (a pause, then a save now and then): the WAL starts over and its file is cut back.
    for (i, id) in ids.iter().take(3).enumerate() {
        tokio::time::sleep(Duration::from_millis(700)).await;
        let body = text(9000 + i as u64, 200);
        c.ok("page.save", json!({ "target": format!("resource:{id}"), "changes": { "body.text": body } })).await;
        expect.insert(id.clone(), body);
    }
    let kept = wal_len(&db);
    eprintln!("wal_size: after a pause and a few saves the WAL is {:.1} MB", kept as f64 / 1e6);
    assert!(kept <= onedesk_kernel::workspace::WAL_HIGH_WATER + 1024 * 1024, "the WAL file was not cut back ({kept} bytes)");

    // Closing tidily folds the WAL in and leaves nothing to read again at the next opening.
    kernel.shutdown();
    drop(c);
    drop(kernel);
    let left = wal_len(&db);
    eprintln!("wal_size: after closing the WAL is {left} bytes");
    assert_eq!(left, 0, "closing left a WAL of {left} bytes");
    assert_eq!(integrity(&db), "ok");
    let got = stored(&db);
    for (id, body) in &expect {
        assert_eq!(got.get(id), Some(body), "page {id} lost its last save");
    }

    // The next opening is about as quick as a fresh workspace's (generous: machines differ, the database is larger).
    let after = opening_ms(&home).await;
    eprintln!("wal_size: opening {small:.1} ms fresh, {after:.1} ms after the bulk");
    assert!(after < (small * 5.0).max(small + 200.0), "opening took {after:.1} ms after the bulk (fresh {small:.1} ms)");
}

/// The opening time of the just-made workspace (closes the kernel it is given first).
async fn opening_ms_before(home: &Path, kernel: Arc<Kernel>, c: Client) -> f64 {
    kernel.shutdown();
    drop(c);
    drop(kernel);
    opening_ms(home).await
}

/* ------------------------------------------------------------------ killed in the middle */

const CHILD_ENV: &str = "ONEDESK_WAL_CHILD_HOME";

/// Run by the test below as a process of its own (`--ignored --exact`): saves pages without pause and prints
/// `saved <id> <seed>` once each save is answered, until it is killed. Not a test by itself.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "run by killed_while_writing_loses_nothing_answered as a child process"]
async fn child_writes_until_killed() {
    let Ok(home) = std::env::var(CHILD_ENV) else { return };
    let home = PathBuf::from(home);
    let kernel = open_kernel(&home);
    let c = Client::in_proc(kernel.clone());
    c.hello().await;
    let ids: Vec<String> = {
        let mut v = Vec::new();
        for i in 0..10 {
            v.push(new_page(&c, &format!("k{i}"), "").await);
        }
        v
    };
    use std::io::Write;
    let mut out = std::io::stdout().lock();
    for (i, id) in (0u64..u64::MAX).zip(ids.iter().cycle()) {
        c.ok("page.save", json!({ "target": format!("resource:{id}"), "changes": { "body.text": text(i, TEXT_BYTES) } })).await;
        writeln!(out, "saved {id} {i}").unwrap();
        out.flush().unwrap();
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn killed_while_writing_loses_nothing_answered() {
    let tmp = tempfile::tempdir().unwrap();
    let home = std::fs::canonicalize(tmp.path()).unwrap();
    plugins(&home);
    let mut child = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["child_writes_until_killed", "--exact", "--ignored", "--nocapture", "--test-threads=1"])
        .env(CHILD_ENV, &home)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    // Killed at a moment of its own choosing: after this many answered saves (the WAL is tens of MB by then).
    let mut last: std::collections::HashMap<String, u64> = std::collections::HashMap::new();
    let mut answered = 0;
    let lines = BufReader::new(child.stdout.take().unwrap()).lines();
    for line in lines {
        let line = line.unwrap();
        let mut parts = line.split(' ');
        if parts.next() != Some("saved") {
            continue;
        }
        let (id, seed) = (parts.next().unwrap().to_string(), parts.next().unwrap().parse::<u64>().unwrap());
        last.insert(id, seed);
        answered += 1;
        if answered == KILL_AFTER {
            break;
        }
    }
    assert_eq!(answered, KILL_AFTER, "the writing child stopped early");
    // SIGKILL: no closing, no last checkpoint, connections left as they are.
    child.kill().unwrap();
    child.wait().unwrap();
    let db = home.join("ws").join(onedesk_kernel::workspace::DB_FILE);
    eprintln!("wal_size: killed after {answered} answered saves; WAL {:.1} MB", wal_len(&db) as f64 / 1e6);
    assert!(wal_len(&db) <= WAL_BOUND, "the WAL had grown to {} bytes when the writer was killed", wal_len(&db));

    // A save answered may be followed by one more that committed before its answer was printed: the page's next.
    let started = Instant::now();
    let kernel = open_kernel(&home);
    let c = Client::in_proc(kernel.clone());
    c.hello().await;
    let opened = started.elapsed();
    for (id, seed) in &last {
        let r: Value = c.ok("resource.get", json!({ "id": id })).await;
        let body = r["body"]["text"].as_str().unwrap_or_default().to_string();
        let ok = body == text(*seed, TEXT_BYTES) || body == text(seed + 10, TEXT_BYTES);
        assert!(ok, "page {id} lost its save {seed}");
    }
    eprintln!("wal_size: reopened in {opened:?}; WAL now {:.1} MB", wal_len(&db) as f64 / 1e6);
    assert!(wal_len(&db) <= WAL_BOUND, "the WAL left by the killed writer was not folded in at opening");
    kernel.shutdown();
    drop(c);
    drop(kernel);
    assert_eq!(integrity(&db), "ok");
    assert_eq!(wal_len(&db), 0);
}
