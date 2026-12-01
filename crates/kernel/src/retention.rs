//! Stage 4 §18 (补-27): keeping a workspace from growing without bound, only when the user says so — how big it is
//! (`workspace.usage`), tidying the history (`history.tidy`), and moving the audit of the years before last out of the
//! database into yearly files (`archive/audit-<year>.jsonl`, nothing lost). The journal is not cleaned in this stage.
//! Also the answers to rules another copy lifted (`sync.loosenPending`, `sync.confirmLoosen`, §12.10).

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::io::Write;
use std::path::PathBuf;

use onedesk_protocol::*;
use rusqlite::{params, Connection};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use crate::kernel::{parse, Inner};
use crate::pipeline::{db_err, Actor, Command, Outcome, Tx};
use crate::store;
use crate::util::*;

const DAY: i64 = 86_400_000;
/// §0.1: a resource's history this big or this long is pointed out on its own.
pub const HEAVY_BYTES: i64 = 5 * 1024 * 1024;
pub const HEAVY_ENTRIES: i64 = 200;
/// The folder of the yearly audit files, in the workspace folder.
pub const ARCHIVE_DIR: &str = "archive";

/* ------------------------------------------------------------------ dates */

/// Days since 1970-01-01 → (year, month, day) (proleptic Gregorian; H. Hinnant's `civil_from_days`).
pub fn civil(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (yoe + era * 400 + i64::from(m <= 2), m, d)
}

/// (year, month, day) → days since 1970-01-01.
pub fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (i64::from(m) + 9) % 12;
    let doy = (153 * mp + 2) / 5 + i64::from(d) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// The UTC year of a time in milliseconds.
pub fn year_of(ms: i64) -> i64 {
    civil(ms.div_euclid(DAY)).0
}

/* ------------------------------------------------------------------ tidying the history */

/// One revision `history.tidy` takes away.
#[derive(Debug, Clone, PartialEq)]
pub struct Drop {
    pub resource: String,
    pub rev: i64,
    pub bytes: i64,
}

/// §18.1: which revisions go. Older than 90 days: one per resource and local day (the last of it); older than a
/// year: one per resource and local week (Monday first). Never the newest of a resource, the one a stamp was put on,
/// one whose body later revisions borrow (`body_at`), nor one a restore names.
pub fn tidy_plan(c: &Connection, resource: Option<&str>, now: i64, offset_minutes: i32) -> rusqlite::Result<Vec<Drop>> {
    let local = |at: i64| at - i64::from(offset_minutes) * 60_000;
    let (day_cut, week_cut) = (now - 90 * DAY, now - 365 * DAY);
    // Everything older than 90 days, in order, per resource.
    let mut st = c.prepare(
        "SELECT resource_id, rev, at, length(snapshot) FROM revisions WHERE at < ?1 AND (?2 IS NULL OR resource_id = ?2) ORDER BY resource_id, rev",
    )?;
    let old: Vec<(String, i64, i64, i64)> = st.query_map(params![day_cut, resource], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?.collect::<Result<_, _>>()?;
    if old.is_empty() {
        return Ok(Vec::new());
    }
    let ids: BTreeSet<&str> = old.iter().map(|o| o.0.as_str()).collect();
    let mut keep: HashMap<&str, BTreeSet<i64>> = HashMap::new();
    for id in &ids {
        let k = keep.entry(id).or_default();
        let newest: Option<i64> = c.query_row("SELECT max(rev) FROM revisions WHERE resource_id = ?1", [id], |r| r.get(0))?;
        k.extend(newest);
        let mut q = c.prepare_cached("SELECT rev FROM stamp_log WHERE resource_id = ?1")?;
        k.extend(q.query_map([id], |r| r.get::<_, i64>(0))?.collect::<Result<Vec<_>, _>>()?);
        // `restored_from` is an entry id, `<rev>:<field>`.
        let mut q = c.prepare_cached("SELECT restored_from FROM revisions WHERE resource_id = ?1 AND restored_from IS NOT NULL")?;
        for r in q.query_map([id], |r| r.get::<_, String>(0))? {
            if let Some(n) = r?.split_once(':').and_then(|(n, _)| n.parse::<i64>().ok()) {
                k.insert(n);
            }
        }
    }
    // The last revision of each bucket stays; the rest go.
    let bucket = |at: i64| -> (u8, i64) {
        let day = local(at).div_euclid(DAY);
        if at < week_cut {
            // 1970-01-01 was a Thursday: +3 makes weeks start on Monday.
            (1, (day + 3).div_euclid(7))
        } else {
            (0, day)
        }
    };
    let mut last: BTreeMap<(&str, (u8, i64)), i64> = BTreeMap::new();
    for (id, rev, at, _) in &old {
        last.insert((id.as_str(), bucket(*at)), *rev);
    }
    let candidates: BTreeSet<(&str, i64)> = old
        .iter()
        .filter(|(id, rev, at, _)| last.get(&(id.as_str(), bucket(*at))) != Some(rev) && !keep.get(id.as_str()).is_some_and(|k| k.contains(rev)))
        .map(|(id, rev, _, _)| (id.as_str(), *rev))
        .collect();
    // A revision whose body a remaining one borrows (`body_at`, §17.3) stays; keeping it can make another needed, so
    // until nothing changes (one tidy leaves nothing for the next).
    let mut lends: Vec<(String, i64, i64)> = Vec::new();
    for id in &ids {
        let mut q = c.prepare_cached("SELECT rev, body_at FROM revisions WHERE resource_id = ?1 AND body_at IS NOT NULL")?;
        for x in q.query_map([id], |r| Ok((id.to_string(), r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)))? {
            lends.push(x?);
        }
    }
    let mut drops = candidates.clone();
    loop {
        let needed: BTreeSet<(&str, i64)> = lends.iter().filter(|(id, rev, _)| !drops.contains(&(id.as_str(), *rev))).map(|(id, _, at)| (id.as_str(), *at)).collect();
        let next: BTreeSet<(&str, i64)> = candidates.difference(&needed).copied().collect();
        if next == drops {
            break;
        }
        drops = next;
    }
    Ok(old.iter().filter(|(id, rev, _, _)| drops.contains(&(id.as_str(), *rev))).map(|(id, rev, _, bytes)| Drop { resource: id.clone(), rev: *rev, bytes: *bytes }).collect())
}

impl Tx<'_> {
    /// `history.tidy` with `apply`: the plan worked out again inside the write, so nothing changes in between.
    pub(crate) fn tidy_history(&mut self, resource: Option<&str>, offset_minutes: i32) -> KResult<Outcome> {
        let drops = tidy_plan(self.tx, resource, self.at, offset_minutes).map_err(db_err)?;
        for d in &drops {
            self.tx.execute("DELETE FROM revisions WHERE resource_id = ?1 AND rev = ?2", params![d.resource, d.rev]).map_err(db_err)?;
        }
        let bytes: i64 = drops.iter().map(|d| d.bytes).sum();
        let resources: BTreeSet<&str> = drops.iter().map(|d| d.resource.as_str()).collect();
        self.audit("history.tidy", resource.unwrap_or(""), &json!({ "revisions": drops.len(), "bytes": bytes, "resources": resources.len() }))?;
        Ok(Outcome { changed: !drops.is_empty(), touched: resources.into_iter().map(String::from).collect(), report: json!({ "revisions": drops.len(), "bytes": bytes }), ..Default::default() })
    }

    /// The yearly audit archive (§18.1): the rows already written to their files leave the database. The guard on
    /// the audit table lets a deletion through only while `meta.audit.archiving` is set, in this transaction alone.
    pub(crate) fn archive_audit(&mut self, before: i64, upto: i64, years: &[i64]) -> KResult<Outcome> {
        self.tx.execute("INSERT OR REPLACE INTO meta (key, value) VALUES ('audit.archiving', '1')", []).map_err(db_err)?;
        let n = self.tx.execute("DELETE FROM audit WHERE seq <= ?1 AND at < ?2", params![upto, before]).map_err(db_err)?;
        self.tx.execute("DELETE FROM meta WHERE key = 'audit.archiving'", []).map_err(db_err)?;
        self.audit("audit.archive", "", &json!({ "years": years, "rows": n }))?;
        Ok(Outcome { changed: n > 0, ..Default::default() })
    }
}

/* ------------------------------------------------------------------ the kernel's side */

fn sum(c: &Connection, sql: &str) -> rusqlite::Result<f64> {
    c.query_row(sql, [], |r| r.get::<_, Option<i64>>(0)).map(|v| v.unwrap_or(0) as f64)
}

impl Inner {
    fn archive_dir(&self) -> PathBuf {
        self.ws.dir.join(ARCHIVE_DIR)
    }

    /// `workspace.usage`.
    pub(crate) fn usage(&self) -> KResult<WorkspaceUsage> {
        let db = self.ws.dir.join(crate::workspace::DB_FILE);
        let size = |p: PathBuf| std::fs::metadata(p).map(|m| m.len() as f64).unwrap_or(0.0);
        let database = size(db.clone()) + size(PathBuf::from(format!("{}-wal", db.display())));
        let archives = std::fs::read_dir(self.archive_dir())
            .map(|d| d.filter_map(Result::ok).filter(|e| e.file_name().to_string_lossy().ends_with(".jsonl")).count() as u32)
            .unwrap_or(0);
        self.read(|c| {
            let history = sum(c, "SELECT sum(length(snapshot)) FROM revisions")? + sum(c, "SELECT sum(length(value) + length(shown)) FROM overridden")?;
            let journal = sum(c, "SELECT sum(length(data) + length(hash) + length(prev) + length(ts)) FROM journal")?;
            let audit = sum(c, "SELECT sum(length(actor) + length(op) + length(object) + length(summary) + length(result) + 16) FROM audit")?;
            let mut st = c.prepare(
                "SELECT v.resource_id, coalesce(r.name, ''), count(*), sum(length(v.snapshot)) AS b FROM revisions v
                 LEFT JOIN resources r ON r.id = v.resource_id
                 GROUP BY v.resource_id HAVING count(*) > ?1 OR b > ?2 ORDER BY b DESC LIMIT 50",
            )?;
            let heavy = st
                .query_map(params![HEAVY_ENTRIES, HEAVY_BYTES], |r| {
                    Ok(HeavyHistory { id: r.get(0)?, name: r.get(1)?, entries: r.get::<_, i64>(2)? as u32, bytes: r.get::<_, i64>(3)? as f64 })
                })?
                .collect::<Result<_, _>>()?;
            Ok(WorkspaceUsage { database, history, journal, audit, archives, heavy })
        })
    }

    /// `history.tidy`.
    pub(crate) async fn tidy(&self, p: HistoryTidyParams) -> KResult<HistoryTidyResult> {
        if let Some(id) = &p.resource {
            self.read(|c| store::get_any(c, id))?.ok_or_else(|| not_found("resource"))?;
        }
        let offset = p.offset_minutes.unwrap_or(0).clamp(-24 * 60, 24 * 60);
        if p.apply != Some(true) {
            let drops = self.read(|c| tidy_plan(c, p.resource.as_deref(), now_ms(), offset))?;
            return Ok(HistoryTidyResult { revisions: drops.len() as u32, bytes: drops.iter().map(|d| d.bytes).sum::<i64>() as f64 });
        }
        let out = self.execute(Actor::User, Command::TidyHistory { resource: p.resource, offset_minutes: offset }).await?;
        Ok(HistoryTidyResult {
            revisions: out.report["revisions"].as_u64().unwrap_or(0) as u32,
            bytes: out.report["bytes"].as_f64().unwrap_or(0.0),
        })
    }

    /// Stage 5 §10.1: with no sync box nothing needs the journal's older entries (a copy added later starts from a
    /// snapshot), so only the last 30 days are kept. With a box, the sync module cleans what every copy has seen.
    pub async fn clean_journal_alone(&self, now: i64) -> KResult<usize> {
        let boxed: bool = self.read(|c| c.query_row("SELECT EXISTS(SELECT 1 FROM meta WHERE key = 'sync.box')", [], |r| r.get(0)))?;
        if boxed {
            return Ok(0);
        }
        let out = self.execute(Actor::Core, Command::CleanJournal { before: now - crate::journal::KEEP_ALONE_MS }).await?;
        Ok(out.report["entries"].as_u64().unwrap_or(0) as usize)
    }

    /// §18.1: the audit of the years before last (UTC) goes to `archive/audit-<year>.jsonl` with a `.sha256` beside
    /// it, then leaves the database. A file already there for a year (written, the rows not yet gone) is kept and the
    /// new one is `audit-<year>-2.jsonl` (3, …). Returns how many rows left the database.
    pub async fn archive_audit(&self, now: i64) -> KResult<usize> {
        let before = days_from_civil(year_of(now) - 1, 1, 1) * DAY;
        let found: Option<(i64, i64)> = self.read(|c| c.query_row("SELECT min(at), max(seq) FROM audit WHERE at < ?1", [before], |r| Ok((r.get::<_, Option<i64>>(0)?, r.get::<_, Option<i64>>(1)?))).map(|(a, s)| a.zip(s)))?;
        let Some((first, upto)) = found else { return Ok(0) };
        let dir = self.archive_dir();
        std::fs::create_dir_all(&dir).map_err(internal)?;
        let mut years = Vec::new();
        let mut rows = 0usize;
        for year in year_of(first)..year_of(before - 1) + 1 {
            let (from, to) = (days_from_civil(year, 1, 1) * DAY, days_from_civil(year + 1, 1, 1) * DAY);
            let lines: Vec<String> = self.read(|c| {
                let mut st = c.prepare("SELECT seq, at, actor, op, object, summary, result FROM audit WHERE at >= ?1 AND at < ?2 AND seq <= ?3 ORDER BY seq")?;
                let it = st.query_map(params![from, to, upto], |r| {
                    let summary: String = r.get(5)?;
                    Ok(json!({
                        "seq": r.get::<_, i64>(0)?, "at": r.get::<_, i64>(1)?, "actor": r.get::<_, String>(2)?, "op": r.get::<_, String>(3)?,
                        "object": r.get::<_, String>(4)?, "summary": serde_json::from_str::<Value>(&summary).unwrap_or(Value::String(summary)),
                        "result": r.get::<_, String>(6)?,
                    })
                    .to_string())
                })?;
                it.collect()
            })?;
            if lines.is_empty() {
                continue;
            }
            rows += lines.len();
            write_archive(&dir, year, &lines)?;
            years.push(year);
        }
        let out = self.execute(Actor::Core, Command::ArchiveAudit { before, upto, years }).await?;
        Ok(if out.changed { rows } else { 0 })
    }

    /// The protocol methods of this module.
    pub(crate) async fn handle_s4(&self, m: &str, params: Value) -> KResult<Value> {
        let v = |x: Result<Value, serde_json::Error>| x.map_err(internal);
        match m {
            method_s4::WORKSPACE_USAGE => v(serde_json::to_value(self.usage()?)),
            method_s4::HISTORY_TIDY => v(serde_json::to_value(self.tidy(parse(params)?).await?)),
            method_s4::AUDIT_REVEAL_ARCHIVE => {
                let dir = self.archive_dir();
                if !dir.is_dir() {
                    return Err(not_found("archive"));
                }
                (self.cfg.opener.0)(&dir, false).map_err(internal)?;
                Ok(Value::Null)
            }
            method_s4::SYNC_LOOSEN_PENDING => {
                let items = self.read(|c| {
                    let mut st = c.prepare(
                        "SELECT p.resource_id, coalesce(r.name, ''), p.field FROM pending_loosen p LEFT JOIN resources r ON r.id = p.resource_id ORDER BY p.resource_id, p.field",
                    )?;
                    let it = st.query_map([], |r| Ok(LoosenItem { resource_id: r.get(0)?, name: r.get(1)?, field: r.get(2)? }))?;
                    it.collect::<Result<Vec<_>, _>>()
                })?;
                v(serde_json::to_value(items))
            }
            method_s4::SYNC_CONFIRM_LOOSEN => {
                let p: ConfirmLoosenParams = parse(params)?;
                self.execute(Actor::User, Command::ConfirmLoosen { resource: p.resource_id, field: p.field, accept: p.accept }).await?;
                self.emit(topic_s4::LOOSEN, None, None);
                Ok(Value::Null)
            }
            _ => Err(err_p(ErrorCode::UnknownMethod, &[("method", m)])),
        }
    }
}

/// Writes one year's lines as `audit-<year>[-n].jsonl` (a part file, synced, then renamed) and its `.sha256`.
fn write_archive(dir: &std::path::Path, year: i64, lines: &[String]) -> KResult<()> {
    let name = (1..)
        .map(|n| if n == 1 { format!("audit-{year}.jsonl") } else { format!("audit-{year}-{n}.jsonl") })
        .find(|n| !dir.join(n).exists())
        .unwrap_or_default();
    let mut text = lines.join("\n");
    text.push('\n');
    let digest = Sha256::digest(text.as_bytes()).iter().map(|b| format!("{b:02x}")).collect::<String>();
    for (file, content) in [(name.clone(), text), (format!("{name}.sha256"), format!("{digest}  {name}\n"))] {
        let part = dir.join(format!(".{file}.part"));
        let mut f = std::fs::File::create(&part).map_err(internal)?;
        f.write_all(content.as_bytes()).map_err(internal)?;
        f.sync_all().map_err(internal)?;
        drop(f);
        std::fs::rename(&part, dir.join(&file)).map_err(internal)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_go_both_ways() {
        assert_eq!(civil(0), (1970, 1, 1));
        assert_eq!(days_from_civil(2026, 11, 30), 20_787);
        for d in [-1000, 0, 59, 60, 365, 10_957, 20_787, 30_000] {
            let (y, m, dd) = civil(d);
            assert_eq!(days_from_civil(y, m, dd), d);
        }
        assert_eq!(year_of(days_from_civil(2025, 12, 31) * DAY + DAY - 1), 2025);
        assert_eq!(year_of(days_from_civil(2026, 1, 1) * DAY), 2026);
    }
}
