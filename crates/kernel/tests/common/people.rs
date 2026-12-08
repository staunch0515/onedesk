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
        out.push(Pc { d, person: i, id_dir: dir, secrets: s });
    }
    introduce(&out).await;
    out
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

pub async fn round(pc: &Pc, b: &Folder, unit: &str) -> Value {
    let r = pc.k().share_round(b, unit).await.unwrap();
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
