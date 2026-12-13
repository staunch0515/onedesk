//! Stage 4 §12, §13.2 (同-10, 同-18, 同-19): taking in another copy's journal entries.
//!
//! [`apply`] runs in one transaction of the writer (actor `sync`). Every entry goes through §12.1: already taken →
//! skipped; its chain not there yet → waiting (`gap`); chain broken → refused; format too new, clock a day ahead,
//! the resource (or a new one's parent) not there yet → waiting; about a permanently deleted resource → taken and
//! dropped. Taken entries are kept in `journal` as they came (with their writer and number), so they are never taken
//! twice and can be passed on. Waiting ones are tried again after every entry taken, and at every later call.
//!
//! **Registers** merge by their heads ([`merge`]): a write removes the heads it replaced (or notes them in
//! `field_replaced` when they have not arrived yet), and becomes a head unless a known write replaced it. The value is
//! the newest head's. The result depends only on which writes are known, not on their order (同-10).
//!
//! **Places**: the place register holds where each resource wants to be; `resources.parent_id` is where it is. A
//! place whose parent was permanently deleted, or that closes a loop, is put at the top of the tree (§12.6, §12.12,
//! §12.15); which resource of a loop moves is decided by the data alone (the newest place), so every copy picks the
//! same.

use std::collections::{BTreeSet, HashMap};

use onedesk_formats::journal as fmt;
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Map, Value};

use crate::journal::{heads, registers, State};
use crate::pipeline::{db_err, Tx};
use crate::store::{self, Row};
use crate::util::KResult;

/// A timestamp more than this far ahead of this computer's clock waits (§7).
const AHEAD_MS: u64 = 24 * 3600 * 1000;

/// What a call did.
#[derive(Debug, Default)]
pub struct Report {
    pub taken: usize,
    pub skipped: usize,
    pub waiting: usize,
    pub refused: usize,
    /// `journal.notice` codes with their params (§12.14).
    pub notices: Vec<Value>,
}

impl Report {
    pub fn json(&self) -> Value {
        json!({ "taken": self.taken, "skipped": self.skipped, "waiting": self.waiting, "refused": self.refused, "notices": self.notices })
    }
}

/// One incoming entry: its parsed content, or `None` when it was blanked by a permanent deletion.
struct Incoming {
    unit: String,
    writer: String,
    seq: i64,
    ts: String,
    op: String,
    rid: Option<String>,
    prev: String,
    hash: String,
    f: i64,
    body: Option<Map<String, Value>>,
}

fn parse(v: &Value) -> Option<Incoming> {
    let o = v.as_object()?;
    let s = |k: &str| o.get(k).and_then(Value::as_str).map(String::from);
    let blanked = o.get("purged").and_then(Value::as_bool) == Some(true);
    Some(Incoming {
        unit: s("unit")?,
        writer: s("w")?,
        seq: o.get("n")?.as_i64()?,
        ts: s("ts")?,
        op: s("op")?,
        rid: s("id"),
        prev: s("prev").unwrap_or_default(),
        hash: s("hash")?,
        f: o.get("f").and_then(Value::as_i64).unwrap_or(fmt::FORMAT as i64),
        body: (!blanked).then(|| o.clone()),
    })
}

/// The stored form of an entry, as it is passed on: its content, or the blanked marker with its place in the chain.
fn wire(e: &Incoming) -> Value {
    match &e.body {
        Some(b) => Value::Object(b.clone()),
        None => json!({ "purged": true, "unit": e.unit, "w": e.writer, "n": e.seq, "ts": e.ts, "op": e.op, "id": e.rid,
                        "prev": e.prev, "hash": e.hash, "f": e.f }),
    }
}

enum Verdict {
    Take,
    Skip,
    Wait(&'static str),
    Refuse(&'static str),
    /// Stage 7 (attachment A §4, D748): kept for the chain, marked, never taken.
    Reject(&'static str),
}

fn known(c: &Connection, e: &Incoming) -> rusqlite::Result<bool> {
    // A chain has no holes, so everything up to its noted end is here (or was, before the journal was cleaned).
    let upto: Option<i64> =
        c.prepare_cached("SELECT upto FROM journal_seen WHERE unit = ?1 AND writer = ?2")?.query_row(params![e.unit, e.writer], |r| r.get(0)).optional()?;
    if upto.is_some_and(|u| e.seq <= u) {
        return Ok(true);
    }
    c.prepare_cached("SELECT 1 FROM journal WHERE unit = ?1 AND writer = ?2 AND seq = ?3")?
        .query_row(params![e.unit, e.writer, e.seq], |_| Ok(()))
        .optional()
        .map(|x| x.is_some())
}

fn exists(c: &Connection, id: &str) -> rusqlite::Result<bool> {
    c.prepare_cached("SELECT 1 FROM resources WHERE id = ?1")?.query_row([id], |_| Ok(())).optional().map(|x| x.is_some())
}

/// D844: whether this copy takes part in `unit` through a shared box (its members table may not be here yet): its
/// journal is then never blanked, as a shared unit's is not.
fn shared_here(c: &Connection, unit: &str) -> rusqlite::Result<bool> {
    c.prepare_cached("SELECT 1 FROM unit_share WHERE unit = ?1")?.query_row([unit], |_| Ok(())).optional().map(|x| x.is_some())
}

pub(crate) fn purged(c: &Connection, id: &str) -> rusqlite::Result<bool> {
    c.prepare_cached("SELECT 1 FROM purged WHERE id = ?1")?.query_row([id], |_| Ok(())).optional().map(|x| x.is_some())
}

/// Permanently deleted, or known to be: an entry about it came blanked (§13.3) though its `purge` has not arrived.
/// What waits for it would otherwise wait behind the `purge` in the same chain for ever.
fn gone(c: &Connection, id: &str) -> rusqlite::Result<bool> {
    Ok(purged(c, id)?
        || c.prepare_cached("SELECT 1 FROM journal WHERE rid = ?1 AND op <> 'purge' AND data = ?2 LIMIT 1")?
            .query_row(params![id, fmt::PURGED.as_bytes()], |_| Ok(()))
            .optional()?
            .is_some())
}

/// [`chain_verdict`], then, for an entry of a shared unit, whether it counts by the members table (stage 7).
fn verdict(c: &Connection, e: &Incoming, now: u64) -> rusqlite::Result<Verdict> {
    let v = chain_verdict(c, e, now)?;
    let judged = matches!(v, Verdict::Take | Verdict::Reject("notMade"));
    let (true, Some(body)) = (judged, &e.body) else { return Ok(v) };
    let entry = crate::members::Entry { unit: &e.unit, writer: &e.writer, seq: e.seq, op: &e.op, rid: e.rid.as_deref(), body };
    Ok(match crate::members::judge(c, &entry, None)? {
        crate::members::Judgement::Free | crate::members::Judgement::Counts => v,
        crate::members::Judgement::Wait(r) => Verdict::Wait(r),
        crate::members::Judgement::Reject(code) => Verdict::Reject(code),
    })
}

fn chain_verdict(c: &Connection, e: &Incoming, now: u64) -> rusqlite::Result<Verdict> {
    if known(c, e)? {
        return Ok(Verdict::Skip);
    }
    // The chain (§12.1 step 2).
    if e.seq > 1 {
        let prev: Option<String> = match crate::journal::tail(c, &e.unit, &e.writer)? {
            Some((n, h)) if n == e.seq - 1 => Some(h),
            _ => c
                .prepare_cached("SELECT hash FROM journal WHERE unit = ?1 AND writer = ?2 AND seq = ?3")?
                .query_row(params![e.unit, e.writer, e.seq - 1], |r| r.get(0))
                .optional()?,
        };
        match prev {
            None => return Ok(Verdict::Wait("gap")),
            Some(h) if h != e.prev => return Ok(Verdict::Refuse("brokenChain")),
            _ => {}
        }
    } else if !e.prev.is_empty() {
        return Ok(Verdict::Refuse("brokenChain"));
    }
    // A newer format first: its hash may be computed in a way this version does not know.
    if e.f > fmt::READS as i64 {
        return Ok(Verdict::Wait("newerFormat"));
    }
    if let Some(b) = &e.body {
        if !fmt::verify(b) {
            return Ok(Verdict::Refuse("brokenChain"));
        }
    }
    if crate::journal::parse_ts(&e.ts).is_some_and(|(ms, _)| ms > now + AHEAD_MS) {
        return Ok(Verdict::Wait("clockAhead"));
    }
    let Some(body) = &e.body else { return Ok(Verdict::Take) };
    let Some(id) = &e.rid else { return Ok(Verdict::Take) };
    // A side record about a resource (a stamp, a favourite…) needs it too.
    let needs_self = !matches!(e.op.as_str(), "create" | "in" | "purge" | "out");
    if gone(c, id)? {
        // D855: never made counts before permanently deleted, as on the copies that judged this before the deletion came.
        return Ok(if needs_self && not_made(c, &e.unit, id)? { Verdict::Reject("notMade") } else { Verdict::Take });
    }
    // What it needs must be here (§12.1 step 6): the resource, or a new one's parent; a place's parent.
    let parent_of = |v: Option<&Value>| v.and_then(|p| p.get("parent")).and_then(Value::as_str).map(String::from);
    let needs_parent = match e.op.as_str() {
        "create" | "in" => parent_of(body.get("place")),
        "place" => body.get("parent").and_then(Value::as_str).map(String::from),
        _ => None,
    };
    if let Some(p) = needs_parent {
        if !exists(c, &p)? {
            // D855: a parent never made (only by entries that do not count) is that whether or not it was since
            // permanently deleted: which of the two this copy learnt first must not decide.
            if not_made(c, &e.unit, &p)? {
                return Ok(Verdict::Reject("notMade"));
            }
            if !gone(c, &p)? {
                return Ok(Verdict::Wait("missing"));
            }
        }
    }
    if needs_self && !exists(c, id)? {
        return Ok(if not_made(c, &e.unit, id)? { Verdict::Reject("notMade") } else { Verdict::Wait("missing") });
    }
    Ok(Verdict::Take)
}

/// Stage 7 (D760): whether `id` was made in `unit` only by entries that do not count (refused by the members table, or
/// past a cutoff). What needs it can never be taken: it does not count either, alike everywhere, instead of waiting
/// for ever. Never true outside a shared unit (nothing there is refused).
fn not_made(c: &Connection, unit: &str, id: &str) -> rusqlite::Result<bool> {
    c.prepare_cached(
        "SELECT EXISTS(SELECT 1 FROM journal WHERE unit = ?1 AND rid = ?2 AND op IN ('create', 'in') AND refused IS NOT NULL)
           AND NOT EXISTS(SELECT 1 FROM journal WHERE unit = ?1 AND rid = ?2 AND op IN ('create', 'in') AND refused IS NULL)",
    )?
    .query_row(params![unit, id], |r| r.get(0))
}

/// Keeps an entry as taken (with the writer and number it came with).
fn keep(c: &Connection, e: &Incoming) -> rusqlite::Result<()> {
    let text = match &e.body {
        Some(b) => fmt::canonical(&Value::Object(b.clone())),
        None => fmt::PURGED.to_string(),
    };
    let (data, packed) = fmt::pack(&text);
    let mv = e.body.as_ref().and_then(|b| b.get("mv")).and_then(Value::as_str).and_then(onedesk_formats::share::parse_mv).map(|(v, _)| v);
    c.prepare_cached(
        "INSERT INTO journal (unit, writer, seq, ts, op, rid, f, data, packed, prev, hash, mv) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12)",
    )?
    .execute(params![e.unit, e.writer, e.seq, e.ts, e.op, e.rid, e.f, data, packed, e.prev, e.hash, mv])?;
    crate::journal::note_tail(c, &e.unit, &e.writer, e.seq, &e.hash)?;
    c.prepare_cached("DELETE FROM journal_waiting WHERE unit = ?1 AND writer = ?2 AND seq = ?3")?.execute(params![e.unit, e.writer, e.seq])?;
    // §13.3: what the journal held about a permanently deleted resource does not stay.
    if let Some(b) = &e.body {
        if let Some(id) = &e.rid {
            // Not in a shared unit (D760): its journal is what every copy judges by and builds again from (D744), and
            // every member has its entries in the shared box anyway.
            if e.op != "purge" && purged(c, id)? && !crate::members::is_shared(c, &e.unit)? && !shared_here(c, &e.unit)? {
                c.prepare_cached("UPDATE journal SET data = ?3, packed = 0 WHERE unit = ?1 AND rid = ?2 AND op <> 'purge'")?
                    .execute(params![e.unit, id, fmt::PURGED.as_bytes()])?;
            } else if e.op == "aux" {
                crate::journal::log_aux(c, &e.unit, &e.ts, Some(id), b)?;
            }
        } else if e.op == "aux" {
            crate::journal::log_aux(c, &e.unit, &e.ts, None, b)?;
        }
        if e.op == "purge" {
            let ids = b.get("ids").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str);
            let mut del = c.prepare_cached("DELETE FROM aux_log WHERE rid = ?1")?;
            for id in ids {
                del.execute([id])?;
            }
        }
    }
    Ok(())
}

fn wait(c: &Connection, e: &Incoming, reason: &str, at: i64) -> rusqlite::Result<()> {
    let (data, packed) = fmt::pack(&wire(e).to_string());
    c.prepare_cached(
        "INSERT INTO journal_waiting (unit, writer, seq, reason, data, packed, since) VALUES (?1,?2,?3,?4,?5,?6,?7)
         ON CONFLICT(unit, writer, seq) DO UPDATE SET reason = excluded.reason",
    )?
    .execute(params![e.unit, e.writer, e.seq, reason, data, packed, at])?;
    Ok(())
}

fn unwait(c: &Connection, e: &Incoming) -> rusqlite::Result<()> {
    c.prepare_cached("DELETE FROM journal_waiting WHERE unit = ?1 AND writer = ?2 AND seq = ?3")?.execute(params![e.unit, e.writer, e.seq])?;
    Ok(())
}

fn waiting(c: &Connection) -> rusqlite::Result<Vec<Incoming>> {
    let mut st = c.prepare("SELECT data, packed FROM journal_waiting ORDER BY unit, writer, seq")?;
    let rows = st.query_map([], |r| Ok((r.get::<_, Vec<u8>>(0)?, r.get::<_, bool>(1)?)))?;
    let mut out = Vec::new();
    for row in rows {
        let (data, packed) = row?;
        if let Some(e) = fmt::unpack(&data, packed).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok()).as_ref().and_then(parse) {
            out.push(e);
        }
    }
    Ok(out)
}

/// Takes in `incoming` (and whatever was waiting) in this transaction.
pub(crate) fn apply(cx: &Tx<'_>, st: &mut State, incoming: &[Value]) -> KResult<Report> {
    let c: &Connection = cx.tx;
    let now = cx.at.max(0) as u64;
    let mut rep = Report::default();
    let mut queue: Vec<Incoming> = Vec::new();
    for v in incoming {
        match parse(v) {
            Some(e) => queue.push(e),
            None => rep.refused += 1,
        }
    }
    queue.extend(waiting(c).map_err(db_err)?);
    let mut touched = Touched::default();
    // Round after round while something was taken: a taken entry may let a waiting one through.
    loop {
        let mut progress = false;
        let mut rest = Vec::new();
        // Oldest first: by time across chains (D856: what made a page is judged before what was made under it or
        // deleted it, which every honest copy wrote after it), by number within a chain (an entry whose clock was
        // turned back waits a round for the one before it).
        queue.sort_by(|a, b| (&a.unit, &a.writer, a.seq).cmp(&(&b.unit, &b.writer, b.seq)));
        queue.dedup_by(|a, b| a.unit == b.unit && a.writer == b.writer && a.seq == b.seq);
        queue.sort_by(|a, b| (&a.ts, &a.unit, &a.writer, a.seq).cmp(&(&b.ts, &b.unit, &b.writer, b.seq)));
        for e in queue {
            match verdict(c, &e, now).map_err(db_err)? {
                Verdict::Skip => {
                    // A waiting one may be here meanwhile (a snapshot that holds it was loaded): it waits no more.
                    unwait(c, &e).map_err(db_err)?;
                    rep.skipped += 1;
                }
                Verdict::Refuse(code) => {
                    unwait(c, &e).map_err(db_err)?;
                    rep.refused += 1;
                    rep.notices.push(json!({ "code": code, "params": { "writer": e.writer, "unit": e.unit } }));
                }
                Verdict::Wait(reason) => rest.push((e, reason)),
                Verdict::Reject(code) => {
                    // Stage 7: kept (later entries of the chain go on from it), marked, not taken.
                    keep(c, &e).map_err(db_err)?;
                    c.prepare_cached("UPDATE journal SET refused = ?4 WHERE unit = ?1 AND writer = ?2 AND seq = ?3")
                        .map_err(db_err)?
                        .execute(params![e.unit, e.writer, e.seq, code])
                        .map_err(db_err)?;
                    rep.refused += 1;
                    rep.notices.push(json!({ "code": "memberRefused", "params": { "writer": e.writer, "unit": e.unit, "seq": e.seq, "why": code } }));
                    if code == "afterCutoff" {
                        // What came after a cutoff becomes a proposal here as on every copy (§7.4), taken first or not.
                        touched.cut.insert(e.unit.clone());
                    }
                    // D856: what made a page, not counting, came after the page's permanent deletion was taken here: what
                    // was made under it meanwhile was taken as under a deleted page, where the copies that had this first
                    // refused it (`notMade`). Built again, in order of time, as they did.
                    if matches!(e.op.as_str(), "create" | "in") && e.rid.as_deref().map(|id| purged(c, id)).transpose().map_err(db_err)? == Some(true) {
                        touched.retract.insert(e.unit.clone());
                    }
                    progress = true;
                }
                Verdict::Take => {
                    take(cx, &e, &mut touched, &mut rep)?;
                    keep(c, &e).map_err(db_err)?;
                    st.clock.observe(&e.ts, now);
                    rep.taken += 1;
                    progress = true;
                }
            }
        }
        if !progress {
            rep.waiting = rest.len();
            for (e, reason) in &rest {
                wait(c, e, reason, cx.at).map_err(db_err)?;
                if matches!(*reason, "clockAhead" | "newerFormat") {
                    rep.notices.push(json!({ "code": reason, "params": { "writer": e.writer, "unit": e.unit } }));
                }
            }
            break;
        }
        queue = rest.into_iter().map(|(e, _)| e).collect();
    }
    // Stage 7 §7.4 (D744): a members version cut off entries taken here already: the unit is built again from what
    // counts, and what does not becomes a proposal.
    let mut retract = std::mem::take(&mut touched.retract);
    if crate::share_rebuild::rebuilding() {
        retract.clear();
    }
    for unit in &retract {
        crate::share_rebuild::rebuild(cx, st, unit, &mut rep)?;
    }
    for unit in touched.cut.iter().filter(|u| !retract.contains(*u)) {
        crate::share_rebuild::propose(c, unit, cx.at).map_err(db_err)?;
    }
    settle(c, &touched.places, &mut rep.notices).map_err(db_err)?;
    forget_cover(c).map_err(db_err)?;
    for id in touched.deletions.iter().chain(touched.places.iter()) {
        if exists(c, id).map_err(db_err)? {
            crate::journal::derive_deleted(c, id).map_err(db_err)?;
        }
    }
    Ok(rep)
}

/// What the taken entries touched, to work out again once at the end.
#[derive(Default)]
struct Touched {
    places: BTreeSet<String>,
    deletions: BTreeSet<String>,
    rows: BTreeSet<String>,
    registers: BTreeSet<(String, String)>,
    /// Shared units to build again (stage 7 §7.4).
    retract: BTreeSet<String>,
    /// Units with entries refused past a cutoff (their proposal is made again).
    cut: BTreeSet<String>,
}

/* ------------------------------------------------------------------ registers */

/// The value a resource shows for a register.
fn shown(c: &Connection, r: &Row, field: &str) -> rusqlite::Result<Value> {
    Ok(match field {
        "place" => intended(c, r)?,
        "deleted" => {
            let v: Option<Option<String>> = c
                .prepare_cached("SELECT value FROM field_heads WHERE resource_id = ?1 AND field = 'deleted' ORDER BY ts DESC LIMIT 1")?
                .query_row([&r.id], |x| x.get(0))
                .optional()?;
            v.flatten().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or(Value::Null)
        }
        f => registers(r).remove(f).unwrap_or(Value::Null),
    })
}

/// Where a resource wants to be: its place register's newest head (stored when it is not where it is).
fn intended(c: &Connection, r: &Row) -> rusqlite::Result<Value> {
    let stored: Option<Option<String>> = c
        .prepare_cached("SELECT value FROM field_heads WHERE resource_id = ?1 AND field = 'place' ORDER BY ts DESC LIMIT 1")?
        .query_row([&r.id], |x| x.get(0))
        .optional()?;
    Ok(stored.flatten().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_else(|| json!({ "parent": r.parent_id, "ord": r.ord })))
}

fn place_ts(c: &Connection, id: &str) -> rusqlite::Result<String> {
    Ok(heads(c, id, "place")?.pop().unwrap_or_else(|| "0".into()))
}

/// Whether a write with timestamp `ts` was ever taken or written here.
fn seen(c: &Connection, ts: &str) -> rusqlite::Result<bool> {
    c.prepare_cached("SELECT 1 FROM journal WHERE ts = ?1")?.query_row([ts], |_| Ok(())).optional().map(|x| x.is_some())
}

/// Merges a write of register `field` of resource `r` (§12.2). Returns the register's new value when the one shown
/// changed. The deletion register keeps every head's value; the others keep the losers' only (the winner's is on the
/// row), except a place that is not where it wants to be (`settle` stores that).
fn merge(c: &Connection, r: &Row, field: &str, ts: &str, replaced: &[String], v: &Value) -> rusqlite::Result<Option<Value>> {
    // The deletion register's value is not on the row; a place's is kept until `settle` has put the row there; a
    // stamped register shows what the stamp fixed (§12.9), so every head keeps its own.
    let pin = if fixable(field) { fixed(c, &r.id, field)? } else { None };
    let keep_all = field == "deleted" || field == "place" || pin.is_some();
    let rows: Vec<(String, Option<String>)> = c
        .prepare_cached("SELECT ts, value FROM field_heads WHERE resource_id = ?1 AND field = ?2 ORDER BY ts")?
        .query_map(params![r.id, field], |x| Ok((x.get(0)?, x.get(1)?)))?
        .collect::<Result<_, _>>()?;
    let current = shown(c, r, field)?;
    // The opening balance is a head while nothing is stored; make it explicit when another head joins it.
    let mut hs: Vec<(String, Option<String>)> = if rows.is_empty() { vec![("0".into(), None)] } else { rows };
    let winner_before = hs.last().map(|h| h.0.clone()).unwrap_or_default();
    for x in replaced {
        if let Some(i) = hs.iter().position(|h| &h.0 == x) {
            hs.remove(i);
        }
        // Not arrived yet (it may stand here only through a moved page's content, §8.3): when it comes, it is
        // replaced already. (A write whose entry was cleaned from the journal, stage 5 §10.1, is noted here once
        // more when a later write replaces it: a row nothing will ever take away, and nothing reads but the write.)
        if x != "0" && !seen(c, x)? {
            c.prepare_cached("INSERT OR IGNORE INTO field_replaced (resource_id, field, ts) VALUES (?1, ?2, ?3)")?.execute(params![r.id, field, x])?;
        }
    }
    // The opening value is the one the resource was made with: every write was made after it, by a copy that had the
    // resource, so it replaces it — directly or through the writes it replaced. A copy that built the resource from
    // a snapshot or a moved page's content may not know which head that was (§25.12); the opening value goes anyway.
    if ts != "0" {
        hs.retain(|h| h.0 != "0");
    }
    let replaced_before: bool = c
        .prepare_cached("DELETE FROM field_replaced WHERE resource_id = ?1 AND field = ?2 AND ts = ?3")?
        .execute(params![r.id, field, ts])?
        > 0;
    if !replaced_before && !hs.iter().any(|h| h.0 == ts) {
        hs.push((ts.to_string(), Some(v.to_string())));
        hs.sort_by(|a, b| a.0.cmp(&b.0));
    }
    // The value of each head that stays: the old winner's is the row's until now.
    let winner_after = hs.last().map(|h| h.0.clone());
    for h in hs.iter_mut() {
        if h.1.is_none() {
            h.1 = Some(if h.0 == winner_before { current.to_string() } else { Value::Null.to_string() });
        }
    }
    c.prepare_cached("DELETE FROM field_heads WHERE resource_id = ?1 AND field = ?2")?.execute(params![r.id, field])?;
    let only_opening = hs.len() == 1 && hs[0].0 == "0";
    if !only_opening {
        let mut ins = c.prepare_cached("INSERT INTO field_heads (resource_id, field, ts, value) VALUES (?1, ?2, ?3, ?4)")?;
        for (t, val) in &hs {
            let winner = Some(t) == winner_after.as_ref();
            let stored = if winner && !keep_all { None } else { val.clone() };
            ins.execute(params![r.id, field, t, stored])?;
        }
    }
    let new_value: Value = match (&pin, hs.last()) {
        (Some(fv), _) => fv.clone(),
        (None, Some((_, Some(val)))) => serde_json::from_str(val).unwrap_or(Value::Null),
        _ => current.clone(),
    };
    Ok((new_value != current || winner_after.as_deref() != Some(winner_before.as_str())).then_some(new_value))
}

/// Puts a register's value on a row.
pub(crate) fn put(r: &mut Row, field: &str, v: &Value) {
    match field {
        "name" => r.name = v.as_str().unwrap_or_default().to_string(),
        "description" => r.description = v.as_str().unwrap_or_default().to_string(),
        "tags" => r.tags = serde_json::from_value(v.clone()).unwrap_or_default(),
        "defaultEnv" => r.default_env = v.as_str().map(String::from),
        "pluginVersion" => r.plugin_version = v.as_str().map(String::from),
        f => {
            if let Some(n) = f.strip_prefix("params.") {
                let ps = r.body.entry(crate::params::PARAMS_KEY.to_string()).or_insert_with(|| json!({}));
                if let Some(o) = ps.as_object_mut() {
                    if v.is_null() {
                        o.remove(n);
                    } else {
                        o.insert(n.to_string(), v.clone());
                    }
                }
            } else if let Some(k) = f.strip_prefix("body.") {
                if v.is_null() {
                    r.body.remove(k);
                } else {
                    r.body.insert(k.to_string(), v.clone());
                }
            }
        }
    }
}

/* ------------------------------------------------------------------ taking one entry */

fn take(cx: &Tx<'_>, e: &Incoming, t: &mut Touched, rep: &mut Report) -> KResult<()> {
    let c: &Connection = cx.tx;
    let Some(body) = &e.body else { return Ok(()) };
    if e.op == onedesk_formats::share::UNIT_OP {
        // Stage 7: a members version (it counts: `verdict` said so).
        if let Ok(m) = onedesk_formats::share::read_members(body) {
            let first = !crate::members::is_shared(c, &e.unit).map_err(db_err)?;
            if !crate::members::take_version(c, &e.unit, &e.ts, &m).map_err(db_err)?.is_empty() {
                t.retract.insert(e.unit.clone());
            }
            // D844: the first version here, after other writers' entries were taken unchecked: built again, so they
            // are judged by it as on every copy that had it first.
            if first {
                let others: bool = c
                    .prepare_cached("SELECT EXISTS(SELECT 1 FROM journal WHERE unit = ?1 AND writer <> ?2 AND refused IS NULL AND op <> ?3)")
                    .map_err(db_err)?
                    .query_row(params![e.unit, e.writer, onedesk_formats::share::UNIT_OP], |r| r.get(0))
                    .map_err(db_err)?;
                if others {
                    t.retract.insert(e.unit.clone());
                }
            }
        }
        return Ok(());
    }
    let Some(id) = e.rid.as_deref() else { return aux(cx, e, body) };
    // Stage 5 §25.12: the row came from a snapshot that held this entry already.
    if matches!(e.op.as_str(), "set" | "place" | "in" | "delete" | "undelete") && covered(c, id, e).map_err(db_err)? {
        return Ok(());
    }
    if gone(c, id).map_err(db_err)? && e.op != "purge" {
        return Ok(());
    }
    *cx.source.borrow_mut() = Some(format!("journal:{}/{}", e.writer, e.seq));
    match e.op.as_str() {
        "create" => {
            // §12.11: kept as it came; it is read-only here until the plugin is installed.
            if let Some(k) = body.get("kind").and_then(Value::as_str).filter(|k| !cx.rules.contains_key(*k)) {
                rep.notices.push(json!({ "code": "needPlugin", "params": { "id": id, "kind": k, "version": body.get("pluginVersion") } }));
            }
            if !exists(c, id).map_err(db_err)? {
                create(cx, &e.unit, id, body, &e.ts, None)?;
                t.places.insert(id.to_string());
            }
        }
        "in" => {
            // The page and what is below it, when they are not here yet; then its place.
            for item in body.get("items").and_then(Value::as_array).into_iter().flatten() {
                let Some(iid) = item.get("id").and_then(Value::as_str) else { continue };
                if !exists(c, iid).map_err(db_err)? && !purged(c, iid).map_err(db_err)? {
                    create(cx, &e.unit, iid, item.as_object().unwrap_or(&Map::new()), &e.ts, Some(item))?;
                    t.places.insert(iid.to_string());
                }
            }
            let place = body.get("place").cloned().unwrap_or(Value::Null);
            if !place_known(c, id, e).map_err(db_err)? {
                set_place(cx, id, &e.ts, &list(body.get("r")), &place, t)?;
            }
        }
        "set" => {
            let Some(mut row) = store::get_any(c, id).map_err(db_err)? else { return Ok(()) };
            let mut changed = Vec::new();
            for (f, w) in body.get("fields").and_then(Value::as_object).into_iter().flatten() {
                let before = registers(&row).remove(f).unwrap_or(Value::Null);
                // Stage 5 §8.3: a value left out is written again later in the same chain and never shows; it still
                // replaces what it replaced, standing for the value shown until that later write.
                let v = if fmt::thinned(w) { before.clone() } else { w.get("v").cloned().unwrap_or(Value::Null) };
                if let Some(nv) = merge(c, &row, f, &e.ts, &list(w.get("r")), &v).map_err(db_err)? {
                    put(&mut row, f, &nv);
                    changed.push(f.clone());
                }
                let after = registers(&row).remove(f).unwrap_or(Value::Null);
                loosened(c, id, f, &e.ts, &before, &after, rep).map_err(db_err)?;
                // §12.3: a register that is not text keeps the newest; the other change is in the history.
                let hs = heads(c, id, f).map_err(db_err)?;
                if hs.len() > 1 && !(matches!(f.as_str(), "name" | "description" | "tags") || (f.starts_with("body.") && v.is_string())) {
                    rep.notices.push(json!({ "code": "overridden", "params": { "id": id, "field": f } }));
                    // §18.1: each losing value once, so the history lists it and can put it back.
                    c.execute(
                        "INSERT INTO overridden (resource_id, field, value, shown, at, actor, ts)
                         SELECT h.resource_id, h.field, h.value, ?3, ?4, 'sync', h.ts FROM field_heads h
                         WHERE h.resource_id = ?1 AND h.field = ?2 AND h.value IS NOT NULL
                           AND NOT EXISTS (SELECT 1 FROM overridden o WHERE o.resource_id = h.resource_id AND o.field = h.field AND o.ts = h.ts)",
                        rusqlite::params![id, f, after.to_string(), cx.at],
                    )
                    .map_err(db_err)?;
                }
                t.registers.insert((id.to_string(), f.clone()));
            }
            if !changed.is_empty() {
                save(cx, &mut row, &changed)?;
            }
            for f in body.get("fields").and_then(Value::as_object).into_iter().flatten().map(|(f, _)| f) {
                crate::conflicts::refresh(c, id, f, cx.at).map_err(db_err)?;
            }
            t.rows.insert(id.to_string());
        }
        "place" => {
            let place = json!({ "parent": body.get("parent"), "ord": body.get("ord") });
            set_place(cx, id, &e.ts, &list(body.get("r")), &place, t)?;
            // §12.5: moved on two copies; the newer place holds.
            if heads(c, id, "place").map_err(db_err)?.len() > 1 {
                rep.notices.push(json!({ "code": "movedElsewhere", "params": { "id": id } }));
            }
        }
        "delete" | "undelete" => {
            let Some(row) = store::get_any(c, id).map_err(db_err)? else { return Ok(()) };
            let v = if e.op == "delete" {
                // The batch is named after the entry, so every copy names it alike.
                json!({ "at": crate::journal::parse_ts(&e.ts).map(|x| x.0 as i64).unwrap_or(0), "batch": format!("j{}", &e.ts) })
            } else {
                Value::Null
            };
            merge(c, &row, "deleted", &e.ts, &list(body.get("r")), &v).map_err(db_err)?;
            t.deletions.insert(id.to_string());
        }
        "purge" => {
            let ids: Vec<String> = body.get("ids").and_then(Value::as_array).into_iter().flatten().filter_map(|v| v.as_str().map(String::from)).collect();
            purge(cx, &e.unit, &e.ts, &ids, t)?;
        }
        "out" => {}
        "aux" => aux(cx, e, body)?,
        other => rep.notices.push(json!({ "code": "unknownOp", "params": { "op": other } })),
    }
    Ok(())
}

/// Whether resource `id` was taken from snapshots whose copies all had entry `e` (of another unit) already.
fn covered(c: &Connection, id: &str, e: &Incoming) -> rusqlite::Result<bool> {
    let (all, had): (i64, i64) = c.prepare_cached(
        "SELECT COUNT(*), COALESCE(SUM(s.unit != ?2 AND EXISTS (SELECT 1 FROM snapshot_cover v WHERE v.unit = s.unit AND v.other = ?2 AND v.writer = ?3 AND v.upto >= ?4)), 0)
         FROM snapshot_rows s WHERE s.resource_id = ?1 AND s.unit NOT LIKE 'place:%'",
    )?
    .query_row(params![id, e.unit, e.writer, e.seq], |r| Ok((r.get(0)?, r.get(1)?)))?;
    Ok(all > 0 && had == all)
}

/// What a loaded snapshot held of other units is forgotten once this copy has taken those entries itself.
pub(crate) fn forget_cover(c: &Connection) -> rusqlite::Result<()> {
    c.execute(
        "DELETE FROM snapshot_cover WHERE upto <= COALESCE((SELECT j.upto FROM journal_seen j WHERE j.unit = snapshot_cover.other AND j.writer = snapshot_cover.writer), 0)",
        [],
    )?;
    c.execute(
        "DELETE FROM snapshot_rows WHERE resource_id NOT IN (SELECT s.resource_id FROM snapshot_rows s JOIN snapshot_cover v ON v.unit = s.unit OR 'place:' || v.unit = s.unit)",
        [],
    )?;
    Ok(())
}

/// D892 (stage 5 §28.1): a unit root's place here was taken from its parent unit's snapshot (`take_places` notes it as
/// `place:<unit>` in `snapshot_rows`), and that snapshot had entry `e` already: what `e` did to the place is in those
/// heads, or was replaced since — the copies that took `e` itself before the replacing move have no such head.
fn place_known(c: &Connection, id: &str, e: &Incoming) -> rusqlite::Result<bool> {
    c.prepare_cached(
        "SELECT 1 FROM snapshot_rows s JOIN snapshot_cover v ON 'place:' || v.unit = s.unit
         WHERE s.resource_id = ?1 AND v.other = ?2 AND v.writer = ?3 AND v.upto >= ?4",
    )?
    .exists(params![id, e.unit, e.writer, e.seq])
}

fn list(v: Option<&Value>) -> Vec<String> {
    v.and_then(Value::as_array).into_iter().flatten().filter_map(|x| x.as_str().map(String::from)).collect()
}

/// A resource made from an entry (`create`) or from an `in` item.
fn create(cx: &Tx<'_>, unit: &str, id: &str, body: &Map<String, Value>, ts: &str, item: Option<&Value>) -> KResult<()> {
    let c: &Connection = cx.tx;
    let s = |k: &str| body.get(k).and_then(Value::as_str).map(String::from);
    let place = body.get("place").cloned().unwrap_or(Value::Null);
    let ms = crate::journal::parse_ts(ts).map(|x| x.0 as i64).unwrap_or(cx.at);
    let mut row = Row {
        id: id.to_string(),
        kind: s("kind").unwrap_or_default(),
        plugin_version: s("pluginVersion"),
        tree: s("tree"),
        parent_id: place.get("parent").and_then(Value::as_str).map(String::from),
        ord: place.get("ord").and_then(Value::as_str).map(String::from).unwrap_or_else(|| crate::order_key::nth(0)),
        name: String::new(),
        description: String::new(),
        tags: vec![],
        body: Default::default(),
        origin: "original".into(),
        origin_ref: None,
        state: "ok".into(),
        // Stage 5 §10.3: made again after a restart from a snapshot, it goes on from the history kept here (同-16).
        rev: 1 + c.query_row("SELECT COALESCE(MAX(rev), 0) FROM revisions WHERE resource_id = ?1", [id], |x| x.get::<_, i64>(0)).map_err(db_err)?,
        created_at: ms,
        created_by: "sync".into(),
        updated_at: ms,
        updated_by: "sync".into(),
        deleted_at: None,
        default_env: None,
        unit_root: body.get("unitRoot").and_then(Value::as_bool).unwrap_or(false),
    };
    let fields = body.get("fields").and_then(Value::as_object).cloned().unwrap_or_default();
    for (f, w) in &fields {
        put(&mut row, f, w.get("v").unwrap_or(&Value::Null));
    }
    // A parent permanently deleted meanwhile: at the top for now (`settle` places it), wanting to be where it said.
    let orphan = row.parent_id.as_deref().is_some_and(|p| !exists(c, p).unwrap_or(false));
    if orphan {
        row.parent_id = None;
    }
    cx.insert(&row)?;
    // In a shared unit (D764) it stays in the unit it was written in: `settle` puts it at the unit's top, as it does a
    // page whose parent is deleted for good after it was made. Made at the workspace's top level, it would leave the
    // book on this copy alone, depending on which came first.
    if orphan && unit != id && crate::members::is_shared(c, unit).map_err(db_err)? && exists(c, unit).map_err(db_err)? {
        c.prepare_cached("UPDATE resources SET unit = ?2 WHERE id = ?1").map_err(db_err)?.execute(params![id, unit]).map_err(db_err)?;
    }
    // D889 (§28): a place kept for it before it came (its parent unit's snapshot, `take_places`) says already where it
    // wants to be; the opening place goes only where there is none — beside it, it would stay on this copy alone.
    let kept_place = c
        .prepare_cached("SELECT 1 FROM field_heads WHERE resource_id = ?1 AND field = 'place' LIMIT 1")
        .map_err(db_err)?
        .exists([id])
        .map_err(db_err)?;
    if orphan && !kept_place {
        c.prepare_cached("INSERT OR REPLACE INTO field_heads (resource_id, field, ts, value) VALUES (?1, 'place', '0', ?2)")
            .map_err(db_err)?
            .execute(params![id, json!({ "parent": place.get("parent"), "ord": row.ord }).to_string()])
            .map_err(db_err)?;
    }
    // An `in` item carries each register's heads at the sender, each with its value.
    if let Some(item) = item {
        for (f, w) in &fields {
            let shown = w.get("v").cloned().unwrap_or(Value::Null);
            let hv: Vec<(String, Value)> = w
                .get("hv")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|p| Some((p.get(0)?.as_str()?.to_string(), p.get(1).cloned().unwrap_or(Value::Null))))
                .collect();
            if !hv.is_empty() {
                let single = hv.len() == 1 && hv[0].1 == shown && f != "deleted";
                for (t, v) in &hv {
                    let stored = (!single).then(|| v.to_string());
                    c.prepare_cached("INSERT OR IGNORE INTO field_heads (resource_id, field, ts, value) VALUES (?1, ?2, ?3, ?4)")
                        .map_err(db_err)?
                        .execute(params![id, f, t, stored])
                        .map_err(db_err)?;
                }
            } else if let Some(h) = list(w.get("r")).into_iter().filter(|h| h != "0").max() {
                c.prepare_cached("INSERT OR IGNORE INTO field_heads (resource_id, field, ts, value) VALUES (?1, ?2, ?3, NULL)")
                    .map_err(db_err)?
                    .execute(params![id, f, h])
                    .map_err(db_err)?;
            }
        }
        if item.get("deleted").and_then(Value::as_bool) == Some(true) {
            c.prepare_cached("INSERT OR IGNORE INTO field_heads (resource_id, field, ts, value) VALUES (?1, 'deleted', '0', ?2)")
                .map_err(db_err)?
                .execute(params![id, json!({ "at": ms, "batch": format!("j{ts}") }).to_string()])
                .map_err(db_err)?;
        }
    }
    cx.refs_after(&row, None)?;
    // D823: references a package said point to this id (waiting for it) connect now.
    cx.wake_links(&row)?;
    cx.revision(&row, "sync", &["*".to_string()])?;
    Ok(())
}

fn save(cx: &Tx<'_>, row: &mut Row, changed: &[String]) -> KResult<()> {
    row.rev += 1;
    row.updated_at = cx.at;
    row.updated_by = "sync".into();
    cx.save(row)?;
    cx.refs_after(row, Some(changed))?;
    cx.revision(row, "sync", changed)?;
    Ok(())
}

fn set_place(cx: &Tx<'_>, id: &str, ts: &str, r: &[String], place: &Value, t: &mut Touched) -> KResult<()> {
    let c: &Connection = cx.tx;
    let Some(row) = store::get_any(c, id).map_err(db_err)? else { return Ok(()) };
    let v = json!({ "parent": place.get("parent").cloned().unwrap_or(Value::Null), "ord": place.get("ord").cloned().unwrap_or(Value::Null) });
    merge(c, &row, "place", ts, r, &v).map_err(db_err)?;
    // The value shown is where it wants to be; `settle` decides where it is.
    let want = intended(c, &row).map_err(db_err)?;
    let stays = want.get("parent").and_then(Value::as_str) == row.parent_id.as_deref() && want.get("ord").and_then(Value::as_str) == Some(row.ord.as_str());
    if !stays {
        c.prepare_cached("UPDATE field_heads SET value = ?3 WHERE resource_id = ?1 AND field = 'place' AND ts = ?2")
            .map_err(db_err)?
            .execute(params![id, place_ts(c, id).map_err(db_err)?, want.to_string()])
            .map_err(db_err)?;
    }
    t.places.insert(id.to_string());
    Ok(())
}

fn purge(cx: &Tx<'_>, unit: &str, ts: &str, ids: &[String], t: &mut Touched) -> KResult<()> {
    let c: &Connection = cx.tx;
    crate::conflicts::drop_for(c, ids).map_err(db_err)?;
    for id in ids {
        if exists(c, id).map_err(db_err)? {
            // The children that are not in the list (made on another copy meanwhile) stay; `settle` places them.
            let kids: Vec<String> = c
                .prepare_cached("SELECT id FROM resources WHERE parent_id = ?1")
                .map_err(db_err)?
                .query_map([id], |r| r.get(0))
                .map_err(db_err)?
                .collect::<Result<_, _>>()
                .map_err(db_err)?;
            t.places.extend(kids.into_iter().filter(|k| !ids.contains(k)));
            cx.touch_ends(id)?;
            for q in [
                "DELETE FROM refs WHERE source_id = ?1",
                "UPDATE refs SET target_id = NULL WHERE target_id = ?1",
                "DELETE FROM pack_links WHERE resource_id = ?1",
                "DELETE FROM blob_uses WHERE resource_id = ?1",
                "DELETE FROM search WHERE rowid = (SELECT rowid FROM resources WHERE id = ?1)",
                "DELETE FROM resources WHERE id = ?1",
                "DELETE FROM revisions WHERE resource_id = ?1",
                "DELETE FROM resource_meta WHERE resource_id = ?1",
                "DELETE FROM runs WHERE resource_id = ?1",
                "DELETE FROM field_heads WHERE resource_id = ?1",
                "DELETE FROM field_replaced WHERE resource_id = ?1",
                "DELETE FROM overridden WHERE resource_id = ?1",
                "DELETE FROM stamps WHERE resource_id = ?1",
            ] {
                c.execute(q, [id]).map_err(db_err)?;
            }
        }
        c.prepare_cached("INSERT INTO purged (id, ts, unit) VALUES (?1, ?2, ?3) ON CONFLICT(id) DO UPDATE SET ts = excluded.ts, unit = excluded.unit WHERE excluded.ts < purged.ts").map_err(db_err)?.execute(params![id, ts, unit]).map_err(db_err)?;
        if !crate::members::is_shared(c, unit).map_err(db_err)? && !shared_here(c, unit).map_err(db_err)? {
            c.prepare_cached("UPDATE journal SET data = ?2, packed = 0 WHERE rid = ?1 AND op <> 'purge'").map_err(db_err)?.execute(params![id, fmt::PURGED.as_bytes()]).map_err(db_err)?;
        }
        t.places.remove(id);
        t.deletions.remove(id);
        t.rows.remove(id);
    }
    c.execute("INSERT INTO search (search) VALUES ('optimize')", []).map_err(db_err)?;
    Ok(())
}

/// Side records (§9.3).
/// Stage 5 §9.3: a side record of a snapshot, made again as taking it made it (and kept as it came).
pub(crate) fn replay_aux(cx: &Tx<'_>, unit: &str, ts: &str, rid: Option<&str>, what: &str, data: Value) -> KResult<()> {
    let mut body = Map::new();
    body.insert("what".into(), json!(what));
    body.insert("data".into(), data);
    let e = Incoming {
        unit: unit.into(),
        writer: String::new(),
        seq: 0,
        ts: ts.into(),
        op: "aux".into(),
        rid: rid.map(String::from),
        prev: String::new(),
        hash: String::new(),
        f: fmt::FORMAT as i64,
        body: Some(body.clone()),
    };
    if rid.is_some_and(|id| purged(cx.tx, id).unwrap_or(false)) {
        return Ok(());
    }
    aux(cx, &e, &body)?;
    crate::journal::log_aux(cx.tx, unit, ts, rid, &body).map_err(db_err)
}

fn aux(cx: &Tx<'_>, e: &Incoming, body: &Map<String, Value>) -> KResult<()> {
    let c: &Connection = cx.tx;
    let what = body.get("what").and_then(Value::as_str).unwrap_or_default();
    let d = body.get("data").cloned().unwrap_or(Value::Null);
    let s = |k: &str| d.get(k).and_then(Value::as_str).map(String::from);
    let rid = e.rid.as_deref();
    match what {
        "writer" => {
            c.execute(
                "INSERT INTO writers (writer, device, since) VALUES (?1, ?2, ?3) ON CONFLICT(writer) DO UPDATE SET device = excluded.device",
                params![s("writer"), s("device"), cx.at],
            )
            .map_err(db_err)?;
        }
        "name" => {
            // §14.3: the newest name holds; the kernel writes it into `workspace.json` once taken.
            let mine: Option<String> = c.query_row("SELECT value FROM meta WHERE key = 'workspace.name_ts'", [], |r| r.get(0)).optional().map_err(db_err)?;
            if let Some(n) = s("name").filter(|_| mine.as_deref().is_none_or(|m| e.ts.as_str() > m)) {
                for (k, v) in [("workspace.name", n.as_str()), ("workspace.name_ts", e.ts.as_str())] {
                    c.execute("INSERT INTO meta (key, value) VALUES (?1, ?2) ON CONFLICT(key) DO UPDATE SET value = excluded.value", params![k, v]).map_err(db_err)?;
                }
            }
        }
        "favorite" => {
            if let (Some(id), Some(on)) = (s("id"), d.get("on").and_then(Value::as_bool)) {
                if exists(c, &id).map_err(db_err)? {
                    c.execute("INSERT INTO resource_meta (resource_id) VALUES (?1) ON CONFLICT(resource_id) DO NOTHING", [&id]).map_err(db_err)?;
                    c.execute("UPDATE resource_meta SET favorite = ?2 WHERE resource_id = ?1", params![id, i64::from(on)]).map_err(db_err)?;
                }
            }
        }
        // Stage 6 §10.2 (D578): the newest setting of a resource's alarm holds.
        "wake" => {
            if let Some(id) = rid.filter(|id| exists(c, id).unwrap_or(false)) {
                let set_at = d.get("setAt").and_then(Value::as_i64).unwrap_or(cx.at);
                let mine: Option<i64> = c.query_row("SELECT set_at FROM wakes WHERE resource = ?1", [id], |r| r.get(0)).optional().map_err(db_err)?;
                if mine.is_none_or(|m| set_at >= m) {
                    match (d.get("at").and_then(Value::as_i64), s("device")) {
                        (Some(at), Some(device)) => c
                            .execute(
                                "INSERT INTO wakes (resource, at, device, set_at) VALUES (?1, ?2, ?3, ?4)
                                 ON CONFLICT(resource) DO UPDATE SET at = excluded.at, device = excluded.device, set_at = excluded.set_at",
                                params![id, at, device, set_at],
                            )
                            .map_err(db_err)?,
                        _ => c.execute("DELETE FROM wakes WHERE resource = ?1", [id]).map_err(db_err)?,
                    };
                }
            }
        }
        "secretName" => {
            if let Some(n) = s("name") {
                if d.get("present").and_then(Value::as_bool) == Some(true) {
                    c.execute("INSERT INTO secret_names (name, updated_at) VALUES (?1, ?2) ON CONFLICT(name) DO UPDATE SET updated_at = excluded.updated_at", params![n, cx.at]).map_err(db_err)?;
                } else {
                    c.execute("DELETE FROM secret_names WHERE name = ?1", [&n]).map_err(db_err)?;
                }
            }
        }
        "owner" => {
            if let (Some(root), Some(key)) = (s("root"), s("rootKey")) {
                crate::identity::write_owner(c, &root, &key, d.get("since").and_then(Value::as_i64).unwrap_or(cx.at)).map_err(db_err)?;
            }
        }
        "stamp" => {
            if let (Some(id), Some(ts)) = (rid, s("ts")) {
                // A stamp already taken off by an unstamp that came first stays off.
                if exists(c, id).map_err(db_err)? && !unstamped(c, id, &ts).map_err(db_err)? {
                    let first: i64 = c.query_row("SELECT count(*) FROM stamps WHERE resource_id = ?1", [id], |r| r.get(0)).map_err(db_err)?;
                    let _ = first;
                    c.execute(
                        "INSERT OR IGNORE INTO stamps (resource_id, ts, seq, label, signer, at, actor, signer_key, signer_name, content_hash, signature, seal)
                         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
                        params![id, ts, d.get("seq").and_then(Value::as_i64).unwrap_or(1), s("label").unwrap_or_default(), s("signer").unwrap_or_default(),
                                d.get("at").and_then(Value::as_i64).unwrap_or(0), s("actor").unwrap_or_default(), s("signerKey"), s("signerName"),
                                s("contentHash"), s("signature"), d.get("seal").filter(|v| !v.is_null()).map(|v| v.as_str().map(String::from).unwrap_or_else(|| v.to_string()))],
                    )
                    .map_err(db_err)?;
                    for f in d.get("frozen").and_then(Value::as_array).into_iter().flatten() {
                        if let (Some(k), Some(r)) = (f.get("key").and_then(Value::as_str), f.get("result").and_then(Value::as_str)) {
                            c.execute("INSERT OR REPLACE INTO frozen (resource_id, key, result) VALUES (?1, ?2, ?3)", params![id, k, r]).map_err(db_err)?;
                        }
                    }
                    refix_with(c, id, Some((&ts, d.get("values").unwrap_or(&Value::Null)))).map_err(db_err)?;
                }
            }
        }
        "unstamp" => {
            if let Some(id) = rid {
                // The stamps the device that took them off had seen (a stamp made elsewhere meanwhile stays).
                for ts in list(d.get("stamps")) {
                    c.execute("DELETE FROM stamps WHERE resource_id = ?1 AND ts = ?2", params![id, ts]).map_err(db_err)?;
                }
                let left: i64 = c.query_row("SELECT count(*) FROM stamps WHERE resource_id = ?1", [id], |r| r.get(0)).map_err(db_err)?;
                if left == 0 {
                    c.execute("DELETE FROM frozen WHERE resource_id = ?1", [id]).map_err(db_err)?;
                }
                refix(c, id).map_err(db_err)?;
            }
        }
        // 7-0 §6.2 (D600): an original kept on another computer; its file comes as the files a page uses.
        #[cfg(feature = "letters")]
        "original" => {
            if let (Some(digest), Some(w)) = (s("digest"), s("what")) {
                let at = d.get("at").and_then(Value::as_i64).unwrap_or(cx.at);
                let backed = d.get("backed").and_then(Value::as_bool).unwrap_or(false);
                crate::originals::record(c, &w, s("ref").as_deref(), at, &digest, d.get("size").and_then(Value::as_i64).unwrap_or(0), &e.unit, backed).map_err(db_err)?;
            }
        }
        // 7-0 §7 (D620): a volume of proofs made on another computer, or witnesses added to one.
        #[cfg(feature = "letters")]
        "proof" => crate::evidence::apply(c, &d, &e.unit, cx.at).map_err(db_err)?,
        // 7-0 §8.4 (D631): whom the person takes as a witness, changed on another computer.
        #[cfg(feature = "letters")]
        "trust" => crate::evidence::apply_trust(c, &d).map_err(db_err)?,
        // Stage 6.5 §9.3 (D711): a ballot given or used on another computer: known here too.
        #[cfg(feature = "letters")]
        "ballot" => {
            if let Some(letter) = s("letter") {
                crate::ballots::record(c, &letter, s("person").as_deref(), s("mark").as_deref(), d.get("at").and_then(Value::as_i64).unwrap_or(cx.at)).map_err(db_err)?;
            }
        }
        // D825: what a package said a row's references point to (an import or a new printing on another computer); the
        // row's references are worked out again from it.
        "links" => {
            if let (Some(id), Some(root)) = (rid, s("root")) {
                let links: std::collections::BTreeMap<String, String> = serde_json::from_value(d.get("links").cloned().unwrap_or(Value::Null)).unwrap_or_default();
                let targets: std::collections::BTreeMap<String, onedesk_formats::package::PackTarget> = serde_json::from_value(d.get("targets").cloned().unwrap_or(Value::Null)).unwrap_or_default();
                crate::pack_links::put_links(c, id, &root, &links).map_err(db_err)?;
                crate::pack_links::put_targets(c, &targets).map_err(db_err)?;
                c.execute("INSERT INTO pack_roots (root, guess) VALUES (?1, 0) ON CONFLICT(root) DO NOTHING", [&root]).map_err(db_err)?;
                if let Some(row) = store::get_any(c, id).map_err(db_err)? {
                    cx.refs_after(&row, None)?;
                }
            }
        }
        // D824: the reader's switch for an import, changed on another computer.
        "linkGuess" => {
            if let Some(root) = rid {
                crate::pack_links::set_guess(c, root, d.get("guess").and_then(Value::as_bool).unwrap_or(false)).map_err(db_err)?;
                for id in crate::pack_links::rows_of_root(c, root).map_err(db_err)? {
                    if let Some(row) = store::get_any(c, &id).map_err(db_err)? {
                        cx.refs_after(&row, None)?;
                    }
                }
            }
        }
        // Copies, sealed fields, letters, replies and files in use are kept as they came; their tables are filled
        // from them in stage 5 (which brings the files and packages they refer to).
        _ => {}
    }
    Ok(())
}

/* ------------------------------------------------------------------ loosened rules (§12.10) */

/// A change taken in that lifts a `protection.*` rule (forbidden before, not now) does not lift it here until the user
/// says so (`pending_loosen`); the rule's value itself merges as any other, so the copies hold the same.
fn loosened(c: &Connection, id: &str, field: &str, ts: &str, before: &Value, after: &Value, rep: &mut Report) -> rusqlite::Result<()> {
    let Some(name) = field.strip_prefix("params.").filter(|n| n.starts_with("protection.")) else { return Ok(()) };
    let on = |v: &Value| v.get("value").and_then(Value::as_str).is_some_and(crate::policy::truthy);
    if on(after) {
        c.prepare_cached("DELETE FROM pending_loosen WHERE resource_id = ?1 AND field = ?2")?.execute(params![id, field])?;
    } else if on(before) {
        c.prepare_cached("INSERT OR IGNORE INTO pending_loosen (resource_id, field, ts, strict) VALUES (?1, ?2, ?3, ?4)")?.execute(params![id, field, ts, before.to_string()])?;
        rep.notices.push(json!({ "code": "loosened", "params": { "id": id, "rule": name } }));
    }
    Ok(())
}

/* ------------------------------------------------------------------ stamped content (§12.9) */

/// The registers a stamp fixes: the name, description, tags and body keys (not the parameters, plugin version or
/// default environment, which a stamp does not cover).
fn fixable(field: &str) -> bool {
    matches!(field, "name" | "description" | "tags") || field.starts_with("body.")
}

/// At the first stamp: its content, register by register.
pub(crate) fn fix_values(c: &Connection, r: &Row) -> rusqlite::Result<()> {
    c.prepare_cached("DELETE FROM stamp_values WHERE resource_id = ?1")?.execute([&r.id])?;
    let mut ins = c.prepare_cached("INSERT INTO stamp_values (resource_id, field, value) VALUES (?1, ?2, ?3)")?;
    for (k, v) in registers(r).iter().filter(|(k, _)| fixable(k)) {
        ins.execute(params![r.id, k, v.to_string()])?;
    }
    Ok(())
}

/// The stamped content of a resource (field → value), for the stamp's side record.
pub(crate) fn fixed_values(c: &Connection, id: &str) -> rusqlite::Result<Map<String, Value>> {
    let rows: Vec<(String, String)> =
        c.prepare_cached("SELECT field, value FROM stamp_values WHERE resource_id = ?1")?.query_map([id], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<Result<_, _>>()?;
    Ok(rows.into_iter().map(|(k, v)| (k, serde_json::from_str(&v).unwrap_or(Value::Null))).collect())
}

/// What the stamps of a resource fix: the content of the earliest stamp it has (as its side record carried it), so
/// every copy agrees whatever order the stamps came in; none left → the newest heads again.
fn refix(c: &Connection, id: &str) -> rusqlite::Result<()> {
    refix_with(c, id, None)
}

/// `incoming`: the stamp being taken in now (its entry is kept once taken, so it is not in the journal yet).
fn refix_with(c: &Connection, id: &str, incoming: Option<(&str, &Value)>) -> rusqlite::Result<()> {
    let earliest: Option<String> = c.prepare_cached("SELECT MIN(ts) FROM stamps WHERE resource_id = ?1")?.query_row([id], |r| r.get(0))?;
    let Some(earliest) = earliest else { return unfix(c, id) };
    if let Some((ts, Value::Object(values))) = incoming {
        if ts == earliest {
            c.prepare_cached("DELETE FROM stamp_values WHERE resource_id = ?1")?.execute([id])?;
            let mut ins = c.prepare_cached("INSERT INTO stamp_values (resource_id, field, value) VALUES (?1, ?2, ?3)")?;
            for (k, v) in values {
                ins.execute(params![id, k, v.to_string()])?;
            }
            return show_fixed(c, id);
        }
    }
    let rows: Vec<(Vec<u8>, bool)> = c
        .prepare_cached("SELECT data, packed FROM journal WHERE rid = ?1 AND op = 'aux'")?
        .query_map([id], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<Result<_, _>>()?;
    let values = rows.iter().find_map(|(d, p)| {
        let v: Value = fmt::unpack(d, *p).ok().and_then(|t| serde_json::from_str(&t).ok())?;
        (v["what"] == "stamp" && v["data"]["ts"] == earliest.as_str()).then(|| v["data"]["values"].clone())
    });
    // This copy's own stamp, not in the journal yet: what it fixed is already there.
    let Some(Value::Object(values)) = values else { return show_fixed(c, id) };
    c.prepare_cached("DELETE FROM stamp_values WHERE resource_id = ?1")?.execute([id])?;
    let mut ins = c.prepare_cached("INSERT INTO stamp_values (resource_id, field, value) VALUES (?1, ?2, ?3)")?;
    for (k, v) in &values {
        ins.execute(params![id, k, v.to_string()])?;
    }
    show_fixed(c, id)
}

/// Whether an unstamp already taken names the stamp `ts`.
fn unstamped(c: &Connection, id: &str, ts: &str) -> rusqlite::Result<bool> {
    let rows: Vec<(Vec<u8>, bool)> = c
        .prepare_cached("SELECT data, packed FROM journal WHERE rid = ?1 AND op = 'aux'")?
        .query_map([id], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<Result<_, _>>()?;
    Ok(rows.iter().any(|(d, p)| {
        let v: Value = fmt::unpack(d, *p).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(Value::Null);
        v["what"] == "unstamp" && v["data"]["stamps"].as_array().is_some_and(|a| a.iter().any(|x| x == ts))
    }))
}

/// The value a stamp fixed for a register, if the resource is stamped.
fn fixed(c: &Connection, id: &str, field: &str) -> rusqlite::Result<Option<Value>> {
    let v: Option<String> = c.prepare_cached("SELECT value FROM stamp_values WHERE resource_id = ?1 AND field = ?2")?.query_row(params![id, field], |r| r.get(0)).optional()?;
    Ok(v.and_then(|s| serde_json::from_str(&s).ok()))
}

/// A stamp taken in: the page shows what the stamp fixed (a change made here before it arrived stays a head, with its
/// value, and shows as a proposal). Derived: written directly.
fn show_fixed(c: &Connection, id: &str) -> rusqlite::Result<()> {
    let Some(mut row) = store::get_any(c, id)? else { return Ok(()) };
    let fixed: Vec<(String, String)> =
        c.prepare_cached("SELECT field, value FROM stamp_values WHERE resource_id = ?1")?.query_map([id], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<Result<_, _>>()?;
    let mut changed = false;
    for (f, v) in &fixed {
        let v: Value = serde_json::from_str(v).unwrap_or(Value::Null);
        let shown = registers(&row).remove(f).unwrap_or(Value::Null);
        // Every head keeps its own value from now on; the one on the row until now with it.
        let hs = heads(c, id, f)?;
        if hs != vec!["0".to_string()] {
            c.prepare_cached("UPDATE field_heads SET value = ?3 WHERE resource_id = ?1 AND field = ?2 AND value IS NULL")?.execute(params![id, f, shown.to_string()])?;
        } else if v != shown {
            c.prepare_cached("INSERT OR REPLACE INTO field_heads (resource_id, field, ts, value) VALUES (?1, ?2, '0', ?3)")?.execute(params![id, f, shown.to_string()])?;
        }
        if v != shown {
            put(&mut row, f, &v);
            changed = true;
        }
    }
    if changed {
        write_content(c, &row)?;
    }
    for (f, _) in &fixed {
        crate::conflicts::refresh(c, id, f, crate::util::now_ms())?;
    }
    Ok(())
}

/// The content columns of a row written directly (derived changes), with its search text.
fn write_content(c: &Connection, row: &Row) -> rusqlite::Result<()> {
    c.prepare_cached("UPDATE resources SET name = ?2, description = ?3, tags = ?4, body = ?5 WHERE id = ?1")?.execute(params![
        row.id,
        row.name,
        row.description,
        serde_json::to_string(&row.tags).unwrap_or_default(),
        serde_json::to_string(&row.body).unwrap_or_default()
    ])?;
    crate::pipeline::reindex(c, row)
}

/// When the last stamp is gone: each register shows its newest head again. Derived (every copy does it on taking the
/// unstamp): the row is written directly, no journal entry.
pub(crate) fn unfix(c: &Connection, id: &str) -> rusqlite::Result<()> {
    let left: i64 = c.prepare_cached("SELECT count(*) FROM stamps WHERE resource_id = ?1")?.query_row([id], |r| r.get(0))?;
    if left > 0 {
        return refix(c, id);
    }
    let fields: Vec<String> = c.prepare_cached("SELECT field FROM stamp_values WHERE resource_id = ?1")?.query_map([id], |r| r.get(0))?.collect::<Result<_, _>>()?;
    c.prepare_cached("DELETE FROM stamp_values WHERE resource_id = ?1")?.execute([id])?;
    let Some(mut row) = store::get_any(c, id)? else { return Ok(()) };
    let mut changed = false;
    for f in &fields {
        let hs: Vec<(String, Option<String>)> = c
            .prepare_cached("SELECT ts, value FROM field_heads WHERE resource_id = ?1 AND field = ?2 ORDER BY ts")?
            .query_map(params![id, f], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<Result<_, _>>()?;
        let Some((ts, Some(v))) = hs.last().cloned() else { continue };
        let v: Value = serde_json::from_str(&v).unwrap_or(Value::Null);
        let shown = registers(&row).remove(f).unwrap_or(Value::Null);
        // The value shown until now is kept with the head that holds it, the newest one's moves onto the row.
        for (t, val) in &hs {
            if val.is_none() {
                c.prepare_cached("UPDATE field_heads SET value = ?3 WHERE resource_id = ?1 AND field = ?2 AND ts = ?4")?.execute(params![id, f, shown.to_string(), t])?;
            }
        }
        c.prepare_cached("UPDATE field_heads SET value = NULL WHERE resource_id = ?1 AND field = ?2 AND ts = ?3")?.execute(params![id, f, ts])?;
        if v != shown {
            put(&mut row, f, &v);
            changed = true;
        }
        crate::conflicts::refresh(c, id, f, crate::util::now_ms())?;
    }
    if changed {
        write_content(c, &row)?;
    }
    Ok(())
}

/* ------------------------------------------------------------------ settling */

/// Once the entries are taken: where each touched resource is (loops, places under tombstones), its unit, whether it
/// is in the trash.
/// Also after this copy's own moves, restores and permanent deletions (`resettle`): a page put at the top because of
/// a loop goes back where it wants to be once the loop is gone. Rows are moved directly — derived, no journal entry.
pub(crate) fn settle(c: &Connection, places: &BTreeSet<String>, notices: &mut Vec<Value>) -> rusqlite::Result<()> {
    // Resources not where they want to be are looked at again too: a loop may have opened.
    let mut ids: BTreeSet<String> = places.clone();
    let displaced: Vec<String> = c
        .prepare("SELECT DISTINCT resource_id FROM field_heads WHERE field = 'place' AND value IS NOT NULL")
        ?
        .query_map([], |r| r.get(0))
        ?
        .collect::<Result<_, _>>()
        ?;
    ids.extend(displaced);
    let mut intents: HashMap<String, (Option<String>, String)> = HashMap::new();
    let intent = |id: &str, cache: &mut HashMap<String, (Option<String>, String)>| -> rusqlite::Result<Option<(Option<String>, String)>> {
        if let Some(x) = cache.get(id) {
            return Ok(Some(x.clone()));
        }
        let Some(r) = store::get_any(c, id)? else { return Ok(None) };
        let w = intended(c, &r)?;
        let x = (w.get("parent").and_then(Value::as_str).map(String::from), w.get("ord").and_then(Value::as_str).unwrap_or(&r.ord).to_string());
        cache.insert(id.to_string(), x.clone());
        Ok(Some(x))
    };
    let mut work: Vec<String> = ids.iter().cloned().collect();
    let mut done: BTreeSet<String> = BTreeSet::new();
    while let Some(id) = work.pop() {
        if !done.insert(id.clone()) {
            continue;
        }
        let id = &id;
        let Some((want_parent, want_ord)) = intent(id, &mut intents)? else { continue };
        // Up the wanted parents: a tombstone or a loop puts it at the top of its unit. The top of a shared unit is its
        // root (D763): the top level of a workspace is that person's own, and a page put there would leave the book
        // on this copy alone.
        //
        // D851: the unit is the wanted parent's when that was purged (the purge records it), not the one the page
        // stands in now — a page put at the top of the workspace while its book was one person's (before it was shared)
        // stood outside the book since, and comes back to the book's root once the book is shared, as every other copy
        // (which took the purge after the book was shared) put it. A book attached to a shared box counts as shared.
        let top: Option<String> = {
            let gone_in: Option<String> = match &want_parent {
                Some(p) => c.prepare_cached("SELECT unit FROM purged WHERE id = ?1")?.query_row([p], |r| r.get(0)).optional()?,
                None => None,
            };
            // D854: otherwise the unit of the newest entry that put it where it wants to be (made or moved it), which
            // every copy has alike; the unit the row stands in now depends on the order this copy settled things (a
            // page of a loop closed for a moment reads as the workspace's), and only last of all is it asked.
            let placed_in = || -> rusqlite::Result<Option<String>> {
                c.prepare_cached("SELECT unit FROM journal WHERE rid = ?1 AND op IN ('create', 'place', 'in') AND refused IS NULL ORDER BY ts DESC LIMIT 1")?
                    .query_row([id], |r| r.get(0))
                    .optional()
            };
            let unit: Option<String> = match gone_in {
                Some(u) => Some(u),
                None => match placed_in()? {
                    Some(u) => Some(u),
                    None => c.prepare_cached("SELECT unit FROM resources WHERE id = ?1")?.query_row([id], |r| r.get(0)).optional()?.flatten(),
                },
            };
            match unit {
                Some(u) if u != *id && (crate::members::is_shared(c, &u)? || shared_here(c, &u)?) && exists(c, &u)? => Some(u),
                _ => None,
            }
        };
        let mut actual = want_parent.clone();
        if let Some(p) = &want_parent {
            if !exists(c, p)? {
                actual = top.clone();
                notices.push(json!({ "code": "orphanPlaced", "params": { "id": id } }));
            } else {
                let mut path = vec![id.clone()];
                let mut at = p.clone();
                let mut looped = false;
                for _ in 0..10_000 {
                    if path.contains(&at) {
                        looped = at == *id;
                        break;
                    }
                    path.push(at.clone());
                    match intent(&at, &mut intents)? {
                        Some((Some(up), _)) => at = up,
                        _ => break,
                    }
                }
                if looped {
                    // The member of the loop with the newest place moves; the others stay as they want.
                    let mut newest = (String::new(), String::new());
                    for m in &path {
                        let ts = place_ts(c, m)?;
                        if (ts.clone(), m.clone()) > newest {
                            newest = (ts, m.clone());
                        }
                    }
                    if newest.1 == *id {
                        actual = top.clone();
                        notices.push(json!({ "code": "cycleFixed", "params": { "id": id } }));
                    } else if !done.contains(&newest.1) {
                        // Another member moves: see to it first, then to this one again (D853). Put under its wanted
                        // parent now, this one would close the loop in the table for a moment; the unit of a page in a
                        // closed loop reads as the workspace's, and the member moving out would then go to the top of
                        // the workspace instead of its book's root — on the copies that happened to come to it this way.
                        done.remove(id);
                        work.push(id.clone());
                        work.push(newest.1.clone());
                        continue;
                    }
                }
            }
        }
        let Some(row) = store::get_any(c, id)? else { continue };
        if row.parent_id != actual || row.ord != want_ord {
            c.prepare_cached("UPDATE resources SET parent_id = ?2, ord = ?3 WHERE id = ?1")?.execute(params![id, actual, want_ord])?;
            if row.parent_id != actual {
                crate::units::replace_subtree(c, id)?;
            }
        }
        // Where it wants to be is kept with the head when it is not there (and only then).
        let here = actual == want_parent;
        let value = (!here).then(|| json!({ "parent": want_parent, "ord": want_ord }).to_string());
        if heads(c, id, "place")? != vec!["0".to_string()] {
            c.prepare_cached("UPDATE field_heads SET value = ?3 WHERE resource_id = ?1 AND field = 'place' AND ts = ?2")?
                .execute(params![id, place_ts(c, id)?, value])?;
        } else if let Some(v) = value {
            c.prepare_cached("INSERT OR REPLACE INTO field_heads (resource_id, field, ts, value) VALUES (?1, 'place', '0', ?2)")?.execute(params![id, v])?;
        } else {
            c.prepare_cached("DELETE FROM field_heads WHERE resource_id = ?1 AND field = 'place' AND ts = '0'")?.execute([id])?;
        }
    }
    Ok(())
}

/// After this copy's own changes of places: see to the pages put elsewhere because of loops and tombstones.
pub(crate) fn resettle(c: &Connection, moved: &[String]) -> rusqlite::Result<()> {
    settle(c, &moved.iter().cloned().collect(), &mut Vec::new())
}

/// §12.12 on this copy's own permanent deletion: what stays below the deleted ones (deleted on its own before, so not
/// in the batch) goes to the top of its unit, wanting to be where it was — the same every copy does on taking the
/// `purge` (`settle`). Derived: no journal entry.
pub(crate) fn orphans_to_top(c: &Connection, ids: &[String]) -> rusqlite::Result<()> {
    let mut found = BTreeSet::new();
    {
        let mut kids = c.prepare_cached("SELECT id FROM resources WHERE parent_id = ?1")?;
        for id in ids {
            let v: Vec<String> = kids.query_map([id], |r| r.get(0))?.collect::<Result<_, _>>()?;
            found.extend(v.into_iter().filter(|k| !ids.contains(k)));
        }
    }
    settle(c, &found, &mut Vec::new())
}

/* ------------------------------------------------------------------ passing entries on */

/// The entries of this copy's journal (its own and those it took), as they are passed on: `seen` says how far the
/// other side has each (unit, writer).
pub fn export(c: &Connection, seen: &HashMap<(String, String), i64>) -> rusqlite::Result<Vec<Value>> {
    // Only the chains the other side is behind on, and only past where it is (the primary key reads them in order).
    let mine = progress(c)?;
    let mut st = c.prepare_cached(
        "SELECT unit, writer, seq, ts, op, rid, f, data, packed, prev, hash FROM journal WHERE unit = ?1 AND writer = ?2 AND seq > ?3 ORDER BY seq",
    )?;
    let mut keys: Vec<&(String, String)> = mine.keys().collect();
    keys.sort();
    let mut out = Vec::new();
    for key in keys {
        let from = seen.get(key).copied().unwrap_or(0);
        if mine[key] <= from {
            continue;
        }
        let rows = st.query_map(params![key.0, key.1, from], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, i64>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, String>(4)?,
                r.get::<_, Option<String>>(5)?,
                r.get::<_, i64>(6)?,
                r.get::<_, Vec<u8>>(7)?,
                r.get::<_, bool>(8)?,
                r.get::<_, String>(9)?,
                r.get::<_, String>(10)?,
            ))
        })?;
        for row in rows {
            let (unit, writer, seq, ts, op, rid, f, data, packed, prev, hash) = row?;
            // One that does not read ends what goes of this chain (D780): passed on blanked, it would be a deletion
            // the other side cannot check.
            let Some(v) = wire_row(unit, writer, seq, ts, op, rid, f, &data, packed, prev, hash) else { break };
            out.push(v);
        }
    }
    Ok(out)
}

/// One stored entry as it is passed on (stage 5: a segment holds these): its content, or — blanked by a permanent
/// deletion — the marker with its place in the chain. `None`: its stored bytes do not read (the database was damaged;
/// this kernel never writes such). It is not passed on as a blank (D780): a blank carries no content to check against
/// its hash, so the other side would take it as a permanent deletion and lose what the entry did, without a word.
#[allow(clippy::too_many_arguments)]
pub(crate) fn wire_row(unit: String, writer: String, seq: i64, ts: String, op: String, rid: Option<String>, f: i64, data: &[u8], packed: bool, prev: String, hash: String) -> Option<Value> {
    let text = fmt::unpack(data, packed).ok()?;
    let v: Value = serde_json::from_str(&text).ok()?;
    let o = v.as_object()?;
    let blanked = o.get("purged").is_some();
    let e = Incoming { unit, writer, seq, ts, op, rid, prev, hash, f, body: (!blanked).then(|| o.clone()) };
    Some(wire(&e))
}

/// How far this copy has each (unit, writer): its chains have no holes, and their ends are noted (stage 5 §10.1).
pub fn progress(c: &Connection) -> rusqlite::Result<HashMap<(String, String), i64>> {
    let mut st = c.prepare("SELECT unit, writer, upto FROM journal_seen")?;
    let v = st.query_map([], |r| Ok(((r.get(0)?, r.get(1)?), r.get(2)?)))?.collect::<Result<_, _>>()?;
    Ok(v)
}
