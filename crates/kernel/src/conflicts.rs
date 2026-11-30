//! Stage 4 §12.3 (同-18): proposals “a change from another device”. A text register with more than one head shows the
//! newest; each other head with another value becomes a proposal to change the register to it. They are worked out on
//! every copy from the heads ([`refresh`]), so every copy has the same ones with the same ids, and they are this copy's
//! own: never in the journal, never in a digest. Accepting writes the proposal's value, discarding writes the value
//! shown; either write replaces every head of the register, so the proposal closes on every copy once it arrives.

use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use crate::journal::registers;
use crate::store::{self, Row};

/// `body.source` of such a proposal.
pub const SOURCE: &str = "conflict";

/// Whether a row is one of them.
pub fn is_conflict(r: &Row) -> bool {
    r.kind == store::KIND_PROPOSAL && r.body.get("source").and_then(Value::as_str) == Some(SOURCE)
}

/// The id of the proposal for the losing head `ts` of `field` of `resource`: the first 16 bytes of a SHA-256, in hex
/// like every resource id, so every copy names it alike.
pub fn proposal_id(resource: &str, field: &str, ts: &str) -> String {
    let d = Sha256::digest(format!("{resource}\n{field}\n{ts}").as_bytes());
    d.iter().take(16).map(|b| format!("{b:02x}")).collect()
}

/// Whether a register with these values is text (§12.3): name, description, tags, and body keys whose values are
/// both text.
fn text(field: &str, a: &Value, b: &Value) -> bool {
    matches!(field, "name" | "description" | "tags") || (field.starts_with("body.") && a.is_string() && b.is_string())
}

/// The proposals of `field` of `resource` as its heads are now: made for each losing head with another value, gone
/// for the heads that are not there any more.
/// The proposals a register should have: (losing head, its value, the value shown).
fn wanted(c: &Connection, row: Option<&Row>, resource: &str, field: &str) -> rusqlite::Result<Vec<(String, Value, Value)>> {
    let heads: Vec<(String, Option<String>)> = c
        .prepare_cached("SELECT ts, value FROM field_heads WHERE resource_id = ?1 AND field = ?2 ORDER BY ts")?
        .query_map(params![resource, field], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<Result<_, _>>()?;
    let mut want = Vec::new();
    if let Some(row) = row {
        // Each head with another value than the one shown (the newest's, or what a stamp fixed, §12.9).
        let shown = registers(row).remove(field).unwrap_or(Value::Null);
        for (ts, v) in &heads {
            let Some(v) = v.as_deref().and_then(|s| serde_json::from_str::<Value>(s).ok()) else { continue };
            if v != shown && text(field, &v, &shown) {
                want.push((ts.clone(), v, shown.clone()));
            }
        }
    }
    Ok(want)
}

/// The ids of the proposals every register here should have (tests: the same as [`all`]).
pub fn expected(c: &Connection) -> rusqlite::Result<Vec<String>> {
    let regs: Vec<(String, String)> = c
        .prepare("SELECT DISTINCT resource_id, field FROM field_heads WHERE field NOT IN ('place', 'deleted')")?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<Result<_, _>>()?;
    let mut out = Vec::new();
    for (id, f) in regs {
        let row = store::get_any(c, &id)?;
        for (ts, _, _) in wanted(c, row.as_ref(), &id, &f)? {
            out.push(proposal_id(&id, &f, &ts));
        }
    }
    out.sort();
    Ok(out)
}

pub fn refresh(c: &Connection, resource: &str, field: &str, at: i64) -> rusqlite::Result<()> {
    let row = store::get_any(c, resource)?;
    let want = wanted(c, row.as_ref(), resource, field)?;
    let have: Vec<String> = c
        .prepare_cached(
            "SELECT id FROM resources WHERE kind = ?1 AND json_extract(body, '$.source') = ?2 AND json_extract(body, '$.resource') = ?3 AND json_extract(body, '$.field') = ?4",
        )?
        .query_map(params![store::KIND_PROPOSAL, SOURCE, resource, field], |r| r.get(0))?
        .collect::<Result<_, _>>()?;
    let keep: Vec<String> = want.iter().map(|(ts, _, _)| proposal_id(resource, field, ts)).collect();
    for id in have.iter().filter(|h| !keep.contains(h)) {
        drop_one(c, id)?;
    }
    let Some(row) = row else { return Ok(()) };
    for ((ts, theirs, shown), id) in want.iter().zip(&keep) {
        if have.contains(id) {
            continue;
        }
        let body = json!({
            "source": SOURCE, "proposer": "sync", "status": "pending", "resource": resource, "field": field, "ts": ts,
            "items": [{ "op": "update", "id": resource, "rev": row.rev, "changes": { field: theirs }, "was": { field: shown }, "result": null }],
        });
        let unit: Option<String> = c.prepare_cached("SELECT unit FROM resources WHERE id = ?1")?.query_row([resource], |r| r.get(0)).optional()?.flatten();
        c.prepare_cached(
            "INSERT INTO resources (id, kind, tree, parent_id, ord, name, description, tags, body, origin, state, rev, created_at, created_by,
                                    updated_at, updated_by, unit, unit_root)
             VALUES (?1, ?2, ?3, NULL, 'a0', ?4, '', '[]', ?5, 'original', 'ok', 1, ?6, 'sync', ?6, 'sync', ?7, 0)",
        )?
        .execute(params![id, store::KIND_PROPOSAL, store::TREE_PROPOSALS, row.name, body.to_string(), at, unit])?;
    }
    Ok(())
}

fn drop_one(c: &Connection, id: &str) -> rusqlite::Result<()> {
    c.prepare_cached("DELETE FROM resources WHERE id = ?1")?.execute([id])?;
    c.prepare_cached("DELETE FROM revisions WHERE resource_id = ?1")?.execute([id])?;
    Ok(())
}

/// The proposals about resources permanently deleted.
pub fn drop_for(c: &Connection, ids: &[String]) -> rusqlite::Result<()> {
    for id in ids {
        let found: Vec<String> = c
            .prepare_cached("SELECT id FROM resources WHERE kind = ?1 AND json_extract(body, '$.source') = ?2 AND json_extract(body, '$.resource') = ?3")?
            .query_map(params![store::KIND_PROPOSAL, SOURCE, id], |r| r.get(0))?
            .collect::<Result<_, _>>()?;
        for p in found {
            drop_one(c, &p)?;
        }
    }
    Ok(())
}

/// The ids of every such proposal here (tests: every copy has the same).
pub fn all(c: &Connection) -> rusqlite::Result<Vec<String>> {
    c.prepare("SELECT id FROM resources WHERE kind = ?1 AND json_extract(body, '$.source') = ?2 ORDER BY id")?
        .query_map(params![store::KIND_PROPOSAL, SOURCE], |r| r.get(0))?
        .collect()
}
