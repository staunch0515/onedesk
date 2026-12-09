//! Workspace folder (kernel-design §3.1): `workspace.json`, `workspace.db` (WAL), the lock.

use crate::platform::sys;
use std::fs::{File, OpenOptions};
use std::path::{Path, PathBuf};

use rusqlite::{Connection, OpenFlags};
use serde::{Deserialize, Serialize};

use crate::util::new_id;

pub const DB_FILE: &str = "workspace.db";
pub const INFO_FILE: &str = "workspace.json";
pub const LOCK_FILE: &str = ".lock";

/// Ordered migrations. Add new files at the end; never edit a published one (rule 6).
pub const MIGRATIONS: &[(&str, &str)] = &[
    ("0001_init", include_str!("../migrations/0001_init.sql")),
    ("0002_search_restore", include_str!("../migrations/0002_search_restore.sql")),
    ("0003_search_rowid", include_str!("../migrations/0003_search_rowid.sql")),
    ("0004_search_secure_delete", include_str!("../migrations/0004_search_secure_delete.sql")),
    ("0005_runs", include_str!("../migrations/0005_runs.sql")),
    ("0006_versions_secrets_counts", include_str!("../migrations/0006_versions_secrets_counts.sql")),
    ("0007_upgrade_prev_active", include_str!("../migrations/0007_upgrade_prev_active.sql")),
    ("0008_refs", include_str!("../migrations/0008_refs.sql")),
    ("0009_resource_names", include_str!("../migrations/0009_resource_names.sql")),
    ("0010_refs_ever", include_str!("../migrations/0010_refs_ever.sql")),
    ("0011_audit_counts_last", include_str!("../migrations/0011_audit_counts_last.sql")),
    ("0012_resources_parent", include_str!("../migrations/0012_resources_parent.sql")),
    ("0013_run_artifacts", include_str!("../migrations/0013_run_artifacts.sql")),
    ("0014_ai_visible_default_off", include_str!("../migrations/0014_ai_visible_default_off.sql")),
    ("0015_default_env", include_str!("../migrations/0015_default_env.sql")),
    ("0016_blobs", include_str!("../migrations/0016_blobs.sql")),
    ("0017_copies", include_str!("../migrations/0017_copies.sql")),
    ("0018_stamps", include_str!("../migrations/0018_stamps.sql")),
    ("0019_identity", include_str!("../migrations/0019_identity.sql")),
    ("0020_letters", include_str!("../migrations/0020_letters.sql")),
    ("0021_default_names", include_str!("../migrations/0021_default_names.sql")),
    ("0022_owner", include_str!("../migrations/0022_owner.sql")),
    // Stage 4 (docs/blueprint/stages/4-sync-base.md §15).
    ("0023_revisions_body_at", include_str!("../migrations/0023_revisions_body_at.sql")),
    ("0024_search_plain_delete", include_str!("../migrations/0024_search_plain_delete.sql")),
    ("0025_order_keys", include_str!("../migrations/0025_order_keys.sql")),
    ("0026_units", include_str!("../migrations/0026_units.sql")),
    ("0027_journal", include_str!("../migrations/0027_journal.sql")),
    ("0028_field_heads", include_str!("../migrations/0028_field_heads.sql")),
    ("0029_stamp_values", include_str!("../migrations/0029_stamp_values.sql")),
    ("0030_retention", include_str!("../migrations/0030_retention.sql")),
    ("0031_journal_tails", include_str!("../migrations/0031_journal_tails.sql")),
    ("0032_sync", include_str!("../migrations/0032_sync.sql")),
    ("0033_handoffs", include_str!("../migrations/0033_handoffs.sql")),
    ("0034_snapshot_cover", include_str!("../migrations/0034_snapshot_cover.sql")),
    ("0035_post", include_str!("../migrations/0035_post.sql")),
    ("0036_letter_extra", include_str!("../migrations/0036_letter_extra.sql")),
    ("0037_wakes", include_str!("../migrations/0037_wakes.sql")),
    ("0038_reply_signed", include_str!("../migrations/0038_reply_signed.sql")),
    // Before stage 7 (docs/blueprint/stages/7-0-signature-agility.md §6).
    ("0039_originals", include_str!("../migrations/0039_originals.sql")),
    ("0040_proofs", include_str!("../migrations/0040_proofs.sql")),
    ("0041_witness_trust", include_str!("../migrations/0041_witness_trust.sql")),
    ("0042_originals_backed", include_str!("../migrations/0042_originals_backed.sql")),
    // docs/blueprint/stages/3-package-references.md §4.3 (D825).
    ("0043_pack_links", include_str!("../migrations/0043_pack_links.sql")),
    // docs/blueprint/stages/6-5-matching.md §15.1 (D708).
    ("0044_matching", include_str!("../migrations/0044_matching.sql")),
    ("0045_shared_books", include_str!("../migrations/0045_shared_books.sql")),
    ("0046_share_signer_member", include_str!("../migrations/0046_share_signer_member.sql")),
];

/// `workspace.json`: what can be known about a workspace without opening its database. The kernel writes it
/// whenever it opens the workspace; the main process reads it to list the workspaces, rewrites it to rename one
/// and keeps the window's place in it. Both use this one definition, so neither drops what the other wrote.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceFile {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub last_opened_at: i64,
    /// Where the last window of this workspace was (logical pixels); written by the main process (D403). The kernel
    /// does nothing with it but carry it over when it rewrites the file. Anything unreadable here counts as absent:
    /// the rest of the file stays usable.
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "window_or_none")]
    pub window: Option<WindowBounds>,
    /// Stage 4 §6.2: this copy's writer (本库号), and the last journal timestamp it gave (§6.3: a database whose journal
    /// ends before it went back, e.g. restored from a backup). Written by the kernel; older versions ignore them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub writer: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clock: Option<String>,
    /// Stage 5 §11.2: a copy made to join a workspace through its sync box (the main process writes it; the kernel
    /// keeps it until the copy has joined). Such a copy makes none of a new workspace's own resources (同-8).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub joining: Option<bool>,
}

/// Position and size of a window, in logical pixels.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct WindowBounds {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

fn window_or_none<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<WindowBounds>, D::Error> {
    Ok(serde_json::Value::deserialize(d).ok().and_then(|v| serde_json::from_value(v).ok()))
}

#[derive(Debug)]
pub enum LockError {
    /// Another process holds the workspace.
    Busy,
    Io(std::io::Error),
}

/// Takes the workspace's exclusive lock. The OS releases it when the process ends, however it ends.
pub fn lock_workspace(dir: &Path) -> Result<File, LockError> {
    std::fs::create_dir_all(dir).map_err(LockError::Io)?;
    let f = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(dir.join(LOCK_FILE))
        .map_err(LockError::Io)?;
    match f.try_lock() {
        Ok(()) => Ok(f),
        Err(std::fs::TryLockError::WouldBlock) => Err(LockError::Busy),
        Err(std::fs::TryLockError::Error(e)) => Err(LockError::Io(e)),
    }
}

pub struct Workspace {
    pub dir: PathBuf,
    pub id: String,
    pub name: String,
    /// Stage 4 §6: this copy's writer, and why it is new (`first`, `restored`, `replaced`; `None` = it was already).
    pub writer: String,
    pub writer_new: Option<&'static str>,
    /// Stage 4 §0.4: the id of the workspace this folder was copied from (it has a new one now).
    pub copied_from: Option<String>,
    /// The day's startup snapshot when it runs after opening (stage 4 §17.1); `None` once waited for or when it
    /// was taken before migrations.
    backup: std::sync::Mutex<Option<BackupThread>>,
}

/// The thread taking the startup snapshot after opening.
type BackupThread = std::thread::JoinHandle<Result<Option<PathBuf>, String>>;

/// Largest `workspace.json` the kernel reads (the real one is well under 1 KiB).
pub const MAX_INFO_BYTES: u64 = 64 * 1024;
/// Longest workspace name kept, in characters (the main process allows 1 to 100).
pub const MAX_NAME_CHARS: usize = 100;

/// Reads `workspace.json` safely (round 14 review #3): only a regular file, not through a symbolic link,
/// never blocking (a FIFO), at most `MAX_INFO_BYTES`; the name is cut to `MAX_NAME_CHARS`. `None` when the
/// file is missing, not a regular file, too large, unreadable, or its name is empty.
pub fn read_info(dir: &Path) -> Option<WorkspaceFile> {
    use std::io::Read;
    use std::os::unix::fs::OpenOptionsExt;
    let f = OpenOptions::new()
        .read(true)
        .custom_flags(sys::O_NOFOLLOW | sys::O_NONBLOCK)
        .open(dir.join(INFO_FILE))
        .ok()?;
    // Checked on the opened file, so it cannot be swapped between the check and the read.
    let meta = f.metadata().ok()?;
    if !meta.is_file() || meta.len() > MAX_INFO_BYTES {
        return None;
    }
    let mut bytes = Vec::new();
    f.take(MAX_INFO_BYTES + 1).read_to_end(&mut bytes).ok()?;
    if bytes.len() as u64 > MAX_INFO_BYTES {
        return None;
    }
    let mut info: WorkspaceFile = serde_json::from_slice(&bytes).ok()?;
    if info.name.chars().count() > MAX_NAME_CHARS {
        info.name = info.name.chars().take(MAX_NAME_CHARS).collect();
    }
    Some(info).filter(|i| !i.name.is_empty())
}

/// Whether another workspace folder next to `dir`, earlier by name, has the id `id` (`dir` is a copy of it).
fn copy_of(dir: &Path, id: &str) -> bool {
    let (Some(parent), Some(mine)) = (dir.parent(), dir.file_name()) else { return false };
    let Ok(rd) = std::fs::read_dir(parent) else { return false };
    rd.filter_map(|e| e.ok())
        .filter(|e| e.file_name().as_os_str() < mine && !e.file_name().to_string_lossy().starts_with('.'))
        .filter(|e| e.path().is_dir() && e.path().join(DB_FILE).is_file())
        .any(|e| read_info(&e.path()).is_some_and(|f| f.id == id))
}

/// Stage 4 §6.3: notes this copy's writer and last journal timestamp in `workspace.json`, keeping the rest of the file
/// (the main process writes the name and the window into it). Best effort: a missed write only means a restore from a
/// backup may go unnoticed, and a replaced database is still noticed by its writer.
pub fn write_clock(path: &Path, writer: &str, clock: &str) {
    let Some(dir) = path.parent() else { return };
    let Some(mut info) = read_info(dir) else { return };
    info.writer = Some(writer.to_string());
    info.clock = Some(clock.to_string());
    let tmp = dir.join(".workspace.json.clock.tmp");
    if std::fs::write(&tmp, serde_json::to_vec_pretty(&info).expect("serializes")).and_then(|_| std::fs::rename(&tmp, path)).is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
}

/// Stage 4 §14.3: the name taken from another copy, written into `workspace.json` (the rest of the file kept).
pub fn write_name(dir: &Path, name: &str) {
    let Some(mut info) = read_info(dir) else { return };
    info.name = name.to_string();
    let tmp = dir.join(".workspace.json.name.tmp");
    if std::fs::write(&tmp, serde_json::to_vec_pretty(&info).expect("serializes")).and_then(|_| std::fs::rename(&tmp, dir.join(INFO_FILE))).is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
}

/// Stage 5 §11.2: a joining copy takes the workspace id of the box (`id`), and stops waiting to join (`joining`).
pub fn write_join_state(dir: &Path, id: Option<&str>, joining: bool) {
    let Some(mut info) = read_info(dir) else { return };
    if let Some(id) = id {
        info.id = id.to_string();
    }
    info.joining = joining.then_some(true);
    let tmp = dir.join(".workspace.json.join.tmp");
    if std::fs::write(&tmp, serde_json::to_vec_pretty(&info).expect("serializes")).and_then(|_| std::fs::rename(&tmp, dir.join(INFO_FILE))).is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
}

/// How far the WAL may grow before the writer folds it into the database file itself, and what its file is cut back to
/// when it starts over (原-35, see `Pipeline::start`). The checkpointer thread keeps it far below this in ordinary use;
/// this bound counts while writing without pause. Not cut back further: a WAL file cut to a few MB at every start-over
/// has to grow again, and that made ordinary saves 10–20% slower (`0-baseline.md` §11.1).
pub const WAL_HIGH_WATER: u64 = 32 * 1024 * 1024;

/// Folds a WAL left behind (a killed worker, an older version that closed without doing it) into the database file
/// and cuts it to nothing, so it is read once now and not at every opening after (原-35). No waiting: another process
/// still reading only means the WAL is folded in later, by the checkpointer.
fn fold_leftover_wal(conn: &Connection, db: &Path) {
    let mut wal = db.as_os_str().to_owned();
    wal.push("-wal");
    if std::fs::metadata(std::path::PathBuf::from(wal)).map(|m| m.len()).unwrap_or(0) == 0 {
        return;
    }
    let _ = conn.busy_timeout(std::time::Duration::ZERO);
    let _ = conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()));
}

fn configure(conn: &Connection) -> rusqlite::Result<()> {
    conn.busy_timeout(std::time::Duration::from_secs(5))?;
    conn.pragma_update(None, "foreign_keys", true)?;
    // D283: freed pages are zeroed, so a permanent deletion leaves nothing in the file.
    conn.pragma_update(None, "secure_delete", true)?;
    Ok(())
}

/// Applies every migration newer than the stored `schema_version`, each in its own transaction.
pub fn migrate(conn: &mut Connection) -> rusqlite::Result<usize> {
    let has_meta: i64 =
        conn.query_row("SELECT count(*) FROM sqlite_master WHERE type='table' AND name='meta'", [], |r| r.get(0))?;
    let current: usize = if has_meta == 0 {
        0
    } else {
        conn.query_row("SELECT value FROM meta WHERE key = 'schema_version'", [], |r| r.get::<_, String>(0))
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(0)
    };
    for (i, (_, stmt_text)) in MIGRATIONS.iter().enumerate().skip(current) {
        let tx = conn.transaction()?;
        tx.execute_batch(stmt_text)?;
        tx.execute(
            "INSERT INTO meta (key, value) VALUES ('schema_version', ?1)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            [(i + 1).to_string()],
        )?;
        tx.commit()?;
    }
    Ok(MIGRATIONS.len())
}

impl Workspace {
    /// Opens the folder, creating `workspace.json` and `workspace.db` when missing.
    /// Returns the workspace and the writable connection (the caller hands it to the writer).
    pub fn open(dir: &Path) -> Result<(Workspace, Connection), String> {
        std::fs::create_dir_all(dir).map_err(|e| format!("create {}: {e}", dir.display()))?;
        // D280: a migration is pending → the copy is taken now, before migrations touch the database, because it is
        // the only way back. Otherwise it runs after opening on its own connection (stage 4 §17.1): opening does not
        // wait for it. A failed snapshot must not keep the workspace closed (#9).
        let db = dir.join(DB_FILE);
        let in_background = db.exists() && !pending_migrations(&db);
        if !in_background {
            if let Err(e) = snapshot(dir, crate::util::now_ms()) {
                eprintln!("onedesk: startup snapshot of {} failed: {e}", dir.display());
            }
        }
        let mut conn = Connection::open(dir.join(DB_FILE)).map_err(|e| format!("open db: {e}"))?;
        conn.pragma_update(None, "journal_mode", "WAL").map_err(|e| format!("wal: {e}"))?;
        fold_leftover_wal(&conn, &db);
        configure(&conn).map_err(|e| e.to_string())?;
        migrate(&mut conn).map_err(|e| format!("migrate: {e}"))?;

        let db_id: Option<String> =
            conn.query_row("SELECT value FROM meta WHERE key = 'workspace_id'", [], |r| r.get(0)).ok();
        let file = read_info(dir);
        // The database is the source of truth for the id; the file is a cache for the main process.
        let mut id = db_id.or_else(|| file.as_ref().map(|f| f.id.clone())).unwrap_or_else(new_id);
        // Stage 4 §0.4, §6.3 (L142): a folder copied by hand is another workspace. The first folder (by name) with an
        // id keeps it, as the main process lists them; this one takes a new id and a new writer.
        let copied_from = copy_of(dir, &id).then(|| std::mem::replace(&mut id, new_id()));
        if copied_from.is_some() {
            conn.execute("UPDATE meta SET value = ?1 WHERE key = 'workspace_id'", [&id]).map_err(|e| e.to_string())?;
            conn.execute("DELETE FROM meta WHERE key = 'journal.writer'", []).map_err(|e| e.to_string())?;
        }
        conn.execute(
            "INSERT INTO meta (key, value) VALUES ('workspace_id', ?1) ON CONFLICT(key) DO NOTHING",
            [&id],
        )
        .map_err(|e| e.to_string())?;
        let name = file
            .as_ref()
            .map(|f| f.name.clone())
            .or_else(|| dir.file_name().map(|n| n.to_string_lossy().into_owned()))
            .unwrap_or_else(|| "workspace".into());
        let window = file.as_ref().and_then(|f| f.window);
        // Stage 4 §14.3: the name kept in the database starts as the one the folder has (a rename later is passed on).
        conn.execute("INSERT INTO meta (key, value) VALUES ('workspace.name', ?1) ON CONFLICT(key) DO NOTHING", [&name])
            .map_err(|e| e.to_string())?;
        // Stage 5 §11.2: waiting to join, until the sync module has built it from the box.
        if file.as_ref().and_then(|f| f.joining) == Some(true) {
            conn.execute("INSERT INTO meta (key, value) VALUES ('sync.joining', '1') ON CONFLICT(key) DO NOTHING", []).map_err(|e| e.to_string())?;
        }
        let joining: bool = conn.query_row("SELECT EXISTS(SELECT 1 FROM meta WHERE key = 'sync.joining')", [], |r| r.get(0)).map_err(|e| e.to_string())?;
        let opened = crate::journal::writer_on_open(
            &conn,
            file.as_ref().and_then(|f| f.writer.as_deref()),
            file.as_ref().and_then(|f| f.clock.as_deref()),
            crate::util::now_ms(),
        )
        .map_err(|e| format!("writer: {e}"))?;
        let clock = crate::journal::last_ts(&conn).map_err(|e| e.to_string())?;
        let info = WorkspaceFile {
            id: id.clone(),
            name: name.clone(),
            last_opened_at: crate::util::now_ms(),
            window,
            writer: Some(opened.writer.clone()),
            clock,
            joining: joining.then_some(true),
        };
        let tmp = dir.join(".workspace.json.tmp");
        std::fs::write(&tmp, serde_json::to_vec_pretty(&info).expect("serializes"))
            .and_then(|_| std::fs::rename(&tmp, dir.join(INFO_FILE)))
            .map_err(|e| format!("write workspace.json: {e}"))?;
        let backup = in_background.then(|| {
            let dir = dir.to_path_buf();
            std::thread::spawn(move || {
                let made = snapshot(&dir, crate::util::now_ms());
                if let Err(e) = &made {
                    eprintln!("onedesk: startup snapshot of {} failed: {e}", dir.display());
                }
                made
            })
        });
        Ok((
            Workspace { dir: dir.to_path_buf(), id, name, writer: opened.writer, writer_new: opened.new, copied_from, backup: std::sync::Mutex::new(backup) },
            conn,
        ))
    }

    /// The current name: `workspace.json` is re-read because the main process renames a workspace by rewriting
    /// that file while its worker runs (round 13 review #10). Falls back to the name read at opening.
    pub fn current_name(&self) -> String {
        read_info(&self.dir).map(|f| f.name).unwrap_or_else(|| self.name.clone())
    }

    /// Waits for the startup snapshot running after opening, if any (tests, and closing tidily).
    pub fn wait_backup(&self) -> Option<Result<Option<PathBuf>, String>> {
        let handle = self.backup.lock().unwrap_or_else(|e| e.into_inner()).take()?;
        Some(handle.join().unwrap_or_else(|_| Err("snapshot thread panicked".into())))
    }

    pub fn open_reader(&self) -> Result<Connection, String> {
        let conn = Connection::open_with_flags(
            self.dir.join(DB_FILE),
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )
        .map_err(|e| format!("open reader: {e}"))?;
        configure(&conn).map_err(|e| e.to_string())?;
        Ok(conn)
    }
}

pub const BACKUPS_DIR: &str = "backups";

/// `YYYY-MM-DD-HHMMSS.db`
fn is_snapshot_name(n: &str) -> bool {
    let b = n.as_bytes();
    n.len() == 20
        && n.ends_with(".db")
        && b[..17].iter().enumerate().all(|(i, c)| if [4, 7, 10].contains(&i) { *c == b'-' } else { c.is_ascii_digit() })
}

/// Whether opening this database will run a migration.
fn pending_migrations(db: &Path) -> bool {
    let Ok(conn) = Connection::open_with_flags(db, OpenFlags::SQLITE_OPEN_READ_ONLY) else { return false };
    let v: Option<String> = conn.query_row("SELECT value FROM meta WHERE key = 'schema_version'", [], |r| r.get(0)).ok();
    v.and_then(|v| v.parse::<usize>().ok()).is_none_or(|v| v < MIGRATIONS.len())
}
pub const BACKUPS_KEPT: usize = 7;
/// All startup snapshots together stay under this many times the database (stage 4 §0.2); the newest is always kept.
pub const BACKUPS_MAX_TIMES_DB: u64 = 3;
/// A copy being written; renamed to its real name when complete. One left behind (the app was closed during the
/// copy) is deleted at the next snapshot.
const PART_SUFFIX: &str = ".part";

/// `YYYY-MM-DD-HHMMSS` (UTC) of a millisecond timestamp.
pub fn stamp(ms: i64) -> String {
    let secs = ms.div_euclid(1000);
    let (days, rem) = (secs.div_euclid(86_400), secs.rem_euclid(86_400));
    // Civil date from days since 1970-01-01 (H. Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02}-{:02}{:02}{:02}", rem / 3600, rem % 3600 / 60, rem % 60)
}

/// Startup snapshot (D280): copies an existing `workspace.db` to `backups/<stamp>.db` with
/// `VACUUM INTO` (a consistent online copy, also while the writer works: WAL), at most once per day, keeping the
/// newest 7 and at most [`BACKUPS_MAX_TIMES_DB`] times the database in all (stage 4 §0.2).
pub fn snapshot(dir: &Path, now: i64) -> Result<Option<PathBuf>, String> {
    let db = dir.join(DB_FILE);
    if !db.exists() {
        return Ok(None);
    }
    let backups = dir.join(BACKUPS_DIR);
    // Not `create_dir_all`: a copy still running when its workspace folder went away must not make it again.
    match std::fs::create_dir(&backups) {
        Err(e) if e.kind() != std::io::ErrorKind::AlreadyExists => return Err(e.to_string()),
        _ => {}
    }
    let name = format!("{}.db", stamp(now));
    let today = &name[..10];
    // Only files this function made (#10): a user's own files in `backups/` are left alone.
    let names: Vec<String> = std::fs::read_dir(&backups)
        .map_err(|e| e.to_string())?
        .filter_map(|e| e.ok())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    for n in &names {
        if n.strip_suffix(PART_SUFFIX).and_then(|b| b.strip_prefix('.')).is_some_and(is_snapshot_name) {
            let _ = std::fs::remove_file(backups.join(n));
        }
    }
    let mut existing: Vec<String> = names.into_iter().filter(|n| is_snapshot_name(n)).collect();
    // #15: a migration is about to run — always keep a copy of the database before it.
    let pending = pending_migrations(&db);
    let made = if existing.iter().any(|n| n.starts_with(today)) && !pending {
        None
    } else {
        let target = backups.join(&name);
        let part = backups.join(format!(".{name}{PART_SUFFIX}"));
        let _ = std::fs::remove_file(&part);
        let conn = Connection::open(&db).map_err(|e| e.to_string())?;
        conn.execute("VACUUM INTO ?1", [part.display().to_string()]).map_err(|e| e.to_string())?;
        drop(conn);
        std::fs::rename(&part, &target).map_err(|e| e.to_string())?;
        if !existing.contains(&name) {
            existing.push(name);
        }
        Some(target)
    };
    existing.sort();
    let size = |n: &String| std::fs::metadata(backups.join(n)).map(|m| m.len()).unwrap_or(0);
    let limit = std::fs::metadata(&db).map(|m| m.len()).unwrap_or(0).saturating_mul(BACKUPS_MAX_TIMES_DB);
    let mut total: u64 = existing.iter().map(size).sum();
    let mut kept = existing.len();
    for old in &existing {
        if kept <= 1 || (kept <= BACKUPS_KEPT && total <= limit) {
            break;
        }
        total = total.saturating_sub(size(old));
        let _ = std::fs::remove_file(backups.join(old));
        kept -= 1;
    }
    Ok(made)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn migration_0001_upgrades_an_empty_database_and_is_idempotent() {
        let mut conn = Connection::open_in_memory().unwrap();
        migrate(&mut conn).unwrap();
        migrate(&mut conn).unwrap();
        let v: String = conn.query_row("SELECT value FROM meta WHERE key='schema_version'", [], |r| r.get(0)).unwrap();
        assert_eq!(v, MIGRATIONS.len().to_string());
        for t in ["resources", "revisions", "audit", "resource_meta", "plugin_storage", "ui_state", "journal", "meta"] {
            let n: i64 = conn
                .query_row("SELECT count(*) FROM sqlite_master WHERE type='table' AND name=?1", [t], |r| r.get(0))
                .unwrap();
            assert_eq!(n, 1, "table {t}");
        }
    }

    #[test]
    fn audit_table_rejects_update_and_delete() {
        let mut conn = Connection::open_in_memory().unwrap();
        migrate(&mut conn).unwrap();
        conn.execute("INSERT INTO audit (at, actor, op, object, summary, result) VALUES (1,'user','x','o','{}','ok')", [])
            .unwrap();
        assert!(conn.execute("UPDATE audit SET op = 'y'", []).is_err());
        assert!(conn.execute("DELETE FROM audit", []).is_err());
        let n: i64 = conn.query_row("SELECT count(*) FROM audit", [], |r| r.get(0)).unwrap();
        assert_eq!(n, 1);
    }

    #[test]
    fn workspace_open_creates_files_and_keeps_its_id() {
        let dir = tempfile::tempdir().unwrap();
        let ws_dir = dir.path().join("ws");
        let (ws, conn) = Workspace::open(&ws_dir).unwrap();
        drop(conn);
        assert!(ws_dir.join(DB_FILE).exists() && ws_dir.join(INFO_FILE).exists());
        let (again, _c) = Workspace::open(&ws_dir).unwrap();
        assert_eq!(ws.id, again.id);
        // workspace.json lost: the id comes back from the database.
        std::fs::remove_file(ws_dir.join(INFO_FILE)).unwrap();
        let (third, _c) = Workspace::open(&ws_dir).unwrap();
        assert_eq!(ws.id, third.id);
    }

    /// 核-20: opening a workspace rewrites `workspace.json` and keeps what the main process wrote there.
    #[test]
    fn opening_keeps_the_window_the_main_process_remembered() {
        let dir = tempfile::tempdir().unwrap();
        let ws_dir = dir.path().join("ws");
        let (ws, conn) = Workspace::open(&ws_dir).unwrap();
        drop(conn);
        let info = ws_dir.join(INFO_FILE);
        // Without a window the file has no such key (as before).
        assert!(!std::fs::read_to_string(&info).unwrap().contains("window"));
        let bounds = WindowBounds { x: 10.0, y: 20.5, width: 1200.0, height: 800.0 };
        let f = WorkspaceFile { id: ws.id.clone(), name: "Work".into(), last_opened_at: 1, window: Some(bounds), writer: None, clock: None, joining: None };
        std::fs::write(&info, serde_json::to_vec_pretty(&f).unwrap()).unwrap();
        let (again, conn) = Workspace::open(&ws_dir).unwrap();
        drop(conn);
        let read = read_info(&ws_dir).unwrap();
        assert_eq!((again.name.as_str(), read.name.as_str(), read.window), ("Work", "Work", Some(bounds)));
        assert!(read.last_opened_at > 1);
        // A window that cannot be read is dropped; the id and the name are still read.
        std::fs::write(&info, format!(r#"{{"id":"{}","name":"Work","window":"left"}}"#, ws.id)).unwrap();
        let read = read_info(&ws_dir).unwrap();
        assert_eq!((read.name.as_str(), read.window), ("Work", None));
    }

    /// Round 14 review #3: `workspace.json` is read only as a small regular file; the name is bounded.
    #[test]
    fn workspace_json_is_read_only_as_a_small_regular_file() {
        let dir = tempfile::tempdir().unwrap();
        let ws_dir = dir.path().join("ws");
        let (ws, conn) = Workspace::open(&ws_dir).unwrap();
        drop(conn);
        let info = ws_dir.join(INFO_FILE);
        let write = |name: &str| {
            let f = WorkspaceFile { id: ws.id.clone(), name: name.into(), last_opened_at: 0, window: None, writer: None, clock: None, joining: None };
            std::fs::write(&info, serde_json::to_vec(&f).unwrap()).unwrap();
        };
        write("Fine");
        assert_eq!(ws.current_name(), "Fine");
        // A name longer than 100 characters is cut (characters, not bytes).
        write(&"名".repeat(150));
        assert_eq!(read_info(&ws_dir).unwrap().name, "名".repeat(MAX_NAME_CHARS));
        // Too large: not read, the name read at opening stays.
        let mut big = serde_json::to_vec(&WorkspaceFile { id: ws.id.clone(), name: "Big".into(), last_opened_at: 0, window: None, writer: None, clock: None, joining: None }).unwrap();
        big.extend(std::iter::repeat_n(b' ', MAX_INFO_BYTES as usize));
        std::fs::write(&info, &big).unwrap();
        assert!(read_info(&ws_dir).is_none());
        assert_eq!(ws.current_name(), ws.name);
        // A symbolic link (here to an endless device) is not followed.
        std::fs::remove_file(&info).unwrap();
        std::os::unix::fs::symlink("/dev/zero", &info).unwrap();
        assert!(read_info(&ws_dir).is_none());
        assert_eq!(ws.current_name(), ws.name);
        // A FIFO with no writer does not block.
        std::fs::remove_file(&info).unwrap();
        let c = std::ffi::CString::new(info.as_os_str().as_encoded_bytes()).unwrap();
        assert_eq!(unsafe { sys::mkfifo(c.as_ptr(), 0o600) }, 0);
        assert!(read_info(&ws_dir).is_none());
        assert_eq!(ws.current_name(), ws.name);
        // Opening the workspace with such a file neither hangs nor fails; the file is replaced by a real one.
        std::fs::remove_file(&info).unwrap();
        std::os::unix::fs::symlink("/dev/zero", &info).unwrap();
        let (again, _c) = Workspace::open(&ws_dir).unwrap();
        assert_eq!(again.id, ws.id);
        assert!(std::fs::symlink_metadata(&info).unwrap().is_file());
    }

    #[test]
    fn stamp_formats_utc_dates() {
        assert_eq!(stamp(0), "1970-01-01-000000");
        assert_eq!(stamp(1_763_200_000_000), "2025-11-15-094640");
        assert_eq!(stamp(951_782_400_000), "2000-02-29-000000");
    }

    #[test]
    fn startup_snapshots_once_a_day_and_keeps_seven() {
        let dir = tempfile::tempdir().unwrap();
        let ws = dir.path();
        let (_w, conn) = Workspace::open(ws).unwrap();
        conn.execute("INSERT INTO meta (key, value) VALUES ('probe', 'kept')", []).unwrap();
        drop(conn);
        let backups = ws.join(BACKUPS_DIR);
        std::fs::create_dir_all(&backups).unwrap();
        for i in 1..=8 {
            std::fs::write(backups.join(format!("2020-01-0{i}-000000.db")), b"old").unwrap();
        }
        let day = 1_763_200_000_000;
        let made = snapshot(ws, day).unwrap().expect("a snapshot today");
        assert!(snapshot(ws, day + 3_600_000).unwrap().is_none(), "only once a day");
        let mut names: Vec<String> =
            std::fs::read_dir(&backups).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
        names.sort();
        assert_eq!(names.len(), BACKUPS_KEPT);
        assert_eq!(names.last().unwrap(), "2025-11-15-094640.db");
        assert!(!names.contains(&"2020-01-01-000000.db".to_string()));
        let copy = Connection::open(made).unwrap();
        let v: String = copy.query_row("SELECT value FROM meta WHERE key = 'probe'", [], |r| r.get(0)).unwrap();
        assert_eq!(v, "kept");
    }

    #[test]
    fn migration_0002_upgrades_a_0001_database_without_losing_data() {
        let mut conn = Connection::open_in_memory().unwrap();
        let tx = conn.transaction().unwrap();
        tx.execute_batch(MIGRATIONS[0].1).unwrap();
        tx.execute("INSERT INTO meta (key, value) VALUES ('schema_version', '1')", []).unwrap();
        tx.execute(
            "INSERT INTO resources (id, kind, name, rev, created_at, created_by, updated_at, updated_by)
             VALUES ('r1', 'core:group', 'Old', 1, 0, 'user', 0, 'user')",
            [],
        )
        .unwrap();
        tx.execute(
            "INSERT INTO revisions (resource_id, rev, at, actor, op, fields, snapshot) VALUES ('r1', 1, 0, 'user', 'create', '[]', '{}')",
            [],
        )
        .unwrap();
        tx.commit().unwrap();
        migrate(&mut conn).unwrap();
        let name: String = conn.query_row("SELECT name FROM resources WHERE id = 'r1'", [], |r| r.get(0)).unwrap();
        assert_eq!(name, "Old");
        let rf: Option<String> = conn.query_row("SELECT restored_from FROM revisions WHERE resource_id = 'r1'", [], |r| r.get(0)).unwrap();
        assert!(rf.is_none());
        conn.execute("INSERT INTO search (rowid, name, text) VALUES (1, 'Old', '')", []).unwrap();
        let v: String = conn.query_row("SELECT value FROM meta WHERE key='schema_version'", [], |r| r.get(0)).unwrap();
        assert_eq!(v, MIGRATIONS.len().to_string());
    }

    #[test]
    fn snapshot_failure_does_not_block_opening_and_user_files_are_kept() {
        let dir = tempfile::tempdir().unwrap();
        let ws = dir.path();
        drop(Workspace::open(ws).unwrap());
        // `backups` is a file: the snapshot fails, the workspace opens anyway.
        std::fs::write(ws.join(BACKUPS_DIR), b"not a folder").unwrap();
        assert!(snapshot(ws, 1_763_200_000_000).is_err());
        let (w, _c) = Workspace::open(ws).unwrap();
        assert!(w.wait_backup().expect("taken after opening").is_err());
        std::fs::remove_file(ws.join(BACKUPS_DIR)).unwrap();
        let backups = ws.join(BACKUPS_DIR);
        std::fs::create_dir_all(&backups).unwrap();
        for i in 1..=9 {
            std::fs::write(backups.join(format!("2020-01-0{i}-000000.db")), b"old").unwrap();
        }
        std::fs::write(backups.join("my-own.db"), b"mine").unwrap();
        snapshot(ws, 1_763_200_000_000).unwrap();
        assert!(backups.join("my-own.db").exists());
        let ours = std::fs::read_dir(&backups).unwrap().filter(|e| is_snapshot_name(&e.as_ref().unwrap().file_name().to_string_lossy())).count();
        assert_eq!(ours, BACKUPS_KEPT);
    }

    #[test]
    fn opening_does_not_wait_for_the_snapshot_and_a_half_copy_is_removed() {
        let dir = tempfile::tempdir().unwrap();
        let ws = dir.path();
        let (first, conn) = Workspace::open(ws).unwrap();
        assert!(first.wait_backup().is_none(), "a new workspace has nothing to copy");
        drop(conn);
        let backups = ws.join(BACKUPS_DIR);
        std::fs::create_dir_all(&backups).unwrap();
        let half = backups.join(".2020-01-01-000000.db.part");
        std::fs::write(&half, b"half").unwrap();
        // Writing goes on while the copy runs.
        let (w, conn) = Workspace::open(ws).unwrap();
        conn.execute("INSERT INTO meta (key, value) VALUES ('probe', 'after')", []).unwrap();
        let made = w.wait_backup().expect("runs after opening").unwrap().expect("today's copy");
        assert!(made.exists());
        assert!(!half.exists(), "the half copy left by a closed app is deleted");
        assert!(w.wait_backup().is_none());
        let names: Vec<String> =
            std::fs::read_dir(&backups).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
        assert!(names.iter().all(|n| !n.ends_with(PART_SUFFIX)), "{names:?}");
    }

    #[test]
    fn snapshots_stay_under_three_times_the_database() {
        let dir = tempfile::tempdir().unwrap();
        let ws = dir.path();
        drop(Workspace::open(ws).unwrap());
        let db_len = std::fs::metadata(ws.join(DB_FILE)).unwrap().len() as usize;
        let backups = ws.join(BACKUPS_DIR);
        std::fs::create_dir_all(&backups).unwrap();
        for i in 1..=4 {
            std::fs::write(backups.join(format!("2020-01-0{i}-000000.db")), vec![0u8; db_len]).unwrap();
        }
        snapshot(ws, 1_763_200_000_000).unwrap().expect("today's copy");
        let mut names: Vec<String> = std::fs::read_dir(&backups)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|n| is_snapshot_name(n))
            .collect();
        names.sort();
        let total: u64 = names.iter().map(|n| std::fs::metadata(backups.join(n)).unwrap().len()).sum();
        assert!(total <= db_len as u64 * BACKUPS_MAX_TIMES_DB, "{names:?} {total}");
        assert_eq!(names.last().unwrap(), "2025-11-15-094640.db", "the newest is kept");
        assert!(!names.contains(&"2020-01-01-000000.db".to_string()), "the oldest go first");
        // A database bigger than the limit alone: the newest copy is still kept.
        for n in &names[..names.len() - 1] {
            std::fs::remove_file(backups.join(n)).unwrap();
        }
        std::fs::write(backups.join("2020-02-01-000000.db"), vec![0u8; db_len * 4]).unwrap();
        snapshot(ws, 1_763_300_000_000).unwrap().expect("next day's copy");
        let left: Vec<String> = std::fs::read_dir(&backups)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|n| is_snapshot_name(n))
            .collect();
        assert!(left.contains(&"2025-11-16-133320.db".to_string()), "{left:?}");
        assert!(!left.contains(&"2020-02-01-000000.db".to_string()), "{left:?}");
    }

    #[test]
    fn snapshot_is_taken_again_the_same_day_when_a_migration_is_pending() {
        let dir = tempfile::tempdir().unwrap();
        let ws = dir.path();
        drop(Workspace::open(ws).unwrap());
        let day = 1_763_200_000_000;
        assert!(snapshot(ws, day).unwrap().is_some());
        assert!(snapshot(ws, day + 1000).unwrap().is_none());
        let conn = Connection::open(ws.join(DB_FILE)).unwrap();
        conn.execute("UPDATE meta SET value = '1' WHERE key = 'schema_version'", []).unwrap();
        drop(conn);
        assert!(snapshot(ws, day + 2000).unwrap().is_some(), "pending migration → another copy");
    }

    #[test]
    fn migration_0003_rebuilds_search_by_rowid_without_losing_data() {
        let mut conn = Connection::open_in_memory().unwrap();
        let tx = conn.transaction().unwrap();
        tx.execute_batch(MIGRATIONS[0].1).unwrap();
        tx.execute_batch(MIGRATIONS[1].1).unwrap();
        tx.execute("INSERT INTO meta (key, value) VALUES ('schema_version', '2'), ('search_built', '1')", []).unwrap();
        tx.execute(
            "INSERT INTO resources (id, kind, name, rev, created_at, created_by, updated_at, updated_by)
             VALUES ('r1', 'core:group', 'Kept', 1, 0, 'user', 0, 'user')",
            [],
        )
        .unwrap();
        tx.execute("INSERT INTO search (id, name, text) VALUES ('r1', 'Kept', '')", []).unwrap();
        tx.commit().unwrap();
        migrate(&mut conn).unwrap();
        let name: String = conn.query_row("SELECT name FROM resources WHERE id = 'r1'", [], |r| r.get(0)).unwrap();
        assert_eq!(name, "Kept");
        assert!(conn.query_row("SELECT id FROM search", [], |r| r.get::<_, String>(0)).is_err(), "no id column any more");
        let built: i64 = conn.query_row("SELECT count(*) FROM meta WHERE key = 'search_built'", [], |r| r.get(0)).unwrap();
        assert_eq!(built, 0, "the kernel rebuilds the index on start");
        let v: String = conn.query_row("SELECT value FROM meta WHERE key='schema_version'", [], |r| r.get(0)).unwrap();
        assert_eq!(v, MIGRATIONS.len().to_string());
    }

    #[test]
    fn migration_0004_turns_on_secure_delete_for_search_and_keeps_data() {
        let mut conn = Connection::open_in_memory().unwrap();
        let tx = conn.transaction().unwrap();
        for (_, m) in &MIGRATIONS[..3] {
            tx.execute_batch(m).unwrap();
        }
        tx.execute("INSERT INTO meta (key, value) VALUES ('schema_version', '3')", []).unwrap();
        tx.execute("INSERT INTO search (rowid, name, text) VALUES (7, 'Kept', 'body')", []).unwrap();
        tx.execute_batch(MIGRATIONS[3].1).unwrap();
        tx.commit().unwrap();
        let v: i64 = conn.query_row("SELECT v FROM search_config WHERE k = 'secure-delete'", [], |r| r.get(0)).unwrap();
        assert_eq!(v, 1);
        migrate(&mut conn).unwrap();
        // Migration 0024 turns it off again (stage 4 §17.2).
        let v: i64 = conn.query_row("SELECT v FROM search_config WHERE k = 'secure-delete'", [], |r| r.get(0)).unwrap();
        assert_eq!(v, 0);
        let name: String = conn.query_row("SELECT name FROM search WHERE rowid = 7", [], |r| r.get(0)).unwrap();
        assert_eq!(name, "Kept");
    }

    #[test]
    fn migration_0005_adds_runs_and_keeps_data() {
        let mut conn = Connection::open_in_memory().unwrap();
        let tx = conn.transaction().unwrap();
        for (_, m) in &MIGRATIONS[..4] {
            tx.execute_batch(m).unwrap();
        }
        tx.execute("INSERT INTO meta (key, value) VALUES ('schema_version', '4')", []).unwrap();
        tx.execute(
            "INSERT INTO resources (id, kind, name, rev, created_at, created_by, updated_at, updated_by)
             VALUES ('r1', 'core:group', 'Kept', 1, 0, 'user', 0, 'user')",
            [],
        )
        .unwrap();
        tx.commit().unwrap();
        migrate(&mut conn).unwrap();
        let name: String = conn.query_row("SELECT name FROM resources WHERE id = 'r1'", [], |r| r.get(0)).unwrap();
        assert_eq!(name, "Kept");
        let n: i64 = conn.query_row("SELECT count(*) FROM runs", [], |r| r.get(0)).unwrap();
        assert_eq!(n, 0);
        let v: String = conn.query_row("SELECT value FROM meta WHERE key='schema_version'", [], |r| r.get(0)).unwrap();
        assert_eq!(v, MIGRATIONS.len().to_string());
    }

    #[test]
    fn migration_0006_adds_round4_tables_and_keeps_data() {
        let mut conn = Connection::open_in_memory().unwrap();
        let tx = conn.transaction().unwrap();
        for (_, m) in &MIGRATIONS[..5] {
            tx.execute_batch(m).unwrap();
        }
        tx.execute("INSERT INTO meta (key, value) VALUES ('schema_version', '5')", []).unwrap();
        tx.execute(
            "INSERT INTO resources (id, kind, name, rev, created_at, created_by, updated_at, updated_by)
             VALUES ('r1', 'core:group', 'Kept', 1, 0, 'user', 0, 'user')",
            [],
        )
        .unwrap();
        tx.commit().unwrap();
        migrate(&mut conn).unwrap();
        let name: String = conn.query_row("SELECT name FROM resources WHERE id = 'r1'", [], |r| r.get(0)).unwrap();
        assert_eq!(name, "Kept");
        for t in ["upgrade_batches", "upgrade_items", "secret_names", "audit_counts"] {
            let n: i64 = conn.query_row(&format!("SELECT count(*) FROM {t}"), [], |r| r.get(0)).unwrap();
            assert_eq!(n, 0, "{t}");
        }
    }

    #[test]
    fn migration_0011_adds_last_summary_and_failures_to_merged_audit_rows() {
        let mut conn = Connection::open_in_memory().unwrap();
        let tx = conn.transaction().unwrap();
        for (_, stmt_text) in &MIGRATIONS[..10] {
            tx.execute_batch(stmt_text).unwrap();
        }
        tx.execute("INSERT INTO meta (key, value) VALUES ('schema_version', '10')", []).unwrap();
        tx.execute(
            "INSERT INTO audit_counts (run_id, op, object, audit_seq, count, first_at, last_at) VALUES ('r', 'network.request', 'h', 1, 3, 0, 5)",
            [],
        )
        .unwrap();
        tx.commit().unwrap();
        migrate(&mut conn).unwrap();
        let row: (i64, Option<String>, i64) =
            conn.query_row("SELECT count, last_summary, failures FROM audit_counts", [], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).unwrap();
        assert_eq!(row, (3, None, 0));
    }

    #[test]
    fn migration_0012_indexes_parents_and_keeps_data() {
        let mut conn = Connection::open_in_memory().unwrap();
        let tx = conn.transaction().unwrap();
        for (_, stmt_text) in &MIGRATIONS[..11] {
            tx.execute_batch(stmt_text).unwrap();
        }
        tx.execute("INSERT INTO meta (key, value) VALUES ('schema_version', '11')", []).unwrap();
        for (id, parent) in [("p", None), ("c", Some("p"))] {
            tx.execute(
                "INSERT INTO resources (id, kind, tree, parent_id, name, rev, created_at, created_by, updated_at, updated_by)
                 VALUES (?1, 'k', 'resources', ?2, ?1, 1, 0, 'user', 0, 'user')",
                rusqlite::params![id, parent],
            )
            .unwrap();
        }
        tx.commit().unwrap();
        migrate(&mut conn).unwrap();
        let n: i64 = conn.query_row("SELECT count(*) FROM resources", [], |r| r.get(0)).unwrap();
        assert_eq!(n, 2);
        // The "has children" look-up uses the new index instead of scanning the table.
        let plans: Vec<String> = conn
            .prepare("EXPLAIN QUERY PLAN SELECT 1 FROM resources WHERE parent_id = 'p' AND deleted_at IS NULL")
            .unwrap()
            .query_map([], |r| r.get::<_, String>(3))
            .unwrap()
            .map(|r| r.unwrap())
            .collect();
        assert!(plans.iter().any(|p| p.contains("resources_parent")), "{plans:?}");
        let v: String = conn.query_row("SELECT value FROM meta WHERE key = 'schema_version'", [], |r| r.get(0)).unwrap();
        assert_eq!(v, MIGRATIONS.len().to_string());
    }

    #[test]
    fn migration_0013_adds_run_artifacts_that_go_with_their_run() {
        let mut conn = Connection::open_in_memory().unwrap();
        let tx = conn.transaction().unwrap();
        for (_, stmt_text) in &MIGRATIONS[..12] {
            tx.execute_batch(stmt_text).unwrap();
        }
        tx.execute("INSERT INTO meta (key, value) VALUES ('schema_version', '12')", []).unwrap();
        tx.execute(
            "INSERT INTO runs (id, seq, title, icon, plugin, action, action_label, actor, source, started_at, status)
             VALUES ('r1', 1, 't', 'i', 'p', 'a', '{}', 'user', 'manual', 0, 'success'), ('r2', 2, 't', 'i', 'p', 'a', '{}', 'user', 'manual', 0, 'success')",
            [],
        )
        .unwrap();
        tx.commit().unwrap();
        migrate(&mut conn).unwrap();
        let n: i64 = conn.query_row("SELECT count(*) FROM runs", [], |r| r.get(0)).unwrap();
        assert_eq!(n, 2, "existing runs are kept");
        for (id, run) in [("a1", "r1"), ("a2", "r1"), ("a3", "r2")] {
            conn.execute("INSERT INTO run_artifacts (id, run_id, plugin, name, kind, data, created_at) VALUES (?1, ?2, 'p', 'n', 'k', '1', 0)", [id, run]).unwrap();
        }
        conn.execute("DELETE FROM runs WHERE id = 'r1'", []).unwrap();
        let left: Vec<String> =
            conn.prepare("SELECT id FROM run_artifacts").unwrap().query_map([], |r| r.get(0)).unwrap().map(|r| r.unwrap()).collect();
        assert_eq!(left, ["a3"], "the run's artifacts go with it");
        let v: String = conn.query_row("SELECT value FROM meta WHERE key = 'schema_version'", [], |r| r.get(0)).unwrap();
        assert_eq!(v, MIGRATIONS.len().to_string());
    }

    #[test]
    fn migration_0007_records_the_previous_active_version_and_keeps_batches() {
        let mut conn = Connection::open_in_memory().unwrap();
        let tx = conn.transaction().unwrap();
        for (_, m) in &MIGRATIONS[..6] {
            tx.execute_batch(m).unwrap();
        }
        tx.execute("INSERT INTO meta (key, value) VALUES ('schema_version', '6')", []).unwrap();
        tx.execute("INSERT INTO upgrade_batches (id, plugin, from_version, to_version, at) VALUES ('b', 'p', '0.1.0', '0.2.0', 1)", []).unwrap();
        tx.commit().unwrap();
        migrate(&mut conn).unwrap();
        let (to, prev): (String, Option<String>) =
            conn.query_row("SELECT to_version, prev_active FROM upgrade_batches WHERE id = 'b'", [], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
        assert_eq!((to.as_str(), prev), ("0.2.0", None));
    }

    #[test]
    fn second_lock_on_the_same_workspace_is_busy() {
        let dir = tempfile::tempdir().unwrap();
        let _held = lock_workspace(dir.path()).unwrap();
        assert!(matches!(lock_workspace(dir.path()), Err(LockError::Busy)));
    }
}
