//! Stage 5 §11 (同-8, 同-25): the first copy puts the workspace into a sync box ("opening the books"); another copy of
//! the same person joins from it; a copy that has the workspace already starts using a box that is this workspace's.

use onedesk_formats::boxfile::{self, BoxInfo, UnitKey};
use rusqlite::types::Value as V;
use rusqlite::OptionalExtension;
use serde_json::{json, Value};

use super::snapshot::Snapshot;
use super::{BoxStore, BOX_INFO};

/// What loading the newest whole set of snapshots came to.
pub(crate) enum SetLoad {
    /// A snapshot of it is written with a key this device has not been given yet.
    Waiting,
    /// No set (to load again: none newer, whole and written after the update).
    None,
    /// Loaded: the set's name key, whether every snapshot of it is written after the update of D887.
    Loaded { key: Option<String>, renewed: bool, notices: Vec<Value> },
}
use crate::kernel::Inner;
use crate::util::*;

impl Inner {
    /// `box.json` of a box, when there is one that reads.
    pub(crate) async fn box_info(&self, store: &dyn BoxStore) -> KResult<Option<BoxInfo>> {
        let Some(bytes) = store.read(BOX_INFO).await? else { return Ok(None) };
        Ok(serde_json::from_slice::<BoxInfo>(&bytes).ok().filter(|b| b.format == 1))
    }

    /// Whether this copy is waiting to join.
    pub(crate) fn joining(&self) -> KResult<bool> {
        self.read(|c| c.query_row("SELECT EXISTS(SELECT 1 FROM meta WHERE key = 'sync.joining')", [], |r| r.get(0)))
    }

    /// The sync box in use here (the id of its resource).
    pub(crate) fn box_in_use(&self) -> KResult<Option<String>> {
        self.read(|c| c.query_row("SELECT value FROM meta WHERE key = 'sync.box'", [], |r| r.get(0)).optional())
    }

    /// Every unit this copy has (the workspace's first).
    fn my_units(&self) -> KResult<Vec<String>> {
        let ws = self.workspace_unit_id()?;
        let mut v: Vec<String> = self.read(|c| c.prepare("SELECT DISTINCT unit FROM resources WHERE unit IS NOT NULL")?.query_map([], |r| r.get(0))?.collect())?;
        v.retain(|u| *u != ws && !u.is_empty());
        v.sort();
        v.insert(0, ws);
        Ok(v)
    }

    /// Stage 5 §11.1: puts this workspace into an empty box (`box_id`: the resource that stands for it): `box.json`,
    /// a book key for every unit given to every device of the owner, a snapshot of every unit, this copy's tips.
    /// A box that is this workspace's already is simply used (this copy has it, and goes on from where it is).
    pub(crate) async fn sync_setup(&self, store: &dyn BoxStore, box_id: &str) -> KResult<Value> {
        self.sealer(None, "sync")?;
        let ws = self.workspace_unit_id()?;
        let me = self.my_writer()?;
        if let Some(info) = self.box_info(store).await? {
            if info.workspace != ws {
                return Err(invalid("otherWorkspace"));
            }
            self.use_box(&info.box_id).await?;
            let r = self.sync_round(store).await?;
            return Ok(json!({ "attached": true, "round": r.json() }));
        }
        if !store.list("").await?.iter().any(|n| boxfile::is_ours(n)) {
            // empty: fine
        } else {
            return Err(invalid("notEmpty"));
        }
        let info = BoxInfo { format: 1, workspace: ws.clone(), box_id: box_id.into(), created: format!("{:016x}", now_ms()) };
        if !store.write(BOX_INFO, serde_json::to_vec_pretty(&info).map_err(internal)?).await? {
            return Err(invalid("notEmpty"));
        }
        let units = self.my_units()?;
        let mut st = Vec::new();
        for unit in &units {
            let key = match self.current_key(unit)? {
                Some((_, k)) => k,
                None => {
                    let k = UnitKey::new();
                    self.keep_unit_key(unit, &me, &k).await?;
                    k
                }
            };
            self.issue_keys(store, unit, &me, &key).await?;
            // What this copy wrote so far is in the snapshot; what is still in its journal from the first entry on is
            // sent too, so a copy that has the workspace already takes it from segments and never needs to start
            // over from the snapshot (stage 5 §25.12). A journal cleaned while alone: from the snapshot only.
            let (upto, rows, first): (i64, i64, Option<i64>) = self.read(|c| {
                let upto: i64 = c.query_row("SELECT upto FROM journal_seen WHERE unit = ?1 AND writer = ?2", rusqlite::params![unit, me], |r| r.get(0)).optional()?.unwrap_or(0);
                let (rows, first): (i64, Option<i64>) =
                    c.query_row("SELECT count(*), MIN(seq) FROM journal WHERE unit = ?1 AND writer = ?2", rusqlite::params![unit, me], |r| Ok((r.get(0)?, r.get(1)?)))?;
                Ok((upto, rows, first))
            })?;
            let upto = if first == Some(1) && rows == upto { 0 } else { upto };
            st.push((
                "INSERT INTO unit_sync (unit, sent_to) VALUES (?1, ?2) ON CONFLICT(unit) DO UPDATE SET sent_to = max(sent_to, excluded.sent_to)".into(),
                vec![V::Text(unit.clone()), V::Integer(upto)],
            ));
        }
        self.sync_local(st).await?;
        self.write_snapshot_set(store).await?;
        self.use_box(box_id).await?;
        let r = self.sync_round(store).await?;
        Ok(json!({ "units": units.len(), "round": r.json() }))
    }

    async fn use_box(&self, box_id: &str) -> KResult<()> {
        // D887 (§28): a copy that starts on a box with this version writes no snapshot without the rows of D887, so it
        // needs no whole set anew after the update (written at once after joining, it would be one of a copy that has
        // not caught up yet).
        self.sync_local(vec![
            (
                "INSERT INTO meta (key, value) SELECT 'sync.snapElsewhere', '1' WHERE NOT EXISTS (SELECT 1 FROM meta WHERE key = 'sync.box') ON CONFLICT(key) DO NOTHING".into(),
                vec![],
            ),
            (
                "INSERT INTO meta (key, value) VALUES ('sync.box', ?1) ON CONFLICT(key) DO UPDATE SET value = excluded.value".into(),
                vec![V::Text(box_id.into())],
            ),
        ])
        .await
    }

    /// Stage 5 §11.2, first half: a copy waiting to join takes the box's workspace id. `true`: it changed, and the
    /// workspace must be opened again before [`Inner::sync_join`].
    pub(crate) async fn sync_adopt(&self, store: &dyn BoxStore) -> KResult<bool> {
        if !self.joining()? {
            return Err(invalid("notJoining"));
        }
        let info = self.box_info(store).await?.ok_or_else(|| invalid("noBox"))?;
        if info.workspace == self.ws.id {
            return Ok(false);
        }
        // Another workspace on this computer is this box's already (one that did not finish joining, say): taking the
        // same id would make this one a copy made by hand, given a new id again at every opening (§25.14 item 5). Say
        // which instead; the user goes on there, or moves it to the trash.
        if let Some(name) = self.workspace_here(&info.workspace) {
            return Err(err_p(onedesk_protocol::ErrorCode::Invalid, &[("reason", "alreadyHere"), ("name", &name)]));
        }
        // Nothing synced yet (this computer's own rows — plugin states — do not count).
        let has: bool = self.read(|c| {
            c.query_row("SELECT EXISTS(SELECT 1 FROM resources WHERE tree IS NOT ?1 AND external_key IS NULL)", [crate::store::TREE_PLUGIN_STATE], |r| r.get(0))
        })?;
        if has {
            return Err(invalid("notEmpty"));
        }
        let old = V::Text(self.ws.id.clone());
        self.sync_local(vec![
            ("UPDATE meta SET value = ?1 WHERE key = 'workspace_id'".into(), vec![V::Text(info.workspace.clone())]),
            // What it wrote under its own id went nowhere: forgotten.
            ("DELETE FROM journal WHERE unit = ?1".into(), vec![old.clone()]),
            ("DELETE FROM journal_seen WHERE unit = ?1".into(), vec![old.clone()]),
            ("DELETE FROM aux_log WHERE unit = ?1".into(), vec![old]),
        ])
        .await
        .map_err(|_| invalid("adopt"))?;
        crate::workspace::write_join_state(&self.ws.dir, Some(&info.workspace), true);
        Ok(true)
    }

    /// The name of another workspace on this computer (a folder beside this one) whose id is `id`.
    fn workspace_here(&self, id: &str) -> Option<String> {
        let parent = self.ws.dir.parent()?;
        std::fs::read_dir(parent)
            .ok()?
            .flatten()
            .filter(|e| e.path() != self.ws.dir && !e.file_name().to_string_lossy().starts_with('.') && e.path().is_dir())
            .filter_map(|e| crate::workspace::read_info(&e.path()))
            .find(|f| f.id == id)
            .map(|f| f.name)
    }

    /// Stage 5 §11.2, second half: builds this copy from the box — the keys for this device, the newest snapshot of
    /// every unit, then the entries after them. `{ waiting: "key" }` while no copy has issued this device its keys.
    pub(crate) async fn sync_join(&self, store: &dyn BoxStore) -> KResult<Value> {
        self.sealer(None, "sync")?;
        let info = self.box_info(store).await?.ok_or_else(|| invalid("noBox"))?;
        if info.workspace != self.ws.id {
            return Err(invalid("otherWorkspace"));
        }
        let ws = self.workspace_unit_id()?;
        self.fetch_keys(store, &ws).await?;
        if !self.has_unit_key(&ws)? {
            return Ok(json!({ "waiting": "key" }));
        }
        self.use_box(&info.box_id).await?;
        // Built from the snapshots already, and a unit was still waiting for its key: only the round again.
        let loaded: bool = self.read(|c| c.query_row("SELECT EXISTS(SELECT 1 FROM meta WHERE key = 'sync.joinLoaded')", [], |r| r.get(0)))?;
        if loaded {
            return self.finish_join(store, vec![]).await;
        }
        let notices = match self.load_newest_set(store, &ws, None).await? {
            SetLoad::Waiting => return Ok(json!({ "waiting": "key" })),
            SetLoad::Loaded { key, renewed, notices } => {
                // D887 (§28): joined from snapshots written before the update — once a whole set written after it is in
                // the box, this copy loads it again (`rejoin_if_due`).
                if !renewed {
                    self.sync_local(vec![(
                        "INSERT INTO meta (key, value) VALUES ('sync.rejoinAfter', ?1) ON CONFLICT(key) DO UPDATE SET value = excluded.value".into(),
                        vec![V::Text(key.unwrap_or_default())],
                    )])
                    .await?;
                }
                notices
            }
            SetLoad::None => vec![],
        };
        self.sync_local(vec![("INSERT INTO meta (key, value) VALUES ('sync.joinLoaded', '1') ON CONFLICT(key) DO NOTHING".into(), vec![])]).await?;
        self.finish_join(store, notices).await
    }

    /// Every unit from the newest whole set of snapshots (the join, §11.2; D886). `after`: only a set newer than that
    /// one, every snapshot of it written after the update of D887 (loading again, §28).
    pub(crate) async fn load_newest_set(&self, store: &dyn BoxStore, ws: &str, after: Option<&str>) -> KResult<SetLoad> {
        let ws = ws.to_string();
        // Every unit from the newest whole set of snapshots (§11.2, §25.12 item 15): one copy at one moment. A unit the
        // set lacks (made after it) comes from its entries, or its own newest snapshot, in the round. Should a set
        // fail to open whole, the snapshots are loaded oldest first and the newer one wins for a resource two hold.
        let mut units: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
        units.insert(ws.clone());
        // D899: the units someone wrote an entry in. One nobody wrote in yet (a book left standing by a purge, D896)
        // is in a copy's tips as soon as that copy wrote a snapshot of it: it does not make a set the others wrote
        // before they had it less whole — loaded from the set when the set has it, else from its own newest snapshot
        // in the round (it has no entries a snapshot could lose).
        let mut written: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
        written.insert(ws.clone());
        let mut notices = Vec::new();
        for name in store.list("tips/").await? {
            if !boxfile::is_ours(&name) {
                continue;
            }
            let Some(bytes) = store.read(&name).await? else { continue };
            if let Some((_, payload)) = self.open_box_file(store, &ws, &name, &bytes).await? {
                if let Ok(t) = serde_json::from_slice::<boxfile::Tips>(&payload) {
                    written.extend(t.wrote.iter().filter(|(_, n)| **n > 0).map(|(u, _)| u.clone()));
                    units.extend(t.wrote.into_keys());
                }
                continue;
            }
            // Written with a key this device has not been given yet: the units of that copy would be left out of the
            // join — wait for the key (§25.14 item 4). Anything else wrong with it is said, and left alone.
            let epoch = boxfile::epoch_of(&bytes).ok();
            if epoch.is_some_and(|e| self.keys_of_epoch(&ws, e).map(|k| k.is_empty()).unwrap_or(true)) {
                return Ok(SetLoad::Waiting);
            }
            notices.push(json!({ "code": "badBoxFile", "params": { "file": name } }));
        }
        let mut names: Vec<(String, Vec<String>)> = Vec::new();
        for unit in &units {
            if !self.has_unit_key(unit)? {
                self.fetch_keys(store, unit).await?;
            }
            names.push((unit.clone(), self.snapshots(store, unit).await?));
        }
        // The newest set every unit that existed then is in (D886): a cloud drive may list only part of a set just
        // written, and a unit loaded from another copy's older snapshot next to a newer set can lose what one says the
        // other holds (an edit made in one unit to a resource since moved to another).
        let keys: Vec<std::collections::BTreeSet<String>> = names.iter().map(|(_, ns)| ns.iter().map(|n| super::snapshot::snap_key(n).to_string()).collect()).collect();
        let mut all: Vec<&String> = keys.iter().flatten().collect();
        all.sort();
        all.dedup();
        // D899: a unit the set lacks while it has an older snapshot counts against the set only when the set's copy had
        // taken anything of it (its workspace snapshot's `cover`): a book made by another copy that this one had not
        // taken yet was made after the set as far as it goes, and comes in the round (from its entries, or its own
        // newest snapshot) — otherwise a set written meanwhile is never whole and a joining copy falls back to an old
        // one whose later entries may be cleaned away already.
        let mut set: Option<String> = None;
        for k in all.into_iter().rev().filter(|k| after.is_none_or(|a| k.as_str() > a)) {
            let lacking: Vec<&String> = names
                .iter()
                .zip(&keys)
                .filter(|((u, _), ks)| written.contains(u) && !(ks.contains(k) || ks.iter().all(|x| x > k)))
                .map(|((u, _), _)| u)
                .collect();
            if lacking.is_empty() {
                set = Some(k.clone());
                break;
            }
            let ws_name = names.iter().find(|(u, _)| *u == ws).and_then(|(_, ns)| ns.iter().find(|n| super::snapshot::snap_key(n) == k.as_str()));
            let Some(ws_name) = ws_name else { continue };
            let Some(snap) = self.read_snapshot_named(store, &ws, ws_name).await? else { continue };
            if lacking.iter().all(|u| snap.cover.get(*u).is_none_or(|m| m.values().all(|n| *n == 0))) {
                set = Some(k.clone());
                break;
            }
        }
        let set = set
            // None whole any more (only the two newest of each unit stay): the newest, as before.
            .or_else(|| if after.is_some() { None } else { names.iter().filter_map(|(_, n)| n.first()).map(|n| super::snapshot::snap_key(n).to_string()).max() });
        if after.is_some() && set.is_none() {
            return Ok(SetLoad::None);
        }
        let mut snaps = Vec::new();
        for (unit, ns) in &names {
            let Some(name) = ns.iter().find(|n| Some(super::snapshot::snap_key(n)) == set.as_deref()) else { continue };
            match self.read_snapshot_named(store, unit, name).await? {
                Some(s) => snaps.push(s),
                None => match self.read_snapshot(store, unit).await? {
                    Some(s) => snaps.push(s),
                    // The box has snapshots of the unit and none opens here: written with a key this device has not
                    // been given yet (§25.14 item 3). Joined without them, the copy would be empty — wait instead.
                    None => return Ok(SetLoad::Waiting),
                },
            }
        }
        let renewed = snaps.iter().all(|s| s.renewed);
        // Loading again (D887): only a set written after the update, whole.
        if after.is_some() && (!renewed || snaps.is_empty()) {
            return Ok(SetLoad::None);
        }
        snaps.sort_by(|a, b| a.ts.cmp(&b.ts));
        let places: Vec<Snapshot> = snaps.iter().filter(|s| !s.places.is_empty()).map(|s| Snapshot { rows: vec![], heads: vec![], replaced: vec![], purged: vec![], aux: vec![], elsewhere: vec![], cover: Default::default(), ..s.clone() }).collect();
        // Loading again (D887, D891) goes the same way: a row each side holds is the set's where the set knew all this
        // copy did, this copy's where it knew all the set did (a unit the set lacks changed it since), and asked for
        // again from a later set where neither (§28.1).
        for s in snaps {
            // This copy's own entries (made when it opened) are put on again.
            self.restart_unit_as(s, true).await?;
        }
        // A unit root's place is its parent unit's (同-7): once every unit is in, the parents' snapshots say again
        // where the roots stand when they know a newer place than the root's own snapshot did.
        for s in places {
            let mut data = serde_json::to_value(&s).map_err(internal)?;
            data["placesOnly"] = Value::Bool(true);
            self.execute(crate::pipeline::Actor::Sync, crate::pipeline::Command::LoadSnapshot(Box::new(data))).await?;
        }
        Ok(SetLoad::Loaded { key: set, renewed, notices })
    }

    /// D887, D891 (§28): a copy that joined from snapshots written before the update, or that met a resource two
    /// snapshots of different moments held and could not tell which side had what (`Side::Unsure`), loads the units
    /// again, once, from the first whole set written after that point.
    pub(crate) async fn rejoin_if_due(&self, store: &dyn BoxStore) -> KResult<bool> {
        let Some(after) = self.read(|c| c.query_row("SELECT value FROM meta WHERE key = 'sync.rejoinAfter'", [], |r| r.get::<_, String>(0)).optional())? else {
            return Ok(false);
        };
        let ws = self.workspace_unit_id()?;
        match self.load_newest_set(store, &ws, Some(&after)).await? {
            SetLoad::Loaded { .. } => {
                // Asked again while loading (a row still neither side's, D891): that mark stays.
                self.sync_local(vec![
                    ("DELETE FROM meta WHERE key = 'sync.rejoinAfter' AND value = ?1".into(), vec![V::Text(after.clone())]),
                    ("DELETE FROM meta WHERE key LIKE 'sync.unsure:%' AND value <= ?1".into(), vec![V::Text(after.clone())]),
                ])
                .await?;
                Ok(true)
            }
            SetLoad::Waiting | SetLoad::None => Ok(false),
        }
    }

    /// The joining round. A unit still waiting for its key (made after the snapshots, its key not given to this device
    /// yet) means not joined yet: `{ waiting: "key" }`, and asked again only the round is done (§25.14 item 4).
    async fn finish_join(&self, store: &dyn BoxStore, notices: Vec<Value>) -> KResult<Value> {
        let mut r = self.sync_round(store).await?;
        r.notices.extend(notices);
        if r.notices.iter().any(|n| n["code"] == "waitingForKey") {
            return Ok(json!({ "waiting": "key", "round": r.json() }));
        }
        if self.joining()? {
            self.sync_local(vec![
                ("DELETE FROM meta WHERE key IN ('sync.joining', 'sync.joinLoaded', 'sync.joinKind')".into(), vec![]),
            ])
            .await?;
            crate::workspace::write_join_state(&self.ws.dir, None, false);
        }
        Ok(json!({ "joined": true, "round": r.json() }))
    }
}
