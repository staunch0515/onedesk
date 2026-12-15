//! Stage 5 §9 (同-25, 服-31): snapshots — a unit's whole synced content at one moment, with how far it has every
//! writer. A copy joining (or coming back after its segments were cleaned away) builds the unit from the newest one
//! and takes the entries after it.
//!
//! What is in one: the unit's resources (their synced columns; this computer's parameters left out), the heads of
//! every register, writes replaced before they arrived, tombstones, and the side records as they came. The tables
//! the side records make (stamps, copies, letters, favourites…) are made again from them the way taking an entry
//! makes them, so every copy ends with the same (同-10).

use std::collections::BTreeMap;

use onedesk_formats::boxfile;
use rusqlite::OptionalExtension;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::BoxStore;
use crate::kernel::Inner;
use crate::store::{self, Row};
use crate::util::*;

pub const SNAPSHOT_FORMAT: u64 = 1;
/// Snapshots of a unit kept in the box (stage 5 §9.2).
pub const KEEP: usize = 2;

/// A snapshot (its payload, deflated, signed and encrypted like any box file).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Snapshot {
    pub f: u64,
    pub unit: String,
    pub writer: String,
    pub ts: String,
    /// How far it has every writer of the unit, and the hash of that entry (a chain goes on from it).
    pub vector: BTreeMap<String, i64>,
    pub tails: BTreeMap<String, String>,
    pub rows: Vec<Row>,
    /// `[resource, field, ts, value]`
    pub heads: Vec<(String, String, String, Option<String>)>,
    /// `[resource, field, ts]`
    pub replaced: Vec<(String, String, String)>,
    /// `[id, ts]`
    pub purged: Vec<(String, String)>,
    /// `[ts, what, resource, data]`
    pub aux: Vec<(String, String, Option<String>, String)>,
    /// Rows made in this unit that now stand in another (§25.12): the unit's root, and what is under it, put into
    /// another book by a move of something above it made at the same time on another device. Their making is only in
    /// this unit's entries, so they come with its snapshot too; a copy loading it takes them only when it has none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub elsewhere: Vec<String>,
    /// Where the roots of other units placed in this one stand: `[id, parent, ord, [[ts, value]…]]`. A unit root's
    /// place is this unit's register (同-7), but the root's row is in its own unit's snapshot, which knows that place
    /// only as of when it was taken (§25.12).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub places: Vec<RootPlace>,
    /// How far the copy that wrote it had each writer of every other unit: what those units' entries did to these rows
    /// is in them already (§25.12).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub cover: BTreeMap<String, BTreeMap<String, i64>>,
    /// Stage 7 (D727): a shared unit's members versions `[v, data, ts]` (its `op: "unit"` entries are in the journal
    /// the snapshot stands for).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub members: Vec<(i64, String, String)>,
    /// D887 (§28): written after the update that puts in `elsewhere` the rows this unit's entries changed in another
    /// unit. A copy that joined from snapshots without it loads the units again from a whole set with it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub renewed: bool,
}


/// Where a unit root placed in a snapshot's unit stands: (id, parent, ord, its place heads `[ts, value]`).
pub type RootPlace = (String, Option<String>, String, Vec<(String, Option<String>)>);

/// The path of a snapshot.
pub fn snap_path(unit: &str, ts: &str, writer: &str) -> String {
    format!("{unit}/snap/{ts}-{writer}")
}

/// What snapshots sort by: their file name (time first). The snapshots of one set share it (§9.2).
pub(crate) fn snap_key(name: &str) -> &str {
    name.rsplit('/').next().unwrap_or(name)
}

/// A unit's synced content as this copy has it now (read in one transaction).
pub fn take(c: &rusqlite::Connection, unit: &str, writer: &str, ts: &str) -> rusqlite::Result<Snapshot> {
    let tx = c.unchecked_transaction()?;
    let snap = take_in(&tx, unit, writer, ts, &[], false)?;
    tx.finish()?;
    Ok(snap)
}

/// A whole set (§9.2, §25.12 item 15): every unit in `units` as this copy has them at one moment (one transaction).
pub fn take_set(c: &rusqlite::Connection, units: &[String], writer: &str, ts: &str) -> rusqlite::Result<Vec<Snapshot>> {
    take_set_as(c, units, writer, ts, false)
}

/// [`take_set`]; `before_d887`: as the version before D887 wrote them (the tests only).
pub(crate) fn take_set_as(c: &rusqlite::Connection, units: &[String], writer: &str, ts: &str, before_d887: bool) -> rusqlite::Result<Vec<Snapshot>> {
    let tx = c.unchecked_transaction()?;
    let strays = strays(&tx, units)?;
    let set = units.iter().map(|u| take_in(&tx, u, writer, ts, strays.get(u).map(Vec::as_slice).unwrap_or(&[]), before_d887)).collect::<rusqlite::Result<Vec<_>>>()?;
    tx.finish()?;
    Ok(set)
}

/// The rows of units the set has no snapshot of — a book that became a unit of its own when a page above it was moved
/// out of another book, and nothing was written in it since (no entries, no key) — each with the nearest unit above
/// it that the set has (the workspace's at the top). They go into that unit's snapshot as rows standing elsewhere.
fn strays(tx: &rusqlite::Connection, units: &[String]) -> rusqlite::Result<BTreeMap<String, Vec<String>>> {
    let set: std::collections::BTreeSet<&str> = units.iter().map(String::as_str).collect();
    let ws = crate::units::workspace_unit(tx)?;
    let all: Vec<(String, Option<String>, Option<String>)> =
        tx.prepare("SELECT id, parent_id, unit FROM resources ORDER BY id")?.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect::<Result<_, _>>()?;
    let by_id: std::collections::HashMap<&str, (Option<&str>, Option<&str>)> = all.iter().map(|(i, p, u)| (i.as_str(), (p.as_deref(), u.as_deref()))).collect();
    let mut out: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (id, parent, unit) in &all {
        if unit.as_deref().is_some_and(|u| set.contains(u)) {
            continue;
        }
        let mut at = parent.as_deref();
        let mut host = None;
        for _ in 0..10_000 {
            let Some(p) = at else { break };
            let Some((pp, pu)) = by_id.get(p) else { break };
            if let Some(u) = pu.filter(|u| set.contains(u)) {
                host = Some(u.to_string());
                break;
            }
            at = *pp;
        }
        let host = host.unwrap_or_else(|| ws.clone());
        if set.contains(host.as_str()) {
            out.entry(host).or_default().push(id.clone());
        }
    }
    Ok(out)
}

fn take_in(tx: &rusqlite::Connection, unit: &str, writer: &str, ts: &str, strays: &[String], before_d887: bool) -> rusqlite::Result<Snapshot> {
    let mut ids: Vec<String> = tx.prepare("SELECT id FROM resources WHERE unit = ?1 ORDER BY id")?.query_map([unit], |r| r.get(0))?.collect::<Result<_, _>>()?;
    let mut elsewhere: Vec<String> = strays.to_vec();
    ids.extend(strays.iter().cloned());
    if let Some(root) = store::get_any(tx, unit)?.filter(|r| r.unit_root) {
        let now: Option<String> = tx.query_row("SELECT unit FROM resources WHERE id = ?1", [unit], |r| r.get(0))?;
        if now.as_deref() != Some(unit) {
            let mut moved = vec![root.id.clone()];
            for d in store::descendants_all(tx, unit)? {
                moved.push(d.id);
            }
            ids.extend(moved.iter().cloned());
            elsewhere.extend(moved);
        }
    }
    // D887 (§28): rows this unit's entries changed that now stand in another unit (moved out meanwhile). The other
    // unit's snapshot may be from before those changes, and this one is not taken again after them: so they come with
    // it too, and a copy loading both keeps, field by field, the newer.
    let touched: Vec<String> = tx
        .prepare_cached(
            "SELECT DISTINCT j.rid FROM journal j JOIN resources r ON r.id = j.rid
             WHERE j.unit = ?1 AND j.rid IS NOT NULL AND j.rid <> ?1 AND r.unit IS NOT ?1 AND j.op IN ('set', 'delete', 'undelete')",
        )?
        .query_map([unit], |r| r.get(0))?
        .collect::<Result<_, _>>()?;
    for id in touched.into_iter().filter(|_| !before_d887) {
        if !ids.contains(&id) {
            ids.push(id.clone());
            elsewhere.push(id);
        }
    }
    let mut rows = Vec::new();
    for id in &ids {
        let Some(mut r) = store::get_any(tx, id)? else { continue };
        if crate::journal::is_local(tx, &r)? || crate::conflicts::is_conflict(&r) {
            continue;
        }
        // §14.3: this computer's parameters of the configuration stay here.
        if r.kind == store::KIND_CONFIG {
            if let Some(Value::Object(ps)) = r.body.get_mut(crate::params::PARAMS_KEY) {
                ps.retain(|n, _| !crate::sync_classes::local_param(n));
            }
        }
        rows.push(r);
    }
    let kept: std::collections::BTreeSet<&str> = rows.iter().map(|r| r.id.as_str()).collect();
    let mut heads = Vec::new();
    let mut replaced = Vec::new();
    for id in &kept {
        heads.extend(
            tx.prepare_cached("SELECT resource_id, field, ts, value FROM field_heads WHERE resource_id = ?1 ORDER BY field, ts")?
                .query_map([id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
                .collect::<Result<Vec<_>, _>>()?,
        );
        replaced.extend(
            tx.prepare_cached("SELECT resource_id, field, ts FROM field_replaced WHERE resource_id = ?1 ORDER BY field, ts")?
                .query_map([id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
                .collect::<Result<Vec<_>, _>>()?,
        );
    }
    let purged = tx.prepare("SELECT id, ts FROM purged WHERE unit = ?1 ORDER BY id")?.query_map([unit], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<Result<_, _>>()?;
    let aux = tx
        .prepare("SELECT ts, what, rid, data FROM aux_log WHERE unit = ?1 ORDER BY ts")?
        .query_map([unit], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
        .collect::<Result<_, _>>()?;
    let mut vector = BTreeMap::new();
    let mut tails = BTreeMap::new();
    for (w, n, t) in tx
        .prepare("SELECT writer, upto, tail FROM journal_seen WHERE unit = ?1")?
        .query_map([unit], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?, r.get::<_, Option<String>>(2)?)))?
        .collect::<Result<Vec<_>, _>>()?
    {
        vector.insert(w.clone(), n);
        if let Some(t) = t {
            tails.insert(w, t);
        }
    }
    let mut cover: BTreeMap<String, BTreeMap<String, i64>> = BTreeMap::new();
    for (u, w, n) in tx
        .prepare("SELECT unit, writer, upto FROM journal_seen WHERE unit != ?1")?
        .query_map([unit], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, i64>(2)?)))?
        .collect::<Result<Vec<_>, _>>()?
    {
        cover.entry(u).or_default().insert(w, n);
    }
    let ws = crate::units::workspace_unit(tx)?;
    let roots: Vec<(String, Option<String>, String)> = tx
        .prepare(
            "SELECT r.id, r.parent_id, r.ord FROM resources r LEFT JOIN resources p ON p.id = r.parent_id
             WHERE r.unit_root = 1 AND r.unit IS NOT ?1 AND r.tree IS NOT ?3 AND r.external_key IS NULL
               AND ((r.parent_id IS NOT NULL AND p.unit = ?1) OR (r.parent_id IS NULL AND ?1 = ?2)) ORDER BY r.id",
        )?
        .query_map(rusqlite::params![unit, ws, store::TREE_PLUGIN_STATE], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
        .collect::<Result<_, _>>()?;
    let mut places = Vec::new();
    for (id, parent, ord) in roots {
        let hs: Vec<(String, Option<String>)> = tx
            .prepare_cached("SELECT ts, value FROM field_heads WHERE resource_id = ?1 AND field = 'place' ORDER BY ts")?
            .query_map([&id], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<Result<_, _>>()?;
        places.push((id, parent, ord, hs));
    }
    let members = crate::members::all(tx, unit)?;
    Ok(Snapshot { f: SNAPSHOT_FORMAT, unit: unit.into(), writer: writer.into(), ts: ts.into(), vector, tails, rows, heads, replaced, purged, aux, elsewhere, places, cover, members, renewed: !before_d887 })
}

impl Inner {
    /// Writes a whole set of snapshots into the box (§9.2, §25.12 item 15): every unit this copy syncs and has a key
    /// for, taken at one moment, each with its unit's current key; their names share the time and the writer.
    /// Returns how many were written.
    pub(crate) async fn write_snapshot_set(&self, store: &dyn BoxStore) -> KResult<usize> {
        self.write_snapshot_set_after(store, None).await
    }

    /// [`Self::write_snapshot_set`]; `after`: a set another copy waits for (D891) — named after that point even when
    /// this copy's clock is behind.
    pub(crate) async fn write_snapshot_set_after(&self, store: &dyn BoxStore, after: Option<&str>) -> KResult<usize> {
        let me = self.my_writer()?;
        let units: Vec<String> = self.read(set_units)?;
        let mut keyed = Vec::new();
        for u in units {
            let key = match self.current_key(&u)? {
                Some((_, k)) => Some(k),
                // D896: a unit this copy holds rows of and nobody wrote in yet gets its key here, as for writing in it.
                None if self.has_unit(&u)? => self.key_for_writing(store, &u, &me).await?,
                None => None,
            };
            if let Some(key) = key {
                keyed.push((u, key));
            }
        }
        if keyed.is_empty() {
            return Ok(0);
        }
        let wanted = after.and_then(|a| a.split('-').next()).and_then(|t| i64::from_str_radix(t, 16).ok()).map_or(0, |t| t + 1);
        let ts = format!("{:016x}", now_ms().max(wanted));
        let names: Vec<String> = keyed.iter().map(|(u, _)| u.clone()).collect();
        let old = self.sync_state.as_before_d887.load(std::sync::atomic::Ordering::SeqCst);
        let set = self.read(|c| take_set_as(c, &names, &me, &ts, old))?;
        for ((unit, key), snap) in keyed.iter().zip(set) {
            let path = snap_path(unit, &ts, &me);
            let bytes = self.seal_box_file(key, &path, &serde_json::to_vec(&snap).map_err(internal)?)?;
            store.write(&path, bytes).await?;
            self.note_snapshot(unit, &path, &snap.vector).await?;
        }
        Ok(keyed.len())
    }

    /// Notes the newest snapshot of a unit known here (`{ name, vector }`), unless a newer one is noted.
    pub(crate) async fn note_snapshot(&self, unit: &str, name: &str, vector: &BTreeMap<String, i64>) -> KResult<()> {
        let noted: Option<String> = self.read(|c| c.query_row("SELECT snapshot FROM unit_sync WHERE unit = ?1", [unit], |r| r.get(0)).optional())?.flatten();
        let newer = noted.and_then(|s| serde_json::from_str::<Value>(&s).ok()).and_then(|v| v["name"].as_str().map(String::from)).is_some_and(|n| snap_key(&n) >= snap_key(name));
        if newer {
            return Ok(());
        }
        let v = serde_json::json!({ "name": name, "vector": vector }).to_string();
        self.sync_local(vec![(
            "INSERT INTO unit_sync (unit, snapshot) VALUES (?1, ?2) ON CONFLICT(unit) DO UPDATE SET snapshot = excluded.snapshot".into(),
            vec![rusqlite::types::Value::Text(unit.into()), rusqlite::types::Value::Text(v)],
        )])
        .await
    }

    /// The snapshots of a unit in the box, newest first: (name, ts).
    pub(crate) async fn snapshots(&self, store: &dyn BoxStore, unit: &str) -> KResult<Vec<String>> {
        let mut v: Vec<String> = store.list(&format!("{unit}/snap/")).await?.into_iter().filter(|n| boxfile::is_ours(n)).collect();
        v.sort();
        v.reverse();
        Ok(v)
    }

    /// The newest snapshot of `unit` that opens, read.
    pub(crate) async fn read_snapshot(&self, store: &dyn BoxStore, unit: &str) -> KResult<Option<Snapshot>> {
        for name in self.snapshots(store, unit).await? {
            if let Some(s) = self.read_snapshot_named(store, unit, &name).await? {
                return Ok(Some(s));
            }
        }
        Ok(None)
    }

    /// The snapshot `name` of `unit`, when it is there and opens.
    pub(crate) async fn read_snapshot_named(&self, store: &dyn BoxStore, unit: &str, name: &str) -> KResult<Option<Snapshot>> {
        let Some(bytes) = store.read(name).await? else { return Ok(None) };
        let Some((_, payload)) = self.open_box_file(store, unit, name, &bytes).await? else { return Ok(None) };
        Ok(serde_json::from_slice::<Snapshot>(&payload).ok().filter(|s| s.unit == unit && s.f <= SNAPSHOT_FORMAT))
    }

    /// Builds `unit` from a snapshot (its content here is replaced).
    pub(crate) async fn load_snapshot(&self, snap: Snapshot) -> KResult<()> {
        self.load_snapshot_as(snap, false).await
    }

    /// [`Self::load_snapshot`]; `joining`: every unit is being loaded, the newer snapshot wins for a resource two hold.
    pub(crate) async fn load_snapshot_as(&self, snap: Snapshot, joining: bool) -> KResult<()> {
        let mut data = serde_json::to_value(&snap).map_err(internal)?;
        data["joining"] = Value::Bool(joining);
        self.execute(crate::pipeline::Actor::Sync, crate::pipeline::Command::LoadSnapshot(Box::new(data))).await?;
        Ok(())
    }

    /// Stage 5 §10.3: builds `unit` again from a snapshot when this copy is behind what the box still has (the
    /// entries it lacks were cleaned away, or were never in a segment). This copy's own entries after the snapshot
    /// are put on it again (they are still sent as before); the other copies' after it are taken again from the box.
    pub(crate) async fn restart_unit(&self, snap: Snapshot) -> KResult<()> {
        self.restart_unit_as(snap, false).await
    }

    /// [`Self::restart_unit`]; `joining`: every unit is being loaded (the newer snapshot wins). When one of this
    /// copy's own entries to put on again does not read, nothing is done: `invalid("unreadableEntries")` — started
    /// over without it, the copy would lose it, and every own entry after it would wait for it (§25.14 item 4).
    pub(crate) async fn restart_unit_as(&self, snap: Snapshot, joining: bool) -> KResult<()> {
        let me = self.my_writer()?;
        let from = snap.vector.get(&me).copied().unwrap_or(0);
        let unit = snap.unit.clone();
        // D902 (§28.1): as they go out (`wire_row`): one blanked by a permanent deletion keeps its place in the chain.
        // Read as stored, a blanked one is the marker alone, not an entry: it was dropped, the chain here went back
        // to the snapshot's end, and the next entry written took a number already sent with other content.
        type Stored = (String, i64, String, String, Option<String>, i64, Vec<u8>, bool, String, String);
        let rows: Vec<Stored> = self.read(|c| {
            c.prepare("SELECT writer, seq, ts, op, rid, f, data, packed, prev, hash FROM journal WHERE unit = ?1 AND writer = ?2 AND seq > ?3 ORDER BY seq")?
                .query_map(rusqlite::params![unit, me, from], |r| {
                    Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?, r.get(7)?, r.get(8)?, r.get(9)?))
                })?
                .collect()
        })?;
        let read: Vec<Option<Value>> = rows
            .into_iter()
            .map(|(w, seq, ts, op, rid, f, data, packed, prev, hash)| crate::apply::wire_row(unit.clone(), w, seq, ts, op, rid, f, &data, packed, prev, hash))
            .collect();
        if read.iter().any(Option::is_none) {
            return Err(invalid("unreadableEntries"));
        }
        let own: Vec<Value> = read.into_iter().flatten().collect();
        self.load_snapshot_as(snap, joining).await?;
        if !own.is_empty() {
            self.apply_entries(own).await?;
        }
        Ok(())
    }

    /// Whether this copy has anything of `unit` (rows, or progress).
    pub(crate) fn has_unit(&self, unit: &str) -> KResult<bool> {
        self.read(|c| {
            c.query_row("SELECT 1 FROM resources WHERE unit = ?1 UNION ALL SELECT 1 FROM journal_seen WHERE unit = ?1 LIMIT 1", [unit], |_| Ok(()))
                .optional()
                .map(|x| x.is_some())
        })
    }
}

/// The units of a whole set this copy writes: every unit it holds, one copy at one moment (§25.12 item 15). D896: also
/// one it has rows of and no entries yet — a book left standing at the top when the book it was in was deleted for
/// good, whose making is in that other unit. Only such a book (D897: made in a unit since purged); any other unit
/// with rows here has entries that come as usual. Stage 7 (D727): a shared unit's snapshots are its keeper's, in its own box.
pub fn set_units(c: &rusqlite::Connection) -> rusqlite::Result<Vec<String>> {
    c.prepare(
        "SELECT unit FROM unit_sync UNION SELECT DISTINCT r.unit FROM resources r WHERE r.unit IS NOT NULL AND r.tree IS NOT ?1 AND r.external_key IS NULL
           AND EXISTS (SELECT 1 FROM journal j JOIN purged p ON p.id = j.unit WHERE j.rid = r.unit AND j.op = 'create')
         EXCEPT SELECT unit FROM unit_members ORDER BY 1",
    )?
    .query_map([store::TREE_PLUGIN_STATE], |r| r.get(0))?
    .collect()
}

/// Builds a unit from a snapshot in the pipeline's transaction (stage 5 §9.3): nothing is journaled, nothing goes
/// into the history; the derived things are worked out again.
pub(crate) fn load(cx: &crate::pipeline::Tx<'_>, data: &Value) -> KResult<()> {
    use rusqlite::params;
    let c: &rusqlite::Connection = cx.tx;
    let mut snap: Snapshot = serde_json::from_value(data.clone()).map_err(|e| invalid_params(e.to_string()))?;
    let db = crate::pipeline::db_err;
    // What the snapshot holds replaces what this copy has of those resources, and what it says was permanently
    // deleted goes. Nothing else is taken away: a resource this copy counts in the unit but the snapshot's copy counted
    // in another (moved between units meanwhile) is that other unit's business, and its entries are taken already.
    // Joining, every unit is loaded (oldest snapshot first) and the later one wins. Otherwise (one unit taken later,
    // or started over) a resource this copy has in another unit stays as it is: that unit's entries made it so.
    let joining = data.get("joining").and_then(Value::as_bool) == Some(true);
    // D888 (§28): what this copy deleted for good, or the snapshot says was, does not come back from it — a copy that had
    // not seen the deletion yet wrote it. Made under it meanwhile on that copy, a row still comes (`settle` places it).
    {
        let mut gone: std::collections::BTreeSet<String> = snap.purged.iter().map(|(id, _)| id.clone()).collect();
        let mut q = c.prepare_cached("SELECT 1 FROM purged WHERE id = ?1").map_err(db)?;
        for id in snap.rows.iter().map(|r| &r.id).chain(snap.places.iter().map(|p| &p.0)) {
            if q.exists([id]).map_err(db)? {
                gone.insert(id.clone());
            }
        }
        if !gone.is_empty() {
            let rows_gone: Vec<String> = snap.rows.iter().filter(|r| gone.contains(&r.id)).map(|r| r.id.clone()).collect();
            snap.rows.retain(|r| !rows_gone.contains(&r.id));
            snap.heads.retain(|h| !rows_gone.contains(&h.0));
            snap.replaced.retain(|h| !rows_gone.contains(&h.0));
            snap.elsewhere.retain(|id| !rows_gone.contains(id));
            snap.places.retain(|p| !gone.contains(&p.0));
        }
    }
    // D891 (§28): a resource both this copy and the snapshot hold is taken whole from the side that has every entry
    // about it the other has; when neither does, this copy keeps its own and loads the units again later.
    let judge = Judge::new(c, &snap, data.get("placesOnly").and_then(Value::as_bool) == Some(true)).map_err(db)?;
    if data.get("placesOnly").and_then(Value::as_bool) == Some(true) {
        let moved = take_places(c, &snap.places, &judge)?;
        let mut notices = Vec::new();
        crate::apply::settle(c, &moved, &mut notices).map_err(db)?;
        for id in &moved {
            crate::units::replace_subtree(c, id).map_err(db)?;
        }
        *cx.journal.borrow_mut() = Default::default();
        return Ok(());
    }
    // Stage 7 (D727): a shared unit's members versions come first (what it holds is judged by them from now on).
    for (_, d, ts) in &snap.members {
        if let Some(m) = serde_json::from_str::<Value>(d).ok().and_then(|v| v.as_object().and_then(|o| onedesk_formats::share::read_members(o).ok())) {
            crate::members::take_version(c, &snap.unit, ts, &m).map_err(db)?;
        }
    }
    // Rows that keep some registers from another snapshot loaded before (joining).
    let mut mixed = std::collections::BTreeSet::new();
    // Rows standing in another unit that this copy has already: not skipped — the unit's entries the snapshot holds
    // may have changed them (a move of the root made at the same time as one in the other unit, §25.12 item 18) —
    // but merged register by register below.
    let mut present_elsewhere = std::collections::BTreeSet::new();
    for id in &snap.elsewhere {
        if c.query_row("SELECT 1 FROM resources WHERE id = ?1", [id], |_| Ok(())).optional().map_err(db)?.is_some() {
            present_elsewhere.insert(id.clone());
        }
    }
    if !joining {
        // The unit's root stands where its parent unit's entries put it (同-7): this snapshot knows that place only
        // as of when it was taken, so a newer place here stays (§25.12).
        let unit = snap.unit.clone();
        let local = store::get_any(c, &unit).map_err(db)?;
        if let Some(row) = snap.rows.iter_mut().find(|r| r.id == unit) {
            // The heads here: the row's, or kept for it before it came (`take_places`).
            let kept: Vec<(String, String, String, Option<String>)> = c
                .prepare_cached("SELECT resource_id, field, ts, value FROM field_heads WHERE resource_id = ?1 AND field = 'place' ORDER BY ts")
                .map_err(db)?
                .query_map([&unit], |x| Ok((x.get(0)?, x.get(1)?, x.get(2)?, x.get(3)?)))
                .map_err(db)?
                .collect::<Result<_, _>>()
                .map_err(db)?;
            let theirs_place: Vec<&String> = snap.heads.iter().filter(|h| h.0 == unit && h.1 == "place").map(|h| &h.2).collect();
            let differs = kept.iter().map(|h| &h.2).collect::<Vec<_>>() != theirs_place;
            let side = if kept.is_empty() { Side::Theirs } else { judge.side(c, &unit, differs, false).map_err(db)? };
            if side == Side::Unsure {
                judge.mark(c, &unit).map_err(db)?;
            }
            if side != Side::Theirs {
                match &local {
                    Some(l) => {
                        row.parent_id = l.parent_id.clone();
                        row.ord = l.ord.clone();
                    }
                    None => {
                        let want = kept.last().and_then(|h| h.3.as_deref()).and_then(|v| serde_json::from_str::<Value>(v).ok());
                        if let Some(w) = want {
                            row.parent_id = w.get("parent").and_then(Value::as_str).map(String::from);
                            if let Some(o) = w.get("ord").and_then(Value::as_str) {
                                row.ord = o.to_string();
                            }
                        }
                    }
                }
                snap.heads.retain(|h| !(h.0 == unit && h.1 == "place"));
                snap.heads.extend(kept);
            }
        }
    }
    // A row this copy has in another unit was moved between units: by this unit's entries (the snapshot holds the
    // move) or by the other's (this copy took it, the snapshot's copy had not). Register by register, like joining.
    let mut other_unit = present_elsewhere;
    if !joining {
        for r in &snap.rows {
            let here: Option<Option<String>> = c.query_row("SELECT unit FROM resources WHERE id = ?1", [&r.id], |x| x.get(0)).optional().map_err(db)?;
            if let Some(Some(u)) = here {
                if u != snap.unit {
                    other_unit.insert(r.id.clone());
                }
            }
        }
    }
    {
        // Joining, a resource another snapshot held already, or one moved between units: D891 — the side that has
        // every entry about it the other has, whole (a register by register mix of two copies' moments is neither:
        // it keeps heads one side replaced, or drops ones neither replaced).
        for row in snap.rows.iter_mut().filter(|r| joining || other_unit.contains(&r.id)) {
            let Some(local) = store::get_any(c, &row.id).map_err(db)? else { continue };
            let differs = {
                let mut a: Vec<(String, String)> = c
                    .prepare_cached("SELECT field, ts FROM field_heads WHERE resource_id = ?1")
                    .map_err(db)?
                    .query_map([&row.id], |x| Ok((x.get(0)?, x.get(1)?)))
                    .map_err(db)?
                    .collect::<Result<_, _>>()
                    .map_err(db)?;
                let mut b: Vec<(String, String)> = snap.heads.iter().filter(|h| h.0 == row.id).map(|h| (h.1.clone(), h.2.clone())).collect();
                a.sort();
                b.sort();
                a != b || local.deleted_at != row.deleted_at || local.parent_id != row.parent_id
            };
            let side = judge.side(c, &row.id, differs, false).map_err(db)?;
            if side == Side::Theirs {
                continue;
            }
            if side == Side::Unsure {
                judge.mark(c, &row.id).map_err(db)?;
            }
            let here: Vec<(String, String, String, Option<String>)> = c
                .prepare_cached("SELECT resource_id, field, ts, value FROM field_heads WHERE resource_id = ?1")
                .map_err(db)?
                .query_map([&row.id], |x| Ok((x.get(0)?, x.get(1)?, x.get(2)?, x.get(3)?)))
                .map_err(db)?
                .collect::<Result<_, _>>()
                .map_err(db)?;
            row.parent_id = local.parent_id.clone();
            row.ord = local.ord.clone();
            for (f, v) in crate::journal::registers(&local) {
                crate::apply::put(row, &f, &v);
            }
            mixed.insert(row.id.clone());
            snap.heads.retain(|h| h.0 != row.id);
            snap.heads.extend(here);
        }
    }
    // D894 (§28.1): a row kept whole as this copy has it knows the unit's entries after the snapshot, which are taken
    // again from the box: each write of them that is not one of its heads now was replaced here (maybe by a write in
    // another unit, after the row moved), and stays replaced when it comes again — the copy had it, so nothing noted
    // that. What it noted as replaced before it arrived stays noted too.
    // D903 (§28.1): so does a row the snapshot does not hold at all (made after it, maybe moved on to another unit since):
    // it stays here as it is, and the unit's entries about it after the snapshot come again too.
    let mut kept_rows = mixed.clone();
    {
        let held: std::collections::BTreeSet<&str> = snap.rows.iter().map(|r| r.id.as_str()).chain(snap.purged.iter().map(|(id, _)| id.as_str())).collect();
        let touched: Vec<String> = c
            .prepare_cached("SELECT DISTINCT j.rid FROM journal j JOIN resources r ON r.id = j.rid WHERE j.unit = ?1")
            .map_err(db)?
            .query_map([&snap.unit], |x| x.get(0))
            .map_err(db)?
            .collect::<Result<_, _>>()
            .map_err(db)?;
        kept_rows.extend(touched.into_iter().filter(|id| !held.contains(id.as_str())));
    }
    let mut still_replaced: Vec<(String, String, String)> = Vec::new();
    for id in &kept_rows {
        let noted: Vec<(String, String, String)> = c
            .prepare_cached("SELECT resource_id, field, ts FROM field_replaced WHERE resource_id = ?1")
            .map_err(db)?
            .query_map([id], |x| Ok((x.get(0)?, x.get(1)?, x.get(2)?)))
            .map_err(db)?
            .collect::<Result<_, _>>()
            .map_err(db)?;
        still_replaced.extend(noted);
        let again: Vec<(String, i64, String, String, Vec<u8>, bool)> = c
            .prepare_cached("SELECT writer, seq, op, ts, data, packed FROM journal WHERE unit = ?1 AND rid = ?2")
            .map_err(db)?
            .query_map(params![snap.unit, id], |x| Ok((x.get(0)?, x.get(1)?, x.get(2)?, x.get(3)?, x.get(4)?, x.get(5)?)))
            .map_err(db)?
            .collect::<Result<_, _>>()
            .map_err(db)?;
        for (w, seq, op, ts, data, packed) in again {
            if snap.vector.get(&w).is_some_and(|n| *n >= seq) {
                continue;
            }
            let fields: Vec<String> = match op.as_str() {
                "set" => onedesk_formats::journal::unpack(&data, packed)
                    .ok()
                    .and_then(|t| serde_json::from_str::<Value>(&t).ok())
                    .and_then(|b| b.get("fields").and_then(Value::as_object).map(|m| m.keys().cloned().collect()))
                    .unwrap_or_default(),
                "place" | "in" => vec!["place".into()],
                "delete" | "undelete" => vec!["deleted".into()],
                _ => vec![],
            };
            for f in fields {
                let head = c
                    .prepare_cached("SELECT 1 FROM field_heads WHERE resource_id = ?1 AND field = ?2 AND ts = ?3")
                    .map_err(db)?
                    .exists(params![id, f, ts])
                    .map_err(db)?;
                if !head {
                    still_replaced.push((id.clone(), f, ts.clone()));
                }
            }
        }
    }
    let mut old: Vec<String> = snap.rows.iter().map(|r| r.id.clone()).collect();
    old.extend(snap.purged.iter().map(|(id, _)| id.clone()));
    for id in &old {
        for sql in ["DELETE FROM field_heads WHERE resource_id = ?1", "DELETE FROM field_replaced WHERE resource_id = ?1", "DELETE FROM search WHERE rowid = (SELECT rowid FROM resources WHERE id = ?1)", "DELETE FROM resources WHERE id = ?1"] {
            c.execute(sql, [id]).map_err(db)?;
        }
    }
    for (id, f, ts) in &still_replaced {
        c.execute("INSERT OR IGNORE INTO field_replaced (resource_id, field, ts) VALUES (?1, ?2, ?3)", params![id, f, ts]).map_err(db)?;
    }
    c.execute("DELETE FROM aux_log WHERE unit = ?1", [&snap.unit]).map_err(db)?;
    // The entries after the snapshot are taken again (this copy's own are put on it again by `restart_unit`).
    let kept: Vec<(String, i64)> = snap.vector.iter().map(|(w, n)| (w.clone(), *n)).collect();
    c.execute("DELETE FROM journal WHERE unit = ?1 AND writer NOT IN (SELECT value FROM json_each(?2))", params![snap.unit, serde_json::to_string(&snap.vector.keys().collect::<Vec<_>>()).unwrap_or_default()]).map_err(db)?;
    for (w, n) in &kept {
        c.execute("DELETE FROM journal WHERE unit = ?1 AND writer = ?2 AND seq > ?3", params![snap.unit, w, n]).map_err(db)?;
    }
    c.execute("DELETE FROM journal_seen WHERE unit = ?1", [&snap.unit]).map_err(db)?;
    // Parents first, so each row's unit is worked out from where it is.
    let mut rows = snap.rows.clone();
    let ids: std::collections::BTreeSet<String> = rows.iter().map(|r| r.id.clone()).collect();
    let mut ordered = Vec::new();
    let mut placed: std::collections::BTreeSet<String> = Default::default();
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
    for (id, f, ts, v) in &snap.heads {
        c.execute("INSERT OR REPLACE INTO field_heads (resource_id, field, ts, value) VALUES (?1, ?2, ?3, ?4)", params![id, f, ts, v]).map_err(db)?;
    }
    for (id, f, ts) in &snap.replaced {
        c.execute("INSERT OR IGNORE INTO field_replaced (resource_id, field, ts) VALUES (?1, ?2, ?3)", params![id, f, ts]).map_err(db)?;
    }
    for (id, ts) in &snap.purged {
        c.execute("INSERT INTO purged (id, ts, unit) VALUES (?1, ?2, ?3) ON CONFLICT(id) DO UPDATE SET ts = excluded.ts WHERE excluded.ts < purged.ts", params![id, ts, snap.unit])
            .map_err(db)?;
    }
    let moved = take_places(c, &snap.places, &judge)?;
    // §25.12: these rows hold what the other units' entries did to them as far as the snapshot's copy had them; the
    // ones this copy has not taken yet are not put on them again when they come.
    c.execute("DELETE FROM snapshot_cover WHERE unit = ?1", [&snap.unit]).map_err(db)?;
    for (other, writers) in &snap.cover {
        for (w, n) in writers {
            let here: i64 = c.query_row("SELECT COALESCE(MAX(upto), 0) FROM journal_seen WHERE unit = ?1 AND writer = ?2", params![other, w], |r| r.get(0)).map_err(db)?;
            if *n > here {
                c.execute("INSERT INTO snapshot_cover (unit, other, writer, upto) VALUES (?1, ?2, ?3, ?4)", params![snap.unit, other, w, n]).map_err(db)?;
            }
        }
    }
    for r in &ordered {
        if !mixed.contains(&r.id) {
            c.execute("DELETE FROM snapshot_rows WHERE resource_id = ?1", [&r.id]).map_err(db)?;
        }
        c.execute("INSERT OR IGNORE INTO snapshot_rows (resource_id, unit) VALUES (?1, ?2)", params![r.id, snap.unit]).map_err(db)?;
    }
    crate::apply::forget_cover(c).map_err(db)?;
    // Which unit each resource is in comes from where it stands (a resource another snapshot holds too was moved
    // between units: the newer snapshot, loaded later, wins — §25.12).
    let everyone: Vec<String> = c.prepare("SELECT id FROM resources WHERE tree IS NOT ?1 AND external_key IS NULL").map_err(db)?
        .query_map([store::TREE_PLUGIN_STATE], |r| r.get(0)).map_err(db)?.collect::<Result<_, _>>().map_err(db)?;
    for id in &everyone {
        let u = crate::units::unit_of(c, id).map_err(db)?;
        c.execute("UPDATE resources SET unit = ?2 WHERE id = ?1 AND unit IS NOT ?2", params![id, u]).map_err(db)?;
    }
    for (ts, what, rid, data) in &snap.aux {
        let data: Value = serde_json::from_str(data).unwrap_or(Value::Null);
        crate::apply::replay_aux(cx, &snap.unit, ts, rid.as_deref(), what, data)?;
    }
    for (w, n) in &snap.vector {
        let tail = snap.tails.get(w).cloned().unwrap_or_default();
        c.execute("INSERT OR REPLACE INTO journal_seen (unit, writer, upto, tail) VALUES (?1, ?2, ?3, ?4)", params![snap.unit, w, n, tail]).map_err(db)?;
    }
    // The derived: the trash, where each page actually is, the conflict proposals, the references.
    let mut all: std::collections::BTreeSet<String> = ordered.iter().map(|r| r.id.clone()).collect();
    all.extend(moved);
    for id in &all {
        crate::journal::derive_deleted(c, id).map_err(db)?;
    }
    let mut notices = Vec::new();
    crate::apply::settle(c, &all, &mut notices).map_err(db)?;
    for (id, f, _, _) in &snap.heads {
        crate::conflicts::refresh(c, id, f, cx.at).map_err(db)?;
    }
    for r in &ordered {
        if let Some(now) = store::get_any(c, &r.id).map_err(db)? {
            cx.refs_after(&now, None)?;
            // D823: rows elsewhere whose package said they point here.
            cx.wake_links(&now)?;
        }
    }
    // The snapshot's own writes are no entries of this copy's.
    *cx.journal.borrow_mut() = Default::default();
    Ok(())
}

/// How far a side has taken each writer of each unit: `(unit, writer) → entry`.
type Knows = BTreeMap<(String, String), i64>;

/// D891 (stage 5 §28): which side of a resource both this copy and a snapshot hold is taken.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Side {
    /// The snapshot's copy had every entry of it this copy has: its side, whole.
    Theirs,
    /// This copy has every entry of it the snapshot's copy had (what it lacks it still takes from the box): its own.
    Mine,
    /// Each has entries the other lacks, and this copy will not take the snapshot's again: its own for now, and the
    /// units are loaded again from a whole set written later (`sync.rejoinAfter`).
    Unsure,
}

/// What decides [`Side`] for one snapshot being loaded.
pub(crate) struct Judge {
    /// How far the snapshot's copy had taken every unit: its `vector` and its `cover`.
    knows: Knows,
    pub(crate) unit: String,
    ts: String,
    writer: String,
    me: String,
    /// Its roots' places only, the unit itself in already.
    pub(crate) loaded: bool,
}

impl Judge {
    pub(crate) fn new(c: &rusqlite::Connection, snap: &Snapshot, loaded: bool) -> rusqlite::Result<Self> {
        let mut knows = Knows::new();
        for (w, n) in &snap.vector {
            knows.insert((snap.unit.clone(), w.clone()), *n);
        }
        for (u, ws) in &snap.cover {
            for (w, n) in ws {
                knows.insert((u.clone(), w.clone()), *n);
            }
        }
        let me: String = c.query_row("SELECT value FROM meta WHERE key = 'journal.writer'", [], |r| r.get(0)).optional()?.unwrap_or_default();
        Ok(Judge { knows, unit: snap.unit.clone(), ts: snap.ts.clone(), writer: snap.writer.clone(), me, loaded })
    }

    fn theirs(&self, k: &(String, String)) -> i64 {
        self.knows.get(k).copied().unwrap_or(0)
    }

    /// The side of resource `id` (this copy has it, or kept heads for it). `differs`: the two sides' heads for it are
    /// not the same (when they are, either is the same). `loaded`: the snapshot's own unit is in already (its roots'
    /// places, taken after every unit of a set): what that unit's entries did, this copy holds now only as it is here.
    pub(crate) fn side(&self, c: &rusqlite::Connection, id: &str, differs: bool, loaded: bool) -> rusqlite::Result<Side> {
        if !differs {
            return Ok(Side::Theirs);
        }
        // Kept as neither side's before, and this snapshot was written after that: it is taken for it.
        let unsure: Option<String> = c.prepare_cached("SELECT value FROM meta WHERE key = 'sync.unsure:' || ?1")?.query_row([id], |r| r.get(0)).optional()?;
        if unsure.is_some_and(|u| format!("{}-{}", self.ts, self.writer) > u) {
            return Ok(Side::Theirs);
        }
        // What this copy has taken: every other writer's entries of every unit (from the box or with the snapshots it
        // loaded); and, of its own, the entries about this resource — they stay in its journal.
        let mut mine = Knows::new();
        let mut put = |u: String, w: String, n: i64| {
            let e = mine.entry((u, w)).or_insert(0);
            *e = (*e).max(n);
        };
        let rows: Vec<(String, String, i64)> = c
            .prepare_cached(
                "SELECT unit, writer, upto FROM journal_seen WHERE writer != ?2
                 UNION ALL SELECT other, writer, upto FROM snapshot_cover WHERE writer != ?2 AND unit IN (SELECT unit FROM snapshot_rows WHERE resource_id = ?1)
                 UNION ALL SELECT unit, writer, MAX(seq) FROM journal WHERE rid = ?1 GROUP BY unit, writer",
            )?
            .query_map(rusqlite::params![id, self.me], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .collect::<Result<_, _>>()?;
        for (u, w, n) in rows {
            put(u, w, n);
        }
        // This copy's own entries of the snapshot's unit are put on it again after it is loaded.
        let ahead_here = mine.iter().any(|(k, n)| !(k.0 == self.unit && k.1 == self.me) && *n > self.theirs(k));
        if !ahead_here {
            return Ok(Side::Theirs);
        }
        // Each has what the other lacks. Its own unit's entries the snapshot had and this copy lacks are not taken again
        // once it is loaded (the copy goes on from its vector): kept as it is here, they would be lost. Its unit in
        // already, the snapshot's heads are not this copy's: what made the difference cannot be told.
        if loaded {
            return Ok(Side::Unsure);
        }
        let lost = self.knows.iter().any(|(k, n)| k.0 == self.unit && k.1 != self.me && *n > mine.get(k).copied().unwrap_or(0));
        // Anything else the snapshot had and this copy lacks it still takes from the box.
        Ok(if lost { Side::Unsure } else { Side::Mine })
    }

    /// Notes that this copy is to load the units again from a whole set written after this snapshot (D891), and that
    /// resource `id` here is neither side's: what this copy counts as taken overstates what that row holds, so a
    /// snapshot written after this point is taken for it whole (`side`).
    pub(crate) fn mark(&self, c: &rusqlite::Connection, id: &str) -> rusqlite::Result<()> {
        // `-~` sorts after every writer's name: only a set written later than this snapshot qualifies.
        let after = format!("{}-~", self.ts);
        c.execute(
            "INSERT INTO meta (key, value) VALUES ('sync.rejoinAfter', ?1) ON CONFLICT(key) DO UPDATE SET value = max(value, excluded.value)",
            [&after],
        )?;
        c.execute(
            "INSERT INTO meta (key, value) VALUES ('sync.unsure:' || ?1, ?2) ON CONFLICT(key) DO UPDATE SET value = max(value, excluded.value)",
            [id, &after],
        )?;
        Ok(())
    }
}

/// The places a snapshot holds for the roots of other units placed in its unit: each one replaces the root's place
/// here when its newest head is newer than the newest here (the root's own snapshot may know an older place).
/// Returns the roots whose place changed.
fn take_places(c: &rusqlite::Connection, places: &[RootPlace], judge: &Judge) -> KResult<std::collections::BTreeSet<String>> {
    use rusqlite::params;
    let db = crate::pipeline::db_err;
    let mut moved = std::collections::BTreeSet::new();
    for (id, parent, ord, heads) in places {
        let here_row = c.query_row("SELECT 1 FROM resources WHERE id = ?1", [id], |_| Ok(())).optional().map_err(db)?.is_some();
        let here: Option<String> = c.query_row("SELECT MAX(ts) FROM field_heads WHERE resource_id = ?1 AND field = 'place'", [id], |r| r.get(0)).map_err(db)?;
        // D891: the place the side with every entry about the root has (none here yet: the snapshot's).
        let mine: Vec<String> = c.prepare_cached("SELECT ts FROM field_heads WHERE resource_id = ?1 AND field = 'place' ORDER BY ts").map_err(db)?.query_map([id], |r| r.get(0)).map_err(db)?.collect::<Result<_, _>>().map_err(db)?;
        let mut theirs_ts: Vec<String> = heads.iter().map(|h| h.0.clone()).collect();
        theirs_ts.sort();
        let side = if here.is_none() && !here_row { Side::Theirs } else { judge.side(c, id, mine != theirs_ts, judge.loaded).map_err(db)? };
        if side == Side::Unsure {
            judge.mark(c, id).map_err(db)?;
        }
        if side != Side::Theirs {
            continue;
        }
        // D892: the place as this snapshot knew it — an `in` of the root's own unit it had already does not put its
        // place beside it again (`apply::place_known`).
        c.execute("INSERT OR IGNORE INTO snapshot_rows (resource_id, unit) VALUES (?1, 'place:' || ?2)", params![id, judge.unit]).map_err(db)?;
        c.execute("DELETE FROM field_heads WHERE resource_id = ?1 AND field = 'place'", [id]).map_err(db)?;
        // Not here yet (its unit comes later, from its entries): the place waits for it — the heads are kept, and
        // where it is put once made follows its newest place (`settle`).
        for (ts, v) in heads {
            let v = v.clone().or_else(|| (!here_row).then(|| serde_json::json!({ "parent": parent, "ord": ord }).to_string()));
            c.execute("INSERT INTO field_heads (resource_id, field, ts, value) VALUES (?1, 'place', ?2, ?3)", params![id, ts, v]).map_err(db)?;
        }
        if here_row {
            c.execute("UPDATE resources SET parent_id = ?2, ord = ?3 WHERE id = ?1", params![id, parent, ord]).map_err(db)?;
            moved.insert(id.clone());
        }
    }
    Ok(moved)
}
