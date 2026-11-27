//! History and restore of a resource: `resource.history` (one entry per field a revision changed)
//! and `resource.restore` (one field back to what it was before a revision).

use std::collections::{BTreeMap, BTreeSet};

use onedesk_protocol::*;
use rusqlite::params;
use serde_json::Value;

use crate::kernel::Inner;
use crate::params as P;
use crate::pipeline::{Actor, Changes, Command, ParamChange};
use crate::store::{self, Row, TREE_PLUGIN_STATE};
use crate::util::*;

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
    m.insert("pos".into(), text(o.get("pos")));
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
        type Rev = (i64, i64, String, String, String, Option<String>, Option<String>);
        let revs: Vec<Rev> = self.read(|c| {
            let mut st = c.prepare_cached(
                "SELECT rev, at, actor, op, snapshot, restored_from, commit_ref FROM revisions WHERE resource_id = ?1 ORDER BY rev",
            )?;
            let rows = st.query_map([id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?)))?;
            rows.collect()
        })?;
        let mut out = Vec::new();
        let mut prev: BTreeMap<String, String> = BTreeMap::new();
        for (rev, at, actor, op, snap, restored_from, commit_ref) in revs {
            // D487 §29: an accepted item of a proposal.
            let proposal = self.history_proposal(commit_ref.as_deref());
            let cur = fields_of(&serde_json::from_str(&snap).unwrap_or(Value::Null));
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
        Ok(out)
    }

    pub(crate) async fn restore_entry(&self, id: &str, entry: &str) -> KResult<()> {
        let (rev, field) = entry.split_once(':').ok_or_else(|| invalid_params("entryId"))?;
        let rev: i64 = rev.parse().map_err(|_| invalid_params("entryId"))?;
        let row = self.live_row(id)?;
        if row.tree.as_deref() == Some(TREE_PLUGIN_STATE) {
            return Err(not_found("resource"));
        }
        // The snapshot before that revision; a field restored from before creation is emptied.
        let before: Value = self
            .read(|c| {
                c.query_row(
                    "SELECT snapshot FROM revisions WHERE resource_id = ?1 AND rev < ?2 ORDER BY rev DESC LIMIT 1",
                    params![id, rev],
                    |r| r.get::<_, String>(0),
                )
                .map(Some)
                .or_else(|e| if e == rusqlite::Error::QueryReturnedNoRows { Ok(None) } else { Err(e) })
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
