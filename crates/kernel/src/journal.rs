//! Stage 4 §6, §7, §9 (同-12 to 同-14): the journal of this workspace copy.
//!
//! - **Writer** (本库号): one per copy of the database, in `meta` (`journal.writer`) and in `workspace.json`; a new one
//!   when the database went back (restored from a backup) or is another workspace's ([`writer_on_open`]).
//! - **Clock**: a hybrid logical clock, `<ms, 12 hex><count, 4 hex>-<writer>`; text order is time order ([`Clock`]).
//! - **Entries**: the low-level writes of the pipeline (`insert`, `save`, the order renumbering) record what each
//!   resource was before its first change in the transaction ([`Recorder::touch`]); deletion, restore, permanent
//!   deletion and the side records say so themselves. Before the commit, [`flush`] compares, and appends one entry per
//!   (unit, resource, kind of change) in the same transaction — commands never write entries themselves (原-23).
//!   Local rows (plugin state, rows indexed from this computer's files) and local commands write none.
//!
//! The registers (格) of a resource: `name`, `description`, `tags`, `defaultEnv`, `pluginVersion`, `body.<key>` for each
//! top-level key of the body but the parameters, `params.<name>`; its place (parent and order key) and its deletion are
//! kept apart (registers `place` and `deleted`). Each written register is `{ "v": value, "r": [replaced heads] }`.
//!
//! **Heads** (§10.1, `field_heads`): the writes on a register no later write replaced; none stored = the opening
//! balance `"0"` (what was there before the journal, and what a resource was made with). A local write replaces the
//! head shown (the newest) of a text register, and every head of any other register (§12.3). The deletion register
//! keeps its value with its head; `deleted_at` / `delete_batch` are worked out from it ([`derive_deleted`], §13.1).

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

use onedesk_formats::journal as fmt;
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Map, Value};

use crate::pipeline::{db_err, Actor, Tx};
use crate::store::{self, Row};
use crate::util::KResult;

/* ------------------------------------------------------------------ clock */

/// A hybrid logical clock (§7).
#[derive(Debug, Clone)]
pub struct Clock {
    ms: u64,
    count: u32,
    writer: String,
    /// The largest timestamp of an entry this copy keeps (given here or taken in): what `workspace.json` notes
    /// (§6.3). Not the clock itself, which moves on to the computer's time when it takes an entry in: noted, that
    /// would be ahead of the journal at the next opening and look like a database put back from a backup.
    top: (u64, u32),
}

/// The (milliseconds, count) of a timestamp, `None` when it is not one. `"0"` (the opening balance) is (0, 0).
pub fn parse_ts(ts: &str) -> Option<(u64, u32)> {
    if ts == "0" {
        return Some((0, 0));
    }
    let head = ts.get(..16)?;
    Some((u64::from_str_radix(head.get(..12)?, 16).ok()?, u32::from_str_radix(head.get(12..)?, 16).ok()?))
}

impl Clock {
    pub fn new(writer: &str, last: Option<&str>) -> Clock {
        let (ms, count) = last.and_then(parse_ts).unwrap_or((0, 0));
        Clock { ms, count, writer: writer.to_string(), top: (ms, count) }
    }

    fn text(&self) -> String {
        format!("{:012x}{:04x}-{}", self.ms, self.count, self.writer)
    }

    /// The next timestamp of a local write at `now` (milliseconds): never smaller than the last one, even when the
    /// computer's time goes back.
    pub fn tick(&mut self, now: u64) -> String {
        if now > self.ms {
            self.ms = now;
            self.count = 0;
        } else {
            self.count += 1;
            if self.count > 0xffff {
                self.ms += 1;
                self.count = 0;
            }
        }
        self.top = (self.ms, self.count);
        self.text()
    }

    /// Takes in a timestamp seen in another device's entry (stage 4 step 7): later local ones come after it.
    pub fn observe(&mut self, ts: &str, now: u64) {
        let Some((ms, count)) = parse_ts(ts) else { return };
        if (ms, count) > (self.ms, self.count) {
            self.ms = ms;
            self.count = count;
        }
        self.top = self.top.max((ms, count));
        if now > self.ms {
            self.ms = now;
            self.count = 0;
        }
    }

    /// The largest timestamp of a kept entry (given here or taken in).
    pub fn last(&self) -> String {
        format!("{:012x}{:04x}-{}", self.top.0, self.top.1, self.writer)
    }
}

/* ------------------------------------------------------------------ writer and device */

/// A new writer id: 16 random hex digits.
fn new_writer() -> String {
    let mut b = [0u8; 8];
    getrandom::fill(&mut b).expect("random");
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// The largest timestamp in the journal.
pub fn last_ts(c: &Connection) -> rusqlite::Result<Option<String>> {
    c.query_row("SELECT MAX(ts) FROM journal", [], |r| r.get(0))
}

/// What opening found (§6.3).
#[derive(Debug, Clone, PartialEq)]
pub struct Opened {
    pub writer: String,
    /// Why the writer is new (`None`: it is the one this copy had): `first`, `restored` or `replaced`.
    pub new: Option<&'static str>,
}

/// §6.3: the writer of this copy. `file_writer` / `file_clock` are what `workspace.json` said.
pub fn writer_on_open(c: &Connection, file_writer: Option<&str>, file_clock: Option<&str>, at: i64) -> rusqlite::Result<Opened> {
    let mine: Option<String> = c.query_row("SELECT value FROM meta WHERE key = 'journal.writer'", [], |r| r.get(0)).optional()?;
    let last = last_ts(c)?;
    let behind = |clock: &str| {
        let seen = parse_ts(clock);
        let have = last.as_deref().and_then(parse_ts).unwrap_or((0, 0));
        seen.is_some_and(|s| s > have)
    };
    let new = match (&mine, file_writer) {
        (None, _) => Some("first"),
        (Some(m), Some(f)) if m != f => Some("replaced"),
        (Some(_), _) if file_clock.is_some_and(behind) => Some("restored"),
        _ => None,
    };
    let writer = match new {
        None => mine.expect("checked"),
        Some(_) => {
            let w = new_writer();
            c.execute(
                "INSERT INTO meta (key, value) VALUES ('journal.writer', ?1) ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                [&w],
            )?;
            // The device is filled in by the writer thread, which knows it (`announce`).
            c.execute("INSERT INTO writers (writer, device, since) VALUES (?1, '', ?2)", params![w, at])?;
            // A new writer's entries start at 1 in every unit: what the sync box was sent so far was the old
            // writer's (stage 5 §25.14), so the new one sends from its first. A database put back keeps its old
            // writer's entries: what of them had not gone out still goes, as the old writer's (§25.14 item 1, the
            // sync module's `push_old_writers`); how far each unit had gone is kept for that.
            if c.query_row("SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'unit_sync'", [], |_| Ok(())).optional()?.is_some() {
                if let (Some("restored"), Some(old)) = (new, mine.as_deref()) {
                    let sent: std::collections::BTreeMap<String, i64> =
                        c.prepare("SELECT unit, sent_to FROM unit_sync")?.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<Result<_, _>>()?;
                    if !sent.is_empty() {
                        c.execute(
                            "INSERT INTO meta (key, value) VALUES (?1, ?2) ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                            params![format!("sync.old.{old}"), serde_json::to_string(&sent).unwrap_or_default()],
                        )?;
                    }
                }
                c.execute("UPDATE unit_sync SET sent_to = 0", [])?;
            }
            w
        }
    };
    Ok(Opened { writer, new })
}

/// This computer's own id when no person is on it (§6.1): `local-<16 hex>`, in `<data folder>/device.json`, shared by
/// all its workspaces. Without an identity folder (tests, devhost) it is kept in this database's `meta`.
pub fn local_device(c: &Connection, identity_dir: Option<&Path>) -> String {
    let fresh = || format!("local-{}", new_writer());
    if let Some(dir) = identity_dir.and_then(Path::parent) {
        let file = dir.join("device.json");
        if let Some(d) = std::fs::read(&file).ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok()).and_then(|v| v["device"].as_str().map(String::from)) {
            return d;
        }
        let d = fresh();
        let tmp = dir.join(".device.json.tmp");
        if std::fs::write(&tmp, json!({ "device": d }).to_string()).and_then(|_| std::fs::rename(&tmp, &file)).is_ok() {
            return d;
        }
    }
    let kept: Option<String> = c.query_row("SELECT value FROM meta WHERE key = 'journal.device'", [], |r| r.get(0)).optional().ok().flatten();
    kept.unwrap_or_else(|| {
        let d = fresh();
        let _ = c.execute("INSERT INTO meta (key, value) VALUES ('journal.device', ?1)", [&d]);
        d
    })
}

/// The writer thread's journal state.
pub struct State {
    pub writer: String,
    /// This computer's id when the actor names no device (core, plugins, a user without a person).
    pub device: String,
    pub clock: Clock,
    /// `workspace.json`, where the clock is noted (§6.3) once a minute and when the writer stops.
    pub info: Option<PathBuf>,
    noted: i64,
}

/// How often the clock is noted in `workspace.json`.
const NOTE_EVERY_MS: i64 = 60_000;

impl State {
    pub fn new(c: &Connection, writer: String, device: String, info: Option<PathBuf>) -> rusqlite::Result<State> {
        let last = last_ts(c)?;
        Ok(State { clock: Clock::new(&writer, last.as_deref()), writer, device, info, noted: 0 })
    }

    /// Notes the clock in `workspace.json` (`force`: now, else at most once a minute).
    pub fn save_clock(&mut self, now: i64, force: bool) {
        if !force && now - self.noted < NOTE_EVERY_MS {
            return;
        }
        self.noted = now;
        if let Some(path) = &self.info {
            crate::workspace::write_clock(path, &self.writer, &self.clock.last());
        }
    }
}

/* ------------------------------------------------------------------ recording */

/// What a transaction changed, as the pipeline's low-level writes report it.
#[derive(Default)]
pub struct Recorder {
    /// Resources in the order first touched, with what they were before (`None`: made in this transaction).
    order: Vec<String>,
    before: HashMap<String, Option<(Row, Option<String>)>>,
    /// Deletion registers set (`true`) or cleared, with the ids of the batch.
    deletions: Vec<(String, bool, Vec<String>)>,
    /// Permanent deletions: (unit, root, ids).
    purges: Vec<(String, String, Vec<String>)>,
    /// Side records: (unit, resource, what, data).
    aux: Vec<(String, Option<String>, String, Value)>,
    /// Registers written replacing every head even when the value stays (a conflict resolved, §12.3).
    forced: Vec<(String, String)>,
    /// Stage 7: members versions (unit, entry content).
    units: Vec<(String, Map<String, Value>)>,
}

fn unit_col(c: &Connection, id: &str) -> rusqlite::Result<Option<String>> {
    c.prepare_cached("SELECT unit FROM resources WHERE id = ?1")?.query_row([id], |r| r.get(0)).optional().map(Option::flatten)
}

impl Recorder {
    /// Before the first change of `id` in this transaction (`made`: it is being made).
    pub fn touch(&mut self, c: &Connection, id: &str, made: bool) -> rusqlite::Result<()> {
        if self.before.contains_key(id) {
            return Ok(());
        }
        let was = if made { None } else { store::get_any(c, id)?.map(|r| Ok::<_, rusqlite::Error>((r, unit_col(c, id)?))).transpose()? };
        self.order.push(id.to_string());
        self.before.insert(id.to_string(), was);
        Ok(())
    }

    pub fn deleted(&mut self, id: &str, on: bool, batch: Vec<String>) {
        self.deletions.push((id.to_string(), on, batch));
    }

    pub fn purged(&mut self, unit: String, root: &str, ids: Vec<String>) {
        self.purges.push((unit, root.to_string(), ids));
    }

    pub fn force(&mut self, id: &str, field: &str) {
        self.forced.push((id.to_string(), field.to_string()));
    }

    /// Stage 7 (D722): a members version of `unit`.
    pub fn unit_op(&mut self, unit: String, content: Map<String, Value>) {
        self.units.push((unit, content));
    }

    pub fn aux(&mut self, unit: String, rid: Option<&str>, what: &str, data: Value) {
        self.aux.push((unit, rid.map(String::from), what.to_string(), data));
    }
}

/// Whether a row stays on this computer (§14.1): plugin state, and rows indexed from local files (`external_key`).
pub(crate) fn is_local(c: &Connection, r: &Row) -> rusqlite::Result<bool> {
    if r.tree.as_deref() == Some(store::TREE_PLUGIN_STATE) || crate::conflicts::is_conflict(r) || crate::share_rebuild::is_retracted(r) {
        return Ok(true);
    }
    let key: Option<String> =
        c.prepare_cached("SELECT external_key FROM resources WHERE id = ?1")?.query_row([&r.id], |x| x.get(0)).optional()?.flatten();
    Ok(key.is_some())
}

/// The registers of a resource and their values.
pub fn registers(r: &Row) -> BTreeMap<String, Value> {
    let mut m = BTreeMap::new();
    m.insert("name".into(), json!(r.name));
    m.insert("description".into(), json!(r.description));
    m.insert("tags".into(), json!(r.tags));
    m.insert("defaultEnv".into(), json!(r.default_env));
    m.insert("pluginVersion".into(), json!(r.plugin_version));
    for (k, v) in &r.body {
        if k == crate::params::PARAMS_KEY {
            for (n, p) in v.as_object().into_iter().flatten() {
                // §14.3: the configuration's parameters that are this computer's are not registers.
                if r.kind == store::KIND_CONFIG && crate::sync_classes::local_param(n) {
                    continue;
                }
                m.insert(format!("params.{n}"), p.clone());
            }
        } else {
            m.insert(format!("body.{k}"), v.clone());
        }
    }
    m
}

fn written(v: &Value) -> Value {
    json!({ "v": v, "r": [] })
}

/// The unit a resource's place belongs to (§8.2): its parent's, or the workspace's at the top of a tree.
fn place_unit(c: &Connection, r: &Row, ws: &str) -> rusqlite::Result<String> {
    Ok(match &r.parent_id {
        Some(p) => unit_col(c, p)?.unwrap_or_else(|| ws.to_string()),
        None => ws.to_string(),
    })
}

/// The unit of a resource's own registers: its `unit`, except a proposal's (§8.2), which goes with what it proposes to
/// change: the resource of its first item, or the parent a new one goes under.
fn own_unit(c: &Connection, r: &Row, ws: &str) -> rusqlite::Result<String> {
    if r.kind == store::KIND_PROPOSAL {
        let first = r.body.get("items").and_then(Value::as_array).and_then(|a| a.first());
        let target = first.and_then(|i| i.get("id").or_else(|| i.get("parent"))).and_then(Value::as_str);
        return Ok(match target {
            Some(t) => unit_col(c, t)?.unwrap_or_else(|| ws.to_string()),
            None => ws.to_string(),
        });
    }
    Ok(unit_col(c, &r.id)?.unwrap_or_else(|| ws.to_string()))
}

/// Whether `r`'s own deletion register is set: deleted, and not only because its parent is (the root of its batch).
fn own_deleted(c: &Connection, r: &Row) -> rusqlite::Result<bool> {
    if r.deleted_at.is_none() {
        return Ok(false);
    }
    let Some(p) = &r.parent_id else { return Ok(true) };
    Ok(store::delete_batch(c, p)? != store::delete_batch(c, &r.id)?)
}

/// The whole content of a resource (an `in` entry's item).
fn whole(c: &Connection, r: &Row) -> rusqlite::Result<Value> {
    let mut fields = Map::new();
    for (k, v) in registers(r) {
        // Each head with its own value (the one on the row stands for the heads that keep none), so the copy that
        // makes the page from this entry holds the same (a stamped page shows the stamp's value, §12.9).
        let held: Vec<(String, Option<String>)> = c
            .prepare_cached("SELECT ts, value FROM field_heads WHERE resource_id = ?1 AND field = ?2 ORDER BY ts")?
            .query_map(params![r.id, k], |x| Ok((x.get(0)?, x.get(1)?)))?
            .collect::<Result<_, _>>()?;
        let hv: Vec<Value> =
            held.iter().map(|(t, val)| json!([t, val.as_deref().and_then(|s| serde_json::from_str::<Value>(s).ok()).unwrap_or_else(|| v.clone())])).collect();
        fields.insert(k.clone(), json!({ "v": v, "r": heads(c, &r.id, &k)?, "hv": hv }));
    }
    Ok(json!({
        "id": r.id, "kind": r.kind, "tree": r.tree, "unitRoot": r.unit_root, "pluginVersion": r.plugin_version,
        "fields": fields, "place": { "parent": r.parent_id, "ord": r.ord }, "deleted": own_deleted(c, r)?,
    }))
}

/* ------------------------------------------------------------------ heads */

/// The heads of a register, oldest first (`["0"]` when none is stored).
pub fn heads(c: &Connection, id: &str, field: &str) -> rusqlite::Result<Vec<String>> {
    let v: Vec<String> = c
        .prepare_cached("SELECT ts FROM field_heads WHERE resource_id = ?1 AND field = ?2 ORDER BY ts")?
        .query_map(params![id, field], |r| r.get(0))?
        .collect::<Result<_, _>>()?;
    Ok(if v.is_empty() { vec!["0".to_string()] } else { v })
}

/// Every head of every register of a resource (a stamp keeps them: §12.9).
fn all_heads(c: &Connection, r: &Row) -> rusqlite::Result<Map<String, Value>> {
    let mut out = Map::new();
    for k in registers(r).keys().map(String::as_str).chain(["place", "deleted"]) {
        out.insert(k.to_string(), json!(heads(c, &r.id, k)?));
    }
    Ok(out)
}

/// Whether a register is text (§12.3): a local write then replaces only the head shown, so another device's
/// unseen change of it stays a head (a proposal in step 7) instead of being lost.
fn is_text(field: &str, value: &Value) -> bool {
    matches!(field, "name" | "description" | "tags") || (field.starts_with("body.") && value.is_string())
}

/// A local write at `ts` on a register: replaces the newest head (text) or all of them; returns what it replaced.
/// `value` is kept with the head only for the deletion register (the others' value is the row's).
fn write_head(c: &Connection, id: &str, field: &str, ts: &str, text: bool, value: Option<&Value>) -> rusqlite::Result<Vec<String>> {
    let now = heads(c, id, field)?;
    let replaced: Vec<String> = if text { now.last().cloned().into_iter().collect() } else { now };
    let mut del = c.prepare_cached("DELETE FROM field_heads WHERE resource_id = ?1 AND field = ?2 AND ts = ?3")?;
    for t in &replaced {
        del.execute(params![id, field, t])?;
        // A head known only from a moved page's content (§8.3) whose own entry has not come yet: when it comes, it is
        // replaced already, as `apply::merge` notes for another copy's write (seed 127 run S127-4). One whose entry
        // was cleaned from the journal is noted too (as there): a row nothing reads but that write.
        let taken = c.prepare_cached("SELECT 1 FROM journal WHERE ts = ?1")?.query_row([t], |_| Ok(())).optional()?.is_some();
        if t != "0" && !taken {
            c.prepare_cached("INSERT OR IGNORE INTO field_replaced (resource_id, field, ts) VALUES (?1, ?2, ?3)")?.execute(params![id, field, t])?;
        }
    }
    c.prepare_cached("INSERT INTO field_heads (resource_id, field, ts, value) VALUES (?1, ?2, ?3, ?4)")?
        .execute(params![id, field, ts, value.map(Value::to_string)])?;
    Ok(replaced)
}

/// The value of a resource's own deletion register: `Some((at, batch))` when it was put in the trash itself.
fn own_deletion(c: &Connection, id: &str) -> rusqlite::Result<Option<(i64, String)>> {
    let v: Option<Option<String>> = c
        .prepare_cached("SELECT value FROM field_heads WHERE resource_id = ?1 AND field = 'deleted' ORDER BY ts DESC LIMIT 1")?
        .query_row([id], |r| r.get(0))
        .optional()?;
    let v: Value = v.flatten().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or(Value::Null);
    Ok(v.get("at").and_then(Value::as_i64).map(|at| (at, v.get("batch").and_then(Value::as_str).unwrap_or_default().to_string())))
}

/// §13.1: `deleted_at` / `delete_batch` of `root` and everything below it, from the deletion registers: a resource is
/// in the trash when it or a resource above it was put there, with the time and batch of the nearest such one.
/// Returns how many rows it changed (none after a local delete or restore: they write the same).
pub fn derive_deleted(c: &Connection, root: &str) -> rusqlite::Result<usize> {
    let mut above: Option<(i64, String)> = None;
    if let Some(r) = store::get_any(c, root)? {
        for a in store::ancestors(c, &r)?.iter().rev() {
            if let Some(d) = own_deletion(c, &a.id)? {
                above = Some(d);
                break;
            }
        }
    }
    let mut set = c.prepare_cached(
        "UPDATE resources SET deleted_at = ?2, delete_batch = ?3 WHERE id = ?1 AND (deleted_at IS NOT ?2 OR delete_batch IS NOT ?3)",
    )?;
    let mut kids = c.prepare_cached("SELECT id FROM resources WHERE parent_id = ?1")?;
    let mut n = 0;
    let mut stack = vec![(root.to_string(), above)];
    let mut seen = std::collections::HashSet::new();
    while let Some((id, inherited)) = stack.pop() {
        if !seen.insert(id.clone()) {
            continue;
        }
        let state = own_deletion(c, &id)?.or(inherited);
        n += set.execute(params![id, state.as_ref().map(|s| s.0), state.as_ref().map(|s| s.1.clone())])?;
        let children: Vec<String> = kids.query_map([&id], |r| r.get(0))?.collect::<Result<_, _>>()?;
        stack.extend(children.into_iter().map(|k| (k, state.clone())));
    }
    Ok(n)
}

/// One entry to append: (unit, resource, op, content).
type Pending = (String, Option<String>, &'static str, Map<String, Value>);

fn content(v: Value) -> Map<String, Value> {
    match v {
        Value::Object(o) => o,
        _ => Map::new(),
    }
}

/// The entries of what `cx` recorded, appended before the commit.
pub(crate) fn flush(cx: &Tx<'_>, st: &mut State) -> KResult<()> {
    let rec = std::mem::take(&mut *cx.journal.borrow_mut());
    if rec.order.is_empty() && rec.deletions.is_empty() && rec.purges.is_empty() && rec.aux.is_empty() && rec.units.is_empty() {
        return Ok(());
    }
    let c: &Connection = cx.tx;
    let ws = crate::units::workspace_unit(c).map_err(db_err)?;
    let mut out: Vec<Pending> = Vec::new();
    for id in &rec.order {
        let Some(now) = store::get_any(c, id).map_err(db_err)? else { continue };
        if is_local(c, &now).map_err(db_err)? {
            continue;
        }
        let unit = own_unit(c, &now, &ws).map_err(db_err)?;
        let place = json!({ "parent": now.parent_id, "ord": now.ord });
        match rec.before.get(id).cloned().flatten() {
            None => {
                let fields: Map<String, Value> = registers(&now).iter().map(|(k, v)| (k.clone(), written(v))).collect();
                out.push((unit.clone(), Some(id.clone()), "create", content(json!({
                    "kind": now.kind, "pluginVersion": now.plugin_version, "tree": now.tree, "unitRoot": now.unit_root,
                    "fields": fields, "place": place,
                }))));
                // A unit's root: where it stands is the unit above's business (同-7).
                let pu = place_unit(c, &now, &ws).map_err(db_err)?;
                if pu != unit {
                    out.push((pu, Some(id.clone()), "place", content(json!({ "parent": now.parent_id, "ord": now.ord, "r": [] }))));
                }
            }
            Some((was, was_unit)) => {
                let was_unit = was_unit.unwrap_or_else(|| ws.clone());
                if was_unit != unit && now.kind != store::KIND_PROPOSAL {
                    // Moved to another unit (§8.3): out of the old one, in with everything below it.
                    out.push((was_unit.clone(), Some(id.clone()), "out", content(json!({ "to": unit }))));
                    let mut items = vec![whole(c, &now).map_err(db_err)?];
                    for d in store::descendants_all(c, id).map_err(db_err)? {
                        items.push(whole(c, &d).map_err(db_err)?);
                    }
                    out.push((unit.clone(), Some(id.clone()), "in", content(json!({ "from": was_unit, "place": place, "items": items }))));
                    continue;
                }
                let (a, b) = (registers(&was), registers(&now));
                let mut fields = Map::new();
                for k in a.keys().chain(b.keys()) {
                    let (x, y) = (a.get(k).unwrap_or(&Value::Null), b.get(k).unwrap_or(&Value::Null));
                    if x != y && !fields.contains_key(k) {
                        fields.insert(k.clone(), written(y));
                    }
                }
                for (_, k) in rec.forced.iter().filter(|(fid, _)| fid == id) {
                    let mut w = written(b.get(k).unwrap_or(&Value::Null));
                    w["all"] = json!(true);
                    fields.insert(k.clone(), w);
                }
                if !fields.is_empty() {
                    out.push((unit.clone(), Some(id.clone()), "set", content(json!({ "fields": fields }))));
                }
                if was.parent_id != now.parent_id || was.ord != now.ord {
                    let pu = place_unit(c, &now, &ws).map_err(db_err)?;
                    out.push((pu, Some(id.clone()), "place", content(json!({ "parent": now.parent_id, "ord": now.ord, "r": [] }))));
                }
            }
        }
    }
    for (id, on, batch) in &rec.deletions {
        let Some(r) = store::get_any(c, id).map_err(db_err)? else { continue };
        if is_local(c, &r).map_err(db_err)? {
            continue;
        }
        let unit = own_unit(c, &r, &ws).map_err(db_err)?;
        let v = if *on { json!({ "r": [], "ids": batch }) } else { json!({ "r": [] }) };
        out.push((unit, Some(id.clone()), if *on { "delete" } else { "undelete" }, content(v)));
    }
    for (unit, root, ids) in &rec.purges {
        // §13.3: what the journal held about them goes; the hashes stay, so the chains still hold.
        let mut st = c.prepare_cached("UPDATE journal SET data = ?2, packed = 0 WHERE rid = ?1").map_err(db_err)?;
        let mut aux = c.prepare_cached("DELETE FROM aux_log WHERE rid = ?1").map_err(db_err)?;
        // Not in a shared unit (D760): its journal stays whole, as every member's copy of it does.
        let shared = crate::members::is_shared(c, unit).map_err(db_err)?;
        for id in ids {
            if !shared {
                st.execute(params![id, fmt::PURGED.as_bytes()]).map_err(db_err)?;
            }
            aux.execute([id]).map_err(db_err)?;
        }
        out.push((unit.clone(), Some(root.clone()), "purge", content(json!({ "ids": ids }))));
    }
    for (unit, rid, what, data) in rec.aux {
        out.push((unit, rid, "aux", content(json!({ "what": what, "data": data }))));
    }
    for (unit, body) in rec.units {
        out.push((unit, None, onedesk_formats::share::UNIT_OP, body));
    }
    if out.is_empty() {
        return Ok(());
    }
    // Stage 7 (attachment A §9): in a shared unit, nothing is written that the members table does not allow this
    // person. Taking entries in, the core's own bookkeeping and members versions are not judged here.
    if !matches!(cx.actor, Actor::Sync | Actor::Core) {
        check_rights(c, cx.actor, &out)?;
    }
    let by = by_of(cx.actor, &st.device, cx.source.borrow().as_deref());
    // §6.2: which device this writer is on (the first entry, and again when this device gets a person's id).
    let device = by["device"].as_str().unwrap_or_default().to_string();
    let known: Option<String> =
        c.prepare_cached("SELECT device FROM writers WHERE writer = ?1").map_err(db_err)?.query_row([&st.writer], |r| r.get(0)).optional().map_err(db_err)?;
    if known.as_deref() != Some(device.as_str()) {
        c.execute(
            "INSERT INTO writers (writer, device, since) VALUES (?1, ?2, ?3) ON CONFLICT(writer) DO UPDATE SET device = excluded.device",
            params![st.writer, device, cx.at],
        )
        .map_err(db_err)?;
        out.insert(0, (ws.clone(), None, "aux", content(json!({ "what": "writer", "data": { "writer": st.writer, "device": device } }))));
    }
    let commit = crate::util::new_id();
    let placed: Vec<String> = out.iter().filter(|p| matches!(p.2, "place" | "in")).filter_map(|p| p.1.clone()).collect();
    for (unit, rid, op, body) in out {
        append(c, st, &unit, rid.as_deref(), op, body, &by, &commit, cx.at)?;
    }
    // D904 (§28.1): a loop is broken where the newest place is (`settle`), and the place written here is that only now —
    // the command's own `resettle` saw the heads from before. A page restored from the trash into a loop whose other
    // member was put at the top: every other copy moves the page out and puts that member back; this one did not.
    if !placed.is_empty() {
        crate::apply::resettle(c, &placed).map_err(db_err)?;
    }
    st.save_clock(cx.at, false);
    Ok(())
}

/// Stage 7 (attachment A §9): every entry about to be written in a shared unit is one this person may write; else
/// `denied` (`noRight`), and nothing of the transaction is written.
fn check_rights(c: &Connection, actor: &Actor, out: &[Pending]) -> KResult<()> {
    let person = match actor {
        Actor::Person { who } => who.split_once('/').map_or(who.as_str(), |x| x.0).to_string(),
        // A plugin (an event of the page the user is on) and a user without a person write as this computer's person.
        _ => c.query_row("SELECT value FROM meta WHERE key = 'share.me'", [], |r| r.get::<_, String>(0)).optional().map_err(db_err)?.unwrap_or_default(),
    };
    let me = onedesk_formats::share::Actor { person, org: None };
    for (unit, rid, op, body) in out {
        if *op == onedesk_formats::share::UNIT_OP || !crate::members::is_shared(c, unit).map_err(db_err)? {
            continue;
        }
        let Some((kind, change)) = crate::members::change_of(c, unit, op, rid.as_deref(), body).map_err(db_err)? else { continue };
        let single = crate::members::latest(c, unit).map_err(db_err)?.and_then(|(m, _)| m.writer);
        if let Some(w) = single {
            // A master copy: only its writer writes (it posts what members hand in, attachment B §1).
            let mine: Option<String> = c.query_row("SELECT value FROM meta WHERE key = 'share.device'", [], |r| r.get(0)).optional().map_err(db_err)?;
            if !mine.is_some_and(|d| onedesk_formats::identity::same(&d, &w)) {
                return Err(crate::util::err_p(onedesk_protocol::ErrorCode::Denied, &[("reason", "notWriter"), ("unit", unit)]));
            }
            continue;
        }
        // D849: or as the organisation this copy writes the unit in the name of.
        let as_org = || -> KResult<bool> {
            let o: Option<String> = c.query_row("SELECT value FROM meta WHERE key = ?1", [format!("share.org.{unit}")], |r| r.get(0)).optional().map_err(db_err)?;
            let Some(org) = o.and_then(|v| serde_json::from_str::<(String, String)>(&v).ok()) else { return Ok(false) };
            let a = onedesk_formats::share::Actor { person: me.person.clone(), org: Some(org) };
            Ok(crate::members::check_local(c, unit, &a, &kind, &change).map_err(db_err)? == Some(true))
        };
        if crate::members::check_local(c, unit, &me, &kind, &change).map_err(db_err)? == Some(false) && !as_org()? {
            return Err(crate::util::err_p(onedesk_protocol::ErrorCode::Denied, &[("reason", "noRight"), ("unit", unit), ("change", &change)]));
        }
    }
    Ok(())
}

/// `by` of an entry (§9.4): the person and device apart from the actor.
fn by_of(actor: &Actor, device: &str, via: Option<&str>) -> Value {
    let (person, device, actor) = match actor {
        Actor::Person { who } => {
            let (root, dev) = who.split_once('/').unwrap_or((who.as_str(), device));
            (root.to_string(), dev.to_string(), "user".to_string())
        }
        other => (String::new(), device.to_string(), other.as_text()),
    };
    let mut by = json!({ "person": person, "device": device, "actor": actor });
    if let Some(v) = via {
        by["via"] = json!(v);
    }
    by
}

/// What a local write does to the heads (§10.1), and the `r` it carries: the heads it replaced.
fn heads_of_write(c: &Connection, unit: &str, id: &str, op: &str, ts: &str, e: &mut Map<String, Value>) -> rusqlite::Result<()> {
    match op {
        "set" => {
            if let Some(Value::Object(fields)) = e.get_mut("fields") {
                for (k, w) in fields.iter_mut() {
                    // A resolved conflict replaces every head (§12.3); the mark is not part of the entry.
                    let all = w.as_object_mut().and_then(|o| o.remove("all")).is_some();
                    let text = is_text(k, &w["v"]) && !all;
                    w["r"] = json!(write_head(c, id, k, ts, text, None)?);
                    crate::conflicts::refresh(c, id, k, crate::util::now_ms())?;
                    // §12.10: the user here set the rule: nothing waits for an answer any more.
                    if k.starts_with("params.protection.") {
                        c.prepare_cached("DELETE FROM pending_loosen WHERE resource_id = ?1 AND field = ?2")?.execute(params![id, k])?;
                    }
                }
            }
        }
        "place" | "in" => {
            e.insert("r".into(), json!(write_head(c, id, "place", ts, false, None)?));
        }
        "delete" | "undelete" => {
            let value = if op == "delete" {
                let (at, batch): (Option<i64>, Option<String>) =
                    c.prepare_cached("SELECT deleted_at, delete_batch FROM resources WHERE id = ?1")?.query_row([id], |r| Ok((r.get(0)?, r.get(1)?)))?;
                json!({ "at": at, "batch": batch })
            } else {
                Value::Null
            };
            e.insert("r".into(), json!(write_head(c, id, "deleted", ts, false, Some(&value))?));
            derive_deleted(c, id)?;
        }
        "purge" => {
            // §13.2: a tombstone each; their heads go with them.
            let ids: Vec<String> = e.get("ids").and_then(Value::as_array).into_iter().flatten().filter_map(|v| v.as_str().map(String::from)).collect();
            crate::conflicts::drop_for(c, &ids)?;
            for gone in &ids {
                c.prepare_cached("INSERT INTO purged (id, ts, unit) VALUES (?1, ?2, ?3) ON CONFLICT(id) DO UPDATE SET ts = excluded.ts, unit = excluded.unit WHERE excluded.ts < purged.ts")?.execute(params![gone, ts, unit])?;
                c.prepare_cached("DELETE FROM field_heads WHERE resource_id = ?1")?.execute([gone])?;
                c.prepare_cached("DELETE FROM field_replaced WHERE resource_id = ?1")?.execute([gone])?;
            }
        }
        "aux" if e.get("what").and_then(Value::as_str) == Some("name") => {
            // §14.3: the newest name holds on every copy.
            c.prepare_cached("INSERT INTO meta (key, value) VALUES ('workspace.name_ts', ?1) ON CONFLICT(key) DO UPDATE SET value = excluded.value")?.execute([ts])?;
        }
        "aux" if matches!(e.get("what").and_then(Value::as_str), Some("stamp" | "unstamp")) => {
            // §12.9: the stamp is known by this timestamp everywhere, and keeps every register's heads at this moment.
            let pending = e["data"].get("pending").and_then(Value::as_str).map(String::from);
            if let Some(p) = &pending {
                c.prepare_cached("UPDATE stamps SET ts = ?3 WHERE resource_id = ?1 AND ts = ?2")?.execute(params![id, p, ts])?;
                c.prepare_cached("UPDATE stamp_log SET ts = ?3 WHERE resource_id = ?1 AND ts = ?2")?.execute(params![id, p, ts])?;
            }
            let heads = match (e.get("what").and_then(Value::as_str), store::get_any(c, id)?) {
                (Some("stamp"), Some(r)) => Some(Value::Object(all_heads(c, &r)?)),
                _ => None,
            };
            if let Some(Value::Object(d)) = e.get_mut("data") {
                d.remove("pending");
                d.insert("ts".into(), json!(ts));
                if let Some(h) = heads {
                    d.insert("heads".into(), h);
                }
            }
        }
        _ => {}
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn append(c: &Connection, st: &mut State, unit: &str, rid: Option<&str>, op: &str, body: Map<String, Value>, by: &Value, commit: &str, at: i64) -> KResult<()> {
    let (seq, prev) = tail(c, unit, &st.writer).map_err(db_err)?.map(|(s, h)| (s + 1, h)).unwrap_or((1, String::new()));
    let ts = st.clock.tick(at.max(0) as u64);
    let mut e = body;
    if let Some(id) = rid {
        heads_of_write(c, unit, id, op, &ts, &mut e).map_err(db_err)?;
    }
    // Stage 7 (D724, D746): an entry of a shared unit names the members version it is written under. A members
    // version names the one before it (the first names none).
    let shared = crate::members::mv_now(c, unit).map_err(db_err)?;
    let f = if shared.is_some() || op == onedesk_formats::share::UNIT_OP { onedesk_formats::share::SHARED_FORMAT } else { fmt::FORMAT };
    let mv = shared.as_ref().map(|(v, _)| *v);
    if let Some((_, text)) = &shared {
        e.insert("mv".into(), json!(text));
    }
    e.insert("f".into(), json!(f));
    e.insert("unit".into(), json!(unit));
    e.insert("w".into(), json!(st.writer));
    e.insert("n".into(), json!(seq));
    e.insert("ts".into(), json!(ts));
    e.insert("prev".into(), json!(prev));
    e.insert("commit".into(), json!(commit));
    e.insert("by".into(), by.clone());
    e.insert("op".into(), json!(op));
    if let Some(id) = rid {
        e.insert("id".into(), json!(id));
    }
    let hash = fmt::hash(&e);
    e.insert("hash".into(), json!(hash));
    if op == onedesk_formats::share::UNIT_OP {
        if let Ok(m) = onedesk_formats::share::read_members(&e) {
            crate::members::take_version(c, unit, &ts, &m).map_err(db_err)?;
        }
    }
    if op == "aux" {
        log_aux(c, unit, &ts, rid, &e).map_err(db_err)?;
    }
    let (data, packed) = fmt::pack(&fmt::canonical(&Value::Object(e)));
    c.prepare_cached(
        "INSERT INTO journal (unit, writer, seq, ts, op, rid, f, data, packed, prev, hash, mv) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12)",
    )
    .map_err(db_err)?
    .execute(params![unit, st.writer, seq, ts, op, rid, f as i64, data, packed, prev, hash, mv])
    .map_err(db_err)?;
    note_tail(c, unit, &st.writer, seq, &hash).map_err(db_err)?;
    Ok(())
}

/// The last number of a chain this copy has, and that entry's hash (stage 5 §10.1: kept in `journal_seen`, so it
/// holds after the entries themselves are cleaned away; the journal's rows when a chain is not noted there yet).
pub(crate) fn tail(c: &Connection, unit: &str, writer: &str) -> rusqlite::Result<Option<(i64, String)>> {
    let noted: Option<(i64, Option<String>)> = c
        .prepare_cached("SELECT upto, tail FROM journal_seen WHERE unit = ?1 AND writer = ?2")?
        .query_row(params![unit, writer], |r| Ok((r.get(0)?, r.get(1)?)))
        .optional()?;
    if let Some((n, Some(h))) = noted {
        return Ok(Some((n, h)));
    }
    c.prepare_cached("SELECT seq, hash FROM journal WHERE unit = ?1 AND writer = ?2 ORDER BY seq DESC LIMIT 1")?
        .query_row(params![unit, writer], |r| Ok((r.get(0)?, r.get(1)?)))
        .optional()
}

/// [`tail`], for tests.
pub fn chain_end(c: &Connection, unit: &str, writer: &str) -> rusqlite::Result<Option<(i64, String)>> {
    tail(c, unit, writer)
}

/// Notes `seq` (with its hash) as the end of a chain, unless the chain is already past it.
pub(crate) fn note_tail(c: &Connection, unit: &str, writer: &str, seq: i64, hash: &str) -> rusqlite::Result<()> {
    c.prepare_cached(
        "INSERT INTO journal_seen (unit, writer, upto, tail) VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT(unit, writer) DO UPDATE SET upto = excluded.upto, tail = excluded.tail WHERE excluded.upto >= journal_seen.upto",
    )?
    .execute(params![unit, writer, seq, hash])?;
    Ok(())
}

/// Keeps a side record as it came (stage 5 §9.1), for the unit digest and the snapshots.
pub(crate) fn log_aux(c: &Connection, unit: &str, ts: &str, rid: Option<&str>, e: &Map<String, Value>) -> rusqlite::Result<()> {
    let what = e.get("what").and_then(Value::as_str).unwrap_or_default();
    let data = fmt::canonical(e.get("data").unwrap_or(&Value::Null));
    c.prepare_cached("INSERT OR IGNORE INTO aux_log (unit, ts, what, rid, data) VALUES (?1, ?2, ?3, ?4, ?5)")?.execute(params![unit, ts, what, rid, data])?;
    Ok(())
}

/// Fills `aux_log` from the journal once (migration 0031: the entries' JSON is needed).
pub(crate) fn build_aux_log(c: &Connection) -> rusqlite::Result<usize> {
    type Stored = (String, String, Option<String>, Vec<u8>, bool);
    let rows: Vec<Stored> = c
        .prepare("SELECT unit, ts, rid, data, packed FROM journal WHERE op = 'aux'")?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)))?
        .collect::<Result<_, _>>()?;
    let mut n = 0;
    for (unit, ts, rid, data, packed) in rows {
        let Some(Value::Object(e)) = fmt::unpack(&data, packed).ok().and_then(|t| serde_json::from_str(&t).ok()) else { continue };
        if e.get("purged").is_some() {
            continue;
        }
        log_aux(c, &unit, &ts, rid.as_deref(), &e)?;
        n += 1;
    }
    Ok(n)
}

/// How long the journal is kept when nothing needs it (stage 5 §10.1: no sync box, no other copy).
pub const KEEP_ALONE_MS: i64 = 30 * 24 * 3600 * 1000;

/// Stage 5 §10.1: the entries older than `before` (milliseconds) leave the journal. Every chain's last number and
/// hash stay in `journal_seen`, so it goes on; the side records stay in `aux_log`. Returns how many went.
pub(crate) fn clean_before(c: &Connection, before: i64) -> rusqlite::Result<usize> {
    let cut = format!("{:012x}", before.max(0));
    c.prepare_cached("DELETE FROM journal WHERE ts < ?1")?.execute([cut])
}

/// The entries of the journal, oldest first per (unit, writer) (tests, and taking them out in stage 5).
pub fn entries(c: &Connection) -> rusqlite::Result<Vec<Value>> {
    let mut st = c.prepare("SELECT data, packed FROM journal ORDER BY ts, unit, writer, seq")?;
    let rows = st.query_map([], |r| Ok((r.get::<_, Vec<u8>>(0)?, r.get::<_, bool>(1)?)))?;
    let mut out = Vec::new();
    for row in rows {
        let (data, packed) = row?;
        let text = fmt::unpack(&data, packed).unwrap_or_default();
        out.push(serde_json::from_str(&text).unwrap_or(Value::Null));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timestamps_sort_as_text_and_never_go_back() {
        let mut c = Clock::new("w1", None);
        let a = c.tick(1_000);
        let b = c.tick(1_000);
        // The computer's time goes back: the clock does not.
        let d = c.tick(900);
        let e = c.tick(2_000);
        assert!(a < b && b < d && d < e, "{a} {b} {d} {e}");
        assert_eq!(parse_ts(&a), Some((1_000, 0)));
        assert_eq!(parse_ts(&d), Some((1_000, 2)));
        assert_eq!(parse_ts(&e), Some((2_000, 0)));
        assert!(a.ends_with("-w1") && a.len() == 16 + 3);
        assert_eq!(parse_ts("0"), Some((0, 0)));
        assert_eq!(parse_ts("nonsense"), None);
    }

    #[test]
    fn many_writes_in_one_millisecond_carry_into_the_next() {
        let mut c = Clock::new("w", None);
        let mut last = c.tick(5);
        for _ in 0..70_000 {
            let t = c.tick(5);
            assert!(t > last);
            last = t;
        }
        assert_eq!(parse_ts(&last).unwrap().0, 6, "past ffff the milliseconds go on");
    }

    #[test]
    fn a_seen_timestamp_far_ahead_moves_the_clock_and_the_last_one_starts_it() {
        let mut c = Clock::new("w", None);
        c.tick(1_000);
        let far = format!("{:012x}{:04x}-other", 9_000_000u64, 7);
        c.observe(&far, 1_000);
        let next = c.tick(1_000);
        assert!(next.as_str() > far.as_str());
        assert_eq!(parse_ts(&next), Some((9_000_000, 8)));
        // Opening again starts from the journal's largest timestamp.
        let again = Clock::new("w", Some(&next)).tick(1_000);
        assert!(again > next);
    }
}
