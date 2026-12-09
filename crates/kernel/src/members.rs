//! Stage 7 (共-18 to 共-27, attachment A, D722, D724, D725, D729, D744–D748): the members table of a shared unit and
//! whether an entry of it counts.
//!
//! - **Versions** come from the unit's own `op: "unit"` entries ([`take_version`]): numbered from 1, chained by
//!   `prev`, written by the keeper only (the first by a device of the custodian). Kept in `unit_members`, their
//!   cutoffs flattened into `unit_cutoffs`. A unit with none is one person's: nothing here applies to it (§2.6).
//! - **Every entry** of a shared unit is judged by the data alone ([`judge`], attachment A §4): who signed it (the box
//!   says, `share_signers`), the version it names (`mv`; not here yet → wait), the cutoffs, the writer of a master
//!   copy, and the rights of the version. So every honest copy ends the same, whatever came first.
//! - **This computer's own writes** are checked the same way before they are written ([`check_local`], §9).
//!
//! Knows no book and no plugin: only resource kinds, kinds of change and act names.

use std::collections::BTreeMap;

use onedesk_formats::identity::same;
use onedesk_formats::share::{self, Actor, Members};
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{Map, Value};

use crate::store;

/// Whether `unit` has a members table (is shared).
pub fn is_shared(c: &Connection, unit: &str) -> rusqlite::Result<bool> {
    c.prepare_cached("SELECT 1 FROM unit_members WHERE unit = ?1 LIMIT 1")?.query_row([unit], |_| Ok(())).optional().map(|x| x.is_some())
}

fn read_row(data: String) -> Option<Members> {
    serde_json::from_str::<Value>(&data).ok().and_then(|v| v.as_object().and_then(|o| share::read_members(o).ok()))
}

/// The newest version of `unit`, with its hash.
pub fn latest(c: &Connection, unit: &str) -> rusqlite::Result<Option<(Members, String)>> {
    let row: Option<(String, String)> =
        c.prepare_cached("SELECT data, hash FROM unit_members WHERE unit = ?1 ORDER BY v DESC LIMIT 1")?.query_row([unit], |r| Ok((r.get(0)?, r.get(1)?))).optional()?;
    Ok(row.and_then(|(d, h)| read_row(d).map(|m| (m, h))))
}

/// Version `v` of `unit`, with its hash.
pub fn version(c: &Connection, unit: &str, v: i64) -> rusqlite::Result<Option<(Members, String)>> {
    let row: Option<(String, String)> =
        c.prepare_cached("SELECT data, hash FROM unit_members WHERE unit = ?1 AND v = ?2")?.query_row(params![unit, v], |r| Ok((r.get(0)?, r.get(1)?))).optional()?;
    Ok(row.and_then(|(d, h)| read_row(d).map(|m| (m, h))))
}

/// The `mv` an entry written here now names: `"<v>:<16 hex>"` of the newest version.
pub fn mv_now(c: &Connection, unit: &str) -> rusqlite::Result<Option<(i64, String)>> {
    Ok(latest(c, unit)?.map(|(m, h)| (m.v, format!("{}:{}", m.v, &h[..16]))))
}

/// Who signed `writer`'s files of `unit` (and with which device): the box said so; this copy's own writer is this
/// person (`me`).
pub fn signer(c: &Connection, unit: &str, writer: &str, me: Option<(&str, &Actor, &str)>) -> rusqlite::Result<Option<(Actor, String)>> {
    if let Some((w, a, d)) = me {
        if w == writer {
            return Ok(Some((a.clone(), d.to_string())));
        }
    }
    let row: Option<(String, String, Option<String>, Option<String>)> = c
        .prepare_cached("SELECT person, device, org, title FROM share_signers WHERE unit = ?1 AND writer = ?2")?
        .query_row(params![unit, writer], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
        .optional()?;
    if let Some((person, device, org, title)) = row {
        return Ok(Some((Actor { person, org: org.map(|o| (o, title.unwrap_or_default())) }, device)));
    }
    // A writer of this person's own computers (their own sync box carries it, D747): the workspace's owner.
    // D852: a device known only by its local id (`local-…`, before its card came) is not known yet: nothing about
    // it can be judged (the caller waits instead of refusing for good).
    let own: Option<String> = c.prepare_cached("SELECT device FROM writers WHERE writer = ?1")?.query_row([writer], |r| r.get(0)).optional()?.filter(|d: &String| !d.starts_with("local-"));
    let owner = crate::identity::read_owner(c)?;
    Ok(match (own, owner) {
        (Some(device), Some((root, _))) => Some((Actor { person: root, org: None }, device)),
        _ => None,
    })
}

/// Notes who signed a writer's files of a shared unit (the first device seen stays: `writer_device_ok`); in an
/// organisation's name, with which membership (D849).
pub fn note_signer(c: &Connection, unit: &str, writer: &str, a: &Actor, device: &str, member: Option<&str>) -> rusqlite::Result<()> {
    let (org, title) = match &a.org {
        Some((o, t)) => (Some(o.clone()), Some(t.clone())),
        None => (None, None),
    };
    c.prepare_cached(
        "INSERT INTO share_signers (unit, writer, person, device, org, title, member) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
         ON CONFLICT(unit, writer) DO UPDATE SET org = excluded.org, title = excluded.title, member = excluded.member
         WHERE share_signers.org IS NULL AND excluded.org IS NOT NULL",
    )?
        .execute(params![unit, writer, a.person, device, org, title, member])?;
    Ok(())
}

/// D849: the writers of `unit` that signed in an organisation's name and are not cut off yet: `(org, membership)`.
pub fn org_writers(c: &Connection, unit: &str) -> rusqlite::Result<Vec<(String, String)>> {
    c.prepare(
        "SELECT DISTINCT s.org, s.member FROM share_signers s WHERE s.unit = ?1 AND s.org IS NOT NULL AND s.member IS NOT NULL
           AND NOT EXISTS (SELECT 1 FROM unit_cutoffs u WHERE u.unit = s.unit AND u.writer = s.writer)",
    )?
    .query_map([unit], |r| Ok((r.get(0)?, r.get(1)?)))?
    .collect()
}

/// D849: the cutoffs for the writers that signed with the memberships `ids` (revoked by their organisation).
pub fn cutoffs_for_members(c: &Connection, unit: &str, ids: &[String]) -> rusqlite::Result<Vec<share::Cutoff>> {
    let rows: Vec<(String, String, Option<String>, i64)> = c
        .prepare("SELECT s.writer, s.device, s.member, COALESCE(j.upto, 0) FROM share_signers s LEFT JOIN journal_seen j ON j.unit = s.unit AND j.writer = s.writer WHERE s.unit = ?1")?
        .query_map([unit], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
        .collect::<Result<_, _>>()?;
    let mut by_device: BTreeMap<String, BTreeMap<String, i64>> = BTreeMap::new();
    for (w, device, member, upto) in rows {
        if member.is_some_and(|m| ids.contains(&m)) {
            by_device.entry(device).or_default().insert(w, upto);
        }
    }
    Ok(by_device.into_iter().map(|(device, writers)| share::Cutoff { device, writers }).collect())
}

/// The kind of resource and the kind of change an entry makes (attachment A §4): `None` when it changes nothing a
/// right is needed for.
pub fn change_of(c: &Connection, unit: &str, op: &str, rid: Option<&str>, body: &Map<String, Value>) -> rusqlite::Result<Option<(String, String)>> {
    let kind_of = |id: &str| kind_anywhere(c, unit, id);
    let kind = match (op, rid) {
        ("create", _) => body.get("kind").and_then(Value::as_str).map(String::from),
        ("in", _) => body.get("items").and_then(Value::as_array).and_then(|a| a.first()).and_then(|i| i.get("kind")).and_then(Value::as_str).map(String::from),
        (_, Some(id)) => kind_of(id)?,
        (_, None) => kind_of(unit)?,
    };
    let Some(kind) = kind else { return Ok(None) };
    let proposal = kind == store::KIND_PROPOSAL;
    let change = match op {
        _ if proposal => "propose",
        "create" | "in" => "create",
        "set" => "edit",
        "place" => "move",
        "delete" | "undelete" | "purge" | "out" => "delete",
        "aux" => match body.get("what").and_then(Value::as_str) {
            Some("stamp" | "unstamp") => "stamp",
            // This copy's own bookkeeping (which device a writer is on): no right needed.
            Some("writer") => return Ok(None),
            _ => "edit",
        },
        _ => return Ok(None),
    };
    Ok(Some((kind, change.to_string())))
}

/// The kind of resource `id`, the same on every copy whatever it has taken so far: its row, else the entry that
/// made it in this unit's journal (kept even when refused: a shared unit's journal is not cleaned, D744). `None`: this
/// copy has not seen it made.
pub fn kind_anywhere(c: &Connection, unit: &str, id: &str) -> rusqlite::Result<Option<String>> {
    if let Some(k) = c.prepare_cached("SELECT kind FROM resources WHERE id = ?1")?.query_row([id], |r| r.get::<_, String>(0)).optional()? {
        return Ok(Some(k));
    }
    let made: Option<(String, Vec<u8>, bool)> = c
        .prepare_cached("SELECT op, data, packed FROM journal WHERE unit = ?1 AND rid = ?2 AND op IN ('create', 'in') ORDER BY ts LIMIT 1")?
        .query_row(params![unit, id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .optional()?;
    let Some((op, data, packed)) = made else { return Ok(None) };
    let body = onedesk_formats::journal::unpack(&data, packed).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok()).unwrap_or(Value::Null);
    Ok(match op.as_str() {
        "create" => body.get("kind").and_then(Value::as_str).map(String::from),
        _ => body.get("items").and_then(Value::as_array).and_then(|a| a.iter().find(|i| i.get("id").and_then(Value::as_str) == Some(id))).and_then(|i| i.get("kind")).and_then(Value::as_str).map(String::from),
    })
}

/// What becomes of an entry of a shared unit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Judgement {
    /// Not a shared unit (or nothing to judge): the stage 4 rules alone.
    Free,
    Counts,
    Wait(&'static str),
    /// Kept for the chain, never taken (attachment A §4).
    Reject(&'static str),
}

/// One entry to judge.
pub struct Entry<'a> {
    pub unit: &'a str,
    pub writer: &'a str,
    pub seq: i64,
    pub op: &'a str,
    pub rid: Option<&'a str>,
    pub body: &'a Map<String, Value>,
}

/// The members version an entry names: `None` (written before the unit was shared: version 0), or `(v, hash16)`.
fn named_version(body: &Map<String, Value>) -> Result<Option<(i64, String)>, &'static str> {
    match body.get("mv") {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => share::parse_mv(s).map(Some).ok_or("badMembers"),
        _ => Err("badMembers"),
    }
}

/// Attachment A §4: whether entry `e` counts. `me`: this copy's writer, person and device.
pub fn judge(c: &Connection, e: &Entry<'_>, me: Option<(&str, &Actor, &str)>) -> rusqlite::Result<Judgement> {
    let unit_op = e.op == share::UNIT_OP && e.body.get("what").and_then(Value::as_str) == Some(share::MEMBERS);
    let shared = is_shared(c, e.unit)?;
    if !shared && !unit_op {
        // D844: one that names a members version was written in a shared unit whose table has not come here yet (a
        // made-up order, a box whose files came out of order): it waits for that version instead of counting unchecked.
        return Ok(if matches!(named_version(e.body), Ok(Some(_)) | Err(_)) { Judgement::Wait("members") } else { Judgement::Free });
    }
    // 1. Who signed it.
    let Some((actor, device)) = signer(c, e.unit, e.writer, me)? else {
        // One of this person's own computers whose card has not come yet (D852): it will be known; others never are.
        let own: bool = c.prepare_cached("SELECT EXISTS(SELECT 1 FROM writers WHERE writer = ?1)")?.query_row([e.writer], |r| r.get(0))?;
        return Ok(if own { Judgement::Wait("signer") } else { Judgement::Reject("unsigned") });
    };
    if unit_op {
        return judge_version(c, e, &actor, &device);
    }
    let by_person = e.body.get("by").and_then(|b| b.get("person")).and_then(Value::as_str).unwrap_or_default();
    // 2. The version it names.
    let named = match named_version(e.body) {
        Ok(n) => n,
        Err(code) => return Ok(Judgement::Reject(code)),
    };
    let (v, members) = match &named {
        None => (0, None),
        Some((v, h)) => match version(c, e.unit, *v)? {
            None => return Ok(Judgement::Wait("members")),
            Some((m, hash)) if hash.starts_with(h.as_str()) => (*v, Some(m)),
            Some(_) => return Ok(Judgement::Reject("badMembers")),
        },
    };
    // 3. Cutoffs: past the number a later version noted for this writer, it must name that version (or a later one).
    let cut: bool = c
        .prepare_cached("SELECT EXISTS(SELECT 1 FROM unit_cutoffs WHERE unit = ?1 AND writer = ?2 AND upto < ?3 AND v > ?4)")?
        .query_row(params![e.unit, e.writer, e.seq, v], |r| r.get(0))?;
    if cut {
        return Ok(Judgement::Reject("afterCutoff"));
    }
    // The writer of a master copy writes in its members' names; it checked their rights when it posted (B §4.2).
    let host = members.as_ref().and_then(|m| m.writer.clone()).is_some_and(|w| same(&w, &device));
    if !by_person.is_empty() && !host && !same(by_person, &actor.person) {
        return Ok(Judgement::Reject("byMismatch"));
    }
    // Before the first version: only the custodian (the one person whose book it was) wrote.
    let Some(m) = members else {
        let first = version(c, e.unit, 1)?;
        let custodian = first.as_ref().is_some_and(|(m, _)| share::is(&m.custodian, &actor, &same));
        return Ok(if custodian { Judgement::Counts } else { Judgement::Reject("noRight") });
    };
    if host {
        return Ok(Judgement::Counts);
    }
    if m.writer.is_some() {
        return Ok(Judgement::Reject("notWriter"));
    }
    // 4. The rights of that version. The kind of what it changes must be known alike everywhere: a resource this copy
    // has not seen made waits for it (unless it is gone for good here, made before the base: then only rights over
    // every kind will do).
    if let (Some(id), false) = (e.rid, matches!(e.op, "create" | "in")) {
        if id != e.unit && kind_anywhere(c, e.unit, id)?.is_none() {
            let gone: bool = c.prepare_cached("SELECT EXISTS(SELECT 1 FROM purged WHERE id = ?1)")?.query_row([id], |r| r.get(0))?;
            if !gone {
                return Ok(Judgement::Wait("missing"));
            }
            let Some((_, change)) = change_of(c, e.unit, e.op, None, e.body)? else { return Ok(Judgement::Counts) };
            return Ok(if share::may(&m, &actor, "", &change, &same) { Judgement::Counts } else { Judgement::Reject("noRight") });
        }
    }
    let Some((kind, change)) = change_of(c, e.unit, e.op, e.rid, e.body)? else { return Ok(Judgement::Counts) };
    Ok(if share::may(&m, &actor, &kind, &change, &same) { Judgement::Counts } else { Judgement::Reject("noRight") })
}

/// Attachment A §2.2: a members version counts when it comes next, after the one it names, and its writer is the
/// keeper of the one before (the first: a device of the custodian, which becomes the keeper).
fn judge_version(c: &Connection, e: &Entry<'_>, actor: &Actor, device: &str) -> rusqlite::Result<Judgement> {
    let Ok(m) = share::read_members(e.body) else { return Ok(Judgement::Reject("badMembers")) };
    let latest = latest(c, e.unit)?;
    match &latest {
        None => {
            if m.v != 1 {
                return Ok(Judgement::Wait("members"));
            }
            if !share::is(&m.custodian, actor, &same) || !same(&m.keeper, device) {
                return Ok(Judgement::Reject("notKeeper"));
            }
        }
        Some((last, hash)) => {
            if m.v <= last.v {
                // Kept here already (the unit is being built again, D744): it counts as before. Another one of the
                // same number does not (one keeper, one chain).
                let kept = version(c, e.unit, m.v)?.is_some_and(|(_, h)| h == share::members_hash(&m));
                return Ok(if kept { Judgement::Counts } else { Judgement::Reject("badMembers") });
            }
            if m.v > last.v + 1 {
                return Ok(Judgement::Wait("members"));
            }
            if m.prev.as_deref() != Some(hash.as_str()) {
                return Ok(Judgement::Reject("badMembers"));
            }
            if !same(&last.keeper, device) {
                return Ok(Judgement::Reject("notKeeper"));
            }
        }
    }
    Ok(Judgement::Counts)
}

/// Keeps a members version that counts (its entry is being taken, or written here). Returns the writers it cuts off
/// that this copy has entries of past the cutoff under an older version — what has to be taken back (§5).
pub fn take_version(c: &Connection, unit: &str, ts: &str, m: &Members) -> rusqlite::Result<Vec<String>> {
    let hash = share::members_hash(m);
    let data = Value::Object(share::members_entry(m)).to_string();
    let custodian = serde_json::to_string(&m.custodian).unwrap_or_default();
    c.prepare_cached("INSERT OR IGNORE INTO unit_members (unit, v, hash, data, keeper, writer, custodian, ts) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)")?
        .execute(params![unit, m.v, hash, data, m.keeper, m.writer, custodian, ts])?;
    let mut back = Vec::new();
    for cut in &m.cutoffs {
        for (w, upto) in &cut.writers {
            c.prepare_cached("INSERT OR IGNORE INTO unit_cutoffs (unit, writer, upto, v) VALUES (?1, ?2, ?3, ?4)")?.execute(params![unit, w, upto, m.v])?;
            let past: bool = c
                .prepare_cached("SELECT EXISTS(SELECT 1 FROM journal WHERE unit = ?1 AND writer = ?2 AND seq > ?3 AND COALESCE(mv, 0) < ?4 AND refused IS NULL)")?
                .query_row(params![unit, w, upto, m.v], |r| r.get(0))?;
            if past {
                back.push(w.clone());
            }
        }
    }
    Ok(back)
}

/// §9: whether this person may make `change` to a resource of `kind` in `unit` now. `None`: not shared.
pub fn check_local(c: &Connection, unit: &str, actor: &Actor, kind: &str, change: &str) -> rusqlite::Result<Option<bool>> {
    let Some((m, _)) = latest(c, unit)? else { return Ok(None) };
    Ok(Some(share::may(&m, actor, kind, change, &same)))
}

/// The cutoffs a new version records for the devices of `people` (narrowed or removed): each of their writers this
/// copy (the keeper) has entries of, up to the number it has now (§7.3).
pub fn cutoffs_for(c: &Connection, unit: &str, people: &[String]) -> rusqlite::Result<Vec<share::Cutoff>> {
    let rows: Vec<(String, String, String, i64)> = c
        .prepare("SELECT s.writer, s.person, s.device, COALESCE(j.upto, 0) FROM share_signers s LEFT JOIN journal_seen j ON j.unit = s.unit AND j.writer = s.writer WHERE s.unit = ?1")?
        .query_map([unit], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
        .collect::<Result<_, _>>()?;
    let mut by_device: BTreeMap<String, BTreeMap<String, i64>> = BTreeMap::new();
    for (w, person, device, upto) in rows {
        if people.iter().any(|p| same(p, &person)) {
            by_device.entry(device).or_default().insert(w, upto);
        }
    }
    Ok(by_device.into_iter().map(|(device, writers)| share::Cutoff { device, writers }).collect())
}

/// Every member version of `unit`, oldest first (a snapshot carries them).
pub fn all(c: &Connection, unit: &str) -> rusqlite::Result<Vec<(i64, String, String)>> {
    c.prepare("SELECT v, data, ts FROM unit_members WHERE unit = ?1 ORDER BY v")?.query_map([unit], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect()
}

/* ------------------------------------------------------------------ writing a version (the keeper) */

/// What the keeper asks for: the rows, and what else changes (`None`: as it was).
#[derive(Debug, Clone, Default, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Spec {
    pub rows: Vec<share::MemberRow>,
    /// `Some(None)`: back to equal copies; `Some(Some(device))`: a master copy on that host.
    #[serde(default, with = "double_option")]
    pub writer: Option<Option<String>>,
    #[serde(default)]
    pub custodian: Option<share::Who>,
    #[serde(default)]
    pub keeper: Option<String>,
    #[serde(default)]
    pub remark: Option<String>,
    /// D849: memberships their organisation revoked — the writers that signed with them are cut off.
    #[serde(default)]
    pub cut_members: Vec<String>,
}

mod double_option {
    use serde::{Deserialize, Deserializer};
    pub fn deserialize<'de, D: Deserializer<'de>, T: Deserialize<'de>>(d: D) -> Result<Option<Option<T>>, D::Error> {
        Ok(Some(Option::deserialize(d)?))
    }
}

/// The version a [`Spec`] makes, and what it changes for people (attachment A §2.3 `plan`).
#[derive(Debug, Clone)]
pub struct Plan {
    pub members: Members,
    pub added: Vec<String>,
    pub removed: Vec<String>,
    pub narrowed: Vec<String>,
    /// Somebody lost every right: the book key turns over (共-27).
    pub rotate: bool,
}

fn rights(m: Option<&Members>) -> BTreeMap<String, std::collections::BTreeSet<(String, String)>> {
    let mut out: BTreeMap<String, std::collections::BTreeSet<(String, String)>> = BTreeMap::new();
    for r in m.map(|m| m.rows.as_slice()).unwrap_or_default() {
        if let share::Who::Person { person } = &r.who {
            let set = out.entry(onedesk_formats::identity::compact(person)).or_default();
            for (k, cs) in &r.kinds {
                set.extend(cs.iter().map(|c| (k.clone(), c.clone())));
            }
        }
    }
    out
}

/// Works out the next version from `spec`, as `me` (on `device`) would write it; `Err` with why not: `notCustodian`,
/// `notKeeper`, `badChange`.
pub fn plan(c: &Connection, unit: &str, spec: &Spec, me: &Actor, device: &str) -> rusqlite::Result<Result<Plan, &'static str>> {
    if spec.rows.iter().any(|r| r.kinds.values().flatten().any(|c| !share::is_change(c))) {
        return Ok(Err("badChange"));
    }
    let last = latest(c, unit)?;
    let (v, prev, custodian, keeper, writer) = match &last {
        None => {
            let custodian = spec.custodian.clone().unwrap_or(share::Who::Person { person: me.person.clone() });
            if !share::is(&custodian, me, &same) {
                return Ok(Err("notCustodian"));
            }
            let keeper = spec.keeper.clone().unwrap_or_else(|| device.to_string());
            (1, None, custodian, keeper, spec.writer.clone().flatten())
        }
        Some((m, hash)) => {
            if !same(&m.keeper, device) {
                return Ok(Err("notKeeper"));
            }
            if !share::is(&m.custodian, me, &same) {
                return Ok(Err("notCustodian"));
            }
            let writer = match &spec.writer {
                Some(w) => w.clone(),
                None => m.writer.clone(),
            };
            (m.v + 1, Some(hash.clone()), spec.custodian.clone().unwrap_or_else(|| m.custodian.clone()), spec.keeper.clone().unwrap_or_else(|| m.keeper.clone()), writer)
        }
    };
    let mut next = Members { v, prev, custodian, keeper, writer, rows: spec.rows.clone(), cutoffs: vec![], remark: spec.remark.clone() };
    let (before, after) = (rights(last.as_ref().map(|(m, _)| m)), rights(Some(&next)));
    let added: Vec<String> = after.keys().filter(|p| !before.contains_key(*p)).cloned().collect();
    let removed: Vec<String> = before.keys().filter(|p| !after.contains_key(*p)).cloned().collect();
    let narrowed: Vec<String> = before.iter().filter(|(p, r)| after.get(*p).is_some_and(|a| !r.is_subset(a))).map(|(p, _)| p.clone()).collect();
    let became_master = next.writer.is_some() && last.as_ref().is_some_and(|(m, _)| m.writer != next.writer);
    let cut: Vec<String> = if became_master {
        // Attachment B §1: from now on only the host writes; every member's device is cut off at what the keeper has.
        let all: Vec<String> = c.prepare("SELECT DISTINCT person FROM share_signers WHERE unit = ?1")?.query_map([unit], |r| r.get(0))?.collect::<Result<_, _>>()?;
        all
    } else {
        removed.iter().chain(narrowed.iter()).cloned().collect()
    };
    if last.is_some() && !cut.is_empty() {
        let mut cuts = cutoffs_for(c, unit, &cut)?;
        // The host's own chain is not cut (it is the writer from now on).
        if let Some(w) = &next.writer {
            cuts.retain(|x| !same(&x.device, w));
        }
        next.cutoffs = cuts;
    }
    if last.is_some() && !spec.cut_members.is_empty() {
        for x in cutoffs_for_members(c, unit, &spec.cut_members)? {
            match next.cutoffs.iter_mut().find(|y| same(&y.device, &x.device)) {
                Some(y) => y.writers.extend(x.writers),
                None => next.cutoffs.push(x),
            }
        }
    }
    // Somebody lost every right, or a membership was revoked: the book key turns over (共-27).
    let rotate = !removed.is_empty() || !spec.cut_members.is_empty();
    Ok(Ok(Plan { members: next, added, removed, narrowed, rotate }))
}

/// Writes the next version (the pipeline's transaction; `writer`: this copy's writer). Only on the keeper, only for
/// the user's own act (the caller sees to that). Returns the plan written.
pub(crate) fn write(cx: &crate::pipeline::Tx<'_>, writer: &str, unit: &str, spec: &Spec, me: &Actor, device: &str) -> crate::util::KResult<Plan> {
    use crate::pipeline::db_err;
    let c: &Connection = cx.tx;
    let is_root: bool = c.query_row("SELECT EXISTS(SELECT 1 FROM resources WHERE id = ?1 AND unit = ?1)", [unit], |r| r.get(0)).map_err(db_err)?;
    if !is_root {
        return Err(crate::util::not_found("unit"));
    }
    let p = plan(c, unit, spec, me, device).map_err(db_err)?.map_err(|why| crate::util::err_p(onedesk_protocol::ErrorCode::Denied, &[("reason", why)]))?;
    note_signer(c, unit, writer, me, device, None).map_err(db_err)?;
    for (k, v) in [("share.me", me.person.as_str()), ("share.device", device)] {
        c.execute("INSERT INTO meta (key, value) VALUES (?1, ?2) ON CONFLICT(key) DO UPDATE SET value = excluded.value", params![k, v]).map_err(db_err)?;
    }
    cx.journal.borrow_mut().unit_op(unit.to_string(), share::members_entry(&p.members));
    cx.audit("unit.members", unit, &serde_json::json!({ "v": p.members.v, "added": p.added, "removed": p.removed, "narrowed": p.narrowed }))?;
    Ok(p)
}
