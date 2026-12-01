//! Stage 4 §21.1 (同-40): three copies of one workspace do random things and exchange random parts of their journals in
//! random order (some dropped, some twice). In the end, after exchanging everything, every unit's digest is the same
//! on all three, nothing waits, no resource is under itself or under a permanently deleted one, and the order of
//! siblings is the same; a fresh copy given everything in a shuffled order ends the same too.
//!
//! Twenty seeds of 2,000 actions each (`SYNC_SEEDS` / `SYNC_STEPS` change that; about six minutes); the long run is `cargo test --test sync_three -- --ignored`, 200 × 5,000. A failure prints its seed;
//! `SYNC_SEED=<n>` runs that one alone (kernel ids and times differ between runs, so a failure shows up again
//! often, not always).

mod common;
#[path = "common/devices.rs"]
mod devices;

use std::collections::BTreeMap;

use devices::{assert_pair, devices, Device};
use rusqlite::Connection;
use serde_json::{json, Value};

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
    fn pick<'a, T>(&mut self, v: &'a [T]) -> Option<&'a T> {
        (!v.is_empty()).then(|| &v[self.below(v.len())])
    }
}

struct Live {
    id: String,
    deleted: bool,
}

fn resources(d: &Device) -> Vec<Live> {
    d.db()
        .prepare("SELECT id, deleted_at IS NOT NULL FROM resources WHERE kind LIKE 'test.shelf:%' ORDER BY id")
        .unwrap()
        .query_map([], |r| Ok(Live { id: r.get(0)?, deleted: r.get(1)? }))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

const WORDS: &[&str] = &["alpha", "beta", "gamma", "delta", "书", "页", "改过", "x"];

/// One random action on `d`; refused ones (a move into its own child, an edit in the trash…) are fine.
async fn act(d: &Device, rng: &mut Rng, log: &mut Vec<String>) {
    let all = resources(d);
    let live: Vec<&Live> = all.iter().filter(|r| !r.deleted).collect();
    let deleted: Vec<&Live> = all.iter().filter(|r| r.deleted).collect();
    let word = WORDS[rng.below(WORDS.len())];
    let roll = rng.below(100);
    let target = |rng: &mut Rng| rng.pick(&live).map(|r| r.id.clone());
    let (what, res) = if roll < 16 || live.is_empty() {
        let kind = if rng.chance(25) { "book" } else { "page" };
        let parent = if rng.chance(70) { target(rng) } else { None };
        let t = match &parent {
            Some(p) => format!("new:test.shelf:{kind}?parent={p}"),
            None => format!("new:test.shelf:{kind}"),
        };
        (format!("create {kind} under {parent:?}"), d.c.call("page.save", json!({ "target": t, "changes": { "name": word } })).await.map(|_| ()))
    } else if roll < 36 {
        let id = target(rng).unwrap();
        let (k, v) = match rng.below(5) {
            0 => ("name", json!(format!("{word} {}", rng.below(10)))),
            1 => ("description", json!(word)),
            2 => ("tags", json!([word])),
            3 => ("body.text", json!(format!("{word} text"))),
            _ => ("body.n", json!(rng.below(100))),
        };
        (format!("set {id} {k}={v}"), d.c.call("page.save", json!({ "target": format!("resource:{id}"), "changes": { k: v } })).await.map(|_| ()))
    } else if roll < 58 {
        let id = target(rng).unwrap();
        let (pos, to) = match rng.below(3) {
            0 => ("inside", target(rng)),
            1 => ("before", target(rng)),
            _ => ("inside", None),
        };
        if pos == "before" && to.is_none() {
            return;
        }
        (format!("move {id} {pos} {to:?}"), d.c.call("tree.move", json!({ "tree": "resources", "key": id, "target": to, "position": pos })).await.map(|_| ()))
    } else if roll < 66 {
        let id = target(rng).unwrap();
        (format!("delete {id}"), d.c.call("resource.delete", json!({ "id": id })).await.map(|_| ()))
    } else if roll < 74 {
        let Some(r) = rng.pick(&deleted) else { return };
        (format!("undelete {}", r.id), d.c.call("resource.undelete", json!({ "id": r.id })).await.map(|_| ()))
    } else if roll < 78 {
        let Some(r) = rng.pick(&deleted) else { return };
        (format!("purge {}", r.id), d.c.call("resource.purge", json!({ "id": r.id })).await.map(|_| ()))
    } else if roll < 84 {
        // Accept or discard a proposal “a change from another device”.
        let ps = onedesk_kernel::conflicts::all(&d.db()).unwrap();
        let Some(p) = rng.pick(&ps) else { return };
        let decision = if rng.chance(50) { "accept" } else { "reject" };
        (format!("{decision} {p}"), d.c.call("proposal.review", json!({ "id": p, "items": [{ "index": 0, "decision": decision }] })).await.map(|_| ()))
    } else if roll < 89 {
        // Stamp or take the stamps off (§12.9).
        let id = target(rng).unwrap();
        let ev = if rng.chance(60) { "sign" } else { "unsign" };
        (format!("{ev} {id}"), d.c.call("page.event", json!({ "target": format!("resource:{id}"), "event": ev, "context": { "params": {} } })).await.map(|_| ()))
    } else if roll < 92 {
        // The workspace read-only, or not (§12.10).
        let config: String = d.db().query_row("SELECT id FROM resources WHERE kind = 'core:config' AND parent_id IS NULL", [], |r| r.get(0)).unwrap();
        let on = rng.chance(15);
        (format!("readonly {on}"), d.c.call("params.set", json!({ "node": config, "name": "protection.readonly", "value": on.to_string(), "type": "boolean" })).await.map(|_| ()))
    } else if roll < 94 {
        // An answer to a rule another copy lifted.
        let pending = d.kernel().loosen_pending().unwrap();
        let Some((r, f, _)) = rng.pick(&pending).cloned() else { return };
        let yes = rng.chance(60);
        (format!("loosen {f} {yes}"), d.kernel().confirm_loosen(&r, &f, yes).await)
    } else {
        let id = target(rng).unwrap();
        let on = rng.chance(60);
        (format!("favorite {id} {on}"), d.c.call("resource.setFavorite", json!({ "id": id, "favorite": on })).await.map(|_| ()))
    };
    log.push(format!("{} {what}{}", d.name, if res.is_err() { " (refused)" } else { "" }));
}

/// Gives `to` a random part of what it has not seen from `from`, shuffled, some twice; the rest stays for later.
async fn exchange(from: &Device, to: &Device, rng: &mut Rng) {
    let mut news = from.news_for(to);
    // Stage 5 §8.3: half the time sent the way a sync box segment is, each chain with the values written again
    // later in it left out.
    if rng.chance(50) {
        let mut chains: BTreeMap<(String, String), Vec<serde_json::Map<String, Value>>> = BTreeMap::new();
        for e in news {
            let key = (e["unit"].as_str().unwrap_or_default().to_string(), e["w"].as_str().unwrap_or_default().to_string());
            chains.entry(key).or_default().push(e.as_object().cloned().unwrap_or_default());
        }
        news = Vec::new();
        for (_, mut chain) in chains {
            chain.sort_by_key(|e| e["n"].as_i64());
            onedesk_formats::journal::thin(&mut chain);
            news.extend(chain.into_iter().map(Value::Object));
        }
    }
    let mut part: Vec<Value> = news.into_iter().filter(|_| rng.chance(70)).collect();
    let twice: Vec<Value> = part.iter().filter(|_| rng.chance(10)).cloned().collect();
    part.extend(twice);
    for i in (1..part.len()).rev() {
        let j = rng.below(i + 1);
        part.swap(i, j);
    }
    if !part.is_empty() {
        to.take(part).await;
    }
}

/// Where everything actually is: (id → parent), and per parent its children in order.
/// id → parent, and parent → its children in order.
type Tree = (BTreeMap<String, Option<String>>, BTreeMap<Option<String>, Vec<String>>);

fn tree(c: &Connection) -> Tree {
    let mut st = c.prepare("SELECT id, parent_id FROM resources WHERE kind LIKE 'test.shelf:%' ORDER BY ord, id").unwrap();
    let rows: Vec<(String, Option<String>)> = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap().map(Result::unwrap).collect();
    let mut kids: BTreeMap<Option<String>, Vec<String>> = BTreeMap::new();
    for (id, p) in &rows {
        kids.entry(p.clone()).or_default().push(id.clone());
    }
    (rows.into_iter().collect(), kids)
}

fn check_tree(d: &Device) {
    let c = d.db();
    let (parents, _) = tree(&c);
    for (id, p) in &parents {
        // The parent is there (not a tombstone), and going up never comes back.
        if let Some(p) = p {
            let there: bool = c.query_row("SELECT EXISTS(SELECT 1 FROM resources WHERE id = ?1)", [p], |r| r.get(0)).unwrap();
            assert!(there, "{}: {id} is under {p}, which is gone", d.name);
        }
        let mut at = p.clone();
        let mut steps = 0;
        while let Some(x) = at {
            assert_ne!(&x, id, "{}: {id} is under itself", d.name);
            steps += 1;
            assert!(steps < 10_000, "{}: a loop above {id}", d.name);
            at = parents.get(&x).cloned().flatten().or_else(|| c.query_row("SELECT parent_id FROM resources WHERE id = ?1", [&x], |r| r.get(0)).ok().flatten());
        }
    }
}

async fn run(seed: u64, steps: usize) {
    let (all, _) = devices(4).await;
    let (ds, fresh) = all.split_at(3);
    let mut rng = Rng::new(seed);
    let mut log = Vec::new();
    let (mut t_act, mut t_ex) = (std::time::Duration::ZERO, std::time::Duration::ZERO);
    for _ in 0..steps {
        let d = &ds[rng.below(3)];
        let t = std::time::Instant::now();
        act(d, &mut rng, &mut log).await;
        t_act += t.elapsed();
        if rng.chance(30) {
            let a = rng.below(3);
            let b = (a + 1 + rng.below(2)) % 3;
            let t = std::time::Instant::now();
            exchange(&ds[a], &ds[b], &mut rng).await;
            t_ex += t.elapsed();
        }
    }
    // Everything, until nothing new comes.
    let t = std::time::Instant::now();
    devices::settle_all(ds).await;
    if std::env::var("SYNC_DEBUG").is_ok() {
        let c = ds[0].db();
        let n = |q: &str| -> i64 { c.query_row(q, [], |r| r.get(0)).unwrap() };
        eprintln!(
            "TIMES actions {t_act:?} exchanges {t_ex:?} settle {:?}; stamps {}, proposals {}, purged {}, multi-head registers {}, refused actions {}",
            t.elapsed(),
            n("SELECT count(*) FROM stamps"),
            n("SELECT count(*) FROM resources WHERE json_extract(body, '$.source') = 'conflict'"),
            n("SELECT count(*) FROM purged"),
            n("SELECT count(*) FROM (SELECT resource_id, field FROM field_heads GROUP BY resource_id, field HAVING count(*) > 1)"),
            log.iter().filter(|l| l.ends_with("(refused)")).count()
        );
    }
    let fail = |what: &str| format!("seed {seed}: {what}; last actions:\n{}", log.iter().rev().take(40).rev().cloned().collect::<Vec<_>>().join("\n"));
    for d in ds {
        assert_eq!(d.waiting(), 0, "{}", fail(&format!("{} has entries waiting", d.name)));
        check_tree(d);
    }
    let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        assert_pair(&ds[0], &ds[1]);
        assert_pair(&ds[0], &ds[2]);
    }));
    if r.is_err() && std::env::var("SYNC_DEBUG").is_ok() {
        let rows = |d: &Device| -> BTreeMap<String, (Option<String>, Option<String>, bool)> {
            d.db().prepare("SELECT id, parent_id, unit, unit_root FROM resources WHERE kind LIKE 'test.shelf:%'").unwrap().query_map([], |r| Ok((r.get(0)?, (r.get(1)?, r.get(2)?, r.get(3)?)))).unwrap().map(Result::unwrap).collect()
        };
        let (a, b, c) = (rows(&ds[0]), rows(&ds[1]), rows(&ds[2]));
        for (id, x) in &a {
            if b.get(id) != Some(x) || c.get(id) != Some(x) {
                eprintln!("ROW {id}: d0 {x:?} d1 {:?} d2 {:?}", b.get(id), c.get(id));
            }
        }
    }
    assert!(r.is_ok(), "{}", fail("the digests differ (see above)"));
    // Every proposal “a change from another device” is a text register with two heads or more, the same on all three.
    let props: Vec<Vec<String>> = ds.iter().map(|d| onedesk_kernel::conflicts::all(&d.db()).unwrap()).collect();
    assert!(props.windows(2).all(|w| w[0] == w[1]), "{}", fail("the proposals differ"));
    for d in ds {
        let c = d.db();
        assert_eq!(onedesk_kernel::conflicts::all(&c).unwrap(), onedesk_kernel::conflicts::expected(&c).unwrap(), "{}", fail(&format!("{}: proposals missing or left over", d.name)));
        let mut st = c.prepare("SELECT json_extract(body, '$.resource'), json_extract(body, '$.field') FROM resources WHERE json_extract(body, '$.source') = 'conflict'").unwrap();
        let rows: Vec<(String, String)> = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap().map(Result::unwrap).collect();
        for (rid, field) in rows {
            let heads = onedesk_kernel::journal::heads(&c, &rid, &field).unwrap();
            // A stamped page shows what the stamp fixed: one head with another value is a proposal too (§12.9).
            let stamped: bool = c.query_row("SELECT EXISTS(SELECT 1 FROM stamps WHERE resource_id = ?1)", [&rid], |r| r.get(0)).unwrap();
            assert!(heads.len() >= 2 || stamped, "{}", fail(&format!("{}: a proposal on {rid}.{field} with one head", d.name)));
        }
    }
    let order: Vec<_> = ds.iter().map(|d| tree(&d.db()).1).collect();
    assert!(order.windows(2).all(|w| w[0] == w[1]), "{}", fail("the trees differ"));
    // Order does not matter: a fresh copy given everything shuffled ends the same.
    let mut everything = ds[0].kernel().journal_export(&Default::default()).unwrap();
    for i in (1..everything.len()).rev() {
        let j = rng.below(i + 1);
        everything.swap(i, j);
    }
    fresh[0].take(everything).await;
    if fresh[0].waiting() > 0 {
        let w: Vec<(String, String, i64, Vec<u8>)> = fresh[0].db().prepare("SELECT reason, writer, seq, data FROM journal_waiting").unwrap().query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))).unwrap().map(Result::unwrap).collect();
        for (reason, writer, seq, data) in w.iter().take(5) {
            eprintln!("WAITING {reason} {writer}/{seq}: {}", String::from_utf8_lossy(data).chars().take(400).collect::<String>());
        }
    }
    assert_eq!(fresh[0].waiting(), 0, "{}", fail("the fresh copy has entries waiting"));
    let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| assert_pair(&ds[0], &fresh[0])));
    if r.is_err() && std::env::var("SYNC_DEBUG").is_ok() {
        let state = |d: &Device, id: &str| -> String {
            let c = d.db();
            let q = |sql: &str| -> Vec<String> { c.prepare(sql).unwrap().query_map([id], |r| r.get::<_, String>(0)).unwrap().map(Result::unwrap).collect() };
            format!(
                "stamps {:?} values {:?} heads {:?} row {:?}",
                q("SELECT ts FROM stamps WHERE resource_id = ?1 ORDER BY ts"),
                q("SELECT field || '=' || value FROM stamp_values WHERE resource_id = ?1 ORDER BY field"),
                q("SELECT field || '@' || ts || '=' || ifnull(value, 'ROW') FROM field_heads WHERE resource_id = ?1 AND field NOT IN ('place') ORDER BY field, ts"),
                q("SELECT name || ' ' || tags || ' ' || body FROM resources WHERE id = ?1")
            )
        };
        let ids: Vec<String> = ds[0].db().prepare("SELECT id FROM resources WHERE kind LIKE 'test.shelf:%'").unwrap().query_map([], |r| r.get(0)).unwrap().map(Result::unwrap).collect();
        for id in ids {
            let (a, b) = (state(&ds[0], &id), state(&fresh[0], &id));
            if a != b {
                eprintln!("DIFF {id}\n  d0    {a}\n  fresh {b}");
                for e in ds[0].kernel().journal_export(&Default::default()).unwrap() {
                    if e["id"] == id.as_str() && (e["op"] == "aux" || e["fields"].get("tags").is_some()) {
                        eprintln!("  {} {}/{} {} {} {}", e["ts"], e["w"], e["n"], e["op"], e["what"], serde_json::to_string(&e["data"]).unwrap_or_default().chars().take(300).collect::<String>() + &e["fields"].to_string().chars().take(200).collect::<String>());
                    }
                }
            }
        }
    }
    assert!(r.is_ok(), "{}", fail("the fresh copy differs"));
}

fn env_num(name: &str, default: usize) -> usize {
    std::env::var(name).ok().and_then(|v| v.parse().ok()).unwrap_or(default)
}

/// Twenty seeds one after the other (side by side is slower: the copies' databases then wait on the disk).
#[tokio::test(flavor = "multi_thread")]
async fn three_copies_end_the_same_whatever_they_do() {
    if let Some(seed) = std::env::var("SYNC_SEED").ok().and_then(|v| v.parse().ok()) {
        return run(seed, env_num("SYNC_STEPS", 2000)).await;
    }
    for seed in 1..=env_num("SYNC_SEEDS", 20) as u64 {
        run(seed, env_num("SYNC_STEPS", 2000)).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "the long run (同-40): 200 seeds × 5,000 actions"]
async fn three_copies_long_run() {
    for seed in 1000..1200 {
        run(seed, 5000).await;
    }
}
