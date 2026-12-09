//! Stage 7 §7.4 (attachment A §5, D726, D744): taking back what turned out not to count. A members version arrived
//! with cutoffs, and this copy had taken entries of a cut-off writer past them (it saw them before the version).
//!
//! The unit is built again in the same transaction: its rows go, its base (the snapshot this copy was built from, or
//! nothing) comes back, and every entry of its journal is taken again through the stage 4 rules and the members
//! table — the versions already here stay, so what is past a cutoff is judged so whatever comes first. That needs every
//! entry since the base: a shared unit's journal is not cleaned here in this stage (D744), and the keeper — the only
//! one writing snapshots of it (D727) — had not seen what is taken back (its cutoff is what it saw).
//!
//! What does not count becomes a proposal on every copy alike ([`propose`]): one per writer and range, with an id
//! worked out from them, this copy's own like the proposals of a conflict (never in the journal, never in a digest).

use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};

use crate::apply::Report;
use crate::journal::State;
use crate::pipeline::{db_err, Tx};
use crate::store::{self, Row};
use crate::util::KResult;

/// `body.source` of a proposal made of what a cut-off writer wrote.
pub const SOURCE: &str = "retracted";

/// Whether a row is such a proposal.
pub fn is_retracted(r: &Row) -> bool {
    r.kind == store::KIND_PROPOSAL && r.body.get("source").and_then(Value::as_str) == Some(SOURCE)
}

/// The id of the proposal of `writer`'s entries `from`–`to` in `unit`: alike on every copy.
pub fn proposal_id(unit: &str, writer: &str, from: i64, to: i64) -> String {
    let d = Sha256::digest(format!("{unit}\n{writer}\n{from}\n{to}").as_bytes());
    d.iter().take(16).map(|b| format!("{b:02x}")).collect()
}

thread_local! {
    /// Set while a unit is being built again: the entries taken again are judged with every version and cutoff
    /// already here, so taking them never starts another rebuild (which would never end).
    static REBUILDING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Whether this thread is building a unit again.
pub(crate) fn rebuilding() -> bool {
    REBUILDING.with(|r| r.get())
}

/// Builds `unit` again (see the module).
pub(crate) fn rebuild(cx: &Tx<'_>, st: &mut State, unit: &str, rep: &mut Report) -> KResult<()> {
    REBUILDING.with(|r| r.set(true));
    let out = rebuild_inner(cx, st, unit, rep);
    REBUILDING.with(|r| r.set(false));
    out
}

fn rebuild_inner(cx: &Tx<'_>, st: &mut State, unit: &str, rep: &mut Report) -> KResult<()> {
    let c: &Connection = cx.tx;
    let entries: Vec<Value> = c
        .prepare("SELECT writer, seq, ts, op, rid, f, data, packed, prev, hash FROM journal WHERE unit = ?1 ORDER BY writer, seq")
        .map_err(db_err)?
        .query_map([unit], |x| {
            let data: Vec<u8> = x.get(6)?;
            Ok(crate::apply::wire_row(unit.to_string(), x.get(0)?, x.get(1)?, x.get(2)?, x.get(3)?, x.get(4)?, x.get(5)?, &data, x.get(7)?, x.get(8)?, x.get(9)?))
        })
        .map_err(db_err)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(db_err)?
        .into_iter()
        .flatten()
        .collect();
    // What was waiting waits again (D764): `clear` empties the waiting list of the unit, and an entry whose turn had
    // not come would otherwise be lost here until the box offered it again.
    let mut entries = entries;
    let waits: Vec<(Vec<u8>, bool)> = c
        .prepare("SELECT data, packed FROM journal_waiting WHERE unit = ?1")
        .map_err(db_err)?
        .query_map([unit], |r| Ok((r.get(0)?, r.get(1)?)))
        .map_err(db_err)?
        .collect::<Result<_, _>>()
        .map_err(db_err)?;
    entries.extend(waits.into_iter().filter_map(|(d, p)| onedesk_formats::journal::unpack(&d, p).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok())));
    // Where the unit's root stands is the business of the unit above (同-7), or of this person (a shared book on their
    // shelf): kept as it is.
    let root: Option<(Option<String>, String)> =
        c.query_row("SELECT parent_id, ord FROM resources WHERE id = ?1", [unit], |r| Ok((r.get(0)?, r.get(1)?))).optional().map_err(db_err)?;
    let root_place: Vec<(String, Option<String>)> = c
        .prepare("SELECT ts, value FROM field_heads WHERE resource_id = ?1 AND field = 'place'")
        .map_err(db_err)?
        .query_map([unit], |r| Ok((r.get(0)?, r.get(1)?)))
        .map_err(db_err)?
        .collect::<Result<_, _>>()
        .map_err(db_err)?;
    clear(cx, unit)?;
    // A base snapshot comes only with sharing (the `sync` feature); without it there is none to load.
    #[cfg(feature = "sync")]
    {
        let base: Option<Vec<u8>> = c.query_row("SELECT base FROM unit_share WHERE unit = ?1", [unit], |r| r.get(0)).optional().map_err(db_err)?.flatten();
        if let Some(b) = base.and_then(|b| serde_json::from_slice::<Value>(&b).ok()) {
            crate::sync::snapshot::load(cx, &b)?;
        }
    }
    let again = crate::apply::apply(cx, st, &entries)?;
    rep.notices.extend(again.notices);
    if let Some((parent, ord)) = root {
        c.execute("UPDATE resources SET parent_id = ?2, ord = ?3 WHERE id = ?1", params![unit, parent, ord]).map_err(db_err)?;
        for (ts, v) in root_place {
            c.execute("INSERT OR IGNORE INTO field_heads (resource_id, field, ts, value) VALUES (?1, 'place', ?2, ?3)", params![unit, ts, v]).map_err(db_err)?;
        }
    }
    propose(c, unit, cx.at).map_err(db_err)?;
    rep.notices.push(json!({ "code": "retracted", "params": { "unit": unit } }));
    Ok(())
}

/// Stage 7 §22 item 7 (D764), for the random tests: `unit` built again as a copy would have built it receiving its
/// journal's entries batch by batch in the order given — another copy's arrival order, recorded by the test. The members
/// versions go too and come back from their entries, so a cutoff arriving part way takes back what it takes back then.
/// Entries no batch names come first, in one batch. Two honest copies must agree whatever the order (同-43).
pub(crate) fn replay(cx: &Tx<'_>, st: &mut State, unit: &str, batches: &[Vec<(String, i64)>]) -> KResult<()> {
    let c: &Connection = cx.tx;
    let mut entries: std::collections::BTreeMap<(String, i64), Value> = c
        .prepare("SELECT writer, seq, ts, op, rid, f, data, packed, prev, hash FROM journal WHERE unit = ?1")
        .map_err(db_err)?
        .query_map([unit], |x| {
            let data: Vec<u8> = x.get(6)?;
            let key: (String, i64) = (x.get(0)?, x.get(1)?);
            Ok((key, crate::apply::wire_row(unit.to_string(), x.get(0)?, x.get(1)?, x.get(2)?, x.get(3)?, x.get(4)?, x.get(5)?, &data, x.get(7)?, x.get(8)?, x.get(9)?)))
        })
        .map_err(db_err)?
        .filter_map(|r| r.ok().and_then(|(k, v)| v.map(|v| (k, v))))
        .collect();
    let named: std::collections::BTreeSet<&(String, i64)> = batches.iter().flatten().collect();
    let first: Vec<Value> = entries.iter().filter(|(k, _)| !named.contains(k)).map(|(_, v)| v.clone()).collect();
    clear(cx, unit)?;
    for q in ["DELETE FROM unit_members WHERE unit = ?1", "DELETE FROM unit_cutoffs WHERE unit = ?1"] {
        c.execute(q, [unit]).map_err(db_err)?;
    }
    #[cfg(feature = "sync")]
    {
        let base: Option<Vec<u8>> = c.query_row("SELECT base FROM unit_share WHERE unit = ?1", [unit], |r| r.get(0)).optional().map_err(db_err)?.flatten();
        if let Some(b) = base.and_then(|b| serde_json::from_slice::<Value>(&b).ok()) {
            crate::sync::snapshot::load(cx, &b)?;
        }
    }
    if !first.is_empty() {
        crate::apply::apply(cx, st, &first)?;
    }
    for batch in batches {
        let these: Vec<Value> = batch.iter().filter_map(|k| entries.remove(k)).collect();
        if !these.is_empty() {
            crate::apply::apply(cx, st, &these)?;
        }
    }
    Ok(())
}

/// Every row of `unit` and what is worked out from them goes; the members versions stay (they count, and the
/// entries are judged by them again). The journal's rows of the unit go too: they are taken again.
pub(crate) fn clear(cx: &Tx<'_>, unit: &str) -> KResult<()> {
    let c: &Connection = cx.tx;
    let ids: Vec<String> =
        c.prepare("SELECT id FROM resources WHERE unit = ?1").map_err(db_err)?.query_map([unit], |r| r.get(0)).map_err(db_err)?.collect::<Result<_, _>>().map_err(db_err)?;
    for id in &ids {
        cx.touch_ends(id)?;
        for q in [
            "DELETE FROM refs WHERE source_id = ?1",
            "UPDATE refs SET target_id = NULL WHERE target_id = ?1",
            "DELETE FROM pack_links WHERE resource_id = ?1",
            "DELETE FROM blob_uses WHERE resource_id = ?1",
            "DELETE FROM search WHERE rowid = (SELECT rowid FROM resources WHERE id = ?1)",
            "DELETE FROM resources WHERE id = ?1",
            "DELETE FROM field_heads WHERE resource_id = ?1",
            "DELETE FROM field_replaced WHERE resource_id = ?1",
            "DELETE FROM overridden WHERE resource_id = ?1",
            "DELETE FROM stamps WHERE resource_id = ?1",
            "DELETE FROM stamp_log WHERE resource_id = ?1",
            "DELETE FROM stamp_values WHERE resource_id = ?1",
        ] {
            c.execute(q, [id]).map_err(db_err)?;
        }
    }
    for q in [
        "DELETE FROM purged WHERE unit = ?1",
        "DELETE FROM aux_log WHERE unit = ?1",
        "DELETE FROM journal WHERE unit = ?1",
        "DELETE FROM journal_seen WHERE unit = ?1",
        "DELETE FROM journal_waiting WHERE unit = ?1",
    ] {
        c.execute(q, [unit]).map_err(db_err)?;
    }
    Ok(())
}

/// A journal row past a cutoff: writer, number, op, resource, data, packed.
type CutRow = (String, i64, String, Option<String>, Vec<u8>, bool);
/// One entry of it, read: number, op, resource, body.
type CutEntry = (i64, String, Option<String>, Map<String, Value>);

/// The proposals of what does not count past a cutoff (§5 step 4), one per writer and range, as the journal says now.
pub(crate) fn propose(c: &Connection, unit: &str, at: i64) -> rusqlite::Result<()> {
    let rows: Vec<CutRow> = c
        .prepare("SELECT writer, seq, op, rid, data, packed FROM journal WHERE unit = ?1 AND refused = 'afterCutoff' ORDER BY writer, seq")?
        .query_map([unit], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?)))?
        .collect::<Result<_, _>>()?;
    let mut by_writer: std::collections::BTreeMap<String, Vec<CutEntry>> = Default::default();
    for (w, n, op, rid, data, packed) in rows {
        let body = onedesk_formats::journal::unpack(&data, packed).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok()).and_then(|v| v.as_object().cloned()).unwrap_or_default();
        by_writer.entry(w).or_default().push((n, op, rid, body));
    }
    let want: Vec<String> = by_writer.iter().map(|(w, es)| proposal_id(unit, w, es[0].0, es[es.len() - 1].0)).collect();
    // The ones of an earlier range (more came since) go; the ones wanted and here stay as they are (maybe adopted).
    let have: Vec<String> = c
        .prepare("SELECT id FROM resources WHERE kind = ?1 AND json_extract(body, '$.source') = ?2 AND unit = ?3")?
        .query_map(params![store::KIND_PROPOSAL, SOURCE, unit], |r| r.get(0))?
        .collect::<Result<_, _>>()?;
    for id in have.iter().filter(|h| !want.contains(h)) {
        c.execute("DELETE FROM resources WHERE id = ?1", [id])?;
    }
    for ((w, es), id) in by_writer.iter().zip(&want) {
        if have.contains(id) {
            continue;
        }
        // Named after the book (D768): the shell says whose changes they are and that they are not in force.
        let title: String = c.query_row("SELECT name FROM resources WHERE id = ?1", [unit], |r| r.get(0)).optional()?.unwrap_or_default();
        let person = es.iter().find_map(|(_, _, _, b)| b.get("by").and_then(|b| b.get("person")).and_then(Value::as_str).filter(|p| !p.is_empty()).map(String::from));
        let mut items = Vec::new();
        for (_, op, rid, b) in es {
            let fields = || -> Map<String, Value> {
                b.get("fields").and_then(Value::as_object).into_iter().flatten().filter_map(|(k, w)| w.get("v").map(|v| (k.clone(), v.clone()))).collect()
            };
            match (op.as_str(), rid) {
                ("set", Some(id)) => items.push(json!({ "op": "update", "id": id, "changes": fields(), "result": null })),
                ("create", Some(_)) => {
                    let f = fields();
                    let parent = b.get("place").and_then(|p| p.get("parent")).cloned().unwrap_or(Value::Null);
                    let name = f.get("name").cloned().unwrap_or(json!(""));
                    let values: Map<String, Value> = f.into_iter().filter_map(|(k, v)| k.strip_prefix("body.").map(|k| (k.to_string(), v))).collect();
                    items.push(json!({ "op": "create", "kind": b.get("kind"), "parent": parent, "name": name, "values": values, "result": null }));
                }
                ("delete", Some(id)) => items.push(json!({ "op": "delete", "id": id, "result": null })),
                _ => {}
            }
        }
        let body = json!({
            "source": SOURCE, "proposer": person.clone().map(|p| format!("person:{p}")).unwrap_or_else(|| "sync".into()), "status": "pending",
            "unit": unit, "writer": w, "from": es[0].0, "to": es[es.len() - 1].0, "person": person, "items": items,
        });
        c.execute(
            "INSERT INTO resources (id, kind, tree, parent_id, ord, name, description, tags, body, origin, state, rev, created_at, created_by,
                                    updated_at, updated_by, unit, unit_root)
             VALUES (?1, ?2, ?3, NULL, 'a0', ?7, '', '[]', ?4, 'original', 'ok', 1, ?5, 'sync', ?5, 'sync', ?6, 0)",
            params![id, store::KIND_PROPOSAL, store::TREE_PROPOSALS, body.to_string(), at, unit, title],
        )?;
    }
    Ok(())
}
