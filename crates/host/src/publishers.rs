//! Stage 1 (D-5, design §4.4): the main process keeps `<data_dir>/plugins/.publishers.json`, the publisher of each
//! plugin (the key of its first signed version). Only the main process writes it (inside the install lock, or while
//! refreshing the index); the worker reads it through `onedesk_kernel::publishers`. Knows no plugin.
//!
//! A record is made when a signed version is installed and the plugin has none yet, and when the index finds signed
//! versions of a plugin without one (the first start of stage 1, or a package copied in by hand) — unless two keys sign
//! versions of the same plugin: then none is recorded, and the next install decides. Records outlive the versions.

use std::collections::BTreeMap;
use std::path::Path;

use onedesk_kernel::publishers::{self, Publishers, Record, StoredSigning};

/// One writer at a time (an install and a refresh may both add records).
static WRITE: std::sync::Mutex<()> = std::sync::Mutex::new(());
static TMP_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

fn write(plugin_root: &Path, p: &Publishers) -> std::io::Result<()> {
    let path = plugin_root.join(publishers::FILE_NAME);
    let tmp = plugin_root.join(format!("{}.tmp-{}-{}", publishers::FILE_NAME, std::process::id(), TMP_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)));
    let text = serde_json::to_vec_pretty(p).expect("publishers serialize");
    let done = std::fs::write(&tmp, text).and_then(|_| std::fs::rename(&tmp, &path));
    if done.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    done
}

fn now_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

use publishers::newer;

/// The highest unsigned version among `versions` (what stays usable once the plugin is signed).
fn unsigned_up_to(versions: &[(String, StoredSigning)]) -> Option<String> {
    versions.iter().filter(|(_, s)| s.status == "unsigned").map(|(v, _)| v.clone()).reduce(|a, b| if newer(&b, &a) { b } else { a })
}

/// The record of `id` (none: no signed version was recorded).
pub fn record(plugin_root: &Path, id: &str) -> Option<Record> {
    publishers::read(plugin_root).and_then(|p| p.plugins.get(id).cloned())
}

/// After a signed version of `id` was installed: its key becomes the plugin's publisher, if it had none.
/// `installed`: every version of `id` there now, with its signing (to keep the unsigned ones from before usable).
pub fn record_install(plugin_root: &Path, id: &str, version: &str, public_key: &str, fingerprint: &str, name: &str, installed: &[(String, StoredSigning)]) {
    let _one = WRITE.lock().unwrap_or_else(|e| e.into_inner());
    let mut p = publishers::read(plugin_root).unwrap_or(Publishers { format: publishers::FORMAT, ..Default::default() });
    if p.plugins.contains_key(id) {
        return;
    }
    let r = Record { public_key: public_key.into(), fingerprint: fingerprint.into(), name: name.into(), since: now_ms(), first_version: version.into(), unsigned_up_to: unsigned_up_to(installed), history: vec![] };
    p.plugins.insert(id.to_string(), r);
    add_prefixes(&mut p);
    if let Err(e) = write(plugin_root, &p) {
        eprintln!("onedesk-host: could not write plugins/{}: {e}", publishers::FILE_NAME);
    }
}

/// After the index was refreshed: every plugin with signed versions and no record gets one, when one key signs them all
/// (two keys: none, and a log line). Plugins that come with OneDesk are never recorded (`builtin_ids`). A file that is
/// missing or cannot be read is rebuilt this way.
pub fn record_from_index(plugin_root: &Path, by_id: &BTreeMap<String, Vec<(String, StoredSigning)>>, builtin_ids: &[String]) {
    let _one = WRITE.lock().unwrap_or_else(|e| e.into_inner());
    let existing = publishers::read(plugin_root);
    let mut p = existing.clone().unwrap_or(Publishers { format: publishers::FORMAT, ..Default::default() });
    for (id, versions) in by_id {
        if p.plugins.contains_key(id) || builtin_ids.contains(id) {
            continue;
        }
        let signed: Vec<&(String, StoredSigning)> = versions.iter().filter(|(_, s)| s.status == "valid" && s.public_key.is_some()).collect();
        let keys: std::collections::BTreeSet<&str> = signed.iter().filter_map(|(_, s)| s.public_key.as_deref()).collect();
        match keys.len() {
            0 => continue,
            1 => {}
            _ => {
                eprintln!("onedesk-host: versions of {id} are signed by {} different keys; no publisher recorded until the next install", keys.len());
                continue;
            }
        }
        let first = signed.iter().map(|(v, s)| (v.clone(), s)).reduce(|a, b| if newer(&a.0, &b.0) { b } else { a }).expect("one signed");
        let r = Record {
            public_key: first.1.public_key.clone().unwrap_or_default(),
            fingerprint: first.1.fingerprint.clone().unwrap_or_default(),
            name: first.1.name.clone().unwrap_or_default(),
            since: now_ms(),
            first_version: first.0,
            unsigned_up_to: unsigned_up_to(versions),
            history: vec![],
        };
        p.plugins.insert(id.clone(), r);
    }
    add_prefixes(&mut p);
    // A file of format 1 is written again as format 2 (stage 2) even when nothing else changed.
    let on_disk_v1 = std::fs::read(plugin_root.join(publishers::FILE_NAME)).ok().and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok()).and_then(|v| v.get("format").and_then(serde_json::Value::as_u64)) == Some(1);
    if existing.as_ref() != Some(&p) || on_disk_v1 {
        if let Err(e) = write(plugin_root, &p) {
            eprintln!("onedesk-host: could not write plugins/{}: {e}", publishers::FILE_NAME);
        }
    }
}

/// Stage 2 (插-19): a prefix gets a publisher the first time a signed plugin under it is recorded; one already recorded
/// stays (a later plugin of another root does not take it).
fn add_prefixes(p: &mut Publishers) {
    for (prefix, r) in publishers::prefixes_from(&p.plugins) {
        p.prefixes.entry(prefix).or_insert(r);
    }
}

/// Stage 2 (身-14): the user agreed that `id`'s publisher is now another root (a confirmed key change, or checked by
/// hand): the record follows it; the root it had goes into its history.
pub fn record_root_change(plugin_root: &Path, id: &str, public_key: &str, fingerprint: &str, name: &str, how: &str) {
    let _one = WRITE.lock().unwrap_or_else(|e| e.into_inner());
    let Some(mut p) = publishers::read(plugin_root) else { return };
    let Some(r) = p.plugins.get_mut(id) else { return };
    if onedesk_formats::identity::same(&r.fingerprint, fingerprint) {
        return;
    }
    r.history.push(publishers::RootChange { root: r.fingerprint.clone(), root_key: r.public_key.clone(), until: now_ms(), how: how.to_string() });
    r.public_key = public_key.to_string();
    r.fingerprint = fingerprint.to_string();
    r.name = name.to_string();
    if let Some(prefix) = publishers::prefix_of(id) {
        if let Some(x) = p.prefixes.get_mut(&prefix).filter(|x| r.history.last().is_some_and(|h| onedesk_formats::identity::same(&x.root, &h.root))) {
            x.root = fingerprint.to_string();
            x.root_key = public_key.to_string();
        }
    }
    if let Err(e) = write(plugin_root, &p) {
        eprintln!("onedesk-host: could not write plugins/{}: {e}", publishers::FILE_NAME);
    }
}
