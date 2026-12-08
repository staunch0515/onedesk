//! Stage 4 §21.2 (同-43): the digest of a sync unit — what two copies compare to know they hold the same.
//!
//! SHA-256 over, in a fixed order: every resource of the unit by id (kind, plugin version, `unit_root`, every
//! register's value and the timestamps of all its heads, where it wants to be, whether it was put in the trash
//! itself, its stamps and what they fixed), the unit's side records (by timestamp), its tombstones (by id). This copy's own columns, local parameters
//! and everything derived (where a resource actually is, `deleted_at`, the search index, history) are left out.

use std::collections::BTreeMap;

use rusqlite::{params, Connection};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use crate::journal::{heads, registers};
use crate::store;

/// The digest of every unit this copy has: unit → lower-case hex.
pub fn all(c: &Connection) -> rusqlite::Result<BTreeMap<String, String>> {
    let units: Vec<String> = c
        .prepare(
            "SELECT DISTINCT unit FROM resources WHERE unit IS NOT NULL AND tree IS NOT ?1 AND external_key IS NULL
             UNION SELECT DISTINCT unit FROM aux_log UNION SELECT DISTINCT unit FROM purged",
        )?
        .query_map([store::TREE_PLUGIN_STATE], |r| r.get(0))?
        .collect::<Result<_, _>>()?;
    // A unit with nothing synced in it (only this copy's own things — a conflict proposal — say) is not one.
    let mut out = BTreeMap::new();
    for u in units {
        if parts(c, &u)?.is_empty() {
            continue;
        }
        out.insert(u.clone(), unit(c, &u)?);
    }
    Ok(out)
}

/// What the digest of `u` is made of, as one JSON text per part (tests print it when two copies differ).
pub fn parts(c: &Connection, u: &str) -> rusqlite::Result<Vec<String>> {
    let mut out = Vec::new();
    let ids: Vec<String> = c.prepare("SELECT id FROM resources WHERE unit = ?1 ORDER BY id")?.query_map([u], |r| r.get(0))?.collect::<Result<_, _>>()?;
    for id in ids {
        let Some(r) = store::get_any(c, &id)? else { continue };
        if crate::journal::is_local(c, &r)? || crate::conflicts::is_conflict(&r) {
            continue;
        }
        let mut regs = serde_json::Map::new();
        for (k, v) in registers(&r) {
            regs.insert(k.clone(), json!({ "v": v, "h": heads(c, &r.id, &k)? }));
        }
        let place: Option<String> = c
            .prepare_cached("SELECT value FROM field_heads WHERE resource_id = ?1 AND field = 'place' ORDER BY ts DESC LIMIT 1")?
            .query_row([&r.id], |x| x.get(0))
            .ok()
            .flatten();
        let place: Value = place.and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_else(|| json!({ "parent": r.parent_id, "ord": r.ord }));
        // Stage 7: where a shared book stands is each person's own shelf (同-7).
        let root_of_shared = r.id == u && crate::members::is_shared(c, u)?;
        let (place, place_heads) = if root_of_shared { (Value::Null, Vec::new()) } else { (place, heads(c, &r.id, "place")?) };
        let deleted: Option<String> = c
            .prepare_cached("SELECT value FROM field_heads WHERE resource_id = ?1 AND field = 'deleted' ORDER BY ts DESC LIMIT 1")?
            .query_row([&r.id], |x| x.get(0))
            .ok()
            .flatten();
        let deleted = deleted.and_then(|s| serde_json::from_str::<Value>(&s).ok()).is_some_and(|v| !v.is_null());
        // Its stamps and what they fixed (§12.9).
        let stamps: Vec<String> = c.prepare_cached("SELECT ts FROM stamps WHERE resource_id = ?1 ORDER BY ts")?.query_map([&r.id], |x| x.get(0))?.collect::<Result<_, _>>()?;
        let fixed: Vec<(String, String)> =
            c.prepare_cached("SELECT field, value FROM stamp_values WHERE resource_id = ?1 ORDER BY field")?.query_map([&r.id], |x| Ok((x.get(0)?, x.get(1)?)))?.collect::<Result<_, _>>()?;
        out.push(
            json!({
                "id": r.id, "kind": r.kind, "pluginVersion": r.plugin_version, "unitRoot": r.unit_root, "registers": regs,
                "stamps": stamps, "fixed": fixed,
                "place": { "v": place, "h": place_heads },
                "deleted": { "v": deleted, "h": heads(c, &r.id, "deleted")? },
            })
            .to_string(),
        );
    }
    // Side records: as they came, by timestamp (`data` is what every copy wrote alike); none about a permanently
    // deleted resource. The writer records are each copy's own bookkeeping.
    let mut st = c.prepare("SELECT ts, what, rid, data FROM aux_log WHERE unit = ?1 AND what <> 'writer' ORDER BY ts")?;
    let aux: Vec<(String, String, Option<String>, String)> =
        st.query_map([u], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?.collect::<Result<_, _>>()?;
    for (ts, what, rid, data) in aux {
        let data: Value = serde_json::from_str(&data).unwrap_or(Value::Null);
        out.push(json!({ "aux": ts, "what": what, "id": rid, "data": data }).to_string());
    }
    let mut st = c.prepare("SELECT id, ts FROM purged WHERE unit = ?1 ORDER BY id")?;
    let tomb: Vec<(String, String)> = st.query_map(params![u], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<Result<_, _>>()?;
    for (id, ts) in tomb {
        out.push(json!({ "purged": id, "ts": ts }).to_string());
    }
    Ok(out)
}

/// The digest of unit `u`.
pub fn unit(c: &Connection, u: &str) -> rusqlite::Result<String> {
    let mut h = Sha256::new();
    for p in parts(c, u)? {
        h.update(p.as_bytes());
        h.update(b"\n");
    }
    Ok(h.finalize().iter().map(|b| format!("{b:02x}")).collect())
}
