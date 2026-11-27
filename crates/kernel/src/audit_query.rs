//! Reading the audit: `audit.list` (filters, merged repeated calls) and `audit.facets`.
//! Writing audit rows is the pipeline's.

use onedesk_protocol::*;
use serde_json::{json, Value};

use crate::kernel::Inner;
use crate::store;
use crate::util::*;

impl Inner {
    pub(crate) fn audit_list(&self, f: AuditFilter) -> KResult<Vec<AuditRow>> {
        let mut wheres = vec!["1 = 1".to_string()];
        let mut args: Vec<Value> = vec![];
        let mut push = |w: &str, v: Value, wheres: &mut Vec<String>| {
            args.push(v);
            wheres.push(w.replace('?', &format!("?{}", args.len())));
        };
        if let Some(ms) = f.since_ms {
            push("at >= ?", json!(now_ms() - ms), &mut wheres);
        }
        if let Some(a) = &f.actor {
            push("actor = ?", json!(a), &mut wheres);
        }
        if let Some(src) = &f.source {
            // Round 19: an actor type — `ai` is `ai:<client>`.
            push("(actor = ? OR substr(actor, 1, length(?) + 1) = ? || ':')", json!(src), &mut wheres);
        }
        if let Some(o) = &f.operation {
            push("op = ?", json!(o), &mut wheres);
        }
        match f.result {
            Some(AuditResult::Ok) => wheres.push("result = 'ok'".into()),
            Some(AuditResult::Denied) => wheres.push("result = 'failed:denied'".into()),
            Some(AuditResult::Error) => wheres.push("result LIKE 'failed:%' AND result <> 'failed:denied'".into()),
            Some(AuditResult::Cancelled) => wheres.push("result = 'cancelled'".into()),
            Some(AuditResult::Timeout) => wheres.push("result = 'timeout'".into()),
            None => {}
        }
        if let Some(t) = f.text.as_ref().filter(|t| !t.is_empty()) {
            let like = format!("%{}%", t.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_"));
            // Every `?` of the clause becomes the same numbered argument.
            push(
                // The object's *current* name comes from `resources` at query time: names are never
                // written into audit rows, so a permanently deleted resource is not found by name.
                "(op LIKE ? ESCAPE '\\' OR object LIKE ? ESCAPE '\\' OR summary LIKE ? ESCAPE '\\' OR actor LIKE ? ESCAPE '\\' \
                 OR object IN (SELECT id FROM resources WHERE name LIKE ? ESCAPE '\\'))",
                json!(like),
                &mut wheres,
            );
        }
        let limit = f.limit.unwrap_or(200).clamp(1, 1000);
        let stmt_text = format!(
            "SELECT seq, at, actor, op, object, summary, result FROM audit WHERE {} ORDER BY seq DESC LIMIT {limit}",
            wheres.join(" AND ")
        );
        let rows: Vec<(i64, i64, String, String, String, String, String)> = self.read(|c| {
            let mut st = c.prepare(&stmt_text)?;
            let params: Vec<rusqlite::types::Value> = args
                .iter()
                .map(|v| match v {
                    Value::Number(n) => rusqlite::types::Value::Integer(n.as_i64().unwrap_or(0)),
                    other => rusqlite::types::Value::Text(other.as_str().unwrap_or_default().to_string()),
                })
                .collect();
            let rows = st.query_map(rusqlite::params_from_iter(params), |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?))
            })?;
            rows.collect()
        })?;
        rows.into_iter()
            .map(|(seq, at, actor, op, object, summary, result)| {
                let target = self.read(|c| store::get_any(c, &object))?.map(|r| r.name).unwrap_or(object);
                // D309: repeated calls merged into this row.
                let merged: Option<(i64, i64, Option<String>, i64)> = self
                    .read(|c| {
                        c.query_row("SELECT count, last_at, last_summary, failures FROM audit_counts WHERE audit_seq = ?1", [seq], |r| {
                            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
                        })
                            .map(Some)
                            .or_else(|e| if e == rusqlite::Error::QueryReturnedNoRows { Ok(None) } else { Err(e) })
                    })?
                    .filter(|(n, ..)| *n > 1);
                // Review #9: a merged row's detail also carries the last call and the failures.
                let summary = match &merged {
                    Some((_, _, last, failures)) => match serde_json::from_str::<Value>(&summary) {
                        Ok(Value::Object(mut o)) => {
                            if let Some(l) = last.as_deref().and_then(|l| serde_json::from_str::<Value>(l).ok()) {
                                o.insert("last".into(), l);
                            }
                            o.insert("failures".into(), (*failures).into());
                            Value::Object(o).to_string()
                        }
                        _ => summary,
                    },
                    None => summary,
                };
                Ok(AuditRow {
                    count: merged.as_ref().map(|(n, ..)| *n as u64),
                    last_at: merged.as_ref().map(|(_, t, ..)| *t),
                    id: seq.to_string(),
                    at,
                    source: actor.split(':').next().unwrap_or_default().to_string(),
                    actor,
                    operation: op,
                    target,
                    result: match result.as_str() {
                        "ok" => AuditResult::Ok,
                        "failed:denied" => AuditResult::Denied,
                        "cancelled" => AuditResult::Cancelled,
                        "timeout" => AuditResult::Timeout,
                        _ => AuditResult::Error,
                    },
                    detail: summary,
                })
            })
            .collect()
    }

    pub(crate) fn audit_facets(&self) -> KResult<AuditFacets> {
        let col = |c: &rusqlite::Connection, stmt_text: &str| -> rusqlite::Result<Vec<String>> {
            let mut st = c.prepare(stmt_text)?;
            let rows = st.query_map([], |r| r.get(0))?;
            rows.collect()
        };
        Ok(AuditFacets {
            actors: self.read(|c| col(c, "SELECT DISTINCT actor FROM audit ORDER BY actor"))?,
            operations: self.read(|c| col(c, "SELECT DISTINCT op FROM audit ORDER BY op"))?,
        })
    }
}
