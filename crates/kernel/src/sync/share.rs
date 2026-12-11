//! Stage 7 (共-18 to 共-27, §6.6, attachment A §7–§8, D722–D727, D747): a shared book's own box.
//!
//! The box of one shared unit (同-30 with two more folders):
//!
//! ```text
//! share.json                       which unit, whose (ids only in the clear)
//! tips/<writer>                    how far each writer has written the unit (sealed with the unit's key)
//! <unit>/keys/<epoch>-<issuer>-<device>   the book key for one device of a member
//! <unit>/log/<writer>/<from>-<to>  a segment of entries
//! <unit>/snap/<ts>-<writer>        a snapshot (the keeper's only, D727)
//! <unit>/seen/<writer>             how far that writer has taken every writer, and its self-check
//! <unit>/submit/<writer>/<n>       what a member hands the host (master copy, attachment B)
//! <unit>/back/<host>/<from>-<to>   the host's receipts
//! ```
//!
//! A round ([`Inner::share_round`]): this copy's entries of the unit out; the other writers' in, from signers named in
//! the members table; the keeper hands out the book key to every member's devices (a new one when somebody left);
//! the `seen` and its self-check. Each person's own sync box still carries the entries their own computers wrote
//! (D747): the others' come only from here.

use std::collections::{BTreeMap, BTreeSet};

use onedesk_formats::boxfile::{self, Segment, Tips, UnitKey};
use onedesk_formats::identity::{compact, same};
use onedesk_formats::journal as fmt;
use onedesk_formats::share::{self, Actor, ShareInfo};
use rusqlite::types::Value as V;
use rusqlite::OptionalExtension;
use serde_json::{json, Map, Value};

use super::keys::{key_name_parts, key_path};
use super::round::Round;
use super::{tips_path, BoxStore};
use crate::kernel::Inner;
use crate::util::*;

const SEGMENT_ENTRIES: usize = 1000;

impl Inner {
    /// This person and device, as a members table names them.
    pub(crate) fn share_me(&self) -> KResult<(Actor, String)> {
        let p = self.person().ok_or_else(|| invalid("noIdentity"))?;
        let sealer = self.sealer(None, "sync")?;
        Ok((Actor { person: p.root.clone(), org: None }, sealer.device_id.clone()))
    }

    /// D849 (stage 7 §13): this person as `unit`'s members table names them — themself, or else a member of an
    /// organisation it names (by its title), with a membership that keeps books and is not revoked.
    pub(crate) fn share_me_in(&self, unit: &str) -> KResult<(Actor, String)> {
        let (me, device) = self.share_me()?;
        let Some((m, _)) = self.read(|c| crate::members::latest(c, unit))? else { return Ok((me, device)) };
        if share::named(&m, &me, &same) {
            return Ok((me, device));
        }
        for ms in self.person_store().map(|s| s.book_memberships()).unwrap_or_default() {
            let a = Actor { person: me.person.clone(), org: Some((ms.org.clone(), ms.title.clone())) };
            if share::named(&m, &a, &same) {
                return Ok((a, device));
            }
        }
        Ok((me, device))
    }

    /// A file of `unit`'s box sealed as this person is named there (in an organisation's name when so, D849).
    pub(crate) fn seal_unit_file(&self, unit: &str, key: &UnitKey, path: &str, payload: &[u8]) -> KResult<Vec<u8>> {
        let org = self.share_me_in(unit).ok().and_then(|(a, _)| a.org.map(|(o, _)| o));
        let sealer = self.sealer(org.as_deref(), "sync")?;
        boxfile::seal_file(&sealer, key, path, payload).map_err(|e| internal(format!("{e:?}")))
    }

    /// `host.units.members.set` (attachment A §2.3): the next members version of `unit`, by this device (its keeper).
    pub(crate) async fn share_members_set(&self, unit: &str, spec: crate::members::Spec) -> KResult<Value> {
        let (mut me, device) = self.share_me_in(unit)?;
        // D849 (D741): an organisation as the custodian — whoever sets it up holds a membership that keeps its books.
        if let Some(share::Who::Org { org, title }) = &spec.custodian {
            if me.org.is_none() {
                if let Some(ms) = self.person_store().and_then(|s| s.book_memberships().into_iter().find(|m| same(&m.org, org) && (title.is_empty() || &m.title == title))) {
                    me.org = Some((ms.org, ms.title));
                }
            }
        }
        let out = self
            .execute(crate::pipeline::Actor::User, crate::pipeline::Command::UnitMembers { unit: unit.into(), spec: Box::new(spec), person: me.person, org: me.org, device })
            .await?;
        if out.report["rotate"] == true {
            // Somebody lost every right: the next round with the box turns the key over (共-27).
            self.note_meta(&format!("shareRotate.{unit}"), "1").await?;
        }
        Ok(out.report)
    }

    /// The host interface `units.*` (attachment A §2.3): `members.get` reads (pure calls too); `members.set` and
    /// `members.plan` only by the plugin of the unit's root kind or of a kind in the unit, and `set` only in the user's
    /// act (a page event, a command or a run — never an event handler, a pure call or an AI's run, as stamps).
    pub(crate) async fn host_units(&self, plugin: &'static crate::manifest::Plugin, info: &crate::sandbox::CallInfo, op: &str, args: &Value) -> KResult<Value> {
        let user_act = || -> KResult<()> {
            if info.ai {
                return Err(err_p(onedesk_protocol::ErrorCode::Denied, &[("reason", "aiReadOnly")]));
            }
            if info.pure || info.event {
                return Err(denied("notInRun"));
            }
            Ok(())
        };
        match op {
            // The storage places here a shared box can be (§6.6): `[{ id, name, kind }]`.
            "places" => return self.share_place_list(),
            // Joining by an invitation a letter of this plugin's brought (§6.6): `join(letter resource, { place, parent? })`.
            "join" => {
                user_act()?;
                let letter = args.get(0).and_then(Value::as_str).ok_or_else(|| invalid_params("letter must be a string"))?.to_string();
                let o = args.get(1).cloned().unwrap_or(Value::Null);
                let place = o.get("place").and_then(Value::as_str).ok_or_else(|| invalid_params("place"))?;
                let (l, extra) = self.read(|c| crate::letters::letter_with_extra(c, &letter))?.filter(|(l, _)| l.dir == "in").ok_or_else(|| not_found("letter"))?;
                let root = self.read(|c| crate::store::get(c, &l.resource_id))?.ok_or_else(|| not_found("letter"))?;
                if crate::manifest::Registry::split(&root.kind).map(|(p, _)| p) != Some(plugin.id.as_str()) {
                    return Err(denied("foreignKind"));
                }
                let inv: share::Invite = extra.get("invite").cloned().and_then(|v| serde_json::from_value(v).ok()).ok_or_else(|| invalid("notInvite"))?;
                #[cfg(feature = "letters")]
                self.keep_json_original(crate::originals::INVITE, &extra["invite"]).await?;
                let custodian = match &inv.custodian {
                    share::Who::Person { person } => person.clone(),
                    share::Who::Org { org, .. } => org.clone(),
                };
                // One round with a box at a time (the background loop's too): two would write the same file (D767).
                let _one = self.sync_state.busy.lock().await;
                return self.share_join_place(place, &inv.unit, o.get("parent").and_then(Value::as_str), &custodian).await;
            }
            _ => {}
        }
        let unit = args.get(0).and_then(Value::as_str).ok_or_else(|| invalid_params("unit must be a string"))?.to_string();
        let ours = self.read(|c| {
            let root: Option<String> = c.query_row("SELECT kind FROM resources WHERE id = ?1 AND unit_root = 1", [&unit], |r| r.get(0)).optional()?;
            let Some(root) = root else { return Ok(None) };
            let prefix = format!("{}:", plugin.id);
            if root.starts_with(&prefix) {
                return Ok(Some(true));
            }
            let any: bool = c.query_row("SELECT EXISTS (SELECT 1 FROM resources WHERE unit = ?1 AND substr(kind, 1, ?2) = ?3)", rusqlite::params![&unit, prefix.len() as i64, &prefix], |r| r.get(0))?;
            Ok(Some(any))
        })?;
        match ours {
            None => return Err(not_found("unit")),
            Some(false) => return Err(denied("foreignKind")),
            Some(true) => {}
        }
        let spec = || -> KResult<crate::members::Spec> { serde_json::from_value(args.get(1).cloned().unwrap_or(Value::Null)).map_err(|e| invalid_params(e.to_string())) };
        match op {
            "members.get" => self.share_members_get(&unit),
            "members.plan" => self.share_members_plan(&unit, &spec()?),
            "members.set" => {
                user_act()?;
                self.share_members_set(&unit, spec()?).await
            }
            // What this copy knows of the book's sharing (§6.7): its box, when it last met it.
            "status" => self.share_status(&unit),
            "leave" => {
                user_act()?;
                let _one = self.sync_state.busy.lock().await;
                self.share_leave(&unit).await
            }
            // Stage 7 §6.6 (D766): the keeper's own copy uses a storage place here as the book's box —
            // `attach(unit, place)`, once after the first "apply"; the first round puts the book there.
            "attach" => {
                user_act()?;
                if !self.keeper_here(&unit)? {
                    return Err(err_p(onedesk_protocol::ErrorCode::Denied, &[("reason", "notKeeper")]));
                }
                let place = args.get(1).and_then(Value::as_str).ok_or_else(|| invalid_params("place must be a string"))?;
                let (m, _) = self.read(|c| crate::members::latest(c, &unit))?.ok_or_else(|| invalid("notShared"))?;
                let custodian = match &m.custodian {
                    share::Who::Person { person } => person.clone(),
                    share::Who::Org { org, .. } => org.clone(),
                };
                let label = self.read(|c| crate::store::get(c, place))?.ok_or_else(|| not_found("place"))?.name;
                let store = self.plugin_store(place)?;
                let _one = self.sync_state.busy.lock().await;
                let out = Box::pin(self.share_attach(&store, &unit, Some(place), &label, None, &custodian)).await?;
                let r = Box::pin(self.share_round(&store, &unit)).await?;
                Ok(json!({ "unit": out["unit"], "round": r.json() }))
            }
            "now" => {
                user_act()?;
                let place: Option<String> = self.read(|c| c.query_row("SELECT store FROM unit_share WHERE unit = ?1 AND left_at IS NULL", [&unit], |r| r.get(0)).optional())?.flatten();
                let store = self.plugin_store(&place.ok_or_else(|| invalid("notShared"))?)?;
                let _one = self.sync_state.busy.lock().await;
                Ok(self.share_round(&store, &unit).await?.json())
            }
            _ => Err(err_p(onedesk_protocol::ErrorCode::UnknownMethod, &[("method", &format!("units.{op}"))])),
        }
    }

    /// `host.units.members.plan`: what the next version would change.
    pub(crate) fn share_members_plan(&self, unit: &str, spec: &crate::members::Spec) -> KResult<Value> {
        let (me, device) = self.share_me()?;
        let p = self.read(|c| crate::members::plan(c, unit, spec, &me, &device))?.map_err(|why| err_p(onedesk_protocol::ErrorCode::Denied, &[("reason", why)]))?;
        Ok(json!({ "v": p.members.v, "added": p.added, "removed": p.removed, "narrowed": p.narrowed, "rotate": p.rotate, "cutoffs": p.members.cutoffs }))
    }

    /// `host.units.members.get`: the current version (none: one person's).
    pub(crate) fn share_members_get(&self, unit: &str) -> KResult<Value> {
        let Some((m, hash)) = self.read(|c| crate::members::latest(c, unit))? else { return Ok(Value::Null) };
        let device = self.sealer(None, "sync").ok().map(|s| s.device_id.clone());
        let keeper_here = device.as_deref().is_some_and(|d| same(d, &m.keeper));
        let mut v = serde_json::to_value(&m).map_err(internal)?;
        v["hash"] = json!(hash);
        v["keeperHere"] = json!(keeper_here);
        Ok(v)
    }

    /// A `sync.<key>` note of this copy (the `sync.` prefix is written out: only such meta keys are this copy's own).
    pub(crate) async fn note_meta(&self, key: &str, value: &str) -> KResult<()> {
        self.sync_local(vec![(
            "INSERT INTO meta (key, value) VALUES ('sync.' || ?1, ?2) ON CONFLICT(key) DO UPDATE SET value = excluded.value".into(),
            vec![V::Text(key.into()), V::Text(value.into())],
        )])
        .await
    }

    fn meta(&self, key: &str) -> KResult<Option<String>> {
        self.read(|c| c.query_row("SELECT value FROM meta WHERE key = ?1", [key], |r| r.get(0)).optional())
    }

    /// The keeper of a shared unit puts it into `store` (§6.6): `share.json`, the first key, a snapshot. `label`: for
    /// people, where the box is. Also the way a member's other computer connects (nothing to write then).
    pub(crate) async fn share_attach(&self, store: &dyn BoxStore, unit: &str, store_id: Option<&str>, label: &str, parent: Option<&str>, custodian: &str) -> KResult<Value> {
        let info = ShareInfo { format: share::SHARE_FORMAT.into(), unit: unit.into(), custodian: custodian.into() };
        match store.read(share::SHARE_INFO).await? {
            Some(b) => {
                let there: ShareInfo = serde_json::from_slice(&b).map_err(|_| invalid("notShareBox"))?;
                if there.unit != unit {
                    return Err(invalid("otherShareBox"));
                }
            }
            None => {
                store.write(share::SHARE_INFO, serde_json::to_vec(&info).map_err(internal)?).await?;
            }
        }
        self.sync_local(vec![(
            "INSERT INTO unit_share (unit, store, label, parent, custodian, joined_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT(unit) DO UPDATE SET store = excluded.store, label = excluded.label, parent = COALESCE(excluded.parent, unit_share.parent),
                                             custodian = excluded.custodian, left_at = NULL"
                .into(),
            vec![
                V::Text(unit.into()),
                store_id.map(|s| V::Text(s.into())).unwrap_or(V::Null),
                V::Text(label.into()),
                parent.map(|s| V::Text(s.into())).unwrap_or(V::Null),
                V::Text(custodian.into()),
                V::Integer(now_ms()),
            ],
        )])
        .await?;
        let me = self.my_writer()?;
        let (actor, device) = self.share_me()?;
        self.execute(crate::pipeline::Actor::Core, crate::pipeline::Command::ShareSigner { unit: unit.into(), writer: me.clone(), person: actor.person, device, org: None, member: None }).await?;
        Ok(json!({ "unit": unit }))
    }

    /// Stage 7 §6.6 (D723): joining a shared book through a storage place here (a store plugin's resource): the box is
    /// marked as the book's, and the first round brings the keeper's snapshot and what came after.
    pub(crate) async fn share_join_place(&self, place: &str, unit: &str, parent: Option<&str>, custodian: &str) -> KResult<Value> {
        let label = self.read(|c| crate::store::get(c, place))?.ok_or_else(|| not_found("place"))?.name;
        let store = self.plugin_store(place)?;
        let out = Box::pin(self.share_attach(&store, unit, Some(place), &label, parent, custodian)).await?;
        let r = self.share_round(&store, unit).await?;
        Ok(json!({ "unit": out["unit"], "round": r.json() }))
    }

    /// Stage 7 (D843): another device of a book's custodian — the host of its master copy, a second computer — is
    /// connected to the book's box by itself: a storage place here whose box says (`share.json`) it is the box of a
    /// book this person keeps and that is not connected here yet (nor was left here). The book's entries in the
    /// person's own sync box are sealed with the book key, which only the book's box hands out (D747), so the box is
    /// how such a device learns of the book. Nothing is written into a box that is not a book's. Returns how many.
    pub(crate) async fn share_adopt(&self) -> KResult<usize> {
        let roots = self.my_roots();
        if roots.is_empty() {
            return Ok(0);
        }
        let (known, used): (BTreeSet<String>, BTreeSet<String>) = self.read(|c| -> rusqlite::Result<_> {
            let known = c.prepare("SELECT unit FROM unit_share")?.query_map([], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
            let used = c.prepare("SELECT store FROM unit_share WHERE store IS NOT NULL")?.query_map([], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
            Ok((known, used))
        })?;
        let own = self.box_in_use()?;
        let places: Vec<(String, String)> = match self.share_place_list()? {
            Value::Array(a) => a.iter().filter_map(|p| Some((p["id"].as_str()?.to_string(), p["name"].as_str().unwrap_or_default().to_string()))).collect(),
            _ => vec![],
        };
        let mut n = 0;
        for (place, label) in places {
            if used.contains(&place) || own.as_deref() == Some(place.as_str()) {
                continue;
            }
            let Ok(store) = self.plugin_store(&place) else { continue };
            let Ok(Some(b)) = store.read(share::SHARE_INFO).await else { continue };
            let Ok(info) = serde_json::from_slice::<ShareInfo>(&b) else { continue };
            if known.contains(&info.unit) || !crate::identity::among(&roots, &info.custodian) {
                continue;
            }
            Box::pin(self.share_attach(&store, &info.unit, Some(&place), &label, None, &info.custodian)).await?;
            n += 1;
        }
        Ok(n)
    }

    /// The shared books this copy takes part in through a storage place here.
    pub(crate) fn share_places(&self) -> KResult<Vec<(String, String)>> {
        self.read(|c| c.prepare("SELECT unit, store FROM unit_share WHERE left_at IS NULL AND store IS NOT NULL ORDER BY unit")?.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect())
    }

    /// A round with each shared book's box (after this person's own box, §6.6: their own box does not carry them).
    pub(crate) async fn share_now_all(&self) -> KResult<Value> {
        let mut out = Map::new();
        for (unit, place) in self.share_places()? {
            let r = match self.plugin_store(&place) {
                Ok(store) => match self.share_round(&store, &unit).await {
                    Ok(r) => {
                        // What the user should hear about (the rest is in the book's status).
                        for n in &r.notices {
                            if matches!(n["code"].as_str(), Some("handedBack" | "keyTurned" | "waitingForKey" | "gapInBox" | "badBoxFile")) {
                                self.emit(onedesk_protocol::topic_s4::JOURNAL_NOTICE, Some(n.clone()), None);
                            }
                        }
                        json!({ "ok": true, "round": r.json() })
                    }
                    Err(e) => json!({ "ok": false, "error": { "code": e.code, "params": e.params } }),
                },
                Err(e) => json!({ "ok": false, "error": { "code": e.code, "params": e.params } }),
            };
            out.insert(unit, r);
        }
        Ok(Value::Object(out))
    }

    /// Stage 7 §6.6 (D723): leaving — the book goes from here, its originals stay; the box is no longer read.
    pub(crate) async fn share_leave(&self, unit: &str) -> KResult<Value> {
        if self.keeper_here(unit)? {
            return Err(invalid("keeperCannotLeave"));
        }
        self.execute(crate::pipeline::Actor::User, crate::pipeline::Command::ShareLeave { unit: unit.into() }).await?;
        Ok(json!({ "unit": unit }))
    }

    /// Stage 7 §6.6 (D723, D751): the invitation a letter carries — `{ unit, duty, place }` from the members page; the
    /// rest from the members table and the storage place here. Only on the keeper's device. No keys (they go through
    /// the box).
    pub(crate) fn share_invite(&self, o: &Value) -> KResult<Value> {
        let unit = o.get("unit").and_then(Value::as_str).ok_or_else(|| invalid_params("invite"))?.to_string();
        let (m, _) = self.read(|c| crate::members::latest(c, &unit))?.ok_or_else(|| invalid("notShared"))?;
        if !self.keeper_here(&unit)? {
            return Err(err_p(onedesk_protocol::ErrorCode::Denied, &[("reason", "notKeeper")]));
        }
        let title = self.read(|c| crate::store::get(c, &unit))?.map(|r| r.name).unwrap_or_default();
        let place = match o.get("place").and_then(Value::as_str) {
            Some(id) => {
                let r = self.read(|c| crate::store::get(c, id))?.ok_or_else(|| not_found("place"))?;
                share::BoxPlace { kind: r.kind, label: r.name, fingerprint: String::new() }
            }
            None => {
                let label: String = self.read(|c| c.query_row("SELECT label FROM unit_share WHERE unit = ?1", [&unit], |r| r.get(0)).optional())?.unwrap_or_default();
                share::BoxPlace { kind: String::new(), label, fingerprint: String::new() }
            }
        };
        let duty = o.get("duty").and_then(Value::as_str).unwrap_or_default().chars().take(100).collect();
        let inv = share::Invite { format: share::INVITE_FORMAT.into(), unit, title, custodian: m.custodian.clone(), duty, place, mv: share::mv(&m), keys: vec![] };
        serde_json::to_value(inv).map_err(internal)
    }

    /// The storage places here (resources of the kinds a store plugin anchors).
    fn share_place_list(&self) -> KResult<Value> {
        let iface = super::plugin_store::INTERFACE;
        let mut kinds = Vec::new();
        // Every kind the store plugins keep (D843): the main one (a sync box) as well as the others (a mailbox).
        for p in self.implementers(iface) {
            let i = &p.manifest.implements[iface];
            for k in i.kind.iter().chain(i.kinds.iter()) {
                kinds.push(p.full(k));
            }
        }
        let rows = self.read(|c| -> rusqlite::Result<Vec<crate::store::Row>> {
            let mut v = Vec::new();
            for k in &kinds {
                v.extend(crate::store::of_kind(c, k)?);
            }
            Ok(v)
        })?;
        Ok(Value::Array(rows.into_iter().filter(|r| r.deleted_at.is_none()).map(|r| json!({ "id": r.id, "name": r.name, "kind": r.kind })).collect()))
    }

    /// `host.units.status(unit)`: `{ shared, box, label, joinedAt, leftAt, sent, keeperHere }` (null: not shared here).
    fn share_status(&self, unit: &str) -> KResult<Value> {
        #[allow(clippy::type_complexity)]
        let row: Option<(Option<String>, String, i64, Option<i64>, i64)> = self.read(|c| {
            c.query_row("SELECT store, label, joined_at, left_at, sent FROM unit_share WHERE unit = ?1", [unit], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))).optional()
        })?;
        let Some((store, label, joined, left, sent)) = row else { return Ok(Value::Null) };
        let last: Option<i64> = self.read(|c| c.query_row("SELECT max(at) FROM audit WHERE op = 'share.round' AND object = ?1", [unit], |r| r.get(0)).optional())?.flatten();
        // D845: whether the book has a master copy, and whether it is here (a voucher register numbers only there).
        let master = self.read(|c| crate::members::latest(c, unit))?.and_then(|(m, _)| m.writer).is_some();
        let master_here = master && !self.master_elsewhere(unit)?;
        Ok(json!({ "box": store, "label": label, "joinedAt": joined, "leftAt": left, "sent": sent, "lastRound": last, "keeperHere": self.keeper_here(unit)?, "submits": self.submit_status(unit)?, "master": master, "masterHere": master_here }))
    }

    /// Stage 7 (D841): every shared book here that was not left, with its status, its name, and — on the device that
    /// keeps a master copy — how much was posted.
    pub(crate) fn share_list(&self) -> KResult<Value> {
        let units: Vec<String> = self.read(|c| c.prepare("SELECT unit FROM unit_share WHERE left_at IS NULL ORDER BY unit")?.query_map([], |r| r.get(0))?.collect())?;
        let mut out = Vec::new();
        for unit in units {
            let mut v = self.share_status(&unit)?;
            let name: Option<String> = self.read(|c| crate::store::get(c, &unit))?.map(|r| r.name);
            let (posted, last): (i64, Option<i64>) =
                self.read(|c| c.query_row("SELECT count(*), max(at) FROM posted WHERE unit = ?1", [&unit], |r| Ok((r.get(0)?, r.get(1)?))))?;
            v["unit"] = json!(unit);
            v["name"] = json!(name);
            v["posted"] = json!(posted);
            v["lastPosted"] = json!(last);
            out.push(v);
        }
        Ok(Value::Array(out))
    }

    /// Whether this device keeps the members table of `unit`.
    fn keeper_here(&self, unit: &str) -> KResult<bool> {
        let Some((m, _)) = self.read(|c| crate::members::latest(c, unit))? else { return Ok(false) };
        Ok(self.sealer(None, "sync").is_ok_and(|s| same(&s.device_id, &m.keeper)))
    }

    /// The devices that get the book key of `unit`: every live device of every person named in the newest version
    /// (and the custodian). Without a version (a member joining): none.
    fn member_devices(&self, unit: &str) -> KResult<Vec<crate::locks::Device>> {
        let Some((m, _)) = self.read(|c| crate::members::latest(c, unit))? else { return Ok(vec![]) };
        let mut people: Vec<String> = m.rows.iter().filter_map(|r| match &r.who {
            share::Who::Person { person } => Some(person.clone()),
            share::Who::Org { .. } => None,
        }).collect();
        if let share::Who::Person { person } = &m.custodian {
            people.push(person.clone());
        }
        let mut out = Vec::new();
        let mut seen = BTreeSet::new();
        for p in people {
            if !seen.insert(compact(&p)) {
                continue;
            }
            if let Some(card) = self.known_person(&p) {
                out.extend(self.lock_devices(&card));
            }
        }
        // The host of a master copy is a device of the custodian (it is in the custodian's card already).
        Ok(out)
    }

    /// Writes `key` (issued by `issuer`) for each of `devices` that has none of that epoch from that issuer.
    async fn share_issue(&self, store: &dyn BoxStore, unit: &str, issuer: &str, key: &UnitKey, devices: &[crate::locks::Device]) -> KResult<usize> {
        let sealer = self.sealer(None, "sync")?;
        let have: BTreeSet<String> = store
            .list(&format!("{unit}/keys/"))
            .await?
            .iter()
            .filter_map(|n| key_name_parts(n))
            .filter(|(e, i, _)| *e == key.epoch && i == issuer)
            .map(|(_, _, d)| d)
            .collect();
        let mut n = 0;
        for d in devices {
            if have.contains(&compact(&d.device)) {
                continue;
            }
            // 8-0 §8.3: a device with only the old lock, the old lock out of use, gets no key (it must update).
            let Ok(to) = self.pick_device(d) else { continue };
            let bytes = crate::locks::key_file(&sealer, unit, key, &to).map_err(|e| internal(format!("{e:?}")))?;
            if store.write(&key_path(unit, key.epoch, issuer, &d.device), bytes).await? {
                n += 1;
            }
        }
        Ok(n)
    }

    /// Takes the key files for this device in a shared box: issued by a keeper of the unit (any version's, or the
    /// custodian's device before the first version is here) or by another device of this person (attachment A §7).
    async fn share_fetch_keys(&self, store: &dyn BoxStore, unit: &str) -> KResult<usize> {
        let Some(s) = self.person_store() else { return Err(invalid("noIdentity")) };
        let me = s.device_box().map_err(|_| invalid("noIdentity"))?;
        let mine = compact(&onedesk_formats::envelope::BoxOpener::device(&me));
        let kept: BTreeSet<(u32, String)> = self.unit_keys(unit)?.into_iter().map(|(e, i, _)| (e, i)).collect();
        let keepers: Vec<String> = self.read(|c| c.prepare("SELECT DISTINCT keeper FROM unit_members WHERE unit = ?1")?.query_map([unit], |r| r.get(0))?.collect())?;
        let custodian: Option<String> = self.read(|c| c.query_row("SELECT custodian FROM unit_share WHERE unit = ?1", [unit], |r| r.get(0)).optional())?;
        let my_roots = self.my_roots();
        let mut n = 0;
        for name in store.list(&format!("{unit}/keys/")).await? {
            let Some((epoch, issuer, device)) = key_name_parts(&name) else { continue };
            if device != mine || kept.contains(&(epoch, issuer.clone())) {
                continue;
            }
            let Some(bytes) = store.read(&name).await? else { continue };
            let known = |root: &str| self.known_person(root);
            let Ok((key, _, signing)) = boxfile::open_key_file(&bytes, unit, &me, &known) else { continue };
            let onedesk_formats::Signing::Valid { by: Some(b), .. } = &signing else { continue };
            let from_keeper = keepers.iter().any(|k| same(k, &b.device)) || (keepers.is_empty() && custodian.as_deref().is_some_and(|c| !c.is_empty() && same(c, &b.person)));
            let from_me = b.org.is_none() && crate::identity::among(&my_roots, &b.person);
            if key.epoch != epoch || !(from_keeper || from_me) {
                continue;
            }
            self.keep_unit_key(unit, &issuer, &key).await?;
            n += 1;
        }
        Ok(n)
    }

    /// Who may sign files in a shared box: anybody a version of the members table names (or its custodian, or a
    /// keeper's device), or — before any version is here — the custodian the box says.
    fn share_signer_ok(&self, unit: &str, a: &Actor, device: &str) -> KResult<bool> {
        let versions: Vec<String> = self.read(|c| c.prepare("SELECT data FROM unit_members WHERE unit = ?1")?.query_map([unit], |r| r.get(0))?.collect())?;
        if versions.is_empty() {
            let custodian: Option<String> = self.read(|c| c.query_row("SELECT custodian FROM unit_share WHERE unit = ?1", [unit], |r| r.get(0)).optional())?;
            return Ok(custodian.is_some_and(|c| same(&c, &a.person)) || crate::identity::among(&self.my_roots(), &a.person));
        }
        for d in versions {
            let Some(m) = serde_json::from_str::<Value>(&d).ok().and_then(|v| v.as_object().and_then(|o| share::read_members(o).ok())) else { continue };
            if share::named(&m, a, &same) || same(&m.keeper, device) || m.writer.as_deref().is_some_and(|w| same(w, device)) {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// A file of a shared box opened with a kept key of its epoch (fetching keys when none opens it), signed by
    /// somebody who may sign there: `(signer, device, payload)`.
    pub(crate) async fn share_open(&self, store: &dyn BoxStore, unit: &str, path: &str, bytes: &[u8]) -> KResult<Result<(Actor, String, Vec<u8>), (&'static str, Value)>> {
        Ok(self.share_open_as(store, unit, path, bytes).await?.map(|(a, d, p, _)| (a, d, p)))
    }

    /// [`Inner::share_open`], with the membership signed with when in an organisation's name (D849).
    async fn share_open_as(&self, store: &dyn BoxStore, unit: &str, path: &str, bytes: &[u8]) -> KResult<Result<(Actor, String, Vec<u8>, Option<String>), (&'static str, Value)>> {
        let bad = || ("badBoxFile", json!({ "file": path }));
        let Ok(epoch) = boxfile::epoch_of(bytes) else { return Ok(Err(bad())) };
        let known = |root: &str| self.known_person(root);
        for fetch in [false, true] {
            if fetch && self.share_fetch_keys(store, unit).await? == 0 {
                break;
            }
            for k in self.keys_of_epoch(unit, epoch)? {
                if let Ok((block, signing, payload)) = boxfile::open_file(&k, path, bytes, &known) {
                    let onedesk_formats::Signing::Valid { by: Some(b), .. } = signing else { return Ok(Err(bad())) };
                    // Signed in an organisation's name: the membership's title (stage 7 §13); the organisation's card
                    // it carries is kept when newer (how a revocation travels, D849).
                    let ms = block.member.as_ref().and_then(|d| onedesk_formats::identity::open_membership(d).ok());
                    let org = b.org.clone().map(|o| (o, ms.as_ref().map(|m| m.title.clone()).unwrap_or_default()));
                    if let (Some(c), Some(s)) = (&b.org_card, self.person_store()) {
                        if let Ok(o) = onedesk_formats::card2::Person::open(c) {
                            let _l = crate::person_rpc::lock(&s)?;
                            let _ = s.keep_org_card(&o);
                        }
                    }
                    let a = Actor { person: b.person.clone(), org };
                    if !self.share_signer_ok(unit, &a, &b.device)? {
                        return Ok(Err(("notMember", json!({ "file": path }))));
                    }
                    return Ok(Ok((a, b.device.clone(), payload, ms.map(|m| m.id))));
                }
            }
        }
        Ok(Err(("waitingForKey", json!({ "unit": unit, "file": path }))))
    }

    /// The key to write the unit with: the newest kept, or the box's; the keeper of a unit nobody has a key for yet
    /// makes the first.
    async fn share_key(&self, store: &dyn BoxStore, unit: &str, me: &str) -> KResult<Option<UnitKey>> {
        if let Some((_, k)) = self.current_key(unit)? {
            return Ok(Some(k));
        }
        self.share_fetch_keys(store, unit).await?;
        if let Some((_, k)) = self.current_key(unit)? {
            return Ok(Some(k));
        }
        if self.keeper_here(unit)? && !store.list(&format!("{unit}/keys/")).await?.iter().any(|n| key_name_parts(n).is_some()) {
            let key = UnitKey::new();
            self.keep_unit_key(unit, me, &key).await?;
            return Ok(Some(key));
        }
        Ok(None)
    }

    /// One round with a shared unit's box (see the module).
    pub(crate) async fn share_round(&self, store: &dyn BoxStore, unit: &str) -> KResult<Round> {
        let mut r = Round::default();
        let me = self.my_writer()?;
        let Some(mut key) = self.share_key(store, unit, &me).await? else {
            // A member of an organisation the book names asks its keeper for the key (D849).
            self.share_ask(store, unit).await?;
            r.notice("waitingForKey", json!({ "unit": unit }));
            return Ok(r);
        };
        let mut rekeyed = false;
        // The keeper: a new key when somebody left (共-27, attachment A §7), then every key to every member's device.
        if self.keeper_here(unit)? {
            if self.meta(&format!("sync.shareRotate.{unit}"))?.is_some() {
                // What was written up to now (the version that removes somebody among it) goes out under the old key
                // first: the one who left reads that they left, and takes back what they wrote after (§7.8).
                self.share_push(store, unit, &me, &key, &mut r).await?;
                key = key.next();
                self.keep_unit_key(unit, &me, &key).await?;
                self.sync_local(vec![("DELETE FROM meta WHERE key = 'sync.' || ?1".into(), vec![V::Text(format!("shareRotate.{unit}"))])]).await?;
                r.notice("keyTurned", json!({ "unit": unit, "epoch": key.epoch }));
            }
            // Older keys go to whoever is a member now too (they open what is in the box from before); a key turned
            // over for a leaver never reaches them (they are no member any more).
            let mut devices = self.member_devices(unit)?;
            devices.extend(self.share_asked(store, unit).await?);
            // 8-0 §9.2 (D868): every member's computer has the new lock: a new key, given only in it; a snapshot in it
            // follows this round.
            if self.share_suite_due(store, unit, key.epoch, &devices).await? {
                self.share_push(store, unit, &me, &key, &mut r).await?;
                key = key.next();
                self.keep_unit_key(unit, &me, &key).await?;
                self.note_rekey(unit, key.epoch).await?;
                r.notice("rekeyed", json!({ "unit": unit, "epoch": key.epoch }));
                rekeyed = true;
            }
            for (_, issuer, k) in self.unit_keys(unit)? {
                let issuer = if issuer.is_empty() { me.clone() } else { issuer };
                self.share_issue(store, unit, &issuer, &k, &devices).await?;
            }
        } else {
            // A member gives the keys it has to its own new computers (attachment A §7 row 4).
            if let Some(p) = self.person() {
                let mine = self.lock_devices(&p);
                for (_, issuer, k) in self.unit_keys(unit)? {
                    let issuer = if issuer.is_empty() { me.clone() } else { issuer };
                    self.share_issue(store, unit, &issuer, &k, &mine).await?;
                }
            }
        }
        self.share_push(store, unit, &me, &key, &mut r).await?;
        if rekeyed {
            self.share_snapshot(store, unit).await?;
        }
        // A master copy (§8): a member hands in and reads the host's answers.
        if self.master_elsewhere(unit)? {
            self.submit_round(store, unit, &me, &key, &mut r).await?;
        }
        // Twice: a writer named only by a version taken in the first pass is read in the second.
        for _ in 0..2 {
            let before = r.taken;
            self.share_pull(store, unit, &me, &mut r).await?;
            if r.taken == before {
                break;
            }
        }
        self.execute(crate::pipeline::Actor::Core, crate::pipeline::Command::SharePlace { unit: unit.into() }).await?;
        if let Ok((a, device)) = self.share_me_in(unit) {
            if let Some((org, _)) = &a.org {
                let member = self.person_store().and_then(|s| s.book_memberships().into_iter().find(|m| same(&m.org, org))).map(|m| m.id);
                let cmd = crate::pipeline::Command::ShareSigner { unit: unit.into(), writer: me.clone(), person: a.person.clone(), device, org: a.org.clone(), member };
                self.execute(crate::pipeline::Actor::Core, cmd).await?;
            }
        }
        if self.keeper_here(unit)? {
            self.share_cut_revoked(unit, &mut r).await?;
        }
        // The host posts what was handed in (attachment B §4), then sends what it wrote.
        if self.read(|c| crate::members::latest(c, unit))?.and_then(|(m, _)| m.writer).is_some() && !self.master_elsewhere(unit)? {
            self.host_round(store, unit, &me, &key, &mut r).await?;
            self.share_push(store, unit, &me, &key, &mut r).await?;
        }
        self.write_seen(store, &me, unit, &mut r).await?;
        if r.sent > 0 || r.taken > 0 || r.refused > 0 {
            let summary = json!({ "unit": unit, "sent": r.sent, "taken": r.taken, "refused": r.refused });
            self.execute(crate::pipeline::Actor::Sync, crate::pipeline::Command::Audit { op: "share.round".into(), object: unit.into(), summary }).await?;
        }
        Ok(r)
    }

    /// This copy's new entries of the unit as segments, then its tips.
    async fn share_push(&self, store: &dyn BoxStore, unit: &str, me: &str, key: &UnitKey, r: &mut Round) -> KResult<()> {
        let sent: i64 = self.read(|c| c.query_row("SELECT sent FROM unit_share WHERE unit = ?1", [unit], |x| x.get(0)).optional())?.unwrap_or(0);
        let rows = self.share_rows(unit, me, sent)?;
        let mut done = sent;
        if rows.first().is_some_and(|x| x.0 == sent + 1) {
            for chunk in rows.chunks(SEGMENT_ENTRIES) {
                let mut entries: Vec<Map<String, Value>> = chunk.iter().map(|(_, v)| v.as_object().cloned().unwrap_or_default()).collect();
                fmt::thin(&mut entries);
                let (from, to) = (chunk[0].0, chunk[chunk.len() - 1].0);
                let seg = Segment { f: fmt::FORMAT, unit: unit.into(), w: me.into(), from, to, entries: entries.into_iter().map(Value::Object).collect() };
                let path = boxfile::segment_path(unit, me, from, to);
                let bytes = self.seal_unit_file(unit, key, &path, &serde_json::to_vec(&seg).map_err(internal)?)?;
                store.write(&path, bytes).await?;
                done = to;
                r.sent += chunk.len();
            }
            self.sync_local(vec![("UPDATE unit_share SET sent = ?2 WHERE unit = ?1".into(), vec![V::Text(unit.into()), V::Integer(done)])]).await?;
        }
        let sealer = self.sealer(None, "sync")?;
        let mut wrote = BTreeMap::new();
        wrote.insert(unit.to_string(), done);
        let t = Tips { f: 1, w: me.into(), device: sealer.device_id.clone(), at: now_ms().to_string(), wrote, acks: vec![], moved: None };
        let path = tips_path(me);
        let bytes = self.seal_unit_file(unit, key, &path, &serde_json::to_vec(&t).map_err(internal)?)?;
        store.replace(&path, bytes).await
    }

    fn share_rows(&self, unit: &str, writer: &str, after: i64) -> KResult<Vec<(i64, Value)>> {
        let rows: Vec<(i64, Option<Value>)> = self.read(|c| {
            c.prepare("SELECT seq, ts, op, rid, f, data, packed, prev, hash FROM journal WHERE unit = ?1 AND writer = ?2 AND seq > ?3 ORDER BY seq")?
                .query_map(rusqlite::params![unit, writer, after], |x| {
                    let data: Vec<u8> = x.get(5)?;
                    Ok((x.get::<_, i64>(0)?, crate::apply::wire_row(unit.to_string(), writer.to_string(), x.get(0)?, x.get(1)?, x.get(2)?, x.get(3)?, x.get(4)?, &data, x.get(6)?, x.get(7)?, x.get(8)?)))
                })?
                .collect()
        })?;
        Ok(rows.into_iter().map_while(|(n, v)| v.map(|v| (n, v))).collect())
    }

    /// The other writers' segments this copy lacks, from signers that may sign here.
    async fn share_pull(&self, store: &dyn BoxStore, unit: &str, me: &str, r: &mut Round) -> KResult<()> {
        let mut incoming: Vec<Value> = Vec::new();
        for name in store.list("tips/").await? {
            let Some(w) = name.strip_prefix("tips/").filter(|w| boxfile::is_ours(&name) && !w.contains('/') && *w != me) else { continue };
            let Some(bytes) = store.read(&name).await? else { continue };
            // A writer's files always come from one device (the first seen for it here).
            let known: Option<String> = self.read(|c| c.query_row("SELECT device FROM share_signers WHERE unit = ?1 AND writer = ?2", [unit, w], |x| x.get(0)).optional())?;
            let (device, upto) = match self.share_open_as(store, unit, &name, &bytes).await? {
                Ok((signer, device, payload, member)) => {
                    let Ok(t) = serde_json::from_slice::<Tips>(&payload) else { continue };
                    if t.w != w {
                        continue;
                    }
                    if known.as_deref().is_some_and(|d| !same(d, &device)) {
                        r.notice("badBoxFile", json!({ "file": name }));
                        continue;
                    }
                    let cmd = crate::pipeline::Command::ShareSigner { unit: unit.into(), writer: w.into(), person: signer.person.clone(), device: device.clone(), org: signer.org.clone(), member };
                    self.execute(crate::pipeline::Actor::Core, cmd).await?;
                    (device, t.wrote.get(unit).copied().unwrap_or(0))
                }
                // Tips under a key this copy was not given (it was removed, the key turned over): the segments it can
                // still open are read as far as they go, from a writer it already knows (the version that removed
                // it is among them, §7.8).
                Err(("waitingForKey", _)) if known.is_some() && self.has_unit(unit)? => (known.clone().unwrap_or_default(), i64::MAX),
                Err((code, params)) => {
                    r.notice(code, params);
                    continue;
                }
            };
            // A unit this copy has nothing of yet (joining): the keeper's newest snapshot first, unless the box has
            // every writer's segments from the first.
            if !self.has_unit(unit)? {
                self.share_join_snapshot(store, unit, r).await?;
            }
            let from = self.vector_of(unit)?.get(w).copied().unwrap_or(0);
            if upto <= from {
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
            let mut next = from + 1;
            for (a, b, seg_name) in segs {
                if b < next {
                    continue;
                }
                if a > next {
                    r.notice("gapInBox", json!({ "unit": unit, "writer": w, "from": next }));
                    break;
                }
                let Some(bytes) = store.read(&seg_name).await? else { break };
                let (dev, payload) = match self.share_open(store, unit, &seg_name, &bytes).await? {
                    Ok((_, dev, payload)) => (dev, payload),
                    Err(("waitingForKey", _)) if upto == i64::MAX => break,
                    Err(_) => {
                        r.notice("badBoxFile", json!({ "file": seg_name }));
                        break;
                    }
                };
                let seg: Option<Segment> = serde_json::from_slice(&payload).ok();
                let Some(seg) = seg.filter(|s| s.w == w && s.unit == unit && s.from == a && s.to == b && same(&dev, &device)) else {
                    r.notice("badBoxFile", json!({ "file": seg_name }));
                    break;
                };
                incoming.extend(seg.entries.into_iter().filter(|e| e["n"].as_i64().is_some_and(|n| n >= next && n <= upto)));
                next = b + 1;
            }
        }
        if incoming.is_empty() {
            return Ok(());
        }
        let rep = self.apply_entries(incoming).await?;
        r.taken += rep["taken"].as_u64().unwrap_or(0) as usize;
        r.waiting = rep["waiting"].as_u64().unwrap_or(0) as usize;
        r.refused += rep["refused"].as_u64().unwrap_or(0) as usize;
        r.notices.extend(rep["notices"].as_array().cloned().unwrap_or_default());
        Ok(())
    }

    /// D849: a member of an organisation, with no key of `unit` yet, asks its keeper for one — a request in the box
    /// signed in each organisation's name this person keeps books for (the keeper takes the one its table names).
    async fn share_ask(&self, store: &dyn BoxStore, unit: &str) -> KResult<()> {
        let Some(s) = self.person_store() else { return Ok(()) };
        for ms in s.book_memberships() {
            let Ok(sealer) = self.sealer(Some(&ms.org), "sync") else { continue };
            let path = ask_path(unit, &sealer.device_id, &ms.org);
            if store.read(&path).await?.is_some() {
                continue;
            }
            let block = onedesk_formats::seal::make_block(&sealer, &ask_message(unit, &sealer.device_id), true).map_err(|e| internal(format!("{e:?}")))?;
            let doc = json!({ "format": ASK_FORMAT, "unit": unit, "device": sealer.device_id, "signature": block });
            store.write(&path, serde_json::to_vec(&doc).map_err(internal)?).await?;
        }
        Ok(())
    }

    /// D849: the devices that asked for `unit`'s key in the name of an organisation its newest version names (with
    /// the membership's title), the membership not revoked: `(device, root, box key)` as [`Inner::member_devices`].
    async fn share_asked(&self, store: &dyn BoxStore, unit: &str) -> KResult<Vec<crate::locks::Device>> {
        let Some((m, _)) = self.read(|c| crate::members::latest(c, unit))? else { return Ok(vec![]) };
        let known = |root: &str| self.known_person(root);
        let mut out = Vec::new();
        for name in store.list(&format!("{unit}/asks/")).await? {
            if !boxfile::is_ours(&name) {
                continue;
            }
            let Some(bytes) = store.read(&name).await? else { continue };
            let Ok(doc) = serde_json::from_slice::<Value>(&bytes) else { continue };
            let (Some(device), Ok(block)) = (doc["device"].as_str(), serde_json::from_value::<onedesk_formats::seal::SealFile>(doc["signature"].clone())) else { continue };
            if doc["format"] != ASK_FORMAT || doc["unit"] != unit {
                continue;
            }
            let onedesk_formats::Signing::Valid { by: Some(b), .. } = onedesk_formats::seal::verify_block(&block, &ask_message(unit, device), boxfile::ACTION, &known) else { continue };
            let Some(ms) = block.member.as_ref().and_then(|d| onedesk_formats::identity::open_membership(d).ok()) else { continue };
            if b.revoked_later || !same(&b.device, device) {
                continue;
            }
            let a = Actor { person: b.person.clone(), org: Some((ms.org.clone(), ms.title.clone())) };
            if !share::named(&m, &a, &same) {
                continue;
            }
            let card = b.card.as_ref().and_then(|c| onedesk_formats::card2::Person::open(c).ok()).or_else(|| self.known_person(&b.person));
            if let Some(card) = card.filter(|c| same(&c.root, &b.person)) {
                out.extend(self.lock_devices(&card).into_iter().filter(|d| same(&d.device, device)));
            }
        }
        Ok(out)
    }

    /// D849: the keeper cuts off the writers whose membership their organisation revoked (its card here says so): a
    /// new version with the same rows, the cutoffs, and the key turned over.
    async fn share_cut_revoked(&self, unit: &str, r: &mut Round) -> KResult<()> {
        let writers = self.read(|c| crate::members::org_writers(c, unit))?;
        let ids: Vec<String> = writers.into_iter().filter(|(org, id)| self.known_person(org).is_some_and(|o| o.revoked_at("member", id).is_some())).map(|(_, id)| id).collect();
        let Some((m, _)) = self.read(|c| crate::members::latest(c, unit))? else { return Ok(()) };
        if ids.is_empty() {
            return Ok(());
        }
        let spec = crate::members::Spec { rows: m.rows.clone(), cut_members: ids.clone(), ..Default::default() };
        let rep = self.share_members_set(unit, spec).await?;
        r.notice("membershipRevoked", json!({ "unit": unit, "v": rep["v"], "memberships": ids }));
        Ok(())
    }

    /// D850 (stage 7 §12): a box file kept as an original — its name and bytes as they were.
    #[cfg(feature = "letters")]
    pub(crate) async fn keep_box_original(&self, what: &'static str, unit: &str, path: &str, bytes: &[u8]) -> KResult<()> {
        let doc = json!({ "format": crate::originals::BOX_ORIGINAL, "unit": unit, "path": path, "file": onedesk_formats::keys::hex(bytes) });
        self.keep_json_original(what, &doc).await
    }

    /// D850: a JSON original kept once, as this workspace's (not the shared unit's: a member of a master copy writes
    /// nothing in it).
    #[cfg(feature = "letters")]
    pub(crate) async fn keep_json_original(&self, what: &'static str, doc: &Value) -> KResult<()> {
        let text = serde_json::to_vec(doc).map_err(internal)?;
        let digest = crate::blobs::hash(&text);
        let kept: bool = self.read(|c| c.query_row("SELECT EXISTS(SELECT 1 FROM originals WHERE digest = ?1 AND what = ?2)", [&digest, what], |r| r.get(0)))?;
        if !kept {
            self.keep_original_as(crate::pipeline::Actor::Core, what, None, &text, crate::blobs::TYPE_JSON).await?;
        }
        Ok(())
    }

    /// D850: a kept box file opened with this copy's keys of its book, its signature checked as when it came.
    pub(crate) fn check_box_original(&self, bytes: &[u8]) -> onedesk_formats::Signing {
        let bad = onedesk_formats::Signing::Invalid { why: onedesk_formats::Reason::BadSignature };
        let Ok(doc) = serde_json::from_slice::<Value>(bytes) else { return bad };
        let (Some(unit), Some(path), Some(file)) = (doc["unit"].as_str(), doc["path"].as_str(), doc["file"].as_str().and_then(onedesk_formats::keys::unhex)) else { return bad };
        if doc["format"] != crate::originals::BOX_ORIGINAL {
            return bad;
        }
        let Ok(epoch) = boxfile::epoch_of(&file) else { return bad };
        let known = |root: &str| self.known_person(root);
        for k in self.keys_of_epoch(unit, epoch).unwrap_or_default() {
            if let Ok((_, signing, _)) = boxfile::open_file(&k, path, &file, &known) {
                return signing;
            }
        }
        onedesk_formats::Signing::Invalid { why: onedesk_formats::Reason::Missing("key") }
    }

    /// A joining copy builds the unit from the keeper's newest snapshot (D727) and keeps it as its base (D744).
    async fn share_join_snapshot(&self, store: &dyn BoxStore, unit: &str, r: &mut Round) -> KResult<()> {
        let mut names: Vec<String> = store.list(&format!("{unit}/snap/")).await?.into_iter().filter(|n| boxfile::is_ours(n)).collect();
        names.sort();
        names.reverse();
        for name in names {
            let Some(bytes) = store.read(&name).await? else { continue };
            let Ok((_, device, payload)) = self.share_open(store, unit, &name, &bytes).await? else { continue };
            let Ok(snap) = serde_json::from_slice::<super::snapshot::Snapshot>(&payload) else { continue };
            // It carries the members versions it was taken under; it must be the newest one's keeper's (D727).
            let keeper = snap.members.last().and_then(|(_, d, _)| serde_json::from_str::<Value>(d).ok()).and_then(|v| v["keeper"].as_str().map(String::from));
            if snap.unit != unit || !keeper.is_some_and(|k| same(&k, &device)) {
                continue;
            }
            self.sync_local(vec![("UPDATE unit_share SET base = ?2 WHERE unit = ?1".into(), vec![V::Text(unit.into()), V::Blob(payload.clone())])]).await?;
            self.load_snapshot(snap).await?;
            r.notice("joinedFromSnapshot", json!({ "unit": unit }));
            return Ok(());
        }
        Ok(())
    }

    /// The keeper writes a snapshot of the shared unit (D727): only it, so a snapshot never holds what may be taken
    /// back. The members versions go with it as its side records.
    pub(crate) async fn share_snapshot(&self, store: &dyn BoxStore, unit: &str) -> KResult<bool> {
        if !self.keeper_here(unit)? {
            return Ok(false);
        }
        let me = self.my_writer()?;
        let Some((_, key)) = self.current_key(unit)? else { return Ok(false) };
        let ts = format!("{:016x}", now_ms());
        let snap = self.read(|c| super::snapshot::take(c, unit, &me, &ts))?;
        let path = super::snapshot::snap_path(unit, &ts, &me);
        let bytes = self.seal_unit_file(unit, &key, &path, &serde_json::to_vec(&snap).map_err(internal)?)?;
        store.write(&path, bytes).await?;
        Ok(true)
    }
}

/// D849: a member's request for a unit's key, in an organisation's name.
const ASK_FORMAT: &str = "onedesk-share-ask/1";

fn ask_path(unit: &str, device: &str, org: &str) -> String {
    format!("{unit}/asks/{}-{}", compact(device), compact(org))
}

fn ask_message(unit: &str, device: &str) -> Vec<u8> {
    format!("{ASK_FORMAT}\n{unit}\n{}\n", compact(device)).into_bytes()
}
