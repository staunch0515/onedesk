//! Stage 5 §7.1 (同-23, 同-24, 同-43): one round with the box. Every step can be cut off and done again: a segment is
//! written before the tips say so; entries taken move the progress; whatever is there already is skipped.

use std::collections::{BTreeMap, BTreeSet};

use onedesk_formats::boxfile::{self, Check, Seen, Segment, Tips, UnitKey};
use onedesk_formats::journal as fmt;
use rusqlite::types::Value as V;
use rusqlite::OptionalExtension;
use serde_json::{json, Map, Value};

use super::{seen_path, tips_path, BoxStore};
use crate::kernel::Inner;
use crate::util::*;

/// Entries per segment at most.
const SEGMENT_ENTRIES: usize = 1000;
/// Entries taken in one transaction at most, and about how long one may take (stage 5 §7.1 step 3): the user's own
/// saves go in between, so a save waits for one batch at most.
const APPLY_BATCH: usize = 200;
const APPLY_BATCH_MS: f64 = 50.0;
const LULL_MS: i64 = 25;
const LULL_MAX_MS: i64 = 250;

/// What a round did.
#[derive(Debug, Default)]
pub struct Round {
    pub sent: usize,
    pub taken: usize,
    pub waiting: usize,
    pub refused: usize,
    pub notices: Vec<Value>,
    pub mismatches: Vec<Value>,
}

impl Round {
    pub fn json(&self) -> Value {
        json!({ "sent": self.sent, "taken": self.taken, "waiting": self.waiting, "refused": self.refused,
                "notices": self.notices, "mismatches": self.mismatches })
    }

    pub(crate) fn notice(&mut self, code: &str, params: Value) {
        self.notices.push(json!({ "code": code, "params": params }));
    }
}

impl Inner {
    /// This copy's writer (本库号).
    pub(crate) fn my_writer(&self) -> KResult<String> {
        self.read(|c| c.query_row("SELECT value FROM meta WHERE key = 'journal.writer'", [], |r| r.get(0)))
    }

    pub(crate) fn workspace_unit_id(&self) -> KResult<String> {
        self.read(crate::units::workspace_unit)
    }

    /// A content file of `unit` opened with whichever kept key of its epoch opens it (taking keys from the box when
    /// none does). Its signature must be one of this person's devices: `(device, payload)`.
    pub(crate) async fn open_box_file(&self, store: &dyn BoxStore, unit: &str, path: &str, bytes: &[u8]) -> KResult<Option<(String, Vec<u8>)>> {
        Ok(self.open_box_file_why(store, unit, path, bytes).await?.ok())
    }

    /// As `open_box_file`; when it does not open, the notice that says why: `tooNew` (with the algorithm's name) when
    /// it is signed in a way this OneDesk does not know yet (7-0 §4.5, D599), else `badBoxFile`.
    async fn open_box_file_why(&self, store: &dyn BoxStore, unit: &str, path: &str, bytes: &[u8]) -> KResult<Result<(String, Vec<u8>), (&'static str, Value)>> {
        let bad = || ("badBoxFile", json!({ "file": path }));
        let Ok(epoch) = boxfile::epoch_of(bytes) else { return Ok(Err(bad())) };
        let known = |root: &str| self.known_person(root);
        let mut too_new = None;
        let mut revoked = false;
        // The keys of that epoch kept here; when none opens it (another copy issued that epoch too), the box's.
        for fetch in [false, true] {
            if fetch && self.fetch_keys(store, unit).await? == 0 {
                break;
            }
            for k in self.keys_of_epoch(unit, epoch)? {
                match boxfile::open_file(&k, path, bytes, &known) {
                    Ok((_, signing, payload)) => {
                        if !self.signed_by_my_device(&signing) {
                            return Ok(Err(bad()));
                        }
                        let onedesk_formats::Signing::Valid { by: Some(b), .. } = signing else { return Ok(Err(bad())) };
                        return Ok(Ok((b.device.clone(), payload)));
                    }
                    Err(e) if e.reason.is_too_new() => too_new = Some(alg_name(&e.reason)),
                    Err(e) => revoked = revoked || e.reason == onedesk_formats::Reason::RevokedDevice,
                }
            }
        }
        Ok(Err(match too_new {
            Some(name) => ("tooNew", json!({ "file": path, "name": name })),
            // Signed by a revoked device (`revoked`: the round need not wait for it).
            None if revoked => ("badBoxFile", json!({ "file": path, "revoked": true })),
            None => bad(),
        }))
    }

    /// A content file of `unit` sealed by this device with the unit's current key.
    pub(crate) fn seal_box_file(&self, key: &UnitKey, path: &str, payload: &[u8]) -> KResult<Vec<u8>> {
        let sealer = self.sealer(None, "sync")?;
        boxfile::seal_file(&sealer, key, path, payload).map_err(|e| internal(format!("{e:?}")))
    }

    /// The other copies' tips (by writer), and the device each was signed by; and how many tips did not open here
    /// (of writers not cut off: a copy this one cannot see yet, which may still need what is in the box).
    async fn read_tips(&self, store: &dyn BoxStore, ws: &str, me: &str, r: &mut Round) -> KResult<(BTreeMap<String, (String, Tips)>, usize)> {
        let mut out = BTreeMap::new();
        let mut unread = 0;
        for name in store.list("tips/").await? {
            let Some(w) = name.strip_prefix("tips/").filter(|w| boxfile::is_ours(&name) && !w.contains('/')) else { continue };
            if w == me || self.old_writers()?.iter().any(|(o, _)| o == w) {
                continue;
            }
            let Some(bytes) = store.read(&name).await? else { continue };
            let (device, payload) = match self.open_box_file_why(store, ws, &name, &bytes).await? {
                Ok(x) => x,
                Err((code, params)) => {
                    let cut: bool = self.read(|c| c.query_row("SELECT EXISTS(SELECT 1 FROM peers WHERE writer = ?1 AND cutoff IS NOT NULL)", [w], |x| x.get(0)))?;
                    if !cut && params["revoked"] != true {
                        unread += 1;
                    }
                    r.notice(code, params);
                    continue;
                }
            };
            let Ok(t) = serde_json::from_slice::<Tips>(&payload) else { continue };
            if t.w != w || !self.writer_device_ok(w, &device)? {
                r.notice("badBoxFile", json!({ "file": name }));
                continue;
            }
            out.insert(w.to_string(), (device, t));
        }
        Ok((out, unread))
    }

    /// A writer's files must always be signed by the same device (the first one seen for it).
    fn writer_device_ok(&self, writer: &str, device: &str) -> KResult<bool> {
        let known: Option<String> = self.read(|c| c.query_row("SELECT device FROM peers WHERE writer = ?1", [writer], |r| r.get(0)).optional())?;
        Ok(known.is_none_or(|d| d.is_empty() || d == device))
    }

    /// Takes in entries (stage 4's `apply`), with what the kernel says about them.
    pub(crate) async fn apply_entries(&self, entries: Vec<Value>) -> KResult<Value> {
        let out = self.execute(crate::pipeline::Actor::Sync, crate::pipeline::Command::Apply { entries }).await?;
        // Stage 4 §14.3: a name taken from another copy goes into `workspace.json` now.
        let name: Option<String> = self.read(|c| c.query_row("SELECT value FROM meta WHERE key = 'workspace.name'", [], |r| r.get(0)).optional())?;
        if let Some(n) = name.filter(|n| *n != self.ws.current_name()) {
            crate::workspace::write_name(&self.ws.dir, &n);
        }
        let notices = out.report.get("notices").and_then(Value::as_array).cloned().unwrap_or_default();
        for n in &notices {
            self.emit(onedesk_protocol::topic_s4::JOURNAL_NOTICE, Some(n.clone()), None);
        }
        if notices.iter().any(|n| n["code"] == "loosened") {
            self.emit(onedesk_protocol::topic_s4::LOOSEN, None, None);
        }
        Ok(out.report)
    }

    /// One round with the box (stage 5 §7.1). Returns what it did.
    pub(crate) async fn sync_round(&self, store: &dyn BoxStore) -> KResult<Round> {
        let mut r = Round::default();
        let me = self.my_writer()?;
        let ws = self.workspace_unit_id()?;
        if self.key_for_writing(store, &ws, &me).await?.is_none() {
            r.notice("waitingForKey", json!({ "unit": ws }));
            return Ok(r);
        }
        // Whether the other copies may have counted this one as gone (its last tips older than the "away" days):
        // only then can what it lacks have been cleaned away. Otherwise a missing segment is one the box shows late.
        let last_tips: Option<i64> =
            self.read(|c| c.query_row("SELECT value FROM meta WHERE key = 'sync.tipsAt'", [], |x| x.get::<_, String>(0)).optional())?.and_then(|v| v.parse().ok());
        let away_days: i64 = self.read(|c| c.query_row("SELECT value FROM meta WHERE key = 'sync.awayDays'", [], |x| x.get::<_, String>(0)).optional())?.and_then(|v| v.parse().ok()).unwrap_or(super::clean::DEFAULT_AWAY_DAYS);
        let may_restart = last_tips.is_none_or(|t| now_ms() - t >= away_days * 24 * 3600 * 1000);
        let (tips, unread) = self.read_tips(store, &ws, &me, &mut r).await?;
        let mut moved: BTreeSet<String> = BTreeSet::new();
        // A revocation this copy has no cutoff of yet: what the box has is taken first — another copy may have written
        // that cutoff already (a joining copy built from snapshots made before it, §25.14 item 2). Nothing of the
        // revoked device is taken meanwhile (no cutoff: none of it), and nothing goes out before the keys turn over.
        if self.revocation_unrecorded()? {
            self.pull(store, &tips, may_restart, &mut r, &mut moved).await?;
        }
        self.handle_revocations(store, &me, &mut r).await?;
        // Stage 5 §27: devices logging in through the box (their cards first, so their keys follow at once).
        self.pair_round(store, &mut r).await?;
        self.issue_to_new_devices(store, &me).await?;
        // 8-0 §9 (D868, D869): the box's keys and old files move to the new lock.
        self.suite_round(store, &me, &mut r).await?;
        let acks_seen: Vec<(String, Vec<String>)> = tips.iter().map(|(w, (_, t))| (w.clone(), t.acks.clone())).collect();
        let acks = self.handle_inbox(store, &me, &acks_seen, &mut r).await?;
        self.push(store, &me, &ws, &acks, &mut r, &mut moved).await?;
        self.push_old_writers(store, &me, &ws, &mut r, &mut moved).await?;
        self.pull(store, &tips, may_restart, &mut r, &mut moved).await?;
        // The other copies seen this round.
        let now = now_ms();
        // Copies whose tips did not open here: cleaning waits until they do (§25.14 item 4, `maintain`).
        let mut st = vec![(
            "INSERT INTO meta (key, value) VALUES ('sync.unreadTips', ?1) ON CONFLICT(key) DO UPDATE SET value = excluded.value".to_string(),
            vec![V::Text(unread.to_string())],
        )];
        for (w, (device, _)) in &tips {
            st.push((
                "INSERT INTO peers (writer, device, last_tips, away) VALUES (?1, ?2, ?3, 0) ON CONFLICT(writer) DO UPDATE SET device = excluded.device, last_tips = excluded.last_tips, away = 0".into(),
                vec![V::Text(w.clone()), V::Text(device.clone()), V::Integer(now)],
            ));
        }
        self.sync_local(st).await?;
        // D887, D891 (§28): waiting to load the units again: the others are asked (the workspace unit's `seen`), and it
        // is done as soon as a whole set written after that point is in the box.
        if self.read(|c| c.query_row("SELECT 1 FROM meta WHERE key = 'sync.rejoinAfter'", [], |_| Ok(())).optional())?.is_some() {
            moved.insert(ws.clone());
            if self.rejoin_if_due(store).await? {
                r.notice("loadedAgain", json!({}));
                // D898 (§28.1): a row kept as this copy's own may hold entries after the set (taken before it loaded);
                // they are taken again now, so what it holds and its vector agree before the self-check below.
                self.pull(store, &tips, may_restart, &mut r, &mut moved).await?;
            }
        }
        for unit in &moved {
            self.sync_blobs(store, unit, &mut r).await?;
            self.write_seen(store, &me, unit, &mut r).await?;
        }
        // Stage 5 §25.4: a round that did something leaves one audit row (no run record).
        if r.sent > 0 || r.taken > 0 || r.refused > 0 || !r.mismatches.is_empty() {
            let summary = json!({ "sent": r.sent, "taken": r.taken, "refused": r.refused, "mismatches": r.mismatches.len() });
            self.execute(crate::pipeline::Actor::Sync, crate::pipeline::Command::Audit { op: "sync.round".into(), object: "box".into(), summary }).await?;
        }
        Ok(r)
    }

    /// Stage 5 §11.2: when the owner's devices changed (one admitted), every key of every unit kept here goes to the
    /// devices that have none of its epoch yet — the old epochs too: the box still holds snapshots and segments written
    /// with them (a snapshot made just before a rotation), which a joining device must open (§25.14 item 3).
    async fn issue_to_new_devices(&self, store: &dyn BoxStore, me: &str) -> KResult<()> {
        // 8-0: a device counts again when its locks change (one left out while the old lock was stopped early gets its
        // keys once it has the new one).
        let mut devices: Vec<String> = self.own_lock_devices().into_iter().map(|d| format!("{} {}", d.device, d.keys.iter().map(|(s, _)| *s).collect::<Vec<_>>().join(","))).collect();
        devices.sort();
        // "2:": noted since every epoch is issued; a copy that noted the devices when only the current key went out
        // issues the older ones once.
        let now = format!("2:{}", boxfile::vector_hash(&devices.iter().map(|d| (d.clone(), 0)).collect()));
        let noted: Option<String> = self.read(|c| c.query_row("SELECT value FROM meta WHERE key = 'sync.devices'", [], |x| x.get(0)).optional())?;
        if noted.as_deref() == Some(now.as_str()) {
            return Ok(());
        }
        let units: Vec<String> = self.read(|c| c.prepare("SELECT DISTINCT unit FROM unit_keys")?.query_map([], |x| x.get(0))?.collect())?;
        for unit in units {
            for (_, issuer, key) in self.unit_keys(&unit)? {
                let issuer = if issuer.is_empty() { me.to_string() } else { issuer };
                self.issue_keys(store, &unit, &issuer, &key).await?;
            }
        }
        self.sync_local(vec![(
            "INSERT INTO meta (key, value) VALUES ('sync.devices', ?1) ON CONFLICT(key) DO UPDATE SET value = excluded.value".into(),
            vec![V::Text(now)],
        )])
        .await
    }

    /// This copy's new entries out as segments, then its tips.
    async fn push(&self, store: &dyn BoxStore, me: &str, ws: &str, acks: &[String], r: &mut Round, moved: &mut BTreeSet<String>) -> KResult<()> {
        let chains: Vec<(String, i64, i64)> = self.read(|c| {
            c.prepare("SELECT s.unit, s.upto, COALESCE(u.sent_to, 0) FROM journal_seen s LEFT JOIN unit_sync u ON u.unit = s.unit WHERE s.writer = ?1")?
                .query_map([me], |x| Ok((x.get(0)?, x.get(1)?, x.get(2)?)))?
                .collect()
        })?;
        for (unit, upto, sent) in chains {
            if upto <= sent {
                continue;
            }
            let Some(key) = self.key_for_writing(store, &unit, me).await? else {
                r.notice("waitingForKey", json!({ "unit": unit }));
                continue;
            };
            // Blanked entries (a permanent deletion) go out with their place in the chain, as stage 4's export does.
            let (rows, stopped) = self.own_rows(&unit, me, sent, r)?;
            if rows.is_empty() && stopped {
                continue;
            }
            if rows.first().is_none_or(|x| x.0 != sent + 1) {
                // Gone from this journal before it went out (cannot happen while a box is in use): a snapshot covers it.
                r.notice("unsent", json!({ "unit": unit, "from": sent + 1 }));
                continue;
            }
            let mut done = sent;
            for chunk in rows.chunks(SEGMENT_ENTRIES) {
                let mut entries: Vec<Map<String, Value>> = chunk.iter().map(|(_, v)| v.as_object().cloned().unwrap_or_default()).collect();
                fmt::thin(&mut entries);
                let (from, to) = (chunk[0].0, chunk[chunk.len() - 1].0);
                let seg = Segment { f: fmt::FORMAT, unit: unit.clone(), w: me.into(), from, to, entries: entries.into_iter().map(Value::Object).collect() };
                let path = boxfile::segment_path(&unit, me, from, to);
                let bytes = self.seal_box_file(&key, &path, &serde_json::to_vec(&seg).map_err(internal)?)?;
                store.write(&path, bytes).await?;
                done = to;
                r.sent += chunk.len();
            }
            self.sync_local(vec![(
                "INSERT INTO unit_sync (unit, sent_to) VALUES (?1, ?2) ON CONFLICT(unit) DO UPDATE SET sent_to = excluded.sent_to".into(),
                vec![V::Text(unit.clone()), V::Integer(done)],
            )])
            .await?;
            moved.insert(unit);
        }
        self.write_tips(store, me, ws, acks).await
    }

    /// The entries of `writer`'s chain in `unit` after `after`, as they go out. One that does not read stops them
    /// (D780): neither it nor any after it goes (the chain has no holes), the round says `unreadableEntries`, and the
    /// next round tries again from it. Passed on as a blank, it would reach the other side as a permanent deletion.
    /// With whether it stopped there.
    fn own_rows(&self, unit: &str, writer: &str, after: i64, r: &mut Round) -> KResult<(Vec<(i64, Value)>, bool)> {
        let rows: Vec<(i64, Option<Value>)> = self.read(|c| {
            c.prepare("SELECT seq, ts, op, rid, f, data, packed, prev, hash FROM journal WHERE unit = ?1 AND writer = ?2 AND seq > ?3 ORDER BY seq")?
                .query_map(rusqlite::params![unit, writer, after], |x| {
                    let data: Vec<u8> = x.get(5)?;
                    Ok((x.get::<_, i64>(0)?, crate::apply::wire_row(unit.to_string(), writer.to_string(), x.get(0)?, x.get(1)?, x.get(2)?, x.get(3)?, x.get(4)?, &data, x.get(6)?, x.get(7)?, x.get(8)?)))
                })?
                .collect()
        })?;
        let mut out = Vec::with_capacity(rows.len());
        for (n, v) in rows {
            let Some(v) = v else {
                r.notice("unreadableEntries", json!({ "unit": unit, "from": n }));
                return Ok((out, true));
            };
            out.push((n, v));
        }
        Ok((out, false))
    }

    /// This copy's earlier writers (its database put back from a backup, §25.14 item 1) and, by unit, how far each
    /// had gone out to the box when the writer changed: `meta` `sync.old.<writer>`.
    pub(crate) fn old_writers(&self) -> KResult<Vec<(String, BTreeMap<String, i64>)>> {
        let rows: Vec<(String, String)> = self.read(|c| c.prepare("SELECT key, value FROM meta WHERE key LIKE 'sync.old.%'")?.query_map([], |x| Ok((x.get(0)?, x.get(1)?)))?.collect())?;
        Ok(rows.into_iter().filter_map(|(k, v)| Some((k.strip_prefix("sync.old.")?.to_string(), serde_json::from_str(&v).ok()?))).collect())
    }

    /// What this copy's earlier writers wrote and had not sent when the writer changed goes out now, as theirs (their
    /// chains, signed by this device as before), with their tips (§25.14 item 1).
    async fn push_old_writers(&self, store: &dyn BoxStore, me: &str, ws: &str, r: &mut Round, moved: &mut BTreeSet<String>) -> KResult<()> {
        for (w, mut sent) in self.old_writers()? {
            let ends: BTreeMap<String, i64> = self.read(|c| c.prepare("SELECT unit, upto FROM journal_seen WHERE writer = ?1")?.query_map([&w], |x| Ok((x.get(0)?, x.get(1)?)))?.collect())?;
            let behind: Vec<(String, i64, i64)> = sent.iter().filter_map(|(u, n)| ends.get(u).filter(|e| **e > *n).map(|e| (u.clone(), *n, *e))).collect();
            if behind.is_empty() {
                continue;
            }
            for (unit, from, _) in behind {
                let Some(key) = self.key_for_writing(store, &unit, me).await? else {
                    r.notice("waitingForKey", json!({ "unit": unit }));
                    continue;
                };
                let (rows, stopped) = self.own_rows(&unit, &w, from, r)?;
                if rows.is_empty() && stopped {
                    continue;
                }
                if rows.first().is_none_or(|x| x.0 != from + 1) {
                    r.notice("unsent", json!({ "unit": unit, "from": from + 1 }));
                    continue;
                }
                for chunk in rows.chunks(SEGMENT_ENTRIES) {
                    let mut entries: Vec<Map<String, Value>> = chunk.iter().map(|(_, v)| v.as_object().cloned().unwrap_or_default()).collect();
                    fmt::thin(&mut entries);
                    let (a, b) = (chunk[0].0, chunk[chunk.len() - 1].0);
                    let seg = Segment { f: fmt::FORMAT, unit: unit.clone(), w: w.clone(), from: a, to: b, entries: entries.into_iter().map(Value::Object).collect() };
                    let path = boxfile::segment_path(&unit, &w, a, b);
                    let bytes = self.seal_box_file(&key, &path, &serde_json::to_vec(&seg).map_err(internal)?)?;
                    store.write(&path, bytes).await?;
                    sent.insert(unit.clone(), b);
                    r.sent += chunk.len();
                }
                moved.insert(unit);
            }
            // Its tips: what the box's said, raised by what went now.
            let mut wrote: BTreeMap<String, i64> = BTreeMap::new();
            let path = tips_path(&w);
            if let Some(bytes) = store.read(&path).await? {
                if let Some((_, payload)) = self.open_box_file(store, ws, &path, &bytes).await? {
                    if let Ok(t) = serde_json::from_slice::<Tips>(&payload) {
                        wrote = t.wrote;
                    }
                }
            }
            for (u, n) in &sent {
                let e = wrote.entry(u.clone()).or_insert(0);
                *e = (*e).max(*n);
            }
            let sealer = self.sealer(None, "sync")?;
            let t = Tips { f: 1, w: w.clone(), device: sealer.device_id.clone(), at: now_ms().to_string(), wrote, acks: vec![], moved: None };
            if let Some((_, key)) = self.current_key(ws)? {
                let bytes = self.seal_box_file(&key, &path, &serde_json::to_vec(&t).map_err(internal)?)?;
                store.replace(&path, bytes).await?;
            }
            self.sync_local(vec![(
                "UPDATE meta SET value = ?2 WHERE key = 'sync.old.' || ?1".into(),
                vec![V::Text(w.clone()), V::Text(serde_json::to_string(&sent).map_err(internal)?)],
            )])
            .await?;
        }
        Ok(())
    }

    /// This copy's tips: how far it has written each unit.
    pub(crate) async fn write_tips(&self, store: &dyn BoxStore, me: &str, ws: &str, acks: &[String]) -> KResult<()> {
        let wrote: BTreeMap<String, i64> =
            self.read(|c| c.prepare("SELECT unit, sent_to FROM unit_sync")?.query_map([], |x| Ok((x.get(0)?, x.get(1)?)))?.collect())?;
        let sealer = self.sealer(None, "sync")?;
        let t = Tips { f: 1, w: me.into(), device: sealer.device_id.clone(), at: now_ms().to_string(), wrote, acks: acks.to_vec(), moved: None };
        let Some((_, key)) = self.current_key(ws)? else { return Ok(()) };
        let path = tips_path(me);
        let bytes = self.seal_box_file(&key, &path, &serde_json::to_vec(&t).map_err(internal)?)?;
        store.replace(&path, bytes).await?;
        self.sync_local(vec![(
            "INSERT INTO meta (key, value) VALUES ('sync.tipsAt', ?1) ON CONFLICT(key) DO UPDATE SET value = excluded.value".into(),
            vec![V::Text(now_ms().to_string())],
        )])
        .await
    }

    /// The segments others wrote that this copy lacks, taken in.
    async fn pull(&self, store: &dyn BoxStore, tips: &BTreeMap<String, (String, Tips)>, may_restart: bool, r: &mut Round, moved: &mut BTreeSet<String>) -> KResult<()> {
        let mut incoming: Vec<Value> = Vec::new();
        for (w, (device, t)) in tips {
            for (unit, upto) in &t.wrote {
                // A revoked device's: only up to its cutoff (stage 5 §10.2).
                let limit = self.take_limit(w, unit, device)?;
                let upto = &limit.map_or(*upto, |l| (*upto).min(l));
                // A unit this copy has nothing of: built from its newest snapshot first (stage 5 §11.2, §10.3).
                if !self.has_unit(unit)? {
                    if !self.has_unit_key(unit)? && self.fetch_keys(store, unit).await? == 0 {
                        r.notice("waitingForKey", json!({ "unit": unit }));
                        continue;
                    }
                    // While the box still has every writer's segments from the first, they are taken instead: a
                    // snapshot holds the unit's rows, not what its entries did to rows that now stand in another unit.
                    let firsts: BTreeSet<String> = store
                        .list(&format!("{unit}/log/"))
                        .await?
                        .into_iter()
                        .filter(|n| boxfile::is_ours(n) && boxfile::segment_range(n).is_some_and(|(a, _)| a == 1))
                        .filter_map(|n| n.split('/').nth(2).map(String::from))
                        .collect();
                    let whole = tips.iter().all(|(w2, (_, t2))| t2.wrote.get(unit).is_none_or(|n| *n == 0) || firsts.contains(w2));
                    // D899: nobody wrote an entry in it (a book left standing by a purge, its making in the purged
                    // unit): its rows are in its snapshots only.
                    let unwritten = tips.iter().all(|(_, (_, t2))| t2.wrote.get(unit).is_none_or(|n| *n == 0));
                    // D901 (§28.1): a copy the others still count has every segment it lacks in the box (nothing is
                    // cleaned before its `seen` says it has it): one not listed yet is the box showing it late. Built
                    // from the snapshot meanwhile, a page moved into the unit and, at the same time, into another unit
                    // on another copy would lose here the place the unit's entry gave it — the snapshot's copy had the
                    // page in that other unit already. So it waits for the entries.
                    if !whole && !unwritten && !may_restart {
                        continue;
                    }
                    if !whole || unwritten {
                        match self.read_snapshot(store, unit).await? {
                            Some(s) => {
                                self.load_snapshot(s).await?;
                                moved.insert(unit.clone());
                            }
                            // Snapshots there and none opens (a key of an older epoch not given here yet, §25.14
                            // item 3): built from the later segments alone the unit would stay half (it is "had"
                            // from then on and its snapshot never tried again) — wait for the key instead.
                            None if !self.snapshots(store, unit).await?.is_empty() => {
                                r.notice("waitingForKey", json!({ "unit": unit }));
                                continue;
                            }
                            None => {}
                        }
                    }
                }
                let mut from = self.vector_of(unit)?.get(w).copied().unwrap_or(0);
                if *upto <= from {
                    continue;
                }
                if !self.has_unit_key(unit)? && self.fetch_keys(store, unit).await? == 0 {
                    r.notice("waitingForKey", json!({ "unit": unit }));
                    continue;
                }
                let mut segs: Vec<(i64, i64, String)> = store
                    .list(&format!("{unit}/log/{w}/"))
                    .await?
                    .into_iter()
                    .filter(|n| boxfile::is_ours(n))
                    .filter_map(|n| boxfile::segment_range(&n).map(|(a, b)| (a, b, n)))
                    .filter(|(_, b, _)| *b > from)
                    .collect();
                segs.sort();
                // What this copy lacks is not in any segment (cleaned away, or before the box): from the newest
                // snapshot that covers it (stage 5 §10.3), then the segments after it.
                if may_restart && (segs.first().is_some_and(|(a, _, _)| *a > from + 1) || (segs.is_empty() && *upto > from)) {
                    if let Some(s) = self.read_snapshot(store, unit).await?.filter(|s| s.vector.get(w).copied().unwrap_or(0) > from) {
                        // Taken so far this round, of this unit: taken again after the snapshot.
                        match self.restart_unit(s).await {
                            Ok(()) => {
                                incoming.retain(|e| e["unit"].as_str() != Some(unit.as_str()));
                                r.notice("restartedFromSnapshot", json!({ "unit": unit }));
                                from = self.vector_of(unit)?.get(w).copied().unwrap_or(0);
                                segs.retain(|(_, b, _)| *b > from);
                            }
                            // This copy's own entries after the snapshot would not all go on it again: not started
                            // over (nothing of them is dropped), and said so (§25.14 item 4).
                            Err(e) if e.params.get("reason").map(String::as_str) == Some("unreadableEntries") => {
                                r.notice("unreadableEntries", json!({ "unit": unit }));
                            }
                            Err(e) => return Err(e),
                        }
                    }
                }
                let mut next = from + 1;
                for (a, b, name) in segs {
                    if b < next {
                        continue;
                    }
                    if a > next {
                        r.notice("gapInBox", json!({ "unit": unit, "writer": w, "from": next }));
                        break;
                    }
                    let Some(bytes) = store.read(&name).await? else { break };
                    let (signer, payload) = match self.open_box_file_why(store, unit, &name, &bytes).await? {
                        Ok(x) => x,
                        Err((code, params)) => {
                            r.notice(code, params);
                            break;
                        }
                    };
                    let seg: Option<Segment> = serde_json::from_slice(&payload).ok();
                    let Some(seg) = seg.filter(|s| &s.w == w && &s.unit == unit && s.from == a && s.to == b && &signer == device) else {
                        r.notice("badBoxFile", json!({ "file": name }));
                        break;
                    };
                    incoming.extend(seg.entries.into_iter().filter(|e| e["n"].as_i64().is_some_and(|n| n >= next && n <= *upto)));
                    next = b + 1;
                }
                moved.insert(unit.clone());
            }
        }
        // The batch grows or shrinks so that one takes about `APPLY_BATCH_MS` (taking an entry costs about what a save
        // costs: the history, the search index, the references).
        let mut size = 10;
        let mut rest: &[Value] = &incoming;
        while !rest.is_empty() {
            self.lull().await;
            let (batch, after) = rest.split_at(size.min(rest.len()));
            rest = after;
            let started = std::time::Instant::now();
            let rep = self.apply_entries(batch.to_vec()).await?;
            let took = started.elapsed().as_secs_f64() * 1000.0;
            size = ((batch.len() as f64 * APPLY_BATCH_MS / took.max(1.0)) as usize).clamp(1, APPLY_BATCH);
            r.taken += rep["taken"].as_u64().unwrap_or(0) as usize;
            r.waiting = rep["waiting"].as_u64().unwrap_or(0) as usize;
            r.refused += rep["refused"].as_u64().unwrap_or(0) as usize;
            r.notices.extend(rep["notices"].as_array().cloned().unwrap_or_default());
        }
        Ok(())
    }

    /// Before a batch of another copy's entries: while the user (or anything else) is writing, wait until the
    /// writer has had nothing else for `LULL_MS` — the user's saves go in between (stage 5 §7.1 step 3, §21.4) — but
    /// not longer than `LULL_MAX_MS`, so taking still moves on while someone types without a pause.
    async fn lull(&self) {
        let started = std::time::Instant::now();
        loop {
            let idle = self.pipeline.others_idle_ms();
            if idle >= LULL_MS || started.elapsed().as_millis() as i64 >= LULL_MAX_MS {
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis((LULL_MS - idle).max(1) as u64)).await;
        }
    }

    /// Stage 5 §7.1 step 4: the files the unit's rows use — this copy's go into the box when they are not there, the
    /// ones not here yet are fetched (and checked against their hash).
    pub(crate) async fn sync_blobs(&self, store: &dyn BoxStore, unit: &str, r: &mut Round) -> KResult<()> {
        let hashes = self.read(|c| crate::blobs::of_unit(c, unit))?;
        if hashes.is_empty() {
            return Ok(());
        }
        let Some((_, key)) = self.current_key(unit)? else { return Ok(()) };
        let there: BTreeSet<String> = store.list(&format!("{unit}/blob/")).await?.into_iter().collect();
        for h in hashes {
            let path = format!("{unit}/blob/{}", key.name_of(&h));
            let local = crate::blobs::path(&self.ws.dir, &h);
            match (local.exists(), there.contains(&path)) {
                (true, false) => {
                    let bytes = std::fs::read(&local).map_err(internal)?;
                    let sealed = self.seal_box_file(&key, &path, &bytes)?;
                    store.write(&path, sealed).await?;
                }
                (false, true) => {
                    let Some(bytes) = store.read(&path).await? else { continue };
                    let Some((_, plain)) = self.open_box_file(store, unit, &path, &bytes).await? else {
                        r.notice("badBoxFile", json!({ "file": path }));
                        continue;
                    };
                    if crate::blobs::hash(&plain) != h {
                        r.notice("badBoxFile", json!({ "file": path }));
                        continue;
                    }
                    let Ok(info) = crate::blobs::prepare(&self.ws.dir, &plain) else { continue };
                    self.execute(crate::pipeline::Actor::Sync, crate::pipeline::Command::BlobPut { info, cutoff: 0 }).await?;
                }
                _ => {}
            }
        }
        Ok(())
    }

    /// The progress vector of a unit here: every writer and how far this copy has it.
    pub(crate) fn vector_of(&self, unit: &str) -> KResult<BTreeMap<String, i64>> {
        self.read(|c| c.prepare("SELECT writer, upto FROM journal_seen WHERE unit = ?1")?.query_map([unit], |x| Ok((x.get(0)?, x.get(1)?)))?.collect())
    }

    /// Writes this copy's `seen` of a unit (with the self-check when nothing of it waits), reads the others', and
    /// compares (同-43).
    pub(crate) async fn write_seen(&self, store: &dyn BoxStore, me: &str, unit: &str, r: &mut Round) -> KResult<()> {
        let Some((_, key)) = self.current_key(unit)? else { return Ok(()) };
        let vector = self.vector_of(unit)?;
        // The self-check compares only copies that have taken the same of every unit (a unit's content can depend on
        // other units: a page moved in or out, a place settled once another unit's entries came).
        let waiting: i64 = self.read(|c| c.query_row("SELECT count(*) FROM journal_waiting", [], |x| x.get(0)))?;
        let everything: BTreeMap<String, i64> = self.read(|c| {
            c.prepare("SELECT unit || '/' || writer, upto FROM journal_seen")?.query_map([], |x| Ok((x.get(0)?, x.get(1)?)))?.collect()
        })?;
        let vhash = boxfile::vector_hash(&everything);
        // D887, D891 (§28): waiting to load the units again — what it holds now is not settled; no self-check, and the
        // others are asked for a whole set written after that point.
        let want: Option<String> = self.read(|c| c.query_row("SELECT value FROM meta WHERE key = 'sync.rejoinAfter'", [], |x| x.get(0)).optional())?;
        // D900 (§28.1): a row of this unit taken from a snapshot whose copy had entries this one has not taken yet (of
        // another unit, say: it stood elsewhere then) holds more than this copy's vector says — not comparable with a
        // copy at that vector until those entries come.
        let ahead: bool = self.read(|c| {
            c.query_row(
                "SELECT EXISTS (SELECT 1 FROM resources r JOIN snapshot_rows s ON s.resource_id = r.id
                   JOIN snapshot_cover v ON v.unit = s.unit OR 'place:' || v.unit = s.unit WHERE r.unit = ?1)",
                [unit],
                |x| x.get(0),
            )
        })?;
        let digest = if waiting == 0 && want.is_none() && !ahead { Some(self.read(|c| crate::digest::unit(c, unit))?) } else { None };
        let snap = self.read(|c| c.query_row("SELECT snapshot FROM unit_sync WHERE unit = ?1", [unit], |x| x.get::<_, Option<String>>(0)).optional())?.flatten();
        let snap = snap.and_then(|s| serde_json::from_str::<boxfile::SnapRef>(&s).ok());
        let seen = Seen { f: 1, w: me.into(), at: now_ms().to_string(), seen: vector.clone(), check: digest.clone().map(|d| Check { vector: vhash.clone(), digest: d }), snap, want };
        let path = seen_path(unit, me);
        let bytes = self.seal_box_file(&key, &path, &serde_json::to_vec(&seen).map_err(internal)?)?;
        store.replace(&path, bytes).await?;
        // The others'.
        let mut st: Vec<(String, Vec<V>)> = Vec::new();
        let mut mismatch: Option<Value> = None;
        for name in store.list(&format!("{unit}/seen/")).await? {
            let Some(w) = name.rsplit('/').next().filter(|w| *w != me && boxfile::is_ours(&name)) else { continue };
            let Some(bytes) = store.read(&name).await? else { continue };
            let Some((_, payload)) = self.open_box_file(store, unit, &name, &bytes).await? else { continue };
            let Ok(other) = serde_json::from_slice::<Seen>(&payload) else { continue };
            if other.w != w {
                continue;
            }
            if let Some(s) = &other.snap {
                self.note_snapshot(unit, &s.name, &s.vector).await?;
            }
            // D891: another copy waits for a whole set written after a point; this one writes it at its maintenance.
            if let Some(k) = &other.want {
                st.push((
                    "INSERT INTO meta (key, value) VALUES ('sync.setWanted', ?1) ON CONFLICT(key) DO UPDATE SET value = max(value, excluded.value)".into(),
                    vec![V::Text(k.clone())],
                ));
            }
            for (of, upto) in &other.seen {
                st.push((
                    "INSERT INTO peer_seen (writer, unit, of_writer, upto) VALUES (?1, ?2, ?3, ?4) ON CONFLICT(writer, unit, of_writer) DO UPDATE SET upto = excluded.upto".into(),
                    vec![V::Text(w.into()), V::Text(unit.into()), V::Text(of.clone()), V::Integer(*upto)],
                ));
            }
            if let (Some(theirs), Some(mine)) = (&other.check, &digest) {
                if theirs.vector == vhash && &theirs.digest != mine {
                    let m = json!({ "unit": unit, "writer": w, "vector": vhash, "mine": mine, "theirs": theirs.digest });
                    r.mismatches.push(m.clone());
                    r.notice("selfCheckMismatch", json!({ "unit": unit, "writer": w }));
                    mismatch = Some(m);
                }
            }
        }
        st.push((
            "INSERT INTO unit_sync (unit, synced_at, vector, digest, mismatch) VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(unit) DO UPDATE SET synced_at = excluded.synced_at, vector = excluded.vector, digest = excluded.digest, mismatch = COALESCE(excluded.mismatch, unit_sync.mismatch)"
                .into(),
            vec![
                V::Text(unit.into()),
                V::Integer(now_ms()),
                V::Text(vhash),
                digest.map(V::Text).unwrap_or(V::Null),
                mismatch.map(|m| V::Text(m.to_string())).unwrap_or(V::Null),
            ],
        ));
        self.sync_local(st).await
    }
}

/// The name of the algorithm a `tooNew` reason is about (empty when it is a newer format, not an algorithm).
pub(crate) fn alg_name(r: &onedesk_formats::Reason) -> String {
    match r {
        onedesk_formats::Reason::TooNewAlg(n) => n.clone(),
        _ => String::new(),
    }
}
