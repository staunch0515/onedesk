//! Stage 7 §14.2 (attachment B, D729–D733, D765): a master copy — a small stock book whose only writer is the host
//! (Ann's computer). Members make slips, audit them and post them; each of those is handed in and the host does it as
//! that member: the plugin's own rules (no stock below nothing, nobody audits their own slip, numbers in one place)
//! decide. Temporary folders and in-memory keychains only; the generic test shelf plugin.
#![cfg(feature = "sync")]

mod common;
#[path = "common/devices.rs"]
mod devices;
#[path = "common/people.rs"]
mod people;

use std::collections::BTreeMap;

use devices::make;
use people::*;
use serde_json::{json, Value};

const SLIP: &str = "test.shelf:slip";
const ITEM: &str = "test.shelf:item";

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: usize) -> usize {
        if n == 0 { 0 } else { (self.next() % n as u64) as usize }
    }
    fn chance(&mut self, percent: u64) -> bool {
        self.next() % 100 < percent
    }
}

/// Ann's book with two items in stock, a master copy on her computer; Bo, Cy and Dee may make, audit and post slips.
async fn stock_book() -> (Vec<Pc>, std::sync::Arc<Folder>, tempfile::TempDir, String, Vec<String>) {
    let pcs = people(&["Ann", "Bo", "Cy", "Dee"]).await;
    let tmp = tempfile::tempdir().unwrap();
    let bx = Folder::new(&tmp.path().join("share"));
    let a = &pcs[0];
    let book = make(&a.d.c, "book", "Stock", None).await;
    let mut items = Vec::new();
    for (name, stock) in [("Paper", 6), ("Pens", 4)] {
        let id = make(&a.d.c, "item", name, Some(&book)).await;
        a.d.c.ok("page.save", json!({ "target": format!("resource:{id}"), "changes": { "body.stock": stock } })).await;
        items.push(id);
    }
    let rights = json!({ SLIP: ["create", "edit", "submit", "act:audit", "act:post"], "*": ["propose"] });
    let list: Vec<(String, Value)> = pcs[1..].iter().map(|p| (p.root(), rights.clone())).collect();
    let spec = json!({ "rows": rows(&list.iter().map(|(p, k)| (p.as_str(), k.clone())).collect::<Vec<_>>()), "writer": a.device() });
    a.k().share_members_set(&book, spec).await.unwrap();
    a.k().share_attach(&*bx, &book, "the shared folder", None, &a.root()).await.unwrap();
    round(a, &bx, &book).await;
    for pc in &pcs[1..] {
        pc.k().share_attach(&*bx, &book, "the shared folder", None, &a.root()).await.unwrap();
    }
    let all: Vec<&Pc> = pcs.iter().collect();
    settle(&all, &bx, &book).await;
    (pcs, bx, tmp, book, items)
}

fn slips(pc: &Pc, book: &str) -> Vec<(String, Value)> {
    pc.db()
        .prepare("SELECT id, body FROM resources WHERE unit = ?1 AND kind = ?2 AND deleted_at IS NULL")
        .unwrap()
        .query_map(rusqlite::params![book, SLIP], |r| Ok((r.get::<_, String>(0)?, serde_json::from_str(&r.get::<_, String>(1)?).unwrap())))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

fn stock(pc: &Pc, book: &str) -> BTreeMap<String, i64> {
    pc.db()
        .prepare("SELECT id, json_extract(body, '$.stock') FROM resources WHERE unit = ?1 AND kind = ?2")
        .unwrap()
        .query_map(rusqlite::params![book, ITEM], |r| Ok((r.get(0)?, r.get::<_, Option<i64>>(1)?.unwrap_or(0))))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

async fn new_slip(pc: &Pc, book: &str, item: &str, qty: i64, n: usize) {
    pc.d.c.ok("page.save", json!({ "target": format!("new:{SLIP}?parent={book}"),
        "changes": { "name": format!("slip {n}"), "body.item": item, "body.qty": qty, "body.maker": pc.root() } })).await;
}

async fn audit(pc: &Pc, id: &str) {
    let _ = pc.d.c.call("page.event", json!({ "target": format!("resource:{id}"), "event": "audit" })).await;
}

/// Runs "post" and waits for the run to end (on the host's own computer it runs there; a member's is handed in).
async fn post(pc: &Pc, id: &str) {
    let Ok(run) = pc.d.c.call("run.start", json!({ "action": "post", "resourceId": id, "target": format!("resource:{id}"), "tabId": "t" })).await else { return };
    let run = run.as_str().map(String::from).or_else(|| run["runId"].as_str().map(String::from)).unwrap_or_default();
    for _ in 0..500 {
        let status: Option<String> = pc.db().query_row("SELECT status FROM runs WHERE id = ?1", [&run], |r| r.get(0)).ok();
        if status.is_some_and(|s| s != "running") {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    panic!("run {run} never ended");
}

/// The handed-in items of every member: (writer, seq) → status.
fn submitted(pcs: &[Pc], book: &str) -> BTreeMap<(String, i64), String> {
    let mut out = BTreeMap::new();
    for pc in pcs {
        let rows: Vec<(String, i64, String)> =
            pc.db().prepare("SELECT writer, seq, status FROM submits WHERE unit = ?1").unwrap().query_map([book], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).unwrap().map(Result::unwrap).collect();
        for (w, n, s) in rows {
            out.insert((w, n), s);
        }
    }
    out
}

/// Attachment B §10 `chain_return`-like basics (D765): a slip made by Bo is handed in and made by the host with Bo's id;
/// Cy audits it, Bo posts it — each handed in, done as them; a second slip asking more than is left comes back
/// returned as short. Bo cannot audit his own. Moving and deleting are handed in too.
#[tokio::test(flavor = "multi_thread")]
async fn slips_made_audited_and_posted_by_members_are_done_by_the_host_as_them() {
    let (pcs, bx, _tmp, book, items) = stock_book().await;
    let (a, b, c) = (&pcs[0], &pcs[1], &pcs[2]);
    let all: Vec<&Pc> = pcs.iter().collect();
    new_slip(b, &book, &items[0], -4, 1).await;
    assert!(slips(b, &book).is_empty(), "nothing is made on a member's copy");
    settle(&all, &bx, &book).await;
    let s = slips(a, &book);
    assert_eq!(s.len(), 1, "the host made it");
    let id = s[0].0.clone();
    assert_eq!(slips(b, &book)[0].0, id, "with the id Bo's copy gave it");
    // Bo audits his own: returned.
    audit(b, &id).await;
    settle(&all, &bx, &book).await;
    assert!(slips(a, &book)[0].1.get("audited").is_none());
    audit(c, &id).await;
    settle(&all, &bx, &book).await;
    post(b, &id).await;
    settle(&all, &bx, &book).await;
    for pc in &pcs {
        assert_eq!(stock(pc, &book)[&items[0]], 2, "person {}", pc.person);
        let (_, body) = slips(pc, &book).into_iter().find(|(x, _)| *x == id).unwrap();
        assert_eq!(body["no"], 1, "person {}: {body}", pc.person);
        assert!(onedesk_formats::identity::same(body["poster"].as_str().unwrap(), &b.root()), "posted as Bo: {body}");
    }
    // A second slip for 3: short.
    new_slip(c, &book, &items[0], -3, 2).await;
    settle(&all, &bx, &book).await;
    let id2 = slips(a, &book).into_iter().find(|(x, _)| *x != id).unwrap().0;
    audit(b, &id2).await;
    settle(&all, &bx, &book).await;
    post(c, &id2).await;
    settle(&all, &bx, &book).await;
    let back: String = c.db().query_row("SELECT back FROM submits WHERE unit = ?1 AND op LIKE '%\"run\"%' ORDER BY seq DESC LIMIT 1", [&book], |r| r.get(0)).unwrap();
    assert!(back.contains("short"), "{back}");
    assert_eq!(stock(a, &book)[&items[0]], 2);
    // Moving and deleting, handed in.
    let shelf = make(&a.d.c, "page", "Done", Some(&book)).await;
    settle(&all, &bx, &book).await;
    let moved = b.d.c.call("tree.move", json!({ "tree": "resources", "key": id, "target": shelf, "position": "inside" })).await;
    assert!(moved.is_ok(), "{moved:?}");
    let _ = c.d.c.call("resource.delete", json!({ "id": id2 })).await.unwrap();
    settle(&all, &bx, &book).await;
    // Bo may not move a slip in this book? He may not: `move` is not his. Returned; Cy's deletion likewise.
    let codes: Vec<String> = [b, c].iter().map(|pc| pc.db().query_row("SELECT back FROM submits WHERE unit = ?1 ORDER BY seq DESC LIMIT 1", [&book], |r| r.get::<_, String>(0)).unwrap()).collect();
    assert!(codes.iter().all(|x| x.contains("noRight")), "{codes:?}");
    assert_same(&all, &book);
}

/// Stage 7 §14.2: Ann's computer is the host; Bo, Cy and Dee go offline and back, make slips, audit, post, at random;
/// the host is down now and then. At the end: the stock was never below nothing on the master copy; every item handed
/// in was posted or returned, once; the numbers run 1, 2, 3… without a gap; every copy is the same; what the host
/// wrote for an item is the member's.
async fn master_copy_at_random(seed: u64, steps: usize) {
    let (pcs, bx, _tmp, book, items) = stock_book().await;
    let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
    let a = &pcs[0];
    let mut offline = [false; 4];
    for i in 0..steps {
        let who = rng.below(4);
        let pc = &pcs[who];
        match rng.below(100) {
            0..=24 => {
                let qty = if rng.chance(25) { 1 + rng.below(4) as i64 } else { -(1 + rng.below(4) as i64) };
                new_slip(pc, &book, &items[rng.below(items.len())], qty, i).await;
            }
            25..=44 => {
                let open: Vec<String> = slips(pc, &book).into_iter().filter(|(_, b)| b.get("audited").is_none()).map(|(id, _)| id).collect();
                if let Some(id) = open.get(rng.below(open.len())) {
                    audit(pc, id).await;
                }
            }
            45..=64 => {
                let open: Vec<String> = slips(pc, &book).into_iter().filter(|(_, b)| b.get("audited").is_some() && b.get("posted").is_none()).map(|(id, _)| id).collect();
                if let Some(id) = open.get(rng.below(open.len())) {
                    post(pc, id).await;
                }
            }
            65..=89 => {
                if !offline[who] {
                    round(pc, &bx, &book).await;
                }
            }
            _ => offline[who] = !offline[who],
        }
        // 1. Never below nothing on the master copy.
        for (item, n) in stock(a, &book) {
            assert!(n >= 0, "seed {seed} step {i}: {item} at {n} on the master copy");
        }
    }
    let all: Vec<&Pc> = pcs.iter().collect();
    settle(&all, &bx, &book).await;
    // 2. Every item handed in: posted or returned, and done once.
    let sub = submitted(&pcs, &book);
    for ((w, n), s) in &sub {
        assert!(s == "posted" || s == "returned", "seed {seed}: {w}#{n} is {s}");
    }
    let posted: Vec<(String, i64, String, String)> =
        a.db().prepare("SELECT writer, seq, result, item FROM posted WHERE unit = ?1").unwrap().query_map([&book], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))).unwrap().map(Result::unwrap).collect();
    assert_eq!(posted.len(), sub.len(), "seed {seed}: the host did {} of {} items", posted.len(), sub.len());
    for (w, n, result, _) in &posted {
        assert_eq!(Some(result), sub.get(&(w.clone(), *n)), "seed {seed}: {w}#{n}");
    }
    // 3. The numbers run without a gap.
    let mut nos: Vec<i64> = slips(a, &book).iter().filter_map(|(_, b)| b.get("no").and_then(Value::as_i64)).collect();
    nos.sort();
    assert_eq!(nos, (1..=nos.len() as i64).collect::<Vec<_>>(), "seed {seed}");
    for pc in &pcs {
        for (item, n) in stock(pc, &book) {
            assert!(n >= 0, "seed {seed}: {item} at {n} on person {}", pc.person);
        }
    }
    // 4. Every copy the same.
    assert_same(&all, &book);
    // 5. What the host wrote for an item is the member's.
    let host_writer: String = a.db().query_row("SELECT value FROM meta WHERE key = 'journal.writer'", [], |r| r.get(0)).unwrap();
    let signers: BTreeMap<String, String> =
        a.db().prepare("SELECT writer, person FROM share_signers WHERE unit = ?1").unwrap().query_map([&book], |r| Ok((r.get(0)?, r.get(1)?))).unwrap().map(Result::unwrap).collect();
    for (w, n, result, item) in &posted {
        if result != "posted" {
            continue;
        }
        let item: Value = serde_json::from_str(item).unwrap();
        let person = signers.get(w).unwrap_or_else(|| panic!("seed {seed}: who is {w}?"));
        for e in item["entries"].as_array().unwrap() {
            let (data, packed): (Vec<u8>, bool) =
                a.db().query_row("SELECT data, packed FROM journal WHERE unit = ?1 AND writer = ?2 AND seq = ?3", rusqlite::params![book, host_writer, e.as_i64().unwrap()], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
            let v: Value = serde_json::from_str(&onedesk_formats::journal::unpack(&data, packed).unwrap()).unwrap();
            assert!(onedesk_formats::identity::same(v["by"]["person"].as_str().unwrap_or_default(), person), "seed {seed}: {w}#{n} wrote {v}");
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn master_copy_at_random_a_few_seeds() {
    for seed in 1..=2 {
        master_copy_at_random(seed, 150).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "the long run (§14.2): ONEDESK_MASTER_SEEDS seeds (10) × ONEDESK_MASTER_STEPS steps (1,000)"]
async fn master_copy_at_random_the_long_run() {
    let seeds: u64 = std::env::var("ONEDESK_MASTER_SEEDS").ok().and_then(|s| s.parse().ok()).unwrap_or(10);
    let steps: usize = std::env::var("ONEDESK_MASTER_STEPS").ok().and_then(|s| s.parse().ok()).unwrap_or(1000);
    for seed in 1..=seeds {
        eprintln!("seed {seed}");
        master_copy_at_random(seed, steps).await;
    }
}
