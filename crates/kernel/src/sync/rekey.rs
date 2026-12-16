//! 8-0 §9 (D868, D869): what is already encrypted in the box moves to the new lock. A unit's book key is given to each
//! device in a key file sealed to that device; while those files are sealed with the first generation's lock, someone who
//! copied the box today and can break that lock one day reads everything ("harvest now, decrypt later"). So once every
//! device that should hold the unit's key has the new lock (or the first generation is stopped early), the unit gets a
//! new book key, given only in the new lock (`aux rekey`, reason `suite`); a snapshot set is written at once so the old
//! segments go by the usual rule; the files (`blob`) are encrypted again in place with the new key, a budget a round
//! (policy `sync.reencrypt`, on unless `off`; `sync.reencryptMiB`, 64); and an epoch no file uses any more loses its
//! key files. The naming key stays (§9.5).

use std::collections::{BTreeMap, BTreeSet};

use onedesk_formats::algorithms::{Kind, Status};
use onedesk_formats::boxfile;
use onedesk_formats::envelope::{self, SUITE};
use rusqlite::types::Value as V;
use rusqlite::OptionalExtension;
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::keys::key_name_parts;
use super::BoxStore;
use crate::kernel::Inner;
use crate::util::*;

/// The workspace settings of the policy (D869).
pub const CONFIG_REENCRYPT: &str = "sync.reencrypt";
pub const CONFIG_REENCRYPT_MIB: &str = "sync.reencryptMiB";
const DEFAULT_MIB: u64 = 64;

/// What the status page says of the box's encryption, kept by the round (`meta sync.suite`).
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SuiteState {
    /// The newest lock in use here (none: only the first generation's, nothing to move to).
    pub newest: Option<String>,
    /// The owner's computers that do not have it yet (names), while the first generation is still in use.
    pub waiting: Vec<String>,
    /// Of those, the ones left out (the first generation stopped early): they must update to go on syncing.
    pub left_out: Vec<String>,
    /// Files still in an older key, and their size (what this computer has of them).
    pub old_files: u64,
    pub old_bytes: u64,
    /// The policy is off: old files stay as they are.
    pub reencrypt_off: bool,
    /// When this box's keys last moved to the new lock.
    pub rekeyed_at: Option<i64>,
}

impl Inner {
    /// The policy: on unless `off`; at most that many bytes a round.
    fn reencrypt_budget(&self) -> KResult<Option<u64>> {
        let off = self.config_param(CONFIG_REENCRYPT)?.is_some_and(|(_, v)| v.trim() == "off");
        if off {
            return Ok(None);
        }
        let mib = self.config_param(CONFIG_REENCRYPT_MIB)?.and_then(|(_, v)| v.trim().parse::<u64>().ok()).filter(|m| *m > 0).unwrap_or(DEFAULT_MIB);
        Ok(Some(mib * 1024 * 1024))
    }

    /// The units of this person's own box that have a key here (a shared unit is its keeper's, `share.rs`).
    fn own_keyed_units(&self) -> KResult<Vec<String>> {
        self.read(|c| c.prepare("SELECT DISTINCT unit FROM unit_keys WHERE unit NOT IN (SELECT unit FROM unit_members) ORDER BY unit")?.query_map([], |r| r.get(0))?.collect())
    }

    /// Whether some key file of `unit`'s epoch `epoch` is sealed (wholly or for some device) with the first generation.
    async fn epoch_has_old_lock(&self, store: &dyn BoxStore, unit: &str, epoch: u32) -> KResult<bool> {
        for name in store.list(&format!("{unit}/keys/")).await? {
            if !key_name_parts(&name).is_some_and(|(e, _, _)| e == epoch) {
                continue;
            }
            let Some(bytes) = store.read(&name).await? else { continue };
            let Ok((h, _)) = envelope::header(&bytes) else { continue };
            if h.to.iter().any(|t| h.suite_of(t) == SUITE) {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// The newest later lock in use here, and of `devices` the names of those without it (`waiting`) and of those that
    /// get nothing at all (`left_out`); whether the unit's key may move (all have it, or the first generation stopped).
    pub(crate) fn suite_readiness(&self, devices: &[crate::locks::Device]) -> (Option<&'static str>, Vec<String>, Vec<String>, bool) {
        let t = self.algorithms();
        let now = now_ms();
        let in_use = t.in_use(Kind::Box, now);
        let Some(newest) = envelope::SUITES.iter().rev().find(|s| in_use.contains(*s)).copied().filter(|s| *s != SUITE) else { return (None, vec![], vec![], false) };
        let first_in_use = matches!(t.status_at(SUITE, now), None | Some(Status::InUse));
        let (mut waiting, mut left_out) = (vec![], vec![]);
        for d in devices {
            let got = crate::locks::pick_one(d, &t, now).map(|x| x.suite);
            if got != Some(newest) {
                if got.is_none() {
                    left_out.push(d.device_name.clone());
                }
                waiting.push(d.device_name.clone());
            }
        }
        let ready = waiting.is_empty() || !first_in_use;
        (Some(newest), waiting, left_out, ready)
    }

    /// 8-0 §9.2 (D868), a shared unit on its keeper's device: whether its current key must move to the new lock now
    /// (every member device has it, and some key file of the epoch went out in the first generation).
    pub(crate) async fn share_suite_due(&self, store: &dyn BoxStore, unit: &str, epoch: u32, devices: &[crate::locks::Device]) -> KResult<bool> {
        let (newest, _, _, ready) = self.suite_readiness(devices);
        let Some(newest) = newest.filter(|_| ready) else { return Ok(false) };
        let mark = format!("sync.suiteChecked:{unit}");
        if self.meta_get(&mark)?.as_deref() == Some(&format!("{epoch}:{newest}")) {
            return Ok(false);
        }
        if self.epoch_has_old_lock(store, unit, epoch).await? {
            return Ok(true);
        }
        self.meta_set(&mark, &format!("{epoch}:{newest}")).await?;
        Ok(false)
    }

    /// The side record of a unit's key moved to the new lock (`aux rekey`), and its mark.
    pub(crate) async fn note_rekey(&self, unit: &str, epoch: u32) -> KResult<()> {
        let (newest, ..) = self.suite_readiness(&[]);
        self.execute(crate::pipeline::Actor::Sync, crate::pipeline::Command::SyncAux { what: "rekey".into(), data: json!({ "unit": unit, "epoch": epoch, "reason": "suite", "at": now_ms() }) }).await?;
        if let Some(n) = newest {
            self.meta_set(&format!("sync.suiteChecked:{unit}"), &format!("{epoch}:{n}")).await?;
        }
        Ok(())
    }

    /// 8-0 §9.2 (D868), in a round after revocations: the units whose current key still went out in the first
    /// generation get a new one, only in the new lock, once every computer of the owner has it (or the first generation
    /// is stopped early); a snapshot set follows at once. Then the old files (§9.3). Returns how many units changed key.
    pub(crate) async fn suite_round(&self, store: &dyn BoxStore, me: &str, r: &mut super::round::Round) -> KResult<usize> {
        self.adopt_rekeys(store).await?;
        let (newest, waiting, left_out, ready) = self.suite_readiness(&self.own_lock_devices());
        let mut state = SuiteState { newest: newest.map(String::from), waiting, left_out, ..Default::default() };
        let Some(newest) = newest else {
            self.save_suite_state(&state).await?;
            return Ok(0);
        };
        let mut changed = 0;
        if ready {
            for unit in self.own_keyed_units()? {
                let Some((_, key)) = self.current_key(&unit)? else { continue };
                let checked = self.meta_get(&format!("sync.suiteChecked:{unit}"))?;
                if checked.as_deref() == Some(&format!("{}:{newest}", key.epoch)) {
                    continue;
                }
                if !self.epoch_has_old_lock(store, &unit, key.epoch).await? {
                    self.meta_set(&format!("sync.suiteChecked:{unit}"), &format!("{}:{newest}", key.epoch)).await?;
                    continue;
                }
                let next = key.next();
                self.keep_unit_key(&unit, me, &next).await?;
                self.issue_keys(store, &unit, me, &next).await?;
                self.note_rekey(&unit, next.epoch).await?;
                changed += 1;
            }
            if changed > 0 {
                // Settled at once (D551 "a whole set"), so the segments in the old key go by the usual rule.
                self.write_snapshot_set(store).await?;
                r.notice("rekeyed", json!({ "units": changed }));
            }
        }
        state.rekeyed_at = self.read(|c| c.query_row("SELECT MAX(CAST(json_extract(data, '$.at') AS INTEGER)) FROM aux_log WHERE what = 'rekey'", [], |x| x.get::<_, Option<i64>>(0)))?;
        let budget = self.reencrypt_budget()?;
        state.reencrypt_off = budget.is_none();
        let (files, bytes) = self.reencrypt_old(store, budget.unwrap_or(0), r).await?;
        state.old_files = files;
        state.old_bytes = bytes;
        self.save_suite_state(&state).await?;
        Ok(changed)
    }

    /// D893 (8-0 §9.2): a unit's key another copy moved on (its `aux rekey`) is taken here too, though nothing is written
    /// in the unit with it — a unit nobody writes in any more would otherwise stay in the older key on every copy but
    /// that one, which then never loses the older key files. Every copy ends on the same generation.
    async fn adopt_rekeys(&self, store: &dyn BoxStore) -> KResult<()> {
        let behind: Vec<String> = self.read(|c| {
            c.prepare(
                "SELECT a.unit FROM (SELECT json_extract(data, '$.unit') AS unit, MAX(CAST(json_extract(data, '$.epoch') AS INTEGER)) AS epoch
                   FROM aux_log WHERE what = 'rekey' GROUP BY 1) a
                 WHERE a.unit IS NOT NULL AND a.unit NOT IN (SELECT unit FROM unit_members)
                   AND a.epoch > COALESCE((SELECT MAX(epoch) FROM unit_keys k WHERE k.unit = a.unit), a.epoch)",
            )?
            .query_map([], |r| r.get(0))?
            .collect()
        })?;
        for unit in behind {
            self.fetch_keys(store, &unit).await?;
        }
        Ok(())
    }

    /// 8-0 §9.3 (D869): the files of each unit not in its current key are encrypted again with it, in place (the same
    /// name: the naming key does not change), up to `budget` bytes. Returns what is left in an older key: files, bytes.
    async fn reencrypt_old(&self, store: &dyn BoxStore, budget: u64, r: &mut super::round::Round) -> KResult<(u64, u64)> {
        let mut spent = 0u64;
        let (mut left, mut left_bytes) = (0u64, 0u64);
        for unit in self.own_keyed_units()? {
            let Some((_, key)) = self.current_key(&unit)? else { continue };
            // Only units whose key changed: before that every file is in the first epoch there is.
            let oldest: Option<u32> = self.read(|c| c.query_row("SELECT MIN(epoch) FROM unit_keys WHERE unit = ?1", [&unit], |x| x.get(0)))?;
            let finished = format!("sync.reencryptDone:{unit}");
            if oldest.is_none_or(|o| o >= key.epoch) || self.meta_get(&finished)?.as_deref() == Some(&key.epoch.to_string()) {
                continue;
            }
            let done_key = format!("sync.reencrypted:{unit}");
            let left_before = left;
            let mut done: BTreeMap<String, u32> = self.meta_get(&done_key)?.and_then(|v| serde_json::from_str(&v).ok()).unwrap_or_default();
            let hashes = self.read(|c| crate::blobs::of_unit(c, &unit))?;
            let there: BTreeSet<String> = store.list(&format!("{unit}/blob/")).await?.into_iter().collect();
            let mut changed = false;
            for h in hashes {
                let path = format!("{unit}/blob/{}", key.name_of(&h));
                if !there.contains(&path) || done.get(&path).is_some_and(|e| *e >= key.epoch) {
                    continue;
                }
                let size = std::fs::metadata(crate::blobs::path(&self.ws.dir, &h)).map(|m| m.len()).unwrap_or(0);
                if spent >= budget || (spent > 0 && spent + size > budget) {
                    left += 1;
                    left_bytes += size;
                    continue;
                }
                let Some(bytes) = store.read(&path).await? else { continue };
                spent += bytes.len() as u64;
                match boxfile::epoch_of(&bytes) {
                    Ok(e) if e >= key.epoch => {}
                    Ok(_) => {
                        let Some((_, plain)) = self.open_box_file(store, &unit, &path, &bytes).await? else {
                            r.notice("badBoxFile", json!({ "file": path }));
                            continue;
                        };
                        if crate::blobs::hash(&plain) != h {
                            r.notice("badBoxFile", json!({ "file": path }));
                            continue;
                        }
                        let sealed = self.seal_box_file(&key, &path, &plain)?;
                        store.replace(&path, sealed).await?;
                    }
                    Err(_) => continue,
                }
                done.insert(path, key.epoch);
                changed = true;
            }
            // D879: this copy's own segments in an older key too (only their writer signs them again; the others'
            // are its writers' to do). Without this an old segment some device never marked seen keeps the old key
            // files, and the old lock with them, for good.
            let me = self.my_writer()?;
            // With the policy off nothing old is touched (and the status counts files only, as before).
            let segments = if budget > 0 { store.list(&format!("{unit}/log/{me}/")).await? } else { vec![] };
            for path in segments {
                if !boxfile::is_ours(&path) || done.get(&path).is_some_and(|e| *e >= key.epoch) {
                    continue;
                }
                if spent >= budget {
                    left += 1;
                    continue;
                }
                let Some(bytes) = store.read(&path).await? else { continue };
                if !matches!(boxfile::epoch_of(&bytes), Ok(e) if e < key.epoch) {
                    continue;
                }
                spent += bytes.len() as u64;
                let Some((_, plain)) = self.open_box_file(store, &unit, &path, &bytes).await? else {
                    r.notice("badBoxFile", json!({ "file": path }));
                    continue;
                };
                let sealed = self.seal_box_file(&key, &path, &plain)?;
                store.replace(&path, sealed).await?;
                done.insert(path, key.epoch);
                changed = true;
            }
            if changed {
                self.meta_set(&done_key, &serde_json::to_string(&done).map_err(internal)?).await?;
            }
            if left == left_before && budget > 0 {
                // Every file of this unit is in its current key: not looked at again until the key changes.
                self.meta_set(&finished, &key.epoch.to_string()).await?;
                self.meta_set(&done_key, "{}").await?;
            }
        }
        Ok((left, left_bytes))
    }

    /// 8-0 §9.3: an epoch of a unit (older than its current one) that no segment, snapshot or file in the box uses any
    /// more loses its key files — once every copy that counts has been seen since the key changed (it has the new one)
    /// and this copy's files of the unit are all in the current key. With the maintenance (every ten minutes); the box's
    /// segments and snapshots are read again only when their list changed.
    pub(crate) async fn drop_unused_epochs(&self, store: &dyn BoxStore) -> KResult<()> {
        for unit in self.own_keyed_units()? {
            let Some((_, key)) = self.current_key(&unit)? else { continue };
            let oldest: Option<u32> = self.read(|c| c.query_row("SELECT MIN(epoch) FROM unit_keys WHERE unit = ?1", [&unit], |x| x.get(0)))?;
            let reencrypted = self.meta_get(&format!("sync.reencryptDone:{unit}"))?.as_deref() == Some(&key.epoch.to_string());
            if oldest.is_some_and(|o| o < key.epoch) && !reencrypted {
                continue;
            }
            let names = store.list(&format!("{unit}/keys/")).await?;
            let old: BTreeSet<u32> = names.iter().filter_map(|n| key_name_parts(n)).map(|(e, _, _)| e).filter(|e| *e < key.epoch).collect();
            if old.is_empty() {
                continue;
            }
            // Every device of the owner holds the current key (D885): one still on the old lock, the old lock stopped
            // early, gets none and goes on writing with the older key, which must stay for whoever joins later.
            let current: BTreeSet<String> = names.iter().filter_map(|n| key_name_parts(n)).filter(|(e, _, _)| *e == key.epoch).map(|(_, _, d)| d).collect();
            if self.own_lock_devices().iter().any(|d| !current.contains(&onedesk_formats::identity::compact(&d.device))) {
                continue;
            }
            // Every copy that counts has written its tips since this copy had the current key.
            let since: Option<i64> = self.read(|c| c.query_row("SELECT MIN(since) FROM unit_keys WHERE unit = ?1 AND epoch = ?2", rusqlite::params![unit, key.epoch], |x| x.get(0)))?;
            let behind: i64 = self.read(|c| c.query_row("SELECT COUNT(*) FROM peers WHERE away = 0 AND cutoff IS NULL AND COALESCE(last_tips, 0) < ?1", [since.unwrap_or(i64::MAX)], |x| x.get(0)))?;
            if behind > 0 {
                continue;
            }
            let mut files: Vec<String> = Vec::new();
            for dir in ["log", "snap"] {
                files.extend(store.list(&format!("{unit}/{dir}/")).await?.into_iter().filter(|n| boxfile::is_ours(n)));
            }
            let listed = format!("{}:{}", key.epoch, crate::blobs::hash(files.join("\n").as_bytes()));
            let seen_key = format!("sync.epochsChecked:{unit}");
            if self.meta_get(&seen_key)?.as_deref() == Some(listed.as_str()) {
                continue;
            }
            // The files: this copy's are all in the current key (above); another copy's not yet re-encrypted ones
            // are among the box's, read here only for their header.
            files.extend(store.list(&format!("{unit}/blob/")).await?.into_iter().filter(|n| boxfile::is_ours(n)));
            let mut epochs: Vec<(String, u32)> = Vec::new();
            for n in files {
                let Some(bytes) = store.read(&n).await? else { continue };
                if let Ok(e) = boxfile::epoch_of(&bytes) {
                    epochs.push((n, e));
                }
            }
            // This copy's own snapshots in an older key go once this copy has one in the current key: its own newer
            // snapshot covers them (what it holds only grows). Another copy's newer snapshot may cover less, and the
            // segments an old one covered may be gone already (D884).
            let me = self.my_writer()?;
            let snap_dir = format!("{unit}/snap/");
            let mine = |n: &String| n.starts_with(&snap_dir) && n.ends_with(&format!("-{me}"));
            let current_snap = epochs.iter().any(|(n, e)| mine(n) && *e == key.epoch);
            // Own snapshots only in an older key: this copy writes a set in the current key; the old ones go in a
            // later pass, once the new one is listed (a cloud drive shows a new file late and a removal at once: in
            // between a copy joining would find no snapshot of the unit, D884).
            if !current_snap && epochs.iter().any(|(n, e)| mine(n) && *e < key.epoch) {
                self.write_snapshot_set(store).await?;
            }
            let mut used = BTreeSet::new();
            for (n, e) in &epochs {
                if current_snap && *e < key.epoch && mine(n) {
                    store.remove(n).await?;
                    continue;
                }
                used.insert(*e);
            }
            for n in &names {
                if key_name_parts(n).is_some_and(|(e, _, _)| old.contains(&e) && !used.contains(&e)) {
                    store.remove(n).await?;
                }
            }
            self.meta_set(&seen_key, &listed).await?;
        }
        Ok(())
    }

    async fn save_suite_state(&self, s: &SuiteState) -> KResult<()> {
        self.meta_set("sync.suite", &serde_json::to_string(s).map_err(internal)?).await
    }

    /// What the last round found (for the status page).
    pub(crate) fn suite_state(&self) -> KResult<Option<SuiteState>> {
        Ok(self.meta_get("sync.suite")?.and_then(|v| serde_json::from_str(&v).ok()))
    }

    pub(crate) fn meta_get(&self, key: &str) -> KResult<Option<String>> {
        self.read(|c| c.query_row("SELECT value FROM meta WHERE key = ?1", [key], |x| x.get(0)).optional())
    }

    /// Keys are `sync.…` (the only ones the sync module may write in `meta`).
    pub(crate) async fn meta_set(&self, key: &str, value: &str) -> KResult<()> {
        let rest = key.strip_prefix("sync.").ok_or_else(|| internal("meta key"))?;
        self.sync_local(vec![("INSERT INTO meta (key, value) VALUES ('sync.' || ?1, ?2) ON CONFLICT(key) DO UPDATE SET value = excluded.value".into(), vec![V::Text(rest.into()), V::Text(value.into())])]).await
    }
}
