//! Stage 7 §14.1: several people, each with a workspace of their own (and one or more computers), sharing a book
//! through a box. Every person has an identity folder and an in-memory keychain (rule 8); they know each other's
//! cards (added as contacts, compared).
//!
//! Used with `#[path = "common/people.rs"] mod people;` next to `mod common;` and `#[path = "common/devices.rs"] mod
//! devices;`.
#![allow(dead_code)]

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use onedesk_kernel::person::Store as People;
use onedesk_kernel::secrets::SecretStoreHandle;
use onedesk_kernel::sync::{BoxStore, Fut};
use serde_json::{json, Value};

use crate::devices::{self, Device};

/// One person's computer: a device of the test harness, with its identity folder.
pub struct Pc {
    pub d: Device,
    pub person: usize,
    pub id_dir: PathBuf,
    pub secrets: SecretStoreHandle,
    /// §22 item 7 (D764): the order the entries of the shared unit came to this computer, batch by batch (what was new
    /// after each round or change here), to be replayed on another copy.
    pub arrived: Mutex<Arrivals>,
}

#[derive(Default)]
pub struct Arrivals {
    pub batches: Vec<Vec<(String, i64)>>,
    seen: std::collections::BTreeSet<(String, i64)>,
}

impl Pc {
    pub fn k(&self) -> &Arc<onedesk_kernel::Kernel> {
        self.d.kernel()
    }

    pub fn root(&self) -> String {
        People::new(self.id_dir.clone(), self.secrets.clone()).me().unwrap().root
    }

    pub fn device(&self) -> String {
        People::new(self.id_dir.clone(), self.secrets.clone()).current().unwrap().device.device
    }

    pub fn db(&self) -> rusqlite::Connection {
        self.d.db()
    }
}

/// `n` people with one computer each; each knows the others' cards.
pub async fn people(names: &[&str]) -> Vec<Pc> {
    let mut out = Vec::new();
    for (i, name) in names.iter().enumerate() {
        let (mut ds, _) = devices::devices(1).await;
        let d = ds.remove(0);
        let dir = d.env.tmp.path().join("identity");
        let s = d.kernel().secrets_for_test();
        People::new(dir.clone(), s.clone()).create(name, "", &format!("{name}'s computer"), None, &[]).unwrap();
        out.push(Pc { d, person: i, id_dir: dir, secrets: s, arrived: Default::default() });
    }
    introduce(&out).await;
    out
}

/// A second computer of `pc`'s person (stage 5 pairing: the first admits it). Everybody has to be introduced again
/// ([`introduce`]) for the others to know the new device.
pub async fn second(pc: &Pc) -> Pc {
    let (mut ds, _) = devices::devices(1).await;
    let d = ds.remove(0);
    let dir = d.env.tmp.path().join("identity");
    let s = d.kernel().secrets_for_test();
    let store = People::new(dir.clone(), s.clone());
    let (req, check) = store.pair_request("123456", "second computer").unwrap();
    let card = People::new(pc.id_dir.clone(), pc.secrets.clone()).admit(&req, &check).unwrap();
    store.join_with_card(&card).unwrap();
    Pc { d, person: pc.person, id_dir: dir, secrets: s, arrived: Default::default() }
}

/// Every computer adds every other person's card (they compared fingerprints).
pub async fn introduce(pcs: &[Pc]) {
    for a in pcs {
        for b in pcs {
            if a.person == b.person {
                continue;
            }
            let card = People::new(b.id_dir.clone(), b.secrets.clone()).me().unwrap();
            a.k().contact_card(&card, true).await.unwrap();
        }
        // One's own other computers: their card as it is now (with every device).
        if let Some(own) = pcs.iter().filter(|b| b.person == a.person && b.id_dir != a.id_dir).map(|b| People::new(b.id_dir.clone(), b.secrets.clone()).me().unwrap()).max_by_key(|p| p.devices.len()) {
            let _ = People::new(a.id_dir.clone(), a.secrets.clone()).merge_own(&own);
        }
    }
}

/* ------------------------------------------------------------------ a shared box in a folder */

/// A box in a folder (the same as the sync tests' plain one).
pub struct Folder {
    pub dir: PathBuf,
    pub down: Mutex<bool>,
}

impl Folder {
    pub fn new(dir: &Path) -> Arc<Folder> {
        std::fs::create_dir_all(dir).unwrap();
        Arc::new(Folder { dir: dir.to_path_buf(), down: Mutex::new(false) })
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

    pub fn bytes(&self) -> Vec<(String, Vec<u8>)> {
        self.all().into_iter().map(|n| (n.clone(), std::fs::read(self.dir.join(&n)).unwrap())).collect()
    }

    fn check(&self) -> onedesk_kernel::util::KResult<()> {
        if *self.down.lock().unwrap() {
            return Err(onedesk_kernel::util::invalid("boxDown"));
        }
        Ok(())
    }
}

impl BoxStore for Folder {
    fn list<'a>(&'a self, prefix: &'a str) -> Fut<'a, Vec<String>> {
        Box::pin(async move {
            self.check()?;
            Ok(self.all().into_iter().filter(|n| n.starts_with(prefix)).collect())
        })
    }
    fn read<'a>(&'a self, name: &'a str) -> Fut<'a, Option<Vec<u8>>> {
        Box::pin(async move {
            self.check()?;
            Ok(std::fs::read(self.dir.join(name)).ok())
        })
    }
    fn write<'a>(&'a self, name: &'a str, bytes: Vec<u8>) -> Fut<'a, bool> {
        Box::pin(async move {
            self.check()?;
            let path = self.dir.join(name);
            if path.exists() {
                return Ok(false);
            }
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, &bytes).unwrap();
            Ok(true)
        })
    }
    fn replace<'a>(&'a self, name: &'a str, bytes: Vec<u8>) -> Fut<'a, ()> {
        Box::pin(async move {
            self.check()?;
            let path = self.dir.join(name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, &bytes).unwrap();
            Ok(())
        })
    }
    fn remove<'a>(&'a self, name: &'a str) -> Fut<'a, ()> {
        Box::pin(async move {
            self.check()?;
            let _ = std::fs::remove_file(self.dir.join(name));
            Ok(())
        })
    }
}

/* ------------------------------------------------------------------ helpers */

/// The rows of a members version: (person's root, kind → changes).
pub fn rows(list: &[(&str, Value)]) -> Value {
    Value::Array(list.iter().map(|(p, kinds)| json!({ "who": { "person": p }, "kinds": kinds })).collect())
}

/// Notes what of `unit` came to this computer since the last note (taken, refused or waiting) as one batch.
pub fn note(pc: &Pc, unit: &str) {
    let db = pc.db();
    let mut now: Vec<(String, i64)> = Vec::new();
    for q in ["SELECT writer, seq FROM journal WHERE unit = ?1", "SELECT writer, seq FROM journal_waiting WHERE unit = ?1"] {
        now.extend(db.prepare(q).unwrap().query_map([unit], |r| Ok((r.get(0)?, r.get(1)?))).unwrap().map(Result::unwrap));
    }
    let mut a = pc.arrived.lock().unwrap();
    let new: Vec<(String, i64)> = now.into_iter().filter(|k| !a.seen.contains(k)).collect();
    if !new.is_empty() {
        a.seen.extend(new.iter().cloned());
        a.batches.push(new);
    }
}

/// Each entry (writer, number) of a unit's journal: its op, resource and why it was refused (none: it counts).
type Verdicts = BTreeMap<(String, i64), (String, Option<String>, Option<String>)>;
/// An arrival order: batch by batch, (writer, number).
type Batches = Vec<Vec<(String, i64)>>;

/// §22 item 7 (D764): the unit built again on `on` from its journal in the order each of `from` received it, and in
/// `shuffles` more orders made up from `seed` (each writer's entries in order, the writers mixed at random, cut into
/// batches at random); every one comes out as `on` has it. Changes `on`'s copy: the last thing a test does with it.
pub async fn same_whatever_the_order(on: &Pc, from: &[&Pc], unit: &str, seed: u64, shuffles: usize) {
    let want = digest(on, unit);
    let parts = onedesk_kernel::digest::parts(&on.db(), unit).unwrap();
    let verdicts = |pc: &Pc| -> Verdicts {
        pc.db().prepare("SELECT writer, seq, op, rid, refused FROM journal WHERE unit = ?1").unwrap()
            .query_map([unit], |r| Ok(((r.get::<_, String>(0)?, r.get::<_, i64>(1)?), (r.get::<_, String>(2)?, r.get::<_, Option<String>>(3)?, r.get::<_, Option<String>>(4)?))))
            .unwrap().map(Result::unwrap).collect()
    };
    let judged = verdicts(on);
    let chains_before: Vec<String> = on.db().prepare("SELECT j.writer || ' ' || min(j.seq) || '..' || max(j.seq) || ' n=' || count(*) || ' seen=' || COALESCE((SELECT upto FROM journal_seen s WHERE s.unit = j.unit AND s.writer = j.writer), -1) FROM journal j WHERE unit = ?1 GROUP BY writer").unwrap().query_map([unit], |r| r.get(0)).unwrap().map(Result::unwrap).collect();
    let mut orders: Vec<(String, Batches)> =
        from.iter().map(|pc| (format!("as person {} received it", pc.person), pc.arrived.lock().unwrap().batches.clone())).collect();
    let mut chains: BTreeMap<String, Vec<i64>> = BTreeMap::new();
    for (w, n) in on.db().prepare("SELECT writer, seq FROM journal WHERE unit = ?1 ORDER BY writer, seq").unwrap().query_map([unit], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))).unwrap().map(Result::unwrap) {
        chains.entry(w).or_default().push(n);
    }
    let mut x = seed.wrapping_mul(0x2545_F491_4F6C_DD1D) | 1;
    let mut next = move |n: usize| {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        (x % n.max(1) as u64) as usize
    };
    for s in 0..shuffles {
        let mut left: Vec<(String, std::collections::VecDeque<i64>)> = chains.iter().map(|(w, v)| (w.clone(), v.iter().copied().collect())).collect();
        let mut batches = vec![Vec::new()];
        while !left.is_empty() {
            let i = next(left.len());
            let n = left[i].1.pop_front().unwrap();
            batches.last_mut().unwrap().push((left[i].0.clone(), n));
            if left[i].1.is_empty() {
                left.remove(i);
            }
            if next(8) == 0 {
                batches.push(Vec::new());
            }
        }
        orders.push((format!("in made-up order {s}"), batches));
    }
    // For debugging a failure (`replay_from_a_dump`): the copy as it was, before any replay changes it.
    if let Ok(dir) = std::env::var("ONEDESK_PEOPLE_DUMP") {
        crate::common::copy_dir(on.d.env.tmp.path(), &PathBuf::from(dir).join(format!("ws-{}-{seed}", on.person)));
    }
    for (what, batches) in orders {
        let got = on.k().share_replay(unit, batches.clone()).await.unwrap();
        if got != want {
            let dir = std::env::var("ONEDESK_PEOPLE_DUMP").map(PathBuf::from).unwrap_or_else(|_| std::env::temp_dir());
            let file = dir.join(format!("replay-{}-{seed}.json", on.person));
            let _ = std::fs::write(&file, serde_json::to_vec_pretty(&json!({ "unit": unit, "what": what, "batches": batches })).unwrap());
            let now = onedesk_kernel::digest::parts(&on.db(), unit).unwrap();
            let before: Vec<&String> = parts.iter().filter(|x| !now.contains(x)).collect();
            let after: Vec<&String> = now.iter().filter(|x| !parts.contains(x)).collect();
            let again = verdicts(on);
            let differ: Vec<String> = judged.iter().filter(|(k, v)| again.get(*k) != Some(*v)).map(|(k, v)| format!("{}#{} {:?} then {:?}", &k.0[..6], k.1, v, again.get(k))).collect();
            eprintln!("judged otherwise: {differ:#?}");
            let waiting: Vec<String> = on.db().prepare("SELECT writer || '#' || seq || ':' || reason FROM journal_waiting").unwrap().query_map([], |r| r.get(0)).unwrap().map(Result::unwrap).collect();
            eprintln!("waiting: {waiting:?}\nchains before: {chains_before:#?}");
            // What became of the resource a "missing" one waits for: every entry about it, as judged first and where
            // it came in this order (batch number).
            let at: BTreeMap<(String, i64), usize> = batches.iter().enumerate().flat_map(|(i, b)| b.iter().map(move |k| (k.clone(), i))).collect();
            let stuck: Vec<(String, i64)> = on.db().prepare("SELECT writer, seq FROM journal_waiting WHERE reason = 'missing'").unwrap().query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap().map(Result::unwrap).collect();
            for k in stuck {
                let Some((_, Some(rid), _)) = judged.get(&k) else { continue };
                let about: Vec<String> = judged.iter().filter(|(_, v)| v.1.as_deref() == Some(rid.as_str())).map(|(k2, v)| format!("{}#{} {} {:?} batch {:?}", &k2.0[..6], k2.1, v.0, v.2, at.get(k2))).collect();
                let units: Vec<String> = judged.iter().filter(|(_, v)| v.0 == "unit").map(|(k2, _)| format!("{}#{} batch {:?}", &k2.0[..6], k2.1, at.get(k2))).collect();
                eprintln!("{}#{} waits for {rid}; entries about it: {about:#?}\nmembers versions: {units:?}", &k.0[..6], k.1);
            }
            panic!("seed {seed}: person {}'s copy built {what} differs from it (the order is in {}):\n as it was: {before:#?}\n built so: {after:#?}", on.person, file.display());
        }
    }
}

pub async fn round(pc: &Pc, b: &Folder, unit: &str) -> Value {
    let r = pc.k().share_round(b, unit).await.unwrap();
    note(pc, unit);
    if std::env::var("SHARE_DEBUG").is_ok() {
        eprintln!("person {}: {r}", pc.person);
    }
    r
}

/// Rounds on every computer until a whole pass moves nothing.
pub async fn settle(pcs: &[&Pc], b: &Folder, unit: &str) {
    for _ in 0..20 {
        let mut moved = 0;
        for pc in pcs {
            let r = round(pc, b, unit).await;
            moved += r["sent"].as_u64().unwrap() + r["taken"].as_u64().unwrap();
        }
        if moved == 0 {
            for pc in pcs {
                round(pc, b, unit).await;
            }
            return;
        }
    }
    panic!("the computers never settled through the shared box");
}

/// The digest of `unit` on a computer.
pub fn digest(pc: &Pc, unit: &str) -> Option<String> {
    pc.k().digests().unwrap().get(unit).cloned()
}

pub fn assert_same(pcs: &[&Pc], unit: &str) {
    let first = digest(pcs[0], unit);
    assert!(first.is_some(), "no unit {unit} on the first computer");
    for pc in &pcs[1..] {
        if digest(pc, unit) != first {
            let pa = onedesk_kernel::digest::parts(&pcs[0].db(), unit).unwrap();
            let pb = onedesk_kernel::digest::parts(&pc.db(), unit).unwrap();
            let only_a: Vec<&String> = pa.iter().filter(|x| !pb.contains(x)).collect();
            let only_b: Vec<&String> = pb.iter().filter(|x| !pa.contains(x)).collect();
            // Every id in the difference: what each copy's journal says about it (and its parent).
            let mut why = String::new();
            for part in only_a.iter().chain(only_b.iter()) {
                let v: Value = serde_json::from_str(part).unwrap_or(Value::Null);
                let ids = [v["id"].as_str().or(v["purged"].as_str()), v["place"]["v"]["parent"].as_str()];
                for id in ids.into_iter().flatten() {
                    for q in pcs {
                        let rows: Vec<String> = q
                            .db()
                            .prepare("SELECT writer, seq, op, refused, ts FROM journal WHERE rid = ?1 OR (op = 'place' AND data LIKE '%' || ?1 || '%') OR (op = 'create' AND data LIKE '%' || ?1 || '%') ORDER BY ts")
                            .unwrap()
                            .query_map([id], |r| Ok(format!("{}#{}:{}:{:?}", &r.get::<_, String>(0)?[..6], r.get::<_, i64>(1)?, r.get::<_, String>(2)?, r.get::<_, Option<String>>(3)?)))
                            .unwrap()
                            .map(Result::unwrap)
                            .collect();
                        let waiting: Vec<String> = q.db().prepare("SELECT writer || '#' || seq || ':' || reason FROM journal_waiting").unwrap().query_map([], |r| r.get(0)).unwrap().map(Result::unwrap).collect();
                        why += &format!("\n person {} on {}: {rows:?} waiting {waiting:?}", q.person, &id[..8]);
                        let purges: Vec<(String, i64, Vec<u8>, bool)> = q.db().prepare("SELECT writer, seq, data, packed FROM journal WHERE rid = ?1 AND op = 'purge'").unwrap().query_map([id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))).unwrap().map(Result::unwrap).collect();
                        for (w, n, d, p) in purges {
                            let t = onedesk_formats::journal::unpack(&d, p).unwrap_or_default();
                            let v: Value = serde_json::from_str(&t).unwrap_or(Value::Null);
                            why += &format!("\n   purge {}#{n} ids {} ts {}", &w[..6], v["ids"], v["ts"]);
                        }
                        let row: Option<(Option<String>, Option<i64>, Option<String>)> = q.db().query_row("SELECT parent_id, deleted_at, unit FROM resources WHERE id = ?1", [id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).ok();
                        why += &format!("\n   row {row:?}");
                    }
                }
            }
            panic!("unit {unit} differs between person {} and person {}:\n only in the first: {only_a:#?}\n only in the other: {only_b:#?}{why}", pcs[0].person, pc.person);
        }
    }
}

pub fn text(pc: &Pc, id: &str) -> Option<String> {
    pc.db().query_row("SELECT json_extract(body, '$.text') FROM resources WHERE id = ?1", [id], |r| r.get(0)).ok().flatten()
}

pub fn refused(pc: &Pc, unit: &str) -> BTreeMap<String, i64> {
    let db = pc.db();
    let mut st = db.prepare("SELECT refused, count(*) FROM journal WHERE unit = ?1 AND refused IS NOT NULL GROUP BY refused").unwrap();
    st.query_map([unit], |r| Ok((r.get(0)?, r.get(1)?))).unwrap().map(Result::unwrap).collect()
}

/// A changed program (§14.1 "坏电脑"): its newest entry of `unit`, not sent yet, rewritten — the clock turned back a
/// week (`ts`), or written in somebody else's name (`by.person` = `as_person`) — and its hash made again, so the chain
/// still holds. What comes in is signed by this computer's device as ever.
pub fn forge(pc: &Pc, unit: &str, as_person: Option<&str>) -> bool {
    let db = pc.db();
    let writer: String = db.query_row("SELECT value FROM meta WHERE key = 'journal.writer'", [], |r| r.get(0)).unwrap();
    let Ok((seq, data, packed, ts)) = db.query_row(
        "SELECT seq, data, packed, ts FROM journal WHERE unit = ?1 AND writer = ?2 AND op <> 'unit' ORDER BY seq DESC LIMIT 1",
        [unit, &writer],
        |r| Ok((r.get::<_, i64>(0)?, r.get::<_, Vec<u8>>(1)?, r.get::<_, bool>(2)?, r.get::<_, String>(3)?)),
    ) else {
        return false;
    };
    let last: i64 = db.query_row("SELECT max(seq) FROM journal WHERE unit = ?1 AND writer = ?2", [unit, &writer], |r| r.get(0)).unwrap();
    // Only one not sent yet: rewriting one already in the box would be a fork (two different entries with one
    // number), which no copy can take past (follow-up: forks, docs/handoff/todo.md).
    let sent: i64 = db.query_row("SELECT COALESCE(sent, 0) FROM unit_share WHERE unit = ?1", [unit], |r| r.get(0)).unwrap_or(0);
    if last != seq || seq <= sent {
        return false;
    }
    let mut e: serde_json::Map<String, Value> = serde_json::from_str(&onedesk_formats::journal::unpack(&data, packed).unwrap()).unwrap();
    let ts = match as_person {
        Some(p) => {
            e["by"]["person"] = json!(p);
            ts
        }
        None => {
            // `<ms, 12 hex><count, 4 hex>-<writer>`: a week earlier.
            let ms = u64::from_str_radix(&ts[..12], 16).unwrap().saturating_sub(7 * 24 * 3600 * 1000);
            let back = format!("{ms:012x}{}", &ts[12..]);
            e["ts"] = json!(back);
            back
        }
    };
    e.remove("hash");
    let hash = onedesk_formats::journal::hash(&e);
    e.insert("hash".into(), json!(hash));
    let (data, packed) = onedesk_formats::journal::pack(&onedesk_formats::journal::canonical(&Value::Object(e)));
    db.execute("UPDATE journal SET data = ?1, packed = ?2, hash = ?3, ts = ?4 WHERE unit = ?5 AND writer = ?6 AND seq = ?7", rusqlite::params![data, packed, hash, ts, unit, writer, seq]).unwrap();
    db.execute("UPDATE journal_seen SET tail = ?1 WHERE unit = ?2 AND writer = ?3 AND upto = ?4", rusqlite::params![hash, unit, writer, seq]).unwrap();
    true
}
