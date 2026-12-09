//! Stage 7 §8 (attachment B, D729–D733): a master copy. A members version naming a `writer` (a host's device) makes
//! the unit single-writer: only the host writes its entries. A member's save of a page in it changes nothing of the
//! master copy here; it is handed in — kept in `submits`, written to `<unit>/submit/<writer>/<n>` in the shared box,
//! signed and sealed with the book key. The host takes what is handed in, in each writer's order, checks the person
//! may (by the version handed in under and by the current one, and `submit`), does it as that person, and answers
//! in `<unit>/back/<host writer>/<from>-<to>`. A member's copy learns from the answer whether it was posted (its entries
//! come as the host's) or returned (with the reason in words, attachment B §2.3).
//!
//! What a member handed in and is not posted yet is shown over the page it changes, on that member's copies only
//! ([`Inner::pending_values`]).

use std::collections::BTreeMap;

use onedesk_formats::boxfile;
use onedesk_formats::identity::same;
use onedesk_formats::share::{self, Back, BackItem, Submit, SubmitOp};
use rusqlite::types::Value as V;
use rusqlite::OptionalExtension;
use serde_json::{json, Map, Value};

use super::round::Round;
use super::BoxStore;
use crate::kernel::Inner;
use crate::util::*;

/// `submits.status` of a member's item.
pub const DRAFT: &str = "draft";
pub const SUBMITTED: &str = "submitted";

impl Inner {
    /// The single-writer unit `row` is in when this device is not its writer (a member's copy of a master copy).
    pub(crate) fn master_elsewhere(&self, unit: &str) -> KResult<bool> {
        let Some((m, _)) = self.read(|c| crate::members::latest(c, unit))? else { return Ok(false) };
        let Some(w) = m.writer else { return Ok(false) };
        Ok(!self.sealer(None, "sync").is_ok_and(|s| same(&s.device_id, &w)))
    }

    /// The unit of resource `id` when its event `event` is one its kind declares in `acts` and a member of a master
    /// copy clicked it (handed in, D755); `None`: done here as always.
    pub(crate) fn act_handed_in(&self, id: &str, event: &str) -> KResult<Option<String>> {
        let Ok(unit) = self.read(|c| crate::units::unit_of(c, id)) else { return Ok(None) };
        if !self.master_elsewhere(&unit)? {
            return Ok(None);
        }
        let Some(row) = self.read(|c| crate::store::get(c, id))? else { return Ok(None) };
        Ok(self.act_of(&row, Some(event), None).is_some().then_some(unit))
    }

    /// The master copy resource `id` is in, when this device is a member's and not its writer (D765).
    pub(crate) fn master_unit_of(&self, id: &str) -> KResult<Option<String>> {
        let Ok(unit) = self.read(|c| crate::units::unit_of(c, id)) else { return Ok(None) };
        Ok(self.master_elsewhere(&unit)?.then_some(unit))
    }

    /// The unit of resource `id` when its action `action` is one its kind declares in `acts` and a member of a master
    /// copy ran it (handed in, D765); `None`: run here as always.
    pub(crate) fn run_handed_in(&self, id: &str, action: &str) -> KResult<Option<String>> {
        let Some(unit) = self.master_unit_of(id)? else { return Ok(None) };
        let Some(row) = self.read(|c| crate::store::get(c, id))? else { return Ok(None) };
        let short = action.rsplit(':').next().unwrap_or(action);
        Ok((self.act_of(&row, None, Some(action)).is_some() || self.act_of(&row, None, Some(short)).is_some()).then_some(unit))
    }

    /// `act:<name>` of the kind's `acts` entry for an event or an action of `row`'s kind.
    pub(crate) fn act_of(&self, row: &crate::store::Row, event: Option<&str>, action: Option<&str>) -> Option<String> {
        let (_, decl) = self.registry.kind_at(&row.kind, row.plugin_version.as_deref())?;
        decl.acts.iter().find(|a| (event.is_some() && a.event.as_deref() == event) || (action.is_some() && a.action.as_deref() == action)).map(|a| format!("act:{}", a.name))
    }

    /// A member's save in a master copy (attachment B §3.1): kept to hand in; the next round with the box hands it in.
    pub(crate) async fn submit_save(&self, unit: &str, target: &str, values: &Map<String, Value>, basis: Option<i64>) -> KResult<i64> {
        self.submit_op(unit, SubmitOp::Save { target: target.into(), create: None, base: json!({ "rev": basis }), values: values.clone() }).await
    }

    /// Something to hand in, kept as a draft until the next round.
    pub(crate) async fn submit_op(&self, unit: &str, op: SubmitOp) -> KResult<i64> {
        let me = self.my_writer()?;
        let seq: i64 = self.read(|c| c.query_row("SELECT COALESCE(max(seq), 0) + 1 FROM submits WHERE unit = ?1 AND writer = ?2", [unit, &me], |r| r.get(0)))?;
        self.sync_local(vec![(
            "INSERT INTO submits (unit, writer, seq, proposal, op, chain, status, back, at) VALUES (?1, ?2, ?3, '', ?4, NULL, 'draft', NULL, ?5)".into(),
            vec![V::Text(unit.into()), V::Text(me), V::Integer(seq), V::Text(serde_json::to_string(&op).map_err(internal)?), V::Integer(now_ms())],
        )])
        .await?;
        Ok(seq)
    }

    /// What this copy handed in for resource `id` and is not posted yet: bind path → value, the later over the
    /// earlier (shown over the master copy's values, attachment B §3.2).
    pub(crate) fn pending_values(&self, unit: &str, id: &str) -> KResult<Map<String, Value>> {
        let ops: Vec<String> = self.read(|c| c.prepare("SELECT op FROM submits WHERE unit = ?1 AND status IN ('draft', 'submitted') ORDER BY writer, seq")?.query_map([unit], |r| r.get(0))?.collect())?;
        let mut out = Map::new();
        for op in ops {
            if let Ok(SubmitOp::Save { target, values, .. }) = serde_json::from_str::<SubmitOp>(&op) {
                if target == id {
                    out.extend(values);
                }
            }
        }
        Ok(out)
    }

    /// `host.units.status`'s part about what is handed in: counts by status, and the returned ones with their reason.
    pub(crate) fn submit_status(&self, unit: &str) -> KResult<Value> {
        let rows: Vec<(i64, String, Option<String>, String)> =
            self.read(|c| c.prepare("SELECT seq, status, back, op FROM submits WHERE unit = ?1 ORDER BY writer, seq")?.query_map([unit], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?.collect())?;
        let mut counts: BTreeMap<String, i64> = BTreeMap::new();
        let mut returned = Vec::new();
        for (seq, status, back, op) in rows {
            *counts.entry(status.clone()).or_default() += 1;
            if status == share::RETURNED {
                let b: Value = back.as_deref().and_then(|b| serde_json::from_str(b).ok()).unwrap_or(Value::Null);
                let target = serde_json::from_str::<SubmitOp>(&op).map(|o| o.target().to_string()).unwrap_or_default();
                returned.push(json!({ "n": seq, "target": target, "code": b["code"], "params": b["params"], "text": b["text"] }));
            }
        }
        Ok(json!({ "counts": counts, "returned": returned }))
    }

    /// A member: what is handed in and not in the box yet goes there; the host's answers are read.
    pub(crate) async fn submit_round(&self, store: &dyn BoxStore, unit: &str, me: &str, key: &boxfile::UnitKey, r: &mut Round) -> KResult<()> {
        let Some((m, _)) = self.read(|c| crate::members::latest(c, unit))? else { return Ok(()) };
        let mv = share::mv(&m);
        let drafts: Vec<(i64, String, Option<i64>)> =
            self.read(|c| c.prepare("SELECT seq, op, chain FROM submits WHERE unit = ?1 AND writer = ?2 AND status = 'draft' ORDER BY seq")?.query_map([unit, me], |x| Ok((x.get(0)?, x.get(1)?, x.get(2)?)))?.collect())?;
        let seen = self.vector_of(unit)?;
        for (seq, op, chain) in drafts {
            let op: SubmitOp = serde_json::from_str(&op).map_err(internal)?;
            let host_seen = m.writer.as_ref().and_then(|w| self.writer_of_device(unit, w).ok().flatten()).and_then(|w| seen.get(&w).copied()).unwrap_or(0);
            let item = Submit { format: share::SUBMIT_FORMAT.into(), unit: unit.into(), w: me.into(), n: seq, mv: mv.clone(), seen: host_seen, chain, op, at: now_ms() };
            let path = share::submit_path(unit, me, seq);
            let bytes = self.seal_unit_file(unit, key, &path, &serde_json::to_vec(&item).map_err(internal)?)?;
            store.write(&path, bytes.clone()).await?;
            #[cfg(feature = "letters")]
            self.keep_box_original(crate::originals::SUBMIT, unit, &path, &bytes).await?;
            self.sync_local(vec![("UPDATE submits SET status = 'submitted' WHERE unit = ?1 AND writer = ?2 AND seq = ?3".into(), vec![V::Text(unit.into()), V::Text(me.into()), V::Integer(seq)])]).await?;
            r.sent += 1;
        }
        // The host's answers.
        for name in store.list(&format!("{unit}/back/")).await? {
            if !boxfile::is_ours(&name) {
                continue;
            }
            let Some(bytes) = store.read(&name).await? else { continue };
            let Ok((_, device, payload)) = self.share_open(store, unit, &name, &bytes).await? else { continue };
            if !m.writer.as_ref().is_some_and(|w| same(w, &device)) {
                continue;
            }
            let Ok(back) = serde_json::from_slice::<Back>(&payload) else { continue };
            #[cfg(feature = "letters")]
            if back.items.iter().any(|i| i.w == me) {
                self.keep_box_original(crate::originals::BACK, unit, &name, &bytes).await?;
            }
            for it in back.items.iter().filter(|i| i.w == me) {
                let item = serde_json::to_string(it).map_err(internal)?;
                // The first time this copy reads that something of its own came back: the user is told, with why.
                let pending: bool = self.read(|c| {
                    c.query_row("SELECT EXISTS(SELECT 1 FROM submits WHERE unit = ?1 AND writer = ?2 AND seq = ?3 AND status IN ('draft', 'submitted'))", rusqlite::params![unit, me, it.n], |x| x.get(0))
                })?;
                if pending && it.result == share::RETURNED {
                    r.notice("handedBack", json!({ "unit": unit, "code": it.code, "text": it.text }));
                }
                self.sync_local(vec![(
                    "UPDATE submits SET status = ?4, back = ?5 WHERE unit = ?1 AND writer = ?2 AND seq = ?3 AND status IN ('draft', 'submitted')".into(),
                    vec![V::Text(unit.into()), V::Text(me.into()), V::Integer(it.n), V::Text(it.result.clone()), V::Text(item)],
                )])
                .await?;
            }
        }
        Ok(())
    }

    /// The writer (chain) the device `device` writes `unit` as, as this copy knows it.
    fn writer_of_device(&self, unit: &str, device: &str) -> KResult<Option<String>> {
        let rows: Vec<(String, String)> = self.read(|c| c.prepare("SELECT writer, device FROM share_signers WHERE unit = ?1")?.query_map([unit], |r| Ok((r.get(0)?, r.get(1)?)))?.collect())?;
        Ok(rows.into_iter().find(|(_, d)| same(d, device)).map(|(w, _)| w))
    }

    /// The host (attachment B §4): every item handed in and not done yet, each writer's in order (a gap waits), done
    /// as the person who handed it in; the answers in one receipt.
    pub(crate) async fn host_round(&self, store: &dyn BoxStore, unit: &str, me: &str, key: &boxfile::UnitKey, r: &mut Round) -> KResult<()> {
        let mut by_writer: BTreeMap<String, Vec<(i64, String)>> = BTreeMap::new();
        for name in store.list(&format!("{unit}/submit/")).await? {
            if let Some((w, n)) = share::submit_parts(&name).filter(|_| boxfile::is_ours(&name)) {
                by_writer.entry(w).or_default().push((n, name));
            }
        }
        let mut items = Vec::new();
        for (w, mut list) in by_writer {
            list.sort();
            let done: i64 = self.read(|c| c.query_row("SELECT COALESCE(max(seq), 0) FROM posted WHERE unit = ?1 AND writer = ?2", [unit, &w], |x| x.get(0)))?;
            let mut next = done + 1;
            for (n, name) in list {
                if n < next {
                    continue;
                }
                if n > next {
                    break;
                }
                let Some(bytes) = store.read(&name).await? else { break };
                let item = match self.share_open(store, unit, &name, &bytes).await? {
                    Ok((actor, device, payload)) => match serde_json::from_slice::<Submit>(&payload) {
                        Ok(s) if s.unit == unit && s.w == w && s.n == n => {
                            #[cfg(feature = "letters")]
                            self.keep_box_original(crate::originals::SUBMIT, unit, &name, &bytes).await?;
                            self.post_one(unit, me, &actor, &device, &s).await?
                        }
                        _ => returned(&w, n, "badSubmit", Value::Null),
                    },
                    Err(("waitingForKey", _)) => break,
                    Err(_) => returned(&w, n, "badSubmit", Value::Null),
                };
                let text = serde_json::to_string(&item).map_err(internal)?;
                self.sync_local(vec![(
                    "INSERT OR IGNORE INTO posted (unit, writer, seq, result, item, receipt, at) VALUES (?1, ?2, ?3, ?4, ?5, NULL, ?6)".into(),
                    vec![V::Text(unit.into()), V::Text(w.clone()), V::Integer(n), V::Text(item.result.clone()), V::Text(text), V::Integer(now_ms())],
                )])
                .await?;
                items.push(item);
                next = n + 1;
            }
        }
        if items.is_empty() {
            return Ok(());
        }
        // One receipt for what was done in this round, numbered by the host's receipts.
        let from: i64 = self.read(|c| c.query_row("SELECT COALESCE(max(receipt), 0) + 1 FROM posted WHERE unit = ?1", [unit], |x| x.get(0)))?;
        let to = from;
        let back = Back { format: share::BACK_FORMAT.into(), unit: unit.into(), host: me.into(), items: items.clone() };
        let path = share::back_path(unit, me, from, to);
        let bytes = self.seal_unit_file(unit, key, &path, &serde_json::to_vec(&back).map_err(internal)?)?;
        store.write(&path, bytes.clone()).await?;
        #[cfg(feature = "letters")]
        self.keep_box_original(crate::originals::BACK, unit, &path, &bytes).await?;
        let mut stmts = Vec::new();
        for it in &items {
            stmts.push(("UPDATE posted SET receipt = ?4 WHERE unit = ?1 AND writer = ?2 AND seq = ?3".to_string(), vec![V::Text(unit.into()), V::Text(it.w.clone()), V::Integer(it.n), V::Integer(from)]));
        }
        self.sync_local(stmts).await?;
        r.notice("posted", json!({ "unit": unit, "posted": items.iter().filter(|i| i.result == share::POSTED).count(), "returned": items.iter().filter(|i| i.result == share::RETURNED).count() }));
        Ok(())
    }

    /// One item: checked against the version it was handed in under and the current one, then done as its person.
    async fn post_one(&self, unit: &str, me: &str, actor: &share::Actor, device: &str, s: &Submit) -> KResult<BackItem> {
        let (w, n) = (s.w.as_str(), s.n);
        let current = self.read(|c| crate::members::latest(c, unit))?.map(|(m, _)| m);
        let then = self.read(|c| crate::members::all(c, unit))?.into_iter().filter_map(|(_, data, _)| serde_json::from_str::<serde_json::Map<String, Value>>(&data).ok()).filter_map(|b| share::read_members(&b).ok()).find(|m| share::mv(m) == s.mv);
        let (Some(current), Some(then)) = (current, then) else { return Ok(returned(w, n, "badMembers", Value::Null)) };
        // The item before it in the same piece of work was returned: so is this one.
        if let Some(prev) = s.chain {
            let r: Option<String> = self.read(|c| c.query_row("SELECT result FROM posted WHERE unit = ?1 AND writer = ?2 AND seq = ?3", rusqlite::params![unit, w, prev], |x| x.get(0)).optional())?;
            if r.as_deref() == Some(share::RETURNED) {
                return Ok(returned(w, n, "chain", Value::Null));
            }
        }
        let target = s.op.target().to_string();
        let in_unit = |id: &str| self.read(|c| crate::units::unit_of(c, id)).is_ok_and(|u| u == unit);
        // A page made and handed in (D765): it is not here yet; its kind and parent say what it is, and the parent is in
        // the unit (the unit's root when none is given).
        let made = match &s.op {
            SubmitOp::Save { create: Some(c), .. } => Some(c.clone()),
            _ => None,
        };
        let (kind, row) = match &made {
            Some(c) => {
                let kind = c.get("kind").and_then(Value::as_str).unwrap_or_default().to_string();
                let parent = c.get("parent").and_then(Value::as_str).unwrap_or(unit).to_string();
                if self.read(|c| crate::store::get(c, &parent))?.is_none() || !in_unit(&parent) {
                    return Ok(returned(w, n, "notFound", Value::Null));
                }
                if self.read(|c| crate::store::get_any(c, &target))?.is_some() {
                    return Ok(returned(w, n, "idTaken", Value::Null));
                }
                (kind, None)
            }
            None => {
                let Some(row) = self.read(|c| crate::store::get(c, &target))?.filter(|_| in_unit(&target)) else { return Ok(returned(w, n, "notFound", Value::Null)) };
                (row.kind.clone(), Some(row))
            }
        };
        let change = match (&s.op, &row) {
            (SubmitOp::Save { .. }, None) => "create".to_string(),
            (SubmitOp::Save { .. }, Some(_)) => "edit".to_string(),
            (SubmitOp::Event { event, .. }, Some(r)) => self.act_of(r, Some(event), None).unwrap_or_else(|| "edit".into()),
            (SubmitOp::Run { action, .. }, Some(r)) => self.act_of(r, None, Some(action)).unwrap_or_else(|| "edit".into()),
            (SubmitOp::Move { .. }, _) => "move".to_string(),
            (SubmitOp::Delete { .. }, _) => "delete".to_string(),
            _ => return Ok(returned(w, n, "badSubmit", Value::Null)),
        };
        let may = |m: &share::Members, change: &str| share::may(m, actor, &kind, change, &|a, b| same(a, b));
        if !(may(&then, "submit") && may(&current, "submit") && may(&then, &change) && may(&current, &change)) {
            return Ok(returned(w, n, "noRight", Value::Null));
        }
        let before: i64 = self.read(|c| c.query_row("SELECT COALESCE(max(seq), 0) FROM journal WHERE unit = ?1 AND writer = ?2", [unit, me], |x| x.get(0)))?;
        let who = crate::pipeline::Actor::Person { who: format!("{}/{}", actor.person, device) };
        let name = self.contact_name(&actor.person).unwrap_or_default();
        let actor_ctx = json!({ "person": actor.person, "name": name });
        let done: KResult<Option<Value>> = match &s.op {
            SubmitOp::Save { values, create: Some(c), .. } => {
                let mut changes = match crate::pipeline::Changes::from_bind_map(&values.clone().into_iter().collect()) {
                    Ok(ch) => ch,
                    Err(_) => return Ok(returned(w, n, "badSubmit", Value::Null)),
                };
                let Some((plugin, decl)) = self.registry.kind(&kind) else { return Ok(returned(w, n, "needPlugin", json!({ "kind": kind }))) };
                let mut body = decl.defaults.clone();
                for (k, v) in std::mem::take(&mut changes.body) {
                    if !v.is_null() {
                        body.insert(k, v);
                    }
                }
                let parent = c.get("parent").and_then(Value::as_str).unwrap_or(unit).to_string();
                let new = crate::pipeline::NewResource {
                    kind: kind.clone(),
                    tree: None,
                    parent: Some(parent),
                    name: changes.name.clone().filter(|x| !x.trim().is_empty()).unwrap_or_else(|| decl.new_name.as_deref().map(|k| plugin.text(k, None)).unwrap_or_else(|| kind.clone())),
                    description: changes.description.clone().unwrap_or_default(),
                    tags: changes.tags.clone().unwrap_or_default(),
                    body,
                    plugin_version: Some(plugin.version.clone()),
                };
                self.execute(who, crate::pipeline::Command::CreateAs { id: target.clone(), n: new }).await.map(|_| None)
            }
            SubmitOp::Save { values, .. } => match crate::pipeline::Changes::from_bind_map(&values.clone().into_iter().collect()) {
                Ok(changes) => self.execute(who, crate::pipeline::Command::Update { id: target.clone(), changes, basis: None, overwrite: vec![] }).await.map(|_| None),
                Err(_) => return Ok(returned(w, n, "badSubmit", Value::Null)),
            },
            SubmitOp::Move { parent, before: b, .. } => {
                let dest = match (b, parent) {
                    (Some(b), _) => crate::pipeline::MoveDest::Before(b.clone()),
                    (None, p) => crate::pipeline::MoveDest::Inside(Some(p.clone().unwrap_or_else(|| unit.to_string()))),
                };
                let ok = match &dest {
                    crate::pipeline::MoveDest::Before(x) | crate::pipeline::MoveDest::After(x) | crate::pipeline::MoveDest::Inside(Some(x)) => in_unit(x),
                    crate::pipeline::MoveDest::Inside(None) => false,
                };
                if !ok {
                    return Ok(returned(w, n, "notFound", Value::Null));
                }
                self.execute(who, crate::pipeline::Command::Move { id: target.clone(), dest }).await.map(|_| None)
            }
            SubmitOp::Delete { .. } => self.execute(who, crate::pipeline::Command::Delete { id: target.clone() }).await.map(|_| None),
            SubmitOp::Run { action, input, params, .. } => {
                // The action as the member ran it (attachment B §4.2 step 5): their `ctx.actor`; what it writes is theirs.
                let p = onedesk_protocol::RunStartParams {
                    tab_id: format!("host:{w}/{n}"),
                    target: format!("resource:{target}"),
                    resource_id: Some(target.clone()),
                    action: action.clone(),
                    env_id: None,
                    input: input.as_object().cloned().unwrap_or_default().into_iter().collect(),
                    params: params.as_object().cloned().unwrap_or_default().into_iter().filter_map(|(k, v)| v.as_str().map(|v| (k, v.to_string()))).collect(),
                    locale: None,
                    result_run: None,
                };
                match self.run_for(p, format!("{}/{}", actor.person, device), actor_ctx.clone()).await? {
                    (_, Some(r)) if r.status == "success" => Ok(None),
                    (_, Some(r)) => {
                        let err = r.error.clone().unwrap_or(Value::Null);
                        match err.get("refuse").filter(|x| x.is_object()) {
                            Some(refuse) => Ok(Some(refuse.clone())),
                            None => Ok(Some(json!({ "code": "runFailed", "params": { "status": r.status }, "message": err.get("message").cloned().unwrap_or(Value::Null) }))),
                        }
                    }
                    (_, None) => Ok(Some(json!({ "code": "runFailed", "params": { "status": "timeout" } }))),
                }
            }
            SubmitOp::Event { event, context, .. } => {
                // The page event as the member clicked it (attachment B §4.2 step 5): their `ctx.actor`, their
                // context; what it puts into the page is saved as theirs.
                let cx: onedesk_protocol::PageContext = serde_json::from_value(context.clone()).unwrap_or_default();
                let p = onedesk_protocol::PageEventParams { target: format!("resource:{target}"), event: event.clone(), context: Some(cx) };
                match self.page_event_as(p, None, Some((actor_ctx.clone(), format!("{}/{}", actor.person, device)))).await {
                    Ok((_, Some(refuse))) => Ok(Some(refuse)),
                    Ok((out, None)) => match out.changes.filter(|c| !c.is_empty()) {
                        Some(ch) => match crate::pipeline::Changes::from_bind_map(&ch) {
                            Ok(changes) => self.execute(who, crate::pipeline::Command::Update { id: target.clone(), changes, basis: None, overwrite: vec![] }).await.map(|_| None),
                            Err(_) => Ok(None),
                        },
                        None => Ok(None),
                    },
                    Err(e) => Err(e),
                }
            }
        };
        match done {
            Ok(None) => {
                let entries: Vec<i64> = self.read(|c| c.prepare("SELECT seq FROM journal WHERE unit = ?1 AND writer = ?2 AND seq > ?3 ORDER BY seq")?.query_map(rusqlite::params![unit, me, before], |x| x.get(0))?.collect())?;
                Ok(BackItem { w: w.into(), n, result: share::POSTED.into(), entries, code: None, params: Value::Null, text: String::new() })
            }
            Ok(Some(refuse)) => {
                let code = refuse.get("code").and_then(Value::as_str).unwrap_or("refused").chars().take(64).collect::<String>();
                let text = label_text(refuse.get("message"));
                Ok(BackItem { text, ..returned(w, n, &code, refuse.get("params").cloned().unwrap_or(Value::Null)) })
            }
            Err(e) => Ok(returned(w, n, &e.params.get("reason").cloned().unwrap_or_else(|| format!("{:?}", e.code)), json!(e.params))),
        }
    }
}

fn returned(w: &str, n: i64, code: &str, params: Value) -> BackItem {
    BackItem { w: w.into(), n, result: share::RETURNED.into(), entries: vec![], code: Some(code.into()), params, text: String::new() }
}

/// A plugin's message as one sentence (a label in several languages: the first there is — the host writes the
/// reason down as the plugin gave it, attachment B §2.3).
fn label_text(v: Option<&Value>) -> String {
    let s = match v {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Object(o)) => o.get("zh-CN").or_else(|| o.get("en-US")).or_else(|| o.values().next()).and_then(Value::as_str).unwrap_or_default().to_string(),
        _ => String::new(),
    };
    s.chars().take(500).collect()
}


