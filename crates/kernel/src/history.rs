//! History and restore of a resource: `resource.history` (one entry per field a revision changed)
//! and `resource.restore` (one field back to what it was before a revision).

use std::collections::{BTreeMap, BTreeSet};

use onedesk_protocol::*;
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::Value;

use crate::kernel::Inner;
use crate::params as P;
use crate::pipeline::{Actor, Changes, Command, ParamChange};
use crate::store::{self, Row, TREE_PLUGIN_STATE};
use crate::util::*;

/// Stage 4 §17.3 (migration 0023): a revision that did not change the body stores its snapshot without it, and
/// `body_at` names the revision whose snapshot holds it. Every reader of a snapshot goes through here.
pub(crate) fn snapshot_at(c: &Connection, id: &str, rev: i64) -> rusqlite::Result<Option<String>> {
    let found: Option<(String, Option<i64>)> = c
        .prepare_cached("SELECT snapshot, body_at FROM revisions WHERE resource_id = ?1 AND rev = ?2")?
        .query_row(params![id, rev], |r| Ok((r.get(0)?, r.get(1)?)))
        .optional()?;
    found.map(|(snap, body_at)| with_body(c, id, snap, body_at)).transpose()
}

/// `snap` with the body put back from revision `body_at` (unchanged when it is `None`).
pub(crate) fn with_body(c: &Connection, id: &str, snap: String, body_at: Option<i64>) -> rusqlite::Result<String> {
    let Some(at) = body_at else { return Ok(snap) };
    let mut v: Value = serde_json::from_str(&snap).unwrap_or(Value::Null);
    if let Some(o) = v.as_object_mut() {
        o.insert("body".into(), body_of(c, id, at)?);
    }
    Ok(v.to_string())
}

/// The body stored in revision `rev` (an empty object when there is none).
fn body_of(c: &Connection, id: &str, rev: i64) -> rusqlite::Result<Value> {
    let body: Option<String> = c
        .prepare_cached("SELECT json_extract(snapshot, '$.body') FROM revisions WHERE resource_id = ?1 AND rev = ?2")?
        .query_row(params![id, rev], |r| r.get(0))
        .optional()?
        .flatten();
    Ok(body.and_then(|b| serde_json::from_str(&b).ok()).unwrap_or_else(|| Value::Object(Default::default())))
}

/// For a new revision of `r`: the revision whose stored body equals `r.body`, when the last revision's body is it
/// (`None` = store the body). `fields` are the changed fields; a change of the body or parameters skips the check.
pub(crate) fn unchanged_body_at(c: &Connection, r: &Row, fields: &[String]) -> rusqlite::Result<Option<i64>> {
    let touches_body = |f: &String| f == "*" || f == "body" || f.starts_with("body.") || f.starts_with("params");
    if fields.is_empty() || fields.iter().any(touches_body) {
        return Ok(None);
    }
    let last: Option<(i64, Option<i64>)> = c
        .prepare_cached("SELECT rev, body_at FROM revisions WHERE resource_id = ?1 AND rev < ?2 ORDER BY rev DESC LIMIT 1")?
        .query_row(params![r.id, r.rev], |x| Ok((x.get(0)?, x.get(1)?)))
        .optional()?;
    let Some((rev, body_at)) = last else { return Ok(None) };
    let holder = body_at.unwrap_or(rev);
    let stored = body_of(c, &r.id, holder)?;
    let mine = serde_json::to_value(&r.body).unwrap_or(Value::Null);
    Ok((stored == mine).then_some(holder))
}

/// Text form of a snapshot value for history (objects as compact JSON).
fn text(v: Option<&Value>) -> String {
    match v {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(s)) => s.clone(),
        Some(other) => other.to_string(),
    }
}

/// Field path → value of a snapshot, for every field history knows.
fn fields_of(snap: &Value) -> BTreeMap<String, String> {
    let mut m = BTreeMap::new();
    let Some(o) = snap.as_object() else { return m };
    for k in ["name", "description"] {
        m.insert(k.to_string(), text(o.get(k)));
    }
    let tags = o.get("tags").and_then(Value::as_array).map(|a| a.is_empty()).unwrap_or(true);
    m.insert("tags".into(), if tags { String::new() } else { text(o.get("tags")) });
    m.insert("parent".into(), text(o.get("parentId")));
    // The order among the siblings: a key since stage 4 (`ord`), a number in older snapshots (`pos`).
    m.insert("pos".into(), text(o.get("ord").or_else(|| o.get("pos"))));
    m.insert("deleted".into(), if o.get("deletedAt").is_some_and(|v| !v.is_null()) { "true".into() } else { String::new() });
    if let Some(body) = o.get("body").and_then(Value::as_object) {
        for (k, v) in body {
            if k == P::PARAMS_KEY {
                if let Some(ps) = v.as_object() {
                    for (n, p) in ps {
                        m.insert(format!("params.{n}"), text(p.get("value")));
                    }
                }
            } else {
                m.insert(format!("body.{k}"), text(Some(v)));
            }
        }
    }
    m
}

impl Inner {
    pub fn history(&self, id: &str) -> KResult<Vec<HistoryEntry>> {
        let row = self.read(|c| store::get_any(c, id))?.ok_or_else(|| not_found("resource"))?;
        if row.tree.as_deref() == Some(TREE_PLUGIN_STATE) {
            return Err(not_found("resource"));
        }
        type Rev = (i64, i64, String, String, String, Option<String>, Option<String>, Option<i64>);
        let revs: Vec<Rev> = self.read(|c| {
            let mut st = c.prepare_cached(
                "SELECT rev, at, actor, op, snapshot, restored_from, commit_ref, body_at FROM revisions WHERE resource_id = ?1 ORDER BY rev",
            )?;
            let rows = st.query_map([id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?, r.get(7)?)))?;
            rows.collect()
        })?;
        // §17.3: the last revision that stores a body (the ones after it that did not change it point at it).
        let mut last_body: Option<(i64, Value)> = None;
        let mut out = Vec::new();
        let mut prev: BTreeMap<String, String> = BTreeMap::new();
        for (rev, at, actor, op, snap, restored_from, commit_ref, body_at) in revs {
            // D487 §29: an accepted item of a proposal.
            let proposal = self.history_proposal(commit_ref.as_deref());
            let mut snap: Value = serde_json::from_str(&snap).unwrap_or(Value::Null);
            match body_at {
                None => {
                    if let Some(b) = snap.get("body") {
                        last_body = Some((rev, b.clone()));
                    }
                }
                Some(at) => {
                    let body = match &last_body {
                        Some((r, b)) if *r == at => b.clone(),
                        _ => self.read(|c| body_of(c, id, at))?,
                    };
                    if let Some(o) = snap.as_object_mut() {
                        o.insert("body".into(), body);
                    }
                }
            }
            let cur = fields_of(&snap);
            let keys: BTreeSet<&String> = prev.keys().chain(cur.keys()).collect();
            let mut changed: Vec<(String, String, String)> = keys
                .into_iter()
                .filter_map(|k| {
                    let (b, a) = (prev.get(k).cloned().unwrap_or_default(), cur.get(k).cloned().unwrap_or_default());
                    (b != a).then(|| (k.clone(), b, a))
                })
                .collect();
            // `pos` only when nothing else changed (§6 of the plan); never for a creation.
            if changed.iter().any(|(k, _, _)| k != "pos") || op == "create" {
                changed.retain(|(k, _, _)| k != "pos");
            }
            for (field, before, after) in changed {
                out.push(HistoryEntry {
                    id: format!("{rev}:{field}"),
                    at,
                    actor: actor.clone(),
                    op: op.clone(),
                    field,
                    before,
                    after,
                    restored_from: restored_from.clone(),
                    proposal: proposal.clone(),
                    rev: Some(rev),
                });
            }
            prev = cur;
        }
        out.reverse();
        // Stage 4 §18.1: what lost to another copy's later write, newest first among the rest.
        let mut lost = self.overridden_entries(id)?;
        if !lost.is_empty() {
            out.append(&mut lost);
            out.sort_by_key(|e| std::cmp::Reverse(e.at));
        }
        Ok(out)
    }

    pub(crate) async fn restore_entry(&self, id: &str, entry: &str) -> KResult<()> {
        let (rev, field) = entry.split_once(':').ok_or_else(|| invalid_params("entryId"))?;
        // Stage 4 §18.1: a value another copy's later write overrode goes back as it was.
        if let Some(n) = rev.strip_prefix('o') {
            return self.restore_overridden(id, n, field, entry).await;
        }
        let rev: i64 = rev.parse().map_err(|_| invalid_params("entryId"))?;
        let row = self.live_row(id)?;
        if row.tree.as_deref() == Some(TREE_PLUGIN_STATE) {
            return Err(not_found("resource"));
        }
        // The snapshot before that revision; a field restored from before creation is emptied.
        let before: Value = self
            .read(|c| {
                let found: Option<(String, Option<i64>)> = c
                    .query_row(
                        "SELECT snapshot, body_at FROM revisions WHERE resource_id = ?1 AND rev < ?2 ORDER BY rev DESC LIMIT 1",
                        params![id, rev],
                        |r| Ok((r.get(0)?, r.get(1)?)),
                    )
                    .optional()?;
                found.map(|(snap, body_at)| with_body(c, id, snap, body_at)).transpose()
            })?
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or(Value::Null);
        let exists: bool = self.read(|c| {
            c.query_row("SELECT EXISTS(SELECT 1 FROM revisions WHERE resource_id = ?1 AND rev = ?2)", params![id, rev], |r| r.get(0))
        })?;
        if !exists {
            return Err(not_found("entry"));
        }
        let snap: Option<Row> = serde_json::from_value(before).ok();
        let mut changes = Changes::default();
        let mut parent = None;
        match field {
            "name" => changes.name = Some(snap.as_ref().map(|s| s.name.clone()).ok_or_else(|| invalid("nothingBefore"))?),
            "description" => changes.description = Some(snap.as_ref().map(|s| s.description.clone()).unwrap_or_default()),
            "tags" => changes.tags = Some(snap.as_ref().map(|s| s.tags.clone()).unwrap_or_default()),
            "parent" => parent = Some(snap.as_ref().and_then(|s| s.parent_id.clone())),
            f => {
                if let Some(k) = f.strip_prefix("body.") {
                    changes.body.insert(k.into(), snap.as_ref().and_then(|s| s.body.get(k).cloned()).unwrap_or(Value::Null));
                } else if let Some(n) = f.strip_prefix("params.") {
                    changes.params.insert(n.into(), ParamChange::Exact(snap.as_ref().and_then(|s| P::get(s, n))));
                } else {
                    return Err(invalid("notRestorable"));
                }
            }
        }
        // §7.6 “其他情形” (review #10): restored content from a snapshot bound to another version.
        let mut version = None;
        let snap_version = snap.as_ref().and_then(|s| s.plugin_version.clone());
        if field.starts_with("body.") && snap_version.is_some() && snap_version != row.plugin_version {
            let sv = snap_version.clone().unwrap_or_default();
            let pid = crate::manifest::Registry::split(&row.kind).map(|(p, _)| p.to_string()).unwrap_or_default();
            if self.registry.version(&pid, &sv).is_some() {
                // That version is still installed: the restored content goes back to it.
                version = Some(sv);
            } else {
                // Gone: the active version takes it over if it can, by `migrate`.
                let to = self.registry.plugin(&pid).filter(|p| p.upgrades_from(&sv)).ok_or_else(|| invalid("needsVersion"))?;
                let mut old = row.clone();
                for (k, v) in &changes.body {
                    if v.is_null() {
                        old.body.remove(k);
                    } else {
                        old.body.insert(k.clone(), v.clone());
                    }
                }
                old.plugin_version = Some(sv);
                let item = self.migrate_rows(to, std::slice::from_ref(&old)).await?.remove(0);
                changes.body = row.body.keys().map(|k| (k.clone(), Value::Null)).collect();
                changes.body.extend(item.body);
                version = Some(to.version.clone());
            }
        }
        self.execute(Actor::User, Command::Restore { id: id.into(), changes, parent, entry: entry.into(), version }).await?;
        Ok(())
    }
}

impl Inner {
    /// `resource.restore` of an `overridden` entry (`o<n>:<field>`): the field gets the value that lost.
    async fn restore_overridden(&self, id: &str, n: &str, field: &str, entry: &str) -> KResult<()> {
        let n: i64 = n.parse().map_err(|_| invalid_params("entryId"))?;
        self.live_row(id)?;
        let value: String = self
            .read(|c| {
                c.query_row("SELECT value FROM overridden WHERE id = ?1 AND resource_id = ?2 AND field = ?3", params![n, id, field], |r| r.get(0))
                    .optional()
            })?
            .ok_or_else(|| not_found("entry"))?;
        let v: Value = serde_json::from_str(&value).unwrap_or(Value::Null);
        let mut changes = Changes::default();
        if let Some(k) = field.strip_prefix("body.") {
            changes.body.insert(k.into(), v);
        } else if let Some(p) = field.strip_prefix("params.") {
            // A parameter's register holds the whole entry (`{ type, value }`).
            changes.params.insert(p.into(), ParamChange::Exact(serde_json::from_value::<P::Param>(v).ok()));
        } else {
            return Err(invalid("notRestorable"));
        }
        self.execute(Actor::User, Command::Restore { id: id.into(), changes, parent: None, entry: entry.into(), version: None }).await?;
        Ok(())
    }

    /// Stage 4 §18.1: the values of fields that are not text which lost to another copy's later write, as history
    /// entries (`before` the value shown then, `after` the one that lost).
    pub(crate) fn overridden_entries(&self, id: &str) -> KResult<Vec<HistoryEntry>> {
        self.read(|c| {
            let mut st = c.prepare_cached("SELECT id, field, value, shown, at, actor FROM overridden WHERE resource_id = ?1 ORDER BY id")?;
            let rows = st.query_map([id], |r| {
                let (n, field, value, shown): (i64, String, String, String) = (r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?);
                // A parameter shows its value, as the other history entries do.
                let param = field.starts_with("params.");
                let t = |s: &str| {
                    let v = serde_json::from_str::<Value>(s).ok();
                    text(if param { v.as_ref().and_then(|v| v.get("value")) } else { v.as_ref() })
                };
                Ok(HistoryEntry {
                    id: format!("o{n}:{field}"),
                    at: r.get(4)?,
                    actor: r.get(5)?,
                    op: "overridden".into(),
                    field,
                    before: t(&shown),
                    after: t(&value),
                    restored_from: None,
                    proposal: None,
                    rev: None,
                })
            })?;
            rows.collect()
        })
    }
}
