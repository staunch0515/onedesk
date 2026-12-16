//! Stage 5 §5-1 (D905–D914): checkpoints. A copy that joins, or starts over (back after its segments were cleaned
//! away), loads the whole book from one checkpoint — every unit's snapshot one copy wrote at one moment, listed in
//! `ckpt/<time>-<writer>` — into emptied tables, puts its own entries after it on again, and takes the rest from the
//! box the usual way. It never pieces a unit together from snapshots of different moments (the cause of D887–D904),
//! and it checks itself against the others only once it has caught up (D911).

use std::collections::{BTreeMap, BTreeSet};

use onedesk_formats::boxfile::{self, Checkpoint};
use rusqlite::params;
use serde_json::{json, Value};

use super::snapshot::{snap_path, Snapshot, SNAPSHOT_FORMAT, WANT_KEY};
use super::BoxStore;
use crate::kernel::Inner;
use crate::store;
use crate::util::*;

/// `meta`: the checkpoint this copy loaded last (D909: loading again takes only a newer one).
pub(crate) const LOADED_KEY: &str = "sync.checkpoint";
/// `meta`: loaded, and not caught up with the box yet — no self-check until it has (D911).
pub(crate) const CATCHING_UP_KEY: &str = "sync.catchingUp";

/// What looking for a checkpoint to load came to.
pub(crate) enum Pick {
    /// One of them (or a file of one, or another copy's tips) is written with a key this device has not been given yet.
    Waiting,
    /// None usable.
    None,
    /// Loaded: its name.
    Loaded(String),
}

impl Inner {
    /// The checkpoints in the box, newest first (D909: by name, time then writer).
    pub(crate) async fn checkpoint_names(&self, store: &dyn BoxStore) -> KResult<Vec<String>> {
        let mut v: Vec<String> = store.list("ckpt/").await?.into_iter().filter(|n| boxfile::is_ours(n) && n.matches('/').count() == 1).collect();
        v.sort();
        v.reverse();
        Ok(v)
    }

    /// A checkpoint's list, when it is there and opens (`Err(())`: it does not open with the keys this device has).
    pub(crate) async fn read_checkpoint(&self, store: &dyn BoxStore, name: &str) -> KResult<Result<Option<Checkpoint>, ()>> {
        let ws = self.workspace_unit_id()?;
        let Some(bytes) = store.read(name).await? else { return Ok(Ok(None)) };
        let Some((_, payload)) = self.open_box_file(store, &ws, name, &bytes).await? else { return Ok(Err(())) };
        let id = name.strip_prefix("ckpt/").unwrap_or_default();
        Ok(Ok(serde_json::from_slice::<Checkpoint>(&payload).ok().filter(|c| c.f <= 1 && c.id == id)))
    }

    /// Whether every file a checkpoint lists is in the box as written (D909 item 1, without the keys).
    pub(crate) async fn checkpoint_whole(&self, store: &dyn BoxStore, ck: &Checkpoint) -> KResult<bool> {
        let Some((ts, w)) = ck.id.split_once('-') else { return Ok(false) };
        for (unit, cu) in &ck.units {
            let Some(bytes) = store.read(&snap_path(unit, ts, w)).await? else { return Ok(false) };
            if sha256_hex(&bytes) != cu.hash {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// D907–D909: loads the newest usable checkpoint (newer than `after` when given) — the whole book replaced, this
    /// copy's own entries after it put on again. Usable: its list and every file it names are there as written and open
    /// here, and every unit anyone wrote in is in it, or was made after it (every writer's segments of it still from
    /// the first), and this copy's own entries after it are all still in its journal.
    pub(crate) async fn load_checkpoint(&self, store: &dyn BoxStore, after: Option<&str>) -> KResult<Pick> {
        let ws = self.workspace_unit_id()?;
        let me = self.my_writer()?;
        let mut scratch = super::round::Round::default();
        let (tips, unread) = self.read_tips(store, &ws, &me, &mut scratch).await?;
        if unread > 0 {
            // A copy whose tips do not open here yet: its units could be left out (§25.14 item 4).
            return Ok(Pick::Waiting);
        }
        let written: BTreeMap<String, BTreeSet<String>> = tips.iter().fold(BTreeMap::new(), |mut m, (w, (_, t))| {
            for (u, n) in &t.wrote {
                if *n > 0 {
                    m.entry(u.clone()).or_insert_with(BTreeSet::new).insert(w.clone());
                }
            }
            m
        });
        let mut key_wait = false;
        'next: for name in self.checkpoint_names(store).await? {
            let id = name.strip_prefix("ckpt/").unwrap_or_default().to_string();
            if after.is_some_and(|a| id.as_str() <= a) {
                break;
            }
            let ck = match self.read_checkpoint(store, &name).await? {
                Ok(Some(ck)) => ck,
                Ok(None) => continue,
                Err(()) => {
                    key_wait = true;
                    continue;
                }
            };
            let Some((ts, w)) = ck.id.split_once('-') else { continue };
            let mut snaps = Vec::new();
            for (unit, cu) in &ck.units {
                let path = snap_path(unit, ts, w);
                let Some(bytes) = store.read(&path).await? else { continue 'next };
                if sha256_hex(&bytes) != cu.hash {
                    continue 'next;
                }
                let Some((_, payload)) = self.open_box_file(store, unit, &path, &bytes).await? else {
                    key_wait = true;
                    continue 'next;
                };
                let Some(s) = serde_json::from_slice::<Snapshot>(&payload).ok().filter(|s| &s.unit == unit && s.f <= SNAPSHOT_FORMAT) else { continue 'next };
                snaps.push(s);
            }
            for (unit, writers) in &written {
                if ck.units.contains_key(unit) || ck.absent.contains_key(unit) {
                    continue;
                }
                let firsts: BTreeSet<String> = store
                    .list(&format!("{unit}/log/"))
                    .await?
                    .into_iter()
                    .filter(|n| boxfile::is_ours(n) && boxfile::segment_range(n).is_some_and(|(a, _)| a == 1))
                    .filter_map(|n| n.split('/').nth(2).map(String::from))
                    .collect();
                if !writers.iter().all(|w| firsts.contains(w)) {
                    continue 'next;
                }
            }
            let Some(own) = self.own_after(&ck)? else { continue };
            let data = json!({ "name": id, "snaps": snaps, "own": own });
            self.execute(crate::pipeline::Actor::Sync, crate::pipeline::Command::LoadCheckpoint(Box::new(data))).await?;
            return Ok(Pick::Loaded(id));
        }
        Ok(if key_wait { Pick::Waiting } else { Pick::None })
    }

    /// D910: this copy's own entries (and its earlier writers', §25.14 item 1) after a checkpoint, as they go out; `None`
    /// when they do not go on from it (some were cleaned here and the checkpoint is older than them) or one does not
    /// read (§25.14 item 4: started over without it, the copy would lose it).
    fn own_after(&self, ck: &Checkpoint) -> KResult<Option<Vec<Value>>> {
        let me = self.my_writer()?;
        let mut writers: Vec<String> = self.old_writers()?.into_iter().map(|(w, _)| w).collect();
        writers.push(me);
        type Stored = (String, String, i64, String, String, Option<String>, i64, Vec<u8>, bool, String, String);
        let mut out = Vec::new();
        for w in writers {
            let rows: Vec<Stored> = self.read(|c| {
                c.prepare(
                    "SELECT unit, writer, seq, ts, op, rid, f, data, packed, prev, hash FROM journal
                     WHERE writer = ?1 AND unit NOT IN (SELECT unit FROM unit_members) ORDER BY unit, seq",
                )?
                .query_map([&w], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?, r.get(7)?, r.get(8)?, r.get(9)?, r.get(10)?)))?
                .collect()
            })?;
            let mut last: BTreeMap<String, i64> = BTreeMap::new();
            for (unit, writer, seq, ts, op, rid, f, data, packed, prev, hash) in rows {
                let from = ck.units.get(&unit).and_then(|u| u.vector.get(&writer)).copied().unwrap_or(0);
                if seq <= from {
                    continue;
                }
                let expected = last.get(&unit).copied().unwrap_or(from) + 1;
                if seq != expected {
                    return Ok(None);
                }
                last.insert(unit.clone(), seq);
                let Some(v) = crate::apply::wire_row(unit, writer, seq, ts, op, rid, f, &data, packed, prev, hash) else {
                    return Err(invalid("unreadableEntries"));
                };
                out.push(v);
            }
        }
        Ok(Some(out))
    }

    /// D907, D908 (§4.3): this copy lacks entries the box no longer has (or never had), or meets a unit it cannot take
    /// from the first: the whole book again from a checkpoint newer than the one loaded last. None there: it asks the
    /// others for one in its `seen` (`want`) and waits. Returns whether it loaded.
    pub(crate) async fn reload(&self, store: &dyn BoxStore, r: &mut super::round::Round) -> KResult<bool> {
        let loaded = self.meta_get(LOADED_KEY)?;
        let pick = match self.load_checkpoint(store, loaded.as_deref()).await {
            // §25.14 item 4: one of this copy's own entries does not read — nothing is loaded in its place (it would be
            // lost); the round says why and the unit waits.
            Err(e) if e.params.get("reason").map(String::as_str) == Some("unreadableEntries") => {
                r.notice("unreadableEntries", json!({}));
                return Ok(false);
            }
            p => p?,
        };
        match pick {
            Pick::Loaded(name) => {
                r.notice("loadedCheckpoint", json!({ "checkpoint": name }));
                Ok(true)
            }
            Pick::Waiting => {
                r.notice("waitingForKey", json!({ "unit": self.workspace_unit_id()? }));
                Ok(false)
            }
            Pick::None => {
                self.want_checkpoint().await?;
                r.notice("waitingForCheckpoint", json!({}));
                Ok(false)
            }
        }
    }

    /// Asks the other copies for a checkpoint written after now (the workspace unit's `seen` carries it, D909 item 3).
    pub(crate) async fn want_checkpoint(&self) -> KResult<()> {
        if self.meta_get(WANT_KEY)?.is_none() {
            self.meta_set(WANT_KEY, &format!("{:016x}-~", now_ms())).await?;
        }
        Ok(())
    }
}

/// D908: loads a checkpoint in the pipeline's transaction. What this copy has of the box's units is replaced — rows,
/// their heads and replaced writes, tombstones, side records, every entry and how far it has them; its own entries after
/// the checkpoint go on again through the usual way of taking entries. This computer's own things (its rows of plugin
/// states, its history, its settings, the units of shared books, which have their own boxes) stay.
pub(crate) fn load(cx: &crate::pipeline::Tx<'_>, st: &mut crate::journal::State, data: &Value) -> KResult<crate::apply::Report> {
    let c: &rusqlite::Connection = cx.tx;
    let db = crate::pipeline::db_err;
    let snaps: Vec<Snapshot> = serde_json::from_value(data["snaps"].clone()).map_err(|e| invalid_params(e.to_string()))?;
    let own: Vec<Value> = data["own"].as_array().cloned().unwrap_or_default();
    let name = data["name"].as_str().unwrap_or_default().to_string();
    let shared: BTreeSet<String> = c.prepare("SELECT unit FROM unit_members").map_err(db)?.query_map([], |r| r.get(0)).map_err(db)?.collect::<Result<_, _>>().map_err(db)?;
    // 1. Emptied.
    let all: Vec<(String, Option<String>)> = c.prepare("SELECT id, unit FROM resources").map_err(db)?.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).map_err(db)?.collect::<Result<_, _>>().map_err(db)?;
    for (id, unit) in &all {
        let Some(r) = store::get_any(c, id).map_err(db)? else { continue };
        if crate::journal::is_local(c, &r).map_err(db)? || unit.as_ref().is_some_and(|u| shared.contains(u)) {
            continue;
        }
        c.execute("DELETE FROM search WHERE rowid = (SELECT rowid FROM resources WHERE id = ?1)", [id]).map_err(db)?;
        c.execute("DELETE FROM refs WHERE source_id = ?1", [id]).map_err(db)?;
        c.execute("DELETE FROM resources WHERE id = ?1", [id]).map_err(db)?;
    }
    let outside = "(SELECT unit FROM unit_members)";
    for sql in [
        "DELETE FROM field_heads WHERE resource_id NOT IN (SELECT id FROM resources)".to_string(),
        "DELETE FROM field_replaced WHERE resource_id NOT IN (SELECT id FROM resources)".to_string(),
        format!("DELETE FROM purged WHERE unit NOT IN {outside}"),
        format!("DELETE FROM aux_log WHERE unit NOT IN {outside}"),
        format!("DELETE FROM journal WHERE unit NOT IN {outside}"),
        format!("DELETE FROM journal_seen WHERE unit NOT IN {outside}"),
        format!("DELETE FROM journal_waiting WHERE unit NOT IN {outside}"),
        "DELETE FROM snapshot_rows".to_string(),
        "DELETE FROM snapshot_cover".to_string(),
        "DELETE FROM meta WHERE key IN ('sync.rejoinAfter', 'sync.wantCheckpoint', 'sync.heldSince') OR key LIKE 'sync.unsure:%'".to_string(),
    ] {
        c.execute(&sql, []).map_err(db)?;
    }
    // 2. The checkpoint, as it is: one moment, so a row two files hold (one standing in another unit, §25.12) is the
    // same in both, and nothing in one contradicts another.
    let gone: BTreeSet<String> = snaps.iter().flat_map(|s| s.purged.iter().map(|(id, _)| id.clone())).collect();
    let mut rows: Vec<store::Row> = Vec::new();
    let mut have: BTreeSet<String> = BTreeSet::new();
    for s in &snaps {
        for r in &s.rows {
            if !gone.contains(&r.id) && have.insert(r.id.clone()) {
                rows.push(r.clone());
            }
        }
    }
    // Parents first, so each row's unit is worked out from where it is.
    let ids: BTreeSet<String> = have.clone();
    let mut ordered = Vec::new();
    let mut placed: BTreeSet<String> = BTreeSet::new();
    while !rows.is_empty() {
        let before = rows.len();
        rows.retain(|r| {
            let ready = r.parent_id.as_ref().is_none_or(|p| !ids.contains(p) || placed.contains(p));
            if ready {
                placed.insert(r.id.clone());
                ordered.push(r.clone());
            }
            !ready
        });
        if rows.len() == before {
            ordered.append(&mut rows);
        }
    }
    for r in &ordered {
        let mut r = r.clone();
        r.deleted_at = None;
        // `rev` is this copy's own count (同-16): it goes on from the history kept here.
        let local: Option<i64> = c.query_row("SELECT MAX(rev) FROM revisions WHERE resource_id = ?1", [&r.id], |x| x.get(0)).map_err(db)?;
        r.rev = r.rev.max(local.unwrap_or(0) + 1);
        cx.insert(&r)?;
    }
    let mut heads: Vec<(String, String)> = Vec::new();
    for s in &snaps {
        for (id, f, ts, v) in s.heads.iter().filter(|h| have.contains(&h.0)) {
            c.execute("INSERT OR REPLACE INTO field_heads (resource_id, field, ts, value) VALUES (?1, ?2, ?3, ?4)", params![id, f, ts, v]).map_err(db)?;
            heads.push((id.clone(), f.clone()));
        }
        for (id, f, ts) in s.replaced.iter().filter(|h| have.contains(&h.0)) {
            c.execute("INSERT OR IGNORE INTO field_replaced (resource_id, field, ts) VALUES (?1, ?2, ?3)", params![id, f, ts]).map_err(db)?;
        }
        for (id, ts) in &s.purged {
            c.execute("INSERT INTO purged (id, ts, unit) VALUES (?1, ?2, ?3) ON CONFLICT(id) DO UPDATE SET ts = excluded.ts WHERE excluded.ts < purged.ts", params![id, ts, s.unit]).map_err(db)?;
        }
        for (w, n) in &s.vector {
            let tail = s.tails.get(w).cloned().unwrap_or_default();
            c.execute("INSERT OR REPLACE INTO journal_seen (unit, writer, upto, tail) VALUES (?1, ?2, ?3, ?4)", params![s.unit, w, n, tail]).map_err(db)?;
        }
    }
    let everyone: Vec<String> = c
        .prepare("SELECT id FROM resources WHERE tree IS NOT ?1 AND external_key IS NULL")
        .map_err(db)?
        .query_map([store::TREE_PLUGIN_STATE], |r| r.get(0))
        .map_err(db)?
        .collect::<Result<_, _>>()
        .map_err(db)?;
    for id in &everyone {
        let u = crate::units::unit_of(c, id).map_err(db)?;
        c.execute("UPDATE resources SET unit = ?2 WHERE id = ?1 AND unit IS NOT ?2", params![id, u]).map_err(db)?;
    }
    for s in &snaps {
        for (ts, what, rid, d) in &s.aux {
            let d: Value = serde_json::from_str(d).unwrap_or(Value::Null);
            crate::apply::replay_aux(cx, &s.unit, ts, rid.as_deref(), what, d)?;
        }
    }
    // The derived: the trash, where each page actually is, the conflict proposals, the references.
    let all: BTreeSet<String> = ordered.iter().map(|r| r.id.clone()).collect();
    for id in &all {
        crate::journal::derive_deleted(c, id).map_err(db)?;
    }
    let mut notices = Vec::new();
    crate::apply::settle(c, &all, &mut notices).map_err(db)?;
    heads.sort();
    heads.dedup();
    for (id, f) in &heads {
        crate::conflicts::refresh(c, id, f, cx.at).map_err(db)?;
    }
    for r in &ordered {
        if let Some(now) = store::get_any(c, &r.id).map_err(db)? {
            cx.refs_after(&now, None)?;
            cx.wake_links(&now)?;
        }
    }
    *cx.journal.borrow_mut() = Default::default();
    // 3. This copy's own entries after it, the usual way.
    let rep = if own.is_empty() { crate::apply::Report::default() } else { crate::apply::apply(cx, st, &own)? };
    *cx.journal.borrow_mut() = Default::default();
    for (k, v) in [(super::checkpoint::LOADED_KEY, name.as_str()), (CATCHING_UP_KEY, "1")] {
        c.execute("INSERT INTO meta (key, value) VALUES (?1, ?2) ON CONFLICT(key) DO UPDATE SET value = excluded.value", params![k, v]).map_err(db)?;
    }
    Ok(rep)
}
