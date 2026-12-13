//! Stage 5 §9.2, §10 (同-25, 同-26): snapshots when enough has piled up, and cleaning what every copy has.
//!
//! - A unit gets a new snapshot when 500 entries or 2 MB came after the newest one this copy knows of, or 30 days
//!   passed with changes — written by the copy that wrote the unit's newest entry (two writing one is no harm).
//! - Only the two newest snapshots of a unit stay; an older one is removed by the copy that wrote it.
//! - A segment goes when a snapshot covers it and every known copy has taken it; only its writer removes it (a
//!   revoked or departed writer's, any copy). The same rule cleans this copy's journal.
//! - Known copies: the writers seen in the box whose last tips are not older than the box's `awayDays` (90 by
//!   default), and this one. A copy away longer no longer holds anything back; when it comes back it starts the units
//!   it is behind on from their snapshots (§10.3, `restart_unit`).

use std::collections::BTreeMap;

use onedesk_formats::boxfile;
use onedesk_formats::identity::compact;
use rusqlite::types::Value as V;
use rusqlite::OptionalExtension;
use serde_json::Value;

use super::snapshot::KEEP;
use super::BoxStore;
use crate::kernel::Inner;
use crate::util::*;

const SNAP_ENTRIES: i64 = 500;
const SNAP_BYTES: i64 = 2 * 1024 * 1024;
const SNAP_DAYS_MS: i64 = 30 * 24 * 3600 * 1000;
const DAY_MS: i64 = 24 * 3600 * 1000;
pub const DEFAULT_AWAY_DAYS: i64 = 90;

impl Inner {
    /// Marks the copies not seen for `away_days` as away (and those seen again as back).
    pub(crate) async fn mark_away(&self, away_days: i64) -> KResult<()> {
        let cut = now_ms() - away_days * DAY_MS;
        self.sync_local(vec![
            ("UPDATE peers SET away = 1 WHERE last_tips < ?1".into(), vec![V::Integer(cut)]),
            ("UPDATE peers SET away = 0 WHERE last_tips >= ?1".into(), vec![V::Integer(cut)]),
        ])
        .await
    }

    /// The writers of the copies that count (not away), with this one.
    fn known_writers(&self, me: &str) -> KResult<Vec<String>> {
        let mut v: Vec<String> = self.read(|c| c.prepare("SELECT writer FROM peers WHERE away = 0 AND cutoff IS NULL")?.query_map([], |r| r.get(0))?.collect())?;
        v.push(me.into());
        Ok(v)
    }

    /// Whether a device of the owner that counts (not revoked, made within `away_days`) has not shown itself in the box
    /// yet — on a cloud drive its files may come late (§10.1: the known devices are the identity card's). Nothing of
    /// anyone's is cleaned until it has.
    fn unseen_device(&self, away_days: i64) -> KResult<bool> {
        let Some(p) = self.person() else { return Ok(false) };
        let me = self.sealer(None, "sync")?.device_id;
        let seen: Vec<String> = self.read(|c| c.prepare("SELECT device FROM peers")?.query_map([], |r| r.get(0))?.collect())?;
        let seen: std::collections::BTreeSet<String> = seen.iter().map(|d| compact(d)).collect();
        let cut = now_ms() - away_days * DAY_MS;
        Ok(p.devices.values().any(|(d, _)| {
            p.revoked_at("device", &d.device).is_none() && compact(&d.device) != compact(&me) && !seen.contains(&compact(&d.device)) && d.issued.max(d.since) >= cut
        }))
    }

    /// How far every known copy has every writer of `unit`: the smallest, per writer.
    fn everyone_has(&self, unit: &str, me: &str, unseen: bool) -> KResult<BTreeMap<String, i64>> {
        let known = self.known_writers(me)?;
        let mine = self.vector_of(unit)?;
        let mut out = mine.clone();
        if unseen {
            out.values_mut().for_each(|n| *n = 0);
            return Ok(out);
        }
        for k in known.iter().filter(|k| k.as_str() != me) {
            let theirs: BTreeMap<String, i64> =
                self.read(|c| c.prepare("SELECT of_writer, upto FROM peer_seen WHERE writer = ?1 AND unit = ?2")?.query_map([k, unit], |r| Ok((r.get(0)?, r.get(1)?)))?.collect())?;
            for (w, n) in out.iter_mut() {
                *n = (*n).min(theirs.get(w).copied().unwrap_or(0));
            }
        }
        Ok(out)
    }
}

impl Inner {
    /// What a round does after taking and giving (stage 5 §9.2, §10): marks departed copies, writes snapshots that
    /// are due, removes what every copy has and the snapshots beyond the newest two. Returns `(snapshots written,
    /// files removed, journal entries cleaned)`.
    pub(crate) async fn maintain(&self, store: &dyn BoxStore, me: &str, away_days: i64) -> KResult<(usize, usize, usize)> {
        // D887 (§28): joined from snapshots written before the update: loaded again once a whole set after it is there.
        self.rejoin_if_due(store).await?;
        self.mark_away(away_days).await?;
        // A round uses it to know whether this copy may have been counted as gone.
        self.sync_local(vec![(
            "INSERT INTO meta (key, value) VALUES ('sync.awayDays', ?1) ON CONFLICT(key) DO UPDATE SET value = excluded.value".into(),
            vec![V::Text(away_days.to_string())],
        )])
        .await?;
        let units: Vec<String> = self.read(|c| c.prepare("SELECT unit FROM unit_sync")?.query_map([], |r| r.get(0))?.collect())?;
        let (mut snaps, mut removed, mut cleaned) = (0, 0, 0);
        let unseen = self.unseen_device(away_days)?;
        // The newest snapshot of each unit in the box and how far it goes (its writer says so in its `seen`, or it is
        // ours): every copy's `seen` (and the snapshot it knows of) is read again, and this copy's written. One unit
        // due is enough for a whole set (§9.2, §25.12 item 15).
        let mut due = false;
        for unit in &units {
            let mut r = super::round::Round::default();
            self.write_seen(store, me, unit, &mut r).await?;
            let covered = self.snapshot_vector(store, unit).await?;
            due = due || self.snapshot_due(unit, me, covered.as_ref())?;
        }
        // D887 (§28): snapshots written before it lack the rows their unit's entries changed elsewhere; a copy joining
        // from them could miss such a change. Once after the update, this copy writes a whole set anew.
        let renewed = self.sync_state.as_before_d887.load(std::sync::atomic::Ordering::SeqCst) || self.read(|c| c.query_row("SELECT 1 FROM meta WHERE key = 'sync.snapElsewhere'", [], |_| Ok(())).optional())?.is_some();
        due = due || (!renewed && !units.is_empty());
        // D891 (§28): another copy waits for a whole set written after a point it named; written once for it.
        let wanted: Option<String> = self.read(|c| c.query_row("SELECT value FROM meta WHERE key = 'sync.setWanted'", [], |r| r.get(0)).optional())?;
        let served: Option<String> = self.read(|c| c.query_row("SELECT value FROM meta WHERE key = 'sync.setServed'", [], |r| r.get(0)).optional())?;
        let wanted = wanted.filter(|w| served.as_ref().is_none_or(|s| w > s));
        due = due || (wanted.is_some() && !units.is_empty());
        // Waiting to load the units again itself: what it holds is not settled, and is no set for others to join from.
        let unsettled = self.read(|c| c.query_row("SELECT 1 FROM meta WHERE key = 'sync.rejoinAfter'", [], |_| Ok(())).optional())?.is_some();
        if due && !unsettled {
            snaps = self.write_snapshot_set_after(store, wanted.as_deref()).await?;
            if let (Some(w), true) = (&wanted, snaps > 0) {
                self.sync_local(vec![(
                    "INSERT INTO meta (key, value) VALUES ('sync.setServed', ?1) ON CONFLICT(key) DO UPDATE SET value = excluded.value".into(),
                    vec![V::Text(w.clone())],
                )])
                .await?;
            }
            if !renewed && snaps > 0 {
                self.sync_local(vec![("INSERT INTO meta (key, value) VALUES ('sync.snapElsewhere', '1') ON CONFLICT(key) DO NOTHING".into(), vec![])]).await?;
            }
            for unit in &units {
                let mut r = super::round::Round::default();
                self.write_seen(store, me, unit, &mut r).await?;
            }
        }
        // A copy whose tips did not open in the last round may still need anything: nothing is removed until they do
        // (§25.14 item 4). It is not counted as gone either way.
        let unread: i64 = self.read(|c| c.query_row("SELECT value FROM meta WHERE key = 'sync.unreadTips'", [], |r| r.get::<_, String>(0)).optional())?.and_then(|v| v.parse().ok()).unwrap_or(0);
        if unread > 0 {
            return Ok((snaps, removed, cleaned));
        }
        for unit in units {
            let Some((_, vector)) = self.snapshot_vector(store, &unit).await? else { continue };
            let everyone = self.everyone_has(&unit, me, unseen)?;
            // Segments every known copy has taken and a snapshot covers.
            let away: Vec<String> = self.read(|c| c.prepare("SELECT writer FROM peers WHERE away = 1 OR cutoff IS NOT NULL")?.query_map([], |r| r.get(0))?.collect())?;
            for name in store.list(&format!("{unit}/log/")).await? {
                let Some((_, to)) = boxfile::segment_range(&name) else { continue };
                let writer = name.split('/').nth(2).unwrap_or_default().to_string();
                if writer != me && !away.contains(&writer) {
                    continue;
                }
                let done = vector.get(&writer).is_some_and(|n| *n >= to) && everyone.get(&writer).is_some_and(|n| *n >= to);
                if done {
                    store.remove(&name).await?;
                    removed += 1;
                }
            }
            // This copy's journal: the same rule.
            let mut st = Vec::new();
            for (w, n) in &everyone {
                let upto = (*n).min(vector.get(w).copied().unwrap_or(0));
                if upto > 0 {
                    st.push(("DELETE FROM journal WHERE unit = ?1 AND writer = ?2 AND seq <= ?3".to_string(), vec![V::Text(unit.clone()), V::Text(w.clone()), V::Integer(upto)]));
                }
            }
            if !st.is_empty() {
                let before: i64 = self.read(|c| c.query_row("SELECT count(*) FROM journal WHERE unit = ?1", [&unit], |r| r.get(0)))?;
                self.sync_local(st).await?;
                let after: i64 = self.read(|c| c.query_row("SELECT count(*) FROM journal WHERE unit = ?1", [&unit], |r| r.get(0)))?;
                cleaned += (before - after).max(0) as usize;
            }
            // Only the newest snapshots stay; each copy removes its own older ones.
            let all = self.snapshots(store, &unit).await?;
            for name in all.iter().skip(KEEP) {
                if name.ends_with(&format!("-{me}")) {
                    store.remove(name).await?;
                    removed += 1;
                }
            }
        }
        // 8-0 §9.3: the key files of an epoch nothing uses any more.
        self.drop_unused_epochs(store).await?;
        Ok((snaps, removed, cleaned))
    }
}

impl Inner {
    /// The newest snapshot of `unit` this copy knows of (its own, or another copy's as its `seen` said): (name,
    /// vector). Only while it is still in the box.
    pub(crate) async fn snapshot_vector(&self, store: &dyn BoxStore, unit: &str) -> KResult<Option<(String, BTreeMap<String, i64>)>> {
        let noted: Option<String> = self.read(|c| c.query_row("SELECT snapshot FROM unit_sync WHERE unit = ?1", [unit], |r| r.get(0)).optional())?.flatten();
        let Some(v) = noted.and_then(|s| serde_json::from_str::<Value>(&s).ok()) else { return Ok(None) };
        let name = v["name"].as_str().unwrap_or_default().to_string();
        if name.is_empty() || !self.snapshots(store, unit).await?.contains(&name) {
            return Ok(None);
        }
        let vector: BTreeMap<String, i64> = serde_json::from_value(v["vector"].clone()).unwrap_or_default();
        Ok(Some((name, vector)))
    }

    /// Whether this copy should write a snapshot of `unit` now (stage 5 §9.2).
    fn snapshot_due(&self, unit: &str, me: &str, covered: Option<&(String, BTreeMap<String, i64>)>) -> KResult<bool> {
        let newest: Option<String> = self.read(|c| c.query_row("SELECT writer FROM journal WHERE unit = ?1 ORDER BY ts DESC LIMIT 1", [unit], |r| r.get(0)).optional())?;
        if newest.as_deref() != Some(me) {
            return Ok(false);
        }
        let Some((name, vector)) = covered else { return Ok(true) };
        let mut entries = 0i64;
        let mut bytes = 0i64;
        for (w, n) in self.vector_of(unit)? {
            let from = vector.get(&w).copied().unwrap_or(0);
            if n > from {
                entries += n - from;
                bytes += self.read(|c| c.query_row("SELECT COALESCE(SUM(length(data)), 0) FROM journal WHERE unit = ?1 AND writer = ?2 AND seq > ?3", rusqlite::params![unit, w, from], |r| r.get::<_, i64>(0)))?;
            }
        }
        let made = name.rsplit('/').next().and_then(|n| n.split('-').next()).and_then(|h| i64::from_str_radix(h, 16).ok()).unwrap_or(0);
        Ok(entries >= SNAP_ENTRIES || bytes >= SNAP_BYTES || (entries > 0 && now_ms() - made >= SNAP_DAYS_MS))
    }
}
