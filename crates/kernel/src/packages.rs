//! D487 §21 (docs/redesign/book.md): publishing a subtree and read-only copies (K9), and withheld fields (K10). The
//! kernel knows subtrees, variants and fields here — no book, no answer.
//! - `host.packages.publish(root, { edition, printing, variant, exclude, reveal, path })`: the subtree as it is now is
//!   kept as edition `edition` (in `<workspace>/packages/<root>/`; never changed after), then written as `reprint` does.
//! - `host.packages.reprint(root, { … })`: that kept edition written to `path` (a granted folder) as a package file: the
//!   `teacher` variant whole, the `student` one without `exclude` (and what is below them) and without withheld fields —
//!   unless `reveal`ed, or, when the kind's `seal` gives accepted writings, as fingerprints with the original text to
//!   go to the keychain.
//! - `package.inspect` / `package.import` (the user's): a read-only copy, ids kept, `origin` = `subscribed`; a newer
//!   printing of the same publisher's root replaces it.
//! - `host.sealed.check(resource, field, text)` / `host.sealed.open(resource, field)`: fingerprints, and the keychain.
//!
//! A package is a zip file (stored entries only) holding `package.json` and `blobs/<hash>`.

use std::collections::{HashMap, HashSet};
use std::io::Write;

use onedesk_protocol::*;
use rusqlite::{params, Connection, OptionalExtension};

use serde_json::{json, Value};

use crate::kernel::Inner;
use crate::manifest::Plugin;
use crate::pipeline::{Actor, Command, Outcome, Tx};
use crate::sandbox::CallInfo;
use crate::store::{self, Row, TREE_RESOURCES};
use crate::util::*;

pub use crate::store::{ORIGIN_COPY, ORIGIN_STARTER};
/// The largest package file read (images included).
pub use onedesk_formats::package::MAX_PACKAGE_BYTES;
const SEAL_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(5);

/// The package's own types are the format library's (stage 1 §3.3).
pub use onedesk_formats::package::{LetterMeta, PackRow, PackageFile, ReadPackage, SealedEntry};

/// Everything of one import, written in one transaction.
#[derive(Debug, Clone)]
pub struct PackagePlan {
    pub pkg: PackageFile,
    /// The active version of the plugin of each kind there is in this workspace.
    pub versions: HashMap<String, Option<String>>,
    pub blobs: Vec<BlobInfo>,
    /// Stage 3 (书-24): a starter's rows, with new ids: `origin_ref` of all of them (`<publisher root>/<root>/<edition>.<printing>`).
    pub starter_of: Option<String>,
    /// D824: the reader chose, importing it, to have its references that cannot be found looked up by name.
    pub guess: bool,
}


/// Stage 3 (书-24): a starter with ids of its own — every id, everywhere it appears (parents, fields that hold an id,
/// links, withheld fields), replaced by a new one.
fn renumber(pkg: &mut PackageFile) {
    let map: HashMap<String, String> = pkg.resources.iter().map(|r| (r.id.clone(), new_id())).collect();
    fn walk(v: &mut Value, map: &HashMap<String, String>) {
        match v {
            Value::String(s) => {
                if let Some(n) = map.get(s.as_str()) {
                    *s = n.clone();
                }
            }
            Value::Array(a) => a.iter_mut().for_each(|x| walk(x, map)),
            Value::Object(o) => o.values_mut().for_each(|x| walk(x, map)),
            _ => {}
        }
    }
    for r in pkg.resources.iter_mut() {
        r.id = map[&r.id].clone();
        if let Some(p) = r.parent.as_mut() {
            if let Some(n) = map.get(p.as_str()) {
                *p = n.clone();
            }
        }
        for v in r.body.values_mut() {
            walk(v, &map);
        }
        for t in r.links.values_mut() {
            if let Some(n) = map.get(t.as_str()) {
                *t = n.clone();
            }
        }
    }
    for s in pkg.sealed.iter_mut() {
        if let Some(n) = map.get(&s.resource) {
            s.resource = n.clone();
        }
    }
    if let Some(n) = map.get(&pkg.root) {
        pkg.root = n.clone();
    }
}

/// Each row's place among its siblings in a package (by `pos`, then by where it is in the file); the root has none.
fn places(rows: &[PackRow]) -> HashMap<&str, usize> {
    let mut groups: HashMap<&str, Vec<(i64, usize, &str)>> = HashMap::new();
    for (i, r) in rows.iter().enumerate() {
        if let Some(p) = r.parent.as_deref() {
            groups.entry(p).or_default().push((r.pos, i, r.id.as_str()));
        }
    }
    let mut out = HashMap::new();
    for mut g in groups.into_values() {
        g.sort();
        out.extend(g.into_iter().enumerate().map(|(place, (_, _, id))| (id, place)));
    }
    out
}

/// The fingerprint of an accepted writing.
pub fn fingerprint(salt: &str, resource: &str, field: &str, text: &str) -> String {
    onedesk_formats::package::sealed_fingerprint(salt, resource, field, text)
}

/// The keychain name of a withheld field's original text.
pub fn sealed_secret(resource: &str, field: &str) -> String {
    format!("sealed.{resource}.{field}")
}

/// Named files with their bytes (a package's blobs by hash).
pub type Entries = Vec<(String, Vec<u8>)>;

/// A package file's content, checked (any format read; stage 1 §3.5, §3.7).
pub fn read_package(bytes: &[u8]) -> KResult<ReadPackage> {
    onedesk_formats::package::read(bytes).map_err(format_error)
}

/// A package file of the newest format, signed by `signer` (none: the publisher's own archive).
pub fn write_package(pkg: &PackageFile, blobs: &[(String, Vec<u8>)], signer: Option<&dyn onedesk_formats::seal::Sealer>) -> KResult<Vec<u8>> {
    onedesk_formats::package::write(pkg, blobs, signer).map_err(format_error)
}

/// Stage 3: the user is acting — a page event, or an action run from a page — and no AI client or other plugin is
/// in between.
pub(crate) fn user_acting(info: &CallInfo) -> bool {
    !info.pure && !info.event && !info.ai && info.callers.is_empty() && (info.page_event || info.run_id.is_some())
}

/// Stage 6.5 (D714): the same, but another plugin may be in between — a plugin the user's own click called through
/// `interfaces.call` in the same run (the inbox's “send via my release place” asking the release plugin to `refresh`).
/// Still no AI client, no event handler and no scheduled run.
pub(crate) fn user_acting_through(info: &CallInfo) -> bool {
    !info.pure && !info.event && !info.ai && !info.scheduled && (info.page_event || info.run_id.is_some())
}

/// Stage 3: what each `[[name]]` of `row` points to now (name → id), for a package to carry — the text fields' marks
/// only (a single-reference field holds its id in the body already).
fn links_of(c: &Connection, row: &Row, rules: &HashMap<String, crate::pipeline::KindRule>) -> rusqlite::Result<std::collections::BTreeMap<String, String>> {
    let Some(rule) = rules.get(&row.kind) else { return Ok(Default::default()) };
    let fields: HashSet<String> = rule.text_refs.iter().map(|k| format!("body.{k}")).collect();
    let mut out = std::collections::BTreeMap::new();
    for r in crate::refs::rows_of(c, &row.id)? {
        if let (true, Some(t)) = (fields.contains(&r.field), r.target) {
            out.entry(r.text).or_insert(t);
        }
    }
    Ok(out)
}

/// The ids a row's body holds as single references (`{ "ref": id }`, at any depth of a top-level field's value).
pub(crate) fn ref_ids(body: &onedesk_formats::package::JsonMap) -> Vec<String> {
    fn walk(v: &Value, out: &mut Vec<String>) {
        match v {
            Value::Object(o) => {
                if let Some(id) = o.get("ref").and_then(Value::as_str).filter(|s| !s.is_empty()) {
                    out.push(id.to_string());
                }
                o.values().for_each(|x| walk(x, out));
            }
            Value::Array(a) => a.iter().for_each(|x| walk(x, out)),
            _ => {}
        }
    }
    let mut out = Vec::new();
    body.values().for_each(|v| walk(v, &mut out));
    out
}

/// D822: the targets outside `pkg` its rows point to (by `links` and single references), each described as this
/// workspace has it; one this workspace no longer has keeps the description `earlier` gave it, or — a row the
/// archive held and this printing leaves out — its name in the archive, in the package's own book.
pub(crate) fn targets_of(c: &Connection, pkg: &PackageFile, earlier: &PackageFile) -> rusqlite::Result<std::collections::BTreeMap<String, onedesk_formats::package::PackTarget>> {
    let inside: HashSet<&str> = pkg.resources.iter().map(|r| r.id.as_str()).collect();
    let mut out = std::collections::BTreeMap::new();
    for r in &pkg.resources {
        for id in r.links.values().cloned().chain(ref_ids(&r.body)) {
            if inside.contains(id.as_str()) || out.contains_key(&id) {
                continue;
            }
            let described = match crate::pack_links::describe(c, &id)? {
                Some(t) => Some(t),
                None => earlier.targets.get(&id).cloned().or_else(|| {
                    earlier.resources.iter().find(|x| x.id == id).map(|x| onedesk_formats::package::PackTarget {
                        name: x.name.clone(),
                        place: Some(onedesk_formats::package::PackPlace { root: earlier.root.clone(), title: earlier.title.clone(), ..Default::default() }),
                    })
                }),
            };
            if let Some(t) = described {
                out.insert(id, t);
            }
        }
    }
    Ok(out)
}

/// A signature that may not be taken: refused like the file itself (`badSignature`; `tooNew` with what it needs).
pub fn signing_error(s: &onedesk_formats::Signing) -> Option<ProtocolError> {
    match s {
        onedesk_formats::Signing::Invalid { why } => Some(format_error(why.clone().into())),
        _ => None,
    }
}

/* ------------------------------------------------------------------ publishing */

impl Inner {
    fn archive_path(&self, root: &str, edition: u32) -> std::path::PathBuf {
        self.ws
            .dir
            .join("packages")
            .join(root)
            .join(format!("e{edition}.odpack"))
    }

    /// Where a read-only copy came from.
    pub(crate) fn copy_info(&self, root: Option<&str>) -> KResult<Option<CopyInfo>> {
        let Some(root) = root else { return Ok(None) };
        self.read(|c| {
            c.query_row("SELECT title, publisher_name, edition, printing, variant FROM copies WHERE root_id = ?1", [root], |r| {
                Ok(CopyInfo { title: r.get(0)?, publisher_name: r.get(1)?, edition: r.get(2)?, printing: r.get(3)?, variant: r.get(4)?, links_root: None, guess: None })
            })
            .optional()
        })
    }

    /// Stage 3 (书-24): where a starter came from (`<publisher root>/<root>/<edition>.<printing>`); the publisher's name
    /// as the contacts have it.
    pub(crate) fn starter_info(&self, origin_ref: Option<&str>) -> Option<CopyInfo> {
        let mut parts = origin_ref?.rsplitn(3, '/');
        let (ed, _root, who) = (parts.next()?, parts.next()?, parts.next()?);
        let (edition, printing) = ed.split_once('.')?;
        let publisher_name = self.contact_name(who).unwrap_or_default();
        Some(CopyInfo { title: String::new(), publisher_name, edition: edition.parse().ok()?, printing: printing.parse().ok()?, variant: ORIGIN_STARTER.into(), links_root: None, guess: None })
    }

    /// The subtree below (and with) `root` as it is now, with the blobs it uses.
    fn snapshot(&self, root: &Row) -> KResult<(Vec<PackRow>, Entries)> {
        let out = self.snapshot_rows(root)?;
        let ids: Vec<String> = out.iter().map(|r| r.id.clone()).collect();
        let hashes: Vec<String> = self.read(|c| {
            let mut st = c.prepare("SELECT DISTINCT hash FROM blob_uses WHERE resource_id IN (SELECT value FROM json_each(?1))")?;
            let v = st.query_map([serde_json::to_string(&ids).unwrap_or_default()], |r| r.get(0))?;
            v.collect()
        })?;
        let mut blobs = Vec::new();
        for h in hashes {
            if let Ok(b) = std::fs::read(crate::blobs::path(&self.ws.dir, &h)) {
                blobs.push((h, b));
            }
        }
        Ok((out, blobs))
    }

    /// The rows of `root` and what is below it, as a package holds them (no blobs).
    pub(crate) fn snapshot_rows(&self, root: &Row) -> KResult<Vec<PackRow>> {
        let mut rows = vec![root.clone()];
        rows.extend(self.read(|c| store::descendants(c, &root.id))?);
        let mut seen = HashSet::new();
        let mut out = Vec::new();
        let rules = self.rules.read().map(|g| g.clone()).unwrap_or_default();
        // Stage 4 §11.2: `pos` in the file is the place among the siblings, 0, 1, 2, … (siblings come in order).
        let mut places: HashMap<Option<String>, i64> = HashMap::new();
        for r in &rows {
            if r.kind == store::KIND_TREE || !seen.insert(r.id.clone()) {
                continue;
            }
            let parent = if r.id == root.id { None } else { r.parent_id.clone() };
            let place = places.entry(parent.clone()).or_default();
            *place += 1;
            out.push(PackRow {
                id: r.id.clone(),
                kind: r.kind.clone(),
                parent,
                pos: *place - 1,
                name: r.name.clone(),
                description: r.description.clone(),
                tags: r.tags.clone(),
                body: r.body.clone(),
                links: self.read(|c| links_of(c, r, &rules))?,
            });
        }
        Ok(out)
    }

    /// `host.packages.publish` / `host.packages.reprint`.
    pub(crate) async fn host_packages(
        &self,
        plugin: &'static Plugin,
        info: &CallInfo,
        op: &str,
        args: &Value,
    ) -> KResult<Value> {
        match op {
            "publish" | "reprint" => {}
            // Stage 3: ask the user to import a package (§8.1); what changed since an edition (§8.7).
            "requestImport" => return self.request_import(plugin, info, args).await,
            "changes" => return self.package_changes(plugin, args),
            _ => {
                return Err(err_p(
                    ErrorCode::UnknownMethod,
                    &[("method", &format!("packages.{op}"))],
                ))
            }
        }
        if info.event || info.pure {
            return Err(denied("notInRun"));
        }
        if !plugin.manifest.requires.files {
            return Err(denied("notRequested"));
        }
        // D487 §33 (K18), stage 2: what is published says who published it (this device, for its person).
        self.sealer(None, "publish")?;
        let root_id = args
            .get(0)
            .and_then(Value::as_str)
            .ok_or_else(|| invalid_params("root must be a string"))?;
        let o = args.get(1).cloned().unwrap_or(Value::Null);
        let edition = o
            .get("edition")
            .and_then(Value::as_u64)
            .filter(|e| *e >= 1)
            .ok_or_else(|| invalid_params("edition"))? as u32;
        let printing = o
            .get("printing")
            .and_then(Value::as_u64)
            .filter(|e| *e >= 1)
            .ok_or_else(|| invalid_params("printing"))? as u32;
        let variant = o
            .get("variant")
            .and_then(Value::as_str)
            .filter(|v| matches!(*v, "student" | "teacher"))
            .ok_or_else(|| invalid_params("variant"))?
            .to_string();
        let raw_path = o
            .get("path")
            .and_then(Value::as_str)
            .ok_or_else(|| invalid_params("path"))?
            .to_string();
        let exclude: HashSet<String> =
            serde_json::from_value(o.get("exclude").cloned().unwrap_or(json!([])))
                .map_err(|_| invalid_params("exclude"))?;
        let reveal: HashMap<String, Vec<String>> =
            serde_json::from_value(o.get("reveal").cloned().unwrap_or(json!({})))
                .map_err(|_| invalid_params("reveal"))?;
        // Stage 3 (书-24, 书-23): one of the reader's own; what changed in this edition.
        let starter = match o.get("starter") {
            None | Some(Value::Null) => false,
            Some(Value::Bool(b)) => *b,
            Some(_) => return Err(invalid_params("starter")),
        };
        let changed = match o.get("changed") {
            None | Some(Value::Null) => None,
            Some(Value::String(n)) if n.chars().count() <= onedesk_formats::releases::MAX_CHANGED => Some(n.trim().to_string()).filter(|n| !n.is_empty()),
            Some(_) => return Err(invalid_params("changed")),
        };
        let root = self
            .read(|c| store::get(c, root_id))?
            .ok_or_else(|| not_found("resource"))?;
        // A plugin publishes what it owns (the subtree below may hold anything); stage 3 (§8.3): one asking for
        // `packages.publishAny` publishes any resource, only where the user acted (a page event or a page's action).
        if crate::manifest::Registry::split(&root.kind).map(|(p, _)| p) != Some(plugin.id.as_str()) {
            if !plugin.manifest.requires.packages_publish_any() {
                return Err(denied("foreignKind"));
            }
            if !user_acting(info) {
                return Err(denied("notInteractive"));
            }
        }
        if root.origin == ORIGIN_COPY {
            return Err(denied("readOnlyCopy"));
        }
        // The edition kept as it is now (once).
        let archive = self.archive_path(&root.id, edition);
        let kept = if op == "publish" {
            if archive.exists() {
                return Err(err_p(ErrorCode::Conflict, &[("reason", "exists")]));
            }
            let (resources, blobs) = self.snapshot(&root)?;
            let pkg = PackageFile {
                format: onedesk_formats::package::WRITE_FORMAT,
                publisher: self.ws.id.clone(),
                publisher_name: self.ws.name.clone(),
                root: root.id.clone(),
                title: root.name.clone(),
                edition,
                printing: 0,
                variant: "archive".into(),
                published_at: now_ms(),
                resources,
                sealed: vec![],
                publisher_key: None,
                signature: None,
                letter: None,
                requires: vec![],
                starter: false,
                changed: None, targets: Default::default(),
            };
            let mut pkg = pkg;
            pkg.targets = self.read(|c| targets_of(c, &pkg, &PackageFile { targets: Default::default(), ..pkg.clone() }))?;
            Some(write_package(&pkg, &blobs, None)?)
        } else {
            None
        };
        // Kept only once the printing is written (a failed one leaves nothing, and can be tried again).
        let bytes = match &kept {
            Some(data) => data.clone(),
            None => std::fs::read(&archive).map_err(|_| err_p(ErrorCode::NotFound, &[("what", "edition")]))?,
        };
        // An archive of either format (format 1 ones are kept as they were); what is printed is the newest format.
        let ReadPackage { mut pkg, blobs, .. } = read_package(&bytes)?;
        // D822: as archived, before a student's edition leaves rows out (their targets are described from it).
        let archived = pkg.clone();
        pkg.printing = printing;
        pkg.variant = variant.clone();
        pkg.published_at = now_ms();
        if variant == "student" {
            // Without what is excluded (and what is below it).
            let mut gone: HashSet<String> = exclude.clone();
            for r in &pkg.resources {
                if r.parent.as_ref().is_some_and(|p| gone.contains(p)) {
                    gone.insert(r.id.clone());
                }
            }
            pkg.resources.retain(|r| !gone.contains(&r.id));
            self.withhold(&mut pkg, &reveal).await;
        }
        let keep: HashSet<String> = pkg.resources.iter().map(|r| r.id.clone()).collect();
        let used: HashSet<String> = self.read(|c| {
            let mut st = c.prepare("SELECT DISTINCT hash FROM blob_uses WHERE resource_id IN (SELECT value FROM json_each(?1))")?;
            let v = st.query_map([serde_json::to_string(&keep.iter().collect::<Vec<_>>()).unwrap_or_default()], |r| r.get(0))?;
            v.collect()
        })?;
        let blobs: Vec<(String, Vec<u8>)> = blobs.into_iter().filter(|(h, _)| used.contains(h) || variant == "teacher").collect();
        // D822: the targets outside what is printed, described (a row a student's edition leaves out becomes one).
        pkg.targets = self.read(|c| targets_of(c, &pkg, &archived))?;
        // Stage 3 (书-18): the plugins its kinds belong to; a starter (书-24); what changed (书-23).
        pkg.requires = self.requires_of(&pkg.resources);
        pkg.starter = starter;
        pkg.changed = changed;
        // D487 §33 (K18): signed by the publisher's identity (stage 1: `signature.json`, over the bytes as they are).
        let who = self.sealer(None, "publish")?;
        pkg.publisher_name = onedesk_formats::seal::Sealer::name(&who);
        let data = write_package(&pkg, &blobs, Some(&who))?;
        // 7-0 §6.2 (D622): the printing as signed is an original.
        #[cfg(feature = "letters")]
        let printed = data.clone();
        let (grants, raw) = self.files_scope_pub(plugin, &raw_path)?;
        let me = self
            .me
            .upgrade()
            .ok_or_else(|| internal("kernel stopped"))?;
        let actor = plugin.actor();
        let count = pkg.resources.len();
        let requires = serde_json::to_value(&pkg.requires).unwrap_or(Value::Null);
        let (path, len) = tokio::task::spawn_blocking(move || -> KResult<(String, usize)> {
            let mut part = crate::files::part_file(&grants, &raw, false)?;
            let shown = crate::files::resolve(&grants, &raw)?.display().to_string();
            let mut f = part.take_file();
            f.write_all(&data).map_err(internal)?;
            f.sync_all().map_err(internal)?;
            drop(f);
            part.commit(false)?;
            Ok((shown, data.len()))
        })
        .await
        .map_err(internal)??;
        if let Some(data) = kept {
            std::fs::create_dir_all(archive.parent().unwrap_or(&self.ws.dir)).map_err(internal)?;
            std::fs::write(&archive, data).map_err(internal)?;
        }
        me.execute(actor, Command::Audit { op: "package.publish".into(), object: path.clone(), summary: json!({ "root": root.id, "edition": edition, "printing": printing, "variant": variant, "bytes": len }) })
            .await?;
        #[cfg(feature = "letters")]
        self.keep_original_as(plugin.actor(), crate::originals::PACKAGE_OUT, Some(&root.id), &printed, crate::originals::TYPE_PACKAGE).await?;
        Ok(json!({ "path": path, "resources": count, "requires": requires }))
    }

    /// Stage 3 (§8.7, 书-23): `host.packages.changes(root, { since })` — the subtree below `root` as it is now against
    /// edition `since` as it was kept: `[{ id, name, kind, change }]`, `change` one of `added`, `removed`, `changed`
    /// (name, text, place; not times). Of the plugin's own kinds, or any with `packages.publishAny`.
    pub(crate) fn package_changes(&self, plugin: &'static Plugin, args: &Value) -> KResult<Value> {
        let root_id = args.get(0).and_then(Value::as_str).ok_or_else(|| invalid_params("root must be a string"))?;
        let since = args.get(1).and_then(|o| o.get("since")).and_then(Value::as_u64).filter(|e| *e >= 1).ok_or_else(|| invalid_params("since"))? as u32;
        let root = self.read(|c| store::get(c, root_id))?.ok_or_else(|| not_found("resource"))?;
        if crate::manifest::Registry::split(&root.kind).map(|(p, _)| p) != Some(plugin.id.as_str()) && !plugin.manifest.requires.packages_publish_any() {
            return Err(denied("foreignKind"));
        }
        let bytes = std::fs::read(self.archive_path(&root.id, since)).map_err(|_| err_p(ErrorCode::NotFound, &[("what", "edition")]))?;
        let then = read_package(&bytes)?.pkg.resources;
        let (now, _) = self.snapshot(&root)?;
        let before: HashMap<&str, &PackRow> = then.iter().map(|r| (r.id.as_str(), r)).collect();
        // Older packages kept the database's numbers (with gaps); compare the places among the siblings.
        let (then_place, now_place) = (places(&then), places(&now));
        let after: HashSet<&str> = now.iter().map(|r| r.id.as_str()).collect();
        let mut out = Vec::new();
        for r in &now {
            let change = match before.get(r.id.as_str()) {
                None => "added",
                Some(b) if b.name != r.name || b.body != r.body || b.parent != r.parent || then_place.get(r.id.as_str()) != now_place.get(r.id.as_str()) || b.description != r.description || b.tags != r.tags => "changed",
                Some(_) => continue,
            };
            out.push(json!({ "id": r.id, "name": r.name, "kind": r.kind, "change": change }));
        }
        for r in &then {
            if !after.contains(r.id.as_str()) {
                out.push(json!({ "id": r.id, "name": r.name, "kind": r.kind, "change": "removed" }));
            }
        }
        Ok(Value::Array(out))
    }

    /// Stage 3 (书-18): the plugins the kinds of `rows` belong to, at the version active here, with their publisher's
    /// root when they are signed. The kernel's own kinds need none.
    pub(crate) fn requires_of(&self, rows: &[PackRow]) -> Vec<onedesk_formats::releases::Requirement> {
        let mut seen = std::collections::BTreeMap::new();
        for r in rows {
            let Some((p, _)) = self.registry.kind(&r.kind) else { continue };
            seen.entry(p.id.clone()).or_insert_with(|| onedesk_formats::releases::Requirement {
                id: p.id.clone(),
                version: p.version.clone(),
                root: match &p.signing {
                    onedesk_formats::Signing::Valid { fingerprint, .. } => Some(fingerprint.clone()),
                    _ => None,
                },
            });
        }
        seen.into_values().collect()
    }

    /// Stage 3 (书-18): of what a package needs, the plugins this computer lacks or has only older versions of.
    pub(crate) fn missing_plugins(&self, requires: &[onedesk_formats::releases::Requirement]) -> Vec<onedesk_formats::releases::Requirement> {
        requires
            .iter()
            .filter(|r| {
                let want = semver::Version::parse(&r.version).ok();
                let have = self.registry.active_version(&r.id).and_then(|v| semver::Version::parse(&v).ok());
                match (want, have) {
                    (_, None) => true,
                    (Some(w), Some(h)) => h < w,
                    (None, Some(_)) => false,
                }
            })
            .cloned()
            .collect()
    }

    /// Withheld fields as a student's edition (or a letter) carries them: revealed ones stay; sealed ones go as
    /// fingerprints with their text; the rest go.
    pub(crate) async fn withhold(&self, pkg: &mut PackageFile, reveal: &HashMap<String, Vec<String>>) {
        self.withhold_as(pkg, reveal, &|id: &str| id.to_string()).await
    }

    /// `withhold`, the fingerprints made for the id each resource will have where it goes (`as_id`; a letter gives its
    /// pages ids of their own): a kind's `seal` still sees the resources as they are here.
    pub(crate) async fn withhold_as(&self, pkg: &mut PackageFile, reveal: &HashMap<String, Vec<String>>, as_id: &(dyn Fn(&str) -> String + Sync)) {
        let mut sealed = Vec::new();
        for r in pkg.resources.iter_mut() {
            let Some((owner, decl)) = self.registry.kind(&r.kind) else { continue };
            let withheld: Vec<String> = decl.fields.iter().filter(|(_, f)| f.withheld).map(|(k, _)| k.clone()).collect();
            if withheld.is_empty() {
                continue;
            }
            let open = reveal.get(&r.id).cloned().unwrap_or_default();
            let checks = self.seal_checks(owner, &decl.id, r).await;
            for field in withheld {
                if open.contains(&field) {
                    continue;
                }
                let Some(v) = r.body.remove(&field) else { continue };
                // A field the kind names goes as fingerprints of its writings (none: only to be opened).
                if let Some(list) = checks.get(&field) {
                    let salt = new_id();
                    let target = as_id(&r.id);
                    let hashes = list.iter().map(|t| fingerprint(&salt, &target, &field, t)).collect();
                    let value = match v {
                        Value::String(s) => s,
                        other => other.to_string(),
                    };
                    sealed.push(SealedEntry { resource: target, field, salt, hashes, value });
                }
            }
        }
        pkg.sealed = sealed;
    }

    /// The rows and images of `root` and what is below it, as a package holds them.
    pub(crate) fn snapshot_pub(&self, root: &Row) -> KResult<(Vec<PackRow>, Entries)> {
        self.snapshot(root)
    }

    /// What a kind's `seal` gives: the accepted writings of each withheld field (none when it has no `seal`).
    async fn seal_checks(
        &self,
        plugin: &'static Plugin,
        kind: &str,
        r: &PackRow,
    ) -> HashMap<String, Vec<String>> {
        let ctx = json!({ "resource": { "id": r.id, "kind": r.kind, "name": r.name, "tags": r.tags, "body": r.body, "parentId": r.parent }, "params": {} });
        let info = CallInfo {
            pure: true,
            resource_id: Some(r.id.clone()),
            ..Default::default()
        };
        let Ok(v) = self
            .call_version(
                plugin,
                "kinds",
                kind,
                "seal",
                json!([ctx, {}]),
                info,
                None,
                Some(SEAL_TIMEOUT),
            )
            .await
        else {
            return HashMap::new();
        };
        serde_json::from_value::<HashMap<String, Vec<String>>>(
            v.get("checks").cloned().unwrap_or(Value::Null),
        )
        .unwrap_or_default()
    }

    /* ------------------------------------------------------------------ copies */

    fn read_package_file(&self, path: &str) -> KResult<ReadPackage> {
        read_package_path(path)
    }

    /// What importing `pkg` would do, or why not.
    fn package_info(&self, read: &ReadPackage) -> KResult<PackageInfo> {
        let pkg = &read.pkg;
        // A copy deleted (in the trash, or gone) counts as none: it may be imported again, any printing.
        let live = self
            .read(|c| store::get(c, &pkg.root))?
            .is_some_and(|r| r.origin == ORIGIN_COPY);
        let current = if live {
            self.copy_info(Some(&pkg.root))?
        } else {
            None
        };
        let earlier = self.read(|c| store::get_any(c, &pkg.root))?;
        let publisher: Option<String> = self.read(|c| {
            c.query_row(
                "SELECT publisher FROM copies WHERE root_id = ?1",
                [&pkg.root],
                |r| r.get(0),
            )
            .optional()
        })?;
        // D487 §33 (K18): signed, or published before there were signatures; a copy follows its publisher's key.
        let known_key: Option<String> = self.read(|c| c.query_row("SELECT publisher_key FROM copies WHERE root_id = ?1", [&pkg.root], |r| r.get(0)).optional().map(Option::flatten))?;
        // Format 2: the key of `signature.json`; format 1: `publisherKey` (the same column of `copies` either way, so a
        // copy imported from format 1 is brought up to date by the same publisher's format 2).
        let signature = !matches!(read.signing, onedesk_formats::Signing::Invalid { .. });
        // Stage 3 (书-30): something of it is already here and not as this copy (a page published alone and the
        // whole book: the reader holds one of the two).
        let holder = if pkg.starter { None } else { self.holder_of(pkg)? };

        let counts = |p: &onedesk_formats::card2::Person, o: &str| self.chain_from(p, o) == crate::identity::Chain::Counts;
        let refused = if !signature {
            Some("badSignature")
        } else if pkg.starter {
            // Stage 3 (书-24): new ids, the reader's own — no copy to update, nothing to clash with.
            None
        } else if pkg.publisher == self.ws.id || pkg.publisher_key.as_deref().is_some_and(|k| self.is_mine(k)) {
            Some("ownPackage")
        } else if match (&known_key, &pkg.publisher_key) {
            // Stage 2 (身-14): another root with a chain of key changes from the known one is the same publisher,
            // taken once the user confirms (`rotated` below).
            (Some(k), Some(p)) => k != p && !rotated_from(&read.signing, k, counts),
            (Some(_), None) => true,
            _ => publisher.as_ref().is_some_and(|p| p != &pkg.publisher),
        } {
            Some("otherPublisher")
        } else if current
            .as_ref()
            .is_some_and(|c| (pkg.edition, pkg.printing) <= (c.edition, c.printing))
        {
            Some("notNewer")
        } else if (current.is_none()
            && earlier.is_some_and(|r| {
                r.origin != ORIGIN_COPY || r.origin_ref.as_deref() != Some(pkg.root.as_str())
            }))
            || holder.is_some()
        {
            Some("taken")
        } else {
            None
        };
        let (current, rotated) = if pkg.starter { (None, None) } else { (current, match (&known_key, &pkg.publisher_key) {
            (Some(k), Some(p)) if k != p && rotated_from(&read.signing, k, counts) => Some(true),
            _ => None,
        }) };
        let requires: Vec<PackageRequirement> = pkg.requires.iter().map(|r| PackageRequirement { id: r.id.clone(), version: r.version.clone(), root: r.root.clone() }).collect();
        let missing: Vec<PackageRequirement> = self.missing_plugins(&pkg.requires).into_iter().map(|r| PackageRequirement { id: r.id, version: r.version, root: r.root }).collect();
        Ok(PackageInfo {
            title: pkg.title.clone(),
            publisher_name: pkg.publisher_name.clone(),
            edition: pkg.edition,
            printing: pkg.printing,
            variant: pkg.variant.clone(),
            published_at: pkg.published_at,
            resources: pkg.resources.len() as u32,
            update: current.is_some(),
            current,
            refused: refused.map(String::from),
            rotated,
            signature: Some(read.signing.status().into()),
            publisher_identity: if signature { self.signed_by_signing(&read.signing, &pkg.publisher_name) } else { None },
            requires: (!requires.is_empty()).then_some(requires),
            missing: (!missing.is_empty()).then_some(missing),
            starter: pkg.starter.then_some(true),
            changed: pkg.changed.clone(),
            in_copy: holder.flatten(),
            unmatched: self.unmatched(pkg)?,
        })
    }

    /// D826: the references of `pkg` to resources that are neither in it nor here (by id, or by name inside the same
    /// copy), counted by the copy they are in.
    fn unmatched(&self, pkg: &PackageFile) -> KResult<Option<Vec<PackageUnmatched>>> {
        let inside: HashSet<&str> = pkg.resources.iter().map(|r| r.id.as_str()).collect();
        let mut counts: Vec<PackageUnmatched> = Vec::new();
        self.read(|c| {
            for r in &pkg.resources {
                for (text, id) in &r.links {
                    if inside.contains(id.as_str()) || store::get_any(c, id)?.is_some_and(|t| crate::refs::referenceable(&t)) {
                        continue;
                    }
                    let place = pkg.targets.get(id).and_then(|t| t.place.clone());
                    if let Some(p) = &place {
                        let mut found = false;
                        for cand in crate::refs::candidates(c, text)? {
                            if crate::pack_links::in_place(c, p, &cand)? {
                                found = true;
                                break;
                            }
                        }
                        if found {
                            continue;
                        }
                    }
                    let (title, publisher_name) = match place {
                        Some(p) => (Some(p.title).filter(|t| !t.is_empty()), p.publisher_name),
                        None => (None, None),
                    };
                    match counts.iter_mut().find(|u| u.title == title && u.publisher_name == publisher_name) {
                        Some(u) => u.count += 1,
                        None => counts.push(PackageUnmatched { title, publisher_name, count: 1 }),
                    }
                }
            }
            Ok(())
        })?;
        Ok((!counts.is_empty()).then_some(counts))
    }

    /// D824: an import's switch, set by the user.
    pub(crate) async fn set_link_guess(&self, root: &str, guess: bool) -> KResult<()> {
        if !self.read(|c| crate::pack_links::has_root(c, root))? {
            return Err(not_found("import"));
        }
        self.execute(Actor::User, Command::LinkGuess { root: root.to_string(), guess }).await?;
        Ok(())
    }

    /// Stage 3 (书-30): whether a resource of `pkg` is already here other than as part of this copy: `Some(title of the
    /// copy that holds it)`, `Some(None)` when it is not in a copy.
    fn holder_of(&self, pkg: &PackageFile) -> KResult<Option<Option<String>>> {
        self.read(|c| {
            for r in &pkg.resources {
                let Some(row) = store::get_any(c, &r.id)? else { continue };
                if row.origin == ORIGIN_COPY && row.origin_ref.as_deref() == Some(pkg.root.as_str()) {
                    continue;
                }
                if row.origin == ORIGIN_COPY {
                    let title: Option<String> = c.query_row("SELECT title FROM copies WHERE root_id = ?1", [row.origin_ref.as_deref().unwrap_or_default()], |x| x.get(0)).optional()?;
                    return Ok(Some(title));
                }
                return Ok(Some(None));
            }
            Ok(None)
        })
    }

    pub(crate) async fn handle_packages(&self, m: &str, params: Value) -> KResult<Value> {
        if m == method5::PACKAGE_SET_GUESS {
            let p: PackageSetGuessParams = serde_json::from_value(params).map_err(|e| invalid_params(e.to_string()))?;
            self.set_link_guess(&p.root, p.guess).await?;
            return Ok(Value::Null);
        }
        let p: PackagePathParams =
            serde_json::from_value(params).map_err(|e| invalid_params(e.to_string()))?;
        let path = p.path.clone();
        let mut read = tokio::task::spawn_blocking({
            let me = self
                .me
                .upgrade()
                .ok_or_else(|| internal("kernel stopped"))?;
            move || me.read_package_file(&path)
        })
        .await
        .map_err(internal)??;
        // Stage 2 (§10.2 V6, V7): revocations known here count too, not only those the package carries.
        read.signing = self.recheck(&read.signing);
        if read.pkg.variant == "archive" {
            return Err(invalid("badPackage"));
        }
        // A signature in a newer way: "update OneDesk first" (stage 1 §3.8), not "changed on the way".
        if matches!(&read.signing, onedesk_formats::Signing::Invalid { why } if why.is_too_new()) {
            return Err(signing_error(&read.signing).unwrap_or_else(|| invalid("badSignature")));
        }
        let info = self.package_info(&read)?;
        let ReadPackage { pkg, blobs, .. } = read;
        if m == method5::PACKAGE_INSPECT {
            return serde_json::to_value(info).map_err(internal);
        }
        if let Some(why) = &info.refused {
            return Err(err_p(ErrorCode::Invalid, &[("reason", why)]));
        }
        // Stage 2 (身-14): the publisher changed keys — taken only when the user said they know (`acceptRoot`).
        if info.rotated == Some(true) && !p.accept_root.as_deref().zip(read.signing.public_key().and_then(crate::identity::fingerprint)).is_some_and(|(a, f)| crate::identity::same(a, &f)) {
            return Err(err_p(ErrorCode::Invalid, &[("reason", "rotated")]));
        }
        // The images first (their rows go in with the rest); each was checked against its name as the file was read.
        let mut infos = Vec::new();
        for (_, b) in &blobs {
            infos.push(crate::blobs::prepare(&self.ws.dir, b)?);
        }
        let mut versions = HashMap::new();
        for r in &pkg.resources {
            let v = self.registry.kind(&r.kind).map(|(p, _)| p.version.clone());
            versions.insert(r.kind.clone(), v);
        }
        // Stage 3 (书-24): a starter gets ids of its own; another one from the same source says which edition it is.
        let mut pkg = pkg;
        let starter_of = if pkg.starter {
            let who = read.signing.public_key().and_then(crate::identity::fingerprint).unwrap_or_else(|| pkg.publisher.clone());
            let source = format!("{who}/{}", pkg.root);
            let earlier: i64 = self.read(|c| c.query_row("SELECT COUNT(*) FROM resources WHERE origin = ?1 AND origin_ref LIKE ?2 AND deleted_at IS NULL", params![ORIGIN_STARTER, format!("{source}/%")], |r| r.get(0)))?;
            let at = format!("{source}/{}.{}", pkg.edition, pkg.printing);
            let old_root = pkg.root.clone();
            renumber(&mut pkg);
            if earlier > 0 {
                let edition = pkg.edition;
                if let Some(r) = pkg.resources.iter_mut().find(|r| r.parent.is_none()) {
                    r.name = format!("{} ({edition})", r.name);
                }
            }
            let _ = old_root;
            Some(at)
        } else {
            None
        };
        let sealed = pkg.sealed.clone();
        let root = pkg.root.clone();
        let publisher = (pkg.publisher_key.clone(), pkg.publisher_name.clone());
        let out = self
            .execute(
                Actor::User,
                Command::ImportPackage(Box::new(PackagePlan {
                    pkg,
                    versions,
                    blobs: infos,
                    starter_of,
                    guess: p.guess.unwrap_or(false),
                })),
            )
            .await?;
        // The withheld originals go to the keychain (rule 7); the database holds only their fingerprints.
        for s in &sealed {
            self.secret_set(&sealed_secret(&s.resource, &s.field), &s.value, false)
                .await?;
        }
        // D487 §33 (K18): the publisher goes into the contacts (not checked yet).
        if let (Some(key), name) = &publisher {
            self.contact_put(key, name, "", "package", None, None, None).await?;
        }
        // Stage 2 (身-14): what the signature carries of its signer (new devices, revocations) is kept.
        self.learn_from(&read.signing).await;
        // 7-0 §6.2 (D622): a signed package taken in is kept as it came (read again: it was read as a stream), when it
        // is still the same file. Not one that carried withheld originals: those go only to the keychain (rule 7), and the
        // file holds them as they came.
        #[cfg(feature = "letters")]
        if sealed.is_empty() && matches!(read.signing, onedesk_formats::Signing::Valid { .. }) {
            let path = p.path.clone();
            if let Ok(Ok(bytes)) = tokio::task::spawn_blocking(move || std::fs::read(path)).await {
                if crate::packages::read_package(&bytes).is_ok_and(|again| again.pkg.root == root) {
                    self.keep_original_as(Actor::User, crate::originals::PACKAGE_IN, Some(&root), &bytes, crate::originals::TYPE_PACKAGE).await?;
                }
            }
        }
        let r = &out.report;
        serde_json::to_value(PackageImportResult {
            root,
            created: r["created"].as_u64().unwrap_or(0) as u32,
            updated: r["updated"].as_u64().unwrap_or(0) as u32,
            removed: r["removed"].as_u64().unwrap_or(0) as u32,
        })
        .map_err(internal)
    }

    /* ------------------------------------------------------------------ sealed */

    /// `host.sealed.check` / `host.sealed.open`, for the plugin's own resources.
    pub(crate) fn host_sealed(&self, plugin: &Plugin, op: &str, args: &Value) -> KResult<Value> {
        let id = args
            .get(0)
            .and_then(Value::as_str)
            .ok_or_else(|| invalid_params("resource must be a string"))?;
        let field = args
            .get(1)
            .and_then(Value::as_str)
            .ok_or_else(|| invalid_params("field must be a string"))?;
        let row = self
            .read(|c| store::get(c, id))?
            .ok_or_else(|| not_found("resource"))?;
        if crate::manifest::Registry::split(&row.kind).map(|(p, _)| p) != Some(plugin.id.as_str()) {
            return Err(denied("foreignKind"));
        }
        match op {
            "check" => {
                let text = args
                    .get(2)
                    .and_then(Value::as_str)
                    .ok_or_else(|| invalid_params("text must be a string"))?;
                let found: Option<(String, String)> = self.read(|c| {
                    c.query_row(
                        "SELECT salt, hashes FROM sealed WHERE resource_id = ?1 AND field = ?2",
                        [id, field],
                        |r| Ok((r.get(0)?, r.get(1)?)),
                    )
                    .optional()
                })?;
                Ok(match found {
                    None => Value::Null,
                    Some((salt, hashes)) => {
                        let list: Vec<String> = serde_json::from_str(&hashes).unwrap_or_default();
                        Value::Bool(list.contains(&fingerprint(&salt, id, field, text)))
                    }
                })
            }
            "open" => Ok(self
                .secret_value(&sealed_secret(id, field))?
                .map(Value::String)
                .unwrap_or(Value::Null)),
            _ => Err(err_p(
                ErrorCode::UnknownMethod,
                &[("method", &format!("sealed.{op}"))],
            )),
        }
    }
}

/// Method names this module answers.
pub const METHODS: &[&str] = &[method5::PACKAGE_INSPECT, method5::PACKAGE_IMPORT, method5::PACKAGE_SET_GUESS];

/// Whether `id` is a row of a read-only copy (and not its root).
pub use crate::copies::guard_copy;

impl Tx<'_> {
    /// D825: what a package said its references point to, kept for the import `root` and written to the journal (`aux`
    /// `links`, one per row that has links or had them before), so another computer keeps the same. A package that
    /// says nothing of them (an old one) keeps nothing, and its references go by name as they always did (D827).
    pub(crate) fn keep_links(&self, root: &str, rows: &[PackRow], targets: &std::collections::BTreeMap<String, onedesk_formats::package::PackTarget>, before: &HashMap<String, Row>) -> KResult<()> {
        let says = rows.iter().any(|r| !r.links.is_empty()) || !targets.is_empty();
        let had = crate::pack_links::has_root(self.tx, root).map_err(crate::pipeline::db_err)?;
        if !says && !had {
            return Ok(());
        }
        crate::pack_links::store(self.tx, root, rows, targets).map_err(crate::pipeline::db_err)?;
        for r in rows {
            if r.links.is_empty() && !before.contains_key(&r.id) {
                continue;
            }
            let used: std::collections::BTreeMap<&String, &onedesk_formats::package::PackTarget> =
                r.links.values().chain(ref_ids(&r.body).iter()).filter_map(|id| targets.get_key_value(id)).collect();
            self.aux_of(&r.id, "links", json!({ "root": root, "links": r.links, "targets": used }))?;
        }
        Ok(())
    }

    /// D824: an import's switch: kept, written to the journal, and its rows' references worked out again.
    pub(crate) fn link_guess(&self, root: &str, guess: bool) -> KResult<Outcome> {
        crate::pack_links::set_guess(self.tx, root, guess).map_err(crate::pipeline::db_err)?;
        self.aux_of(root, "linkGuess", json!({ "guess": guess }))?;
        let mut rows = Vec::new();
        for id in crate::pack_links::rows_of_root(self.tx, root).map_err(crate::pipeline::db_err)? {
            if let Some(row) = store::get_any(self.tx, &id).map_err(crate::pipeline::db_err)? {
                self.refs_after(&row, None)?;
                self.touched.borrow_mut().insert(row.id.clone());
                rows.push(row);
            }
        }
        self.audit("package.linkGuess", root, &json!({ "guess": guess }))?;
        Ok(Outcome { id: Some(root.to_string()), changed: true, rows, ..Default::default() })
    }

    /// D487 §21 (K9): a read-only copy made or brought up to date in one transaction — ids kept, everything below the
    /// root as the package says; what it no longer holds is deleted; the fingerprints of withheld fields replaced.
    pub(crate) fn import_package(&mut self, plan: PackagePlan) -> KResult<Outcome> {
        let pkg = plan.pkg;
        for b in &plan.blobs {
            self.tx
                .execute(
                    "INSERT INTO blobs (hash, type, size, width, height, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6) ON CONFLICT(hash) DO NOTHING",
                    params![b.blob, b.r#type, b.size as i64, b.width, b.height, self.at],
                )
                .map_err(crate::pipeline::db_err)?;
        }
        let before: Vec<Row> = {
            let mut st = self
                .tx
                .prepare(&format!(
                    "SELECT {} FROM resources WHERE origin = ?1 AND origin_ref = ?2",
                    store::COLUMNS
                ))
                .map_err(crate::pipeline::db_err)?;
            let v = st
                .query_map(params![ORIGIN_COPY, pkg.root], store::from_row)
                .map_err(crate::pipeline::db_err)?;
            v.collect::<Result<Vec<_>, _>>()
                .map_err(crate::pipeline::db_err)?
        };
        let old: HashMap<String, Row> = before.into_iter().map(|r| (r.id.clone(), r)).collect();
        let actor = self.actor.as_text();
        let (mut created, mut updated) = (0u32, 0u32);
        let mut rows = Vec::new();
        // Siblings in their order.
        let mut order: Vec<&PackRow> = pkg.resources.iter().collect();
        let index: HashMap<&str, usize> = pkg
            .resources
            .iter()
            .enumerate()
            .map(|(i, r)| (r.id.as_str(), i))
            .collect();
        order.sort_by_key(|r| {
            (
                r.parent
                    .as_ref()
                    .and_then(|p| index.get(p.as_str()).copied())
                    .map_or(0, |i| i + 1),
                r.pos,
            )
        });
        let mut placed: HashSet<String> = HashSet::new();
        let mut pending: Vec<&PackRow> = order;
        while !pending.is_empty() {
            let before_len = pending.len();
            let mut rest = Vec::new();
            for r in pending {
                if r.parent.as_ref().is_some_and(|p| !placed.contains(p)) {
                    rest.push(r);
                    continue;
                }
                let version = plan.versions.get(&r.kind).cloned().flatten();
                let tree = if r.kind == store::KIND_GROUP {
                    Some(TREE_RESOURCES.to_string())
                } else {
                    self.rules
                        .get(&r.kind)
                        .and_then(|k| k.tree.clone())
                        .or(Some(TREE_RESOURCES.to_string()))
                };
                match old.get(&r.id) {
                    Some(existing) => {
                        let mut row = existing.clone();
                        let mut changed = Vec::new();
                        if row.name != r.name {
                            row.name = r.name.clone();
                            changed.push("name".to_string());
                        }
                        if row.description != r.description {
                            row.description = r.description.clone();
                            changed.push("description".into());
                        }
                        if row.tags != r.tags {
                            row.tags = r.tags.clone();
                            changed.push("tags".into());
                        }
                        if row.body != r.body {
                            row.body = r.body.clone();
                            changed.push("body".into());
                        }
                        // The root stays where the reader put it (back at the end of the tree if it was deleted).
                        if row.deleted_at.is_some() {
                            row.deleted_at = None;
                            changed.push("deleted".into());
                            if r.parent.is_none() {
                                row.parent_id = None;
                                row.ord = self.next_ord(tree.as_deref(), None)?;
                            }
                        }
                        let ord = crate::order_key::of_position(r.pos);
                        if r.parent.is_some() && (row.parent_id != r.parent || row.ord != ord) {
                            row.parent_id = r.parent.clone();
                            row.ord = ord;
                            changed.push("location".into());
                        }
                        placed.insert(r.id.clone());
                        updated += 1;
                        if changed.is_empty() {
                            continue;
                        }
                        row.rev += 1;
                        row.updated_at = self.at;
                        row.updated_by = actor.clone();
                        self.save(&row)?;
                        self.revision(&row, "import", &changed)?;
                        rows.push(row);
                    }
                    None => {
                        if store::get_any(self.tx, &r.id)
                            .map_err(crate::pipeline::db_err)?
                            .is_some()
                        {
                            return Err(invalid("taken"));
                        }
                        let ord = if r.parent.is_none() {
                            self.next_ord(tree.as_deref(), None)?
                        } else {
                            crate::order_key::of_position(r.pos)
                        };
                        let row = Row {
                            id: r.id.clone(),
                            kind: r.kind.clone(),
                            plugin_version: version,
                            tree,
                            parent_id: r.parent.clone(),
                            ord,
                            name: r.name.clone(),
                            description: r.description.clone(),
                            tags: r.tags.clone(),
                            body: r.body.clone(),
                            origin: if plan.starter_of.is_some() { ORIGIN_STARTER.into() } else { ORIGIN_COPY.into() },
                            origin_ref: Some(plan.starter_of.clone().unwrap_or_else(|| pkg.root.clone())),
                            state: "ok".into(),
                            rev: 1,
                            created_at: self.at,
                            created_by: actor.clone(),
                            updated_at: self.at,
                            updated_by: actor.clone(),
                            deleted_at: None,
                            default_env: None,
                            unit_root: self.unit_root_of(&r.kind),
                        };
                        self.insert(&row)?;
                        self.revision(&row, "import", &["*".to_string()])?;
                        placed.insert(r.id.clone());
                        created += 1;
                        rows.push(row);
                    }
                }
            }
            if rest.len() == before_len {
                return Err(invalid("badPackage"));
            }
            pending = rest;
        }
        // References and the files it uses, once every row is in. D825: what the package says each reference points to
        // is kept (and synced), replacing what an earlier printing said; then every row's references are worked out from
        // it (D823) — the rows whose text did not change too, as the new printing may point them elsewhere.
        self.keep_links(&pkg.root, &pkg.resources, &pkg.targets, &old)?;
        if plan.guess && crate::pack_links::has_root(self.tx, &pkg.root).map_err(crate::pipeline::db_err)? {
            self.link_guess(&pkg.root, true)?;
        }
        let fresh: HashSet<&str> = rows.iter().map(|r| r.id.as_str()).collect();
        for r in &pkg.resources {
            if fresh.contains(r.id.as_str()) {
                continue;
            }
            if let Some(row) = store::get_any(self.tx, &r.id).map_err(crate::pipeline::db_err)? {
                self.refs_after(&row, None)?;
            }
        }
        for row in &rows {
            self.refs_after(row, None)?;
            self.connect_name(row)?;
        }
        // What the new printing no longer holds goes (into the trash, as a deletion would).
        let keep: HashSet<&str> = pkg.resources.iter().map(|r| r.id.as_str()).collect();
        let mut removed = 0u32;
        for (id, r) in &old {
            if keep.contains(id.as_str()) || r.deleted_at.is_some() {
                continue;
            }
            let mut row = r.clone();
            row.deleted_at = Some(self.at);
            row.rev += 1;
            row.updated_at = self.at;
            row.updated_by = actor.clone();
            self.save(&row)?;
            self.revision(&row, "delete", &["deleted".to_string()])?;
            removed += 1;
        }
        let ids: Vec<&str> = pkg.resources.iter().map(|r| r.id.as_str()).collect();
        self.tx
            .execute(
                "DELETE FROM sealed WHERE resource_id IN (SELECT value FROM json_each(?1))",
                [serde_json::to_string(&ids).unwrap_or_default()],
            )
            .map_err(crate::pipeline::db_err)?;
        for s in &pkg.sealed {
            self.aux_of(&s.resource, "sealed", json!({ "field": s.field, "salt": s.salt, "hashes": s.hashes }))?;
            self.tx
                .execute(
                    "INSERT INTO sealed (resource_id, field, salt, hashes) VALUES (?1, ?2, ?3, ?4) ON CONFLICT(resource_id, field) DO UPDATE SET salt = excluded.salt, hashes = excluded.hashes",
                    params![s.resource, s.field, s.salt, serde_json::to_string(&s.hashes).unwrap_or_default()],
                )
                .map_err(crate::pipeline::db_err)?;
        }
        // A starter is the reader's own: no copy to follow.
        if plan.starter_of.is_none() { self.tx
            .execute(
                "INSERT INTO copies (root_id, publisher, publisher_name, title, edition, printing, variant, published_at, imported_at, publisher_key) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10)
                 ON CONFLICT(root_id) DO UPDATE SET publisher_name = excluded.publisher_name, title = excluded.title, edition = excluded.edition,
                 printing = excluded.printing, variant = excluded.variant, published_at = excluded.published_at, imported_at = excluded.imported_at,
                 publisher_key = COALESCE(excluded.publisher_key, copies.publisher_key)",
                params![pkg.root, pkg.publisher, pkg.publisher_name, pkg.title, pkg.edition, pkg.printing, pkg.variant, pkg.published_at, self.at, pkg.publisher_key],
            )
            .map_err(crate::pipeline::db_err)?;
            self.aux_of(&pkg.root, "copy", json!({
                "root": pkg.root, "publisher": pkg.publisher, "publisherName": pkg.publisher_name, "title": pkg.title, "edition": pkg.edition,
                "printing": pkg.printing, "variant": pkg.variant, "publishedAt": pkg.published_at, "publisherKey": pkg.publisher_key,
            }))?;
        }
        self.audit("package.import", &pkg.root, &json!({ "title": pkg.title, "edition": pkg.edition, "printing": pkg.printing, "variant": pkg.variant, "created": created, "updated": updated, "removed": removed }))?;
        Ok(Outcome {
            id: Some(pkg.root.clone()),
            changed: true,
            rows,
            report: json!({ "created": created, "updated": updated, "removed": removed }),
            ..Default::default()
        })
    }
}

/// A package file on disk, read and checked.
pub fn read_package_path(path: &str) -> KResult<ReadPackage> {
    let meta = std::fs::metadata(path).map_err(|_| not_found("file"))?;
    if !meta.is_file() || meta.len() > MAX_PACKAGE_BYTES {
        return Err(invalid("badPackage"));
    }
    read_package(&std::fs::read(path).map_err(|_| not_found("file"))?)
}

/// Whether a signing's carried card says its root was once `old_key`'s (a chain of key changes, 身-14), the chain
/// counting as `counts` says (D811: signed by the later root keys pinned for the old root, not only retired locks).
fn rotated_from(s: &onedesk_formats::Signing, old_key: &str, counts: impl Fn(&onedesk_formats::card2::Person, &str) -> bool) -> bool {
    let onedesk_formats::Signing::Valid { by: Some(b), .. } = s else { return false };
    let Some(old) = crate::identity::fingerprint(old_key) else { return false };
    let card = if b.org.is_some() { b.org_card.as_ref() } else { b.card.as_ref() };
    card.and_then(|c| onedesk_formats::card2::Person::open(c).ok()).is_some_and(|p| p.relation(&old) == onedesk_formats::card2::Relation::Rotated && counts(&p, &old))
}
