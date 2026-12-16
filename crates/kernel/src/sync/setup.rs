//! Stage 5 §11 (同-8, 同-25): the first copy puts the workspace into a sync box ("opening the books"); another copy of
//! the same person joins from it; a copy that has the workspace already starts using a box that is this workspace's.

use onedesk_formats::boxfile::{self, BoxInfo, UnitKey};
use rusqlite::types::Value as V;
use rusqlite::OptionalExtension;
use serde_json::{json, Value};

use super::{BoxStore, BOX_INFO};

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
        self.sync_local(vec![(
            "INSERT INTO meta (key, value) VALUES ('sync.box', ?1) ON CONFLICT(key) DO UPDATE SET value = excluded.value".into(),
            vec![V::Text(box_id.into())],
        )])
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
        // D907–D909: the whole book from the newest checkpoint that opens here, then what came after it.
        match self.load_checkpoint(store, None).await? {
            super::checkpoint::Pick::Waiting => return Ok(json!({ "waiting": "key" })),
            super::checkpoint::Pick::Loaded(_) => {}
            // None in the box yet (the other computers not updated, or none whole): asked for, and waited for.
            super::checkpoint::Pick::None => {
                self.want_checkpoint().await?;
                let mut r = super::round::Round::default();
                self.write_seen(store, &self.my_writer()?, &ws, &mut r).await?;
                return Ok(json!({ "waiting": "checkpoint" }));
            }
        }
        let notices = vec![];
        self.sync_local(vec![("INSERT INTO meta (key, value) VALUES ('sync.joinLoaded', '1') ON CONFLICT(key) DO NOTHING".into(), vec![])]).await?;
        self.finish_join(store, notices).await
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
