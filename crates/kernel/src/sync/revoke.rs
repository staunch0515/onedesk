//! Stage 5 §10.2 (身-12, 同-27): a revoked device. Its time is its own clock's, so "from when" cannot stop it from
//! writing things dated before; what counts is how far the other copies had its chains when they learnt of it — like a
//! stopped cheque: "nothing after number so-and-so". The first copy that learns of the revocation writes that cutoff
//! as a side record of the workspace (`aux cutoff`: device, and for each of its writers how far in each unit) and gives
//! every unit a new book key that only the devices left get. Every copy takes the revoked device's entries up to the
//! earliest cutoff record and none after; until a cutoff has arrived, none at all.
//!
//! (Stage 5 design §2 item 3 put the cutoff into the revocation note itself. A revocation is the person's; the numbers
//! are each workspace's and each book's, so they are written into the workspace — §25.5.)

use std::collections::BTreeMap;

use onedesk_formats::identity::compact;
use rusqlite::types::Value as V;
use serde_json::{json, Value};

use super::BoxStore;
use crate::kernel::Inner;
use crate::util::*;

/// A writer's cutoff: unit → the last number taken.
pub type Cutoff = BTreeMap<String, i64>;

/// Whether a cutoff record names some of writer `w`'s entries (a copy that had none of them says nothing about it).
/// One cutoff record: the device it is about, and writer → cutoff.
type CutoffRecord = (String, BTreeMap<String, Cutoff>);

fn names(writers: &BTreeMap<String, Cutoff>, w: &str) -> bool {
    writers.get(w).is_some_and(|c| c.values().any(|n| *n > 0))
}

impl Inner {
    /// The devices of the owner that are revoked (compact ids).
    pub(crate) fn revoked_devices(&self) -> Vec<String> {
        let Some(p) = self.person() else { return vec![] };
        p.revoked.values().filter(|(r, _)| r.target == "device").map(|(r, _)| compact(&r.id)).collect()
    }

    /// Every cutoff record, earliest first: (device, writer → cutoff); and how many did not read.
    fn cutoff_records(&self) -> KResult<(Vec<CutoffRecord>, usize)> {
        let rows: Vec<String> = self.read(|c| c.prepare("SELECT data FROM aux_log WHERE what = 'cutoff' ORDER BY ts")?.query_map([], |r| r.get(0))?.collect())?;
        let mut out = Vec::new();
        let mut bad = 0;
        for d in rows {
            let v = serde_json::from_str::<Value>(&d).ok();
            match v.as_ref().and_then(|v| Some((compact(v["device"].as_str()?), serde_json::from_value(v["writers"].clone()).ok()?))) {
                Some(x) => out.push(x),
                None => bad += 1,
            }
        }
        Ok((out, bad))
    }

    /// Whether a device is revoked that no cutoff record here is of yet.
    pub(crate) fn revocation_unrecorded(&self) -> KResult<bool> {
        let revoked = self.revoked_devices();
        if revoked.is_empty() {
            return Ok(false);
        }
        let (records, _) = self.cutoff_records()?;
        Ok(revoked.iter().any(|d| !records.iter().any(|(x, _)| x == d)))
    }

    /// What a round does before it sends (stage 5 §10.2): for every revoked device without a cutoff, write one and
    /// give every unit a new key; for a writer of it this copy has entries of and no record names (the copies that
    /// wrote them had none of it), note how far this copy has it (§25.14 item 4); then note on each of its writers
    /// the cutoff that holds (the earliest record that names it; none: nothing of it).
    pub(crate) async fn handle_revocations(&self, store: &dyn BoxStore, me: &str, r: &mut super::round::Round) -> KResult<usize> {
        let revoked = self.revoked_devices();
        if revoked.is_empty() {
            return Ok(0);
        }
        let peers: Vec<(String, String)> = self.read(|c| c.prepare("SELECT writer, device FROM peers")?.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect())?;
        let (mut records, bad) = self.cutoff_records()?;
        if bad > 0 {
            r.notice("badCutoff", json!({ "count": bad }));
        }
        let how_far = |w: &str| -> KResult<Cutoff> { self.read(|c| c.prepare("SELECT unit, upto FROM journal_seen WHERE writer = ?1")?.query_map([w], |r| Ok((r.get(0)?, r.get(1)?)))?.collect()) };
        let mut rotated = 0;
        for d in &revoked {
            if records.iter().any(|(dev, _)| dev == d) {
                let mut writers: BTreeMap<String, Cutoff> = BTreeMap::new();
                for (w, dev) in &peers {
                    if compact(dev) != *d || records.iter().any(|(x, ws)| x == d && names(ws, w)) {
                        continue;
                    }
                    let had = how_far(w)?;
                    if had.values().any(|n| *n > 0) {
                        writers.insert(w.clone(), had);
                    }
                }
                if !writers.is_empty() {
                    self.execute(crate::pipeline::Actor::Sync, crate::pipeline::Command::SyncAux { what: "cutoff".into(), data: json!({ "device": d, "writers": writers }) }).await?;
                    records.push((d.clone(), writers));
                }
                continue;
            }
            // How far this copy has each of its writers, in each unit.
            let mut writers: BTreeMap<String, Cutoff> = BTreeMap::new();
            for (w, _) in peers.iter().filter(|(_, dev)| compact(dev) == *d) {
                writers.insert(w.clone(), how_far(w)?);
            }
            self.execute(crate::pipeline::Actor::Sync, crate::pipeline::Command::SyncAux { what: "cutoff".into(), data: json!({ "device": d, "writers": writers }) }).await?;
            records.push((d.clone(), writers));
            // New keys that only the devices left get (同-27).
            let units: Vec<String> = self.read(|c| c.prepare("SELECT DISTINCT unit FROM unit_keys")?.query_map([], |r| r.get(0))?.collect())?;
            for unit in units {
                if let Some((_, key)) = self.current_key(&unit)? {
                    let next = key.next();
                    self.keep_unit_key(&unit, me, &next).await?;
                    self.issue_keys(store, &unit, me, &next).await?;
                    rotated += 1;
                }
            }
        }
        // The cutoff that holds for each writer of a revoked device: the earliest record's that names it.
        let mut st = Vec::new();
        for (w, dev) in &peers {
            let d = compact(dev);
            if !revoked.contains(&d) {
                continue;
            }
            let held = records.iter().any(|(x, _)| *x == d).then(|| records.iter().find(|(x, ws)| *x == d && names(ws, w)).and_then(|(_, ws)| ws.get(w).cloned()).unwrap_or_default());
            if let Some(c) = held {
                st.push(("UPDATE peers SET cutoff = ?2 WHERE writer = ?1".to_string(), vec![V::Text(w.clone()), V::Text(serde_json::to_string(&c).map_err(internal)?)]));
            }
        }
        self.sync_local(st).await?;
        Ok(rotated)
    }

    /// How far entries of writer `w` in `unit` may be taken: `None` no limit; `Some(n)` up to `n` (0: none — a
    /// revoked device whose cutoff has not arrived yet).
    pub(crate) fn take_limit(&self, w: &str, unit: &str, device: &str) -> KResult<Option<i64>> {
        let cutoff: Option<Option<String>> = self.read(|c| {
            rusqlite::OptionalExtension::optional(c.query_row("SELECT cutoff FROM peers WHERE writer = ?1", [w], |r| r.get(0)))
        })?;
        if let Some(Some(c)) = cutoff {
            let c: Cutoff = serde_json::from_str(&c).unwrap_or_default();
            return Ok(Some(c.get(unit).copied().unwrap_or(0)));
        }
        if self.revoked_devices().contains(&compact(device)) {
            return Ok(Some(0));
        }
        Ok(None)
    }
}
