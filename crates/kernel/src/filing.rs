//! Stage 6 §8.3 (共-10, 网-2, D574): `host.letters.file` — what a plugin fetched from another system (a monthly report,
//! a statement, a bill) put into the user's register of letters received, as a filing: a letter that nobody signed,
//! the reader's own, saying where it came from (`source`), with each thing filed below it as a read-only copy and its
//! files (the originals as the other system gave them) kept as stored files. Filing again with the same `source.ref`
//! refreshes it: the copies take the new content, the old stays in their history.
//!
//! The kernel knows no system and no slip: the register is a resource of a kind that takes letters; the filing and
//! each page are of the kinds its plugin marks `filed: "letter"` / `filed: "page"`; the files go into the page kind's
//! attachment field that takes documents. Values a run showed as “not kept” (D563) are refused.

use std::collections::{BTreeMap, HashMap};

use onedesk_protocol::*;
use rusqlite::{params, OptionalExtension};
use serde_json::{json, Map, Value};

use crate::kernel::Inner;
use crate::letters::{letter_by_resource, LetterRow, MAX_PAGES};
use crate::manifest::{DeclType, Plugin};
use crate::pipeline::{db_err, Actor, Command, Outcome, Tx};
use crate::sandbox::CallInfo;
use crate::store::{self, Row, ORIGIN_COPY};
use crate::util::*;

/// Longest subject, page name, system name or reference.
const MAX_SHORT: usize = 200;
/// Most files one page carries.
const MAX_FILES: usize = 20;
/// Shortest text that counts when looking for “not kept” values (shorter ones are everywhere: dates' parts, units).
const MIN_NOT_KEPT: usize = 6;

/// Everything of one filing, written in one transaction.
#[derive(Debug, Clone)]
pub struct FilePlan {
    /// The register it goes under (a new filing only).
    pub register: String,
    /// The filing's resource: new, or the one refreshed.
    pub root: String,
    pub refresh: bool,
    pub root_kind: String,
    pub page_kind: String,
    pub versions: (Option<String>, Option<String>),
    pub subject: String,
    pub source: Value,
    /// (name, body) of each page, in order.
    pub pages: Vec<(String, BTreeMap<String, Value>)>,
    pub blobs: Vec<BlobInfo>,
}

fn short(v: Option<&Value>, what: &str, required: bool) -> KResult<String> {
    match v {
        None | Some(Value::Null) if !required => Ok(String::new()),
        Some(Value::String(s)) if s.chars().count() <= MAX_SHORT && (!required || !s.trim().is_empty()) => Ok(s.trim().to_string()),
        _ => Err(invalid_params(what.to_string())),
    }
}

/// Every text value in a value (not the keys), for comparing with what was not to be kept.
fn texts<'a>(v: &'a Value, out: &mut Vec<&'a str>) {
    match v {
        Value::String(s) => out.push(s),
        Value::Array(a) => a.iter().for_each(|x| texts(x, out)),
        Value::Object(o) => o.values().for_each(|x| texts(x, out)),
        _ => {}
    }
}

/// Whether anything of `given` is a value a run showed as “not kept”: the same text, or one holding the other.
pub fn holds_not_kept(given: &Value, held: &[Value]) -> bool {
    let mut mine = Vec::new();
    texts(given, &mut mine);
    let mine: Vec<&str> = mine.into_iter().map(str::trim).filter(|s| s.chars().count() >= MIN_NOT_KEPT).collect();
    let mut theirs = Vec::new();
    for h in held {
        texts(h, &mut theirs);
    }
    // The shapes of an output (`type`, column keys, labels) are not values: only the long texts count.
    let theirs: Vec<&str> = theirs.into_iter().map(str::trim).filter(|s| s.chars().count() >= MIN_NOT_KEPT).collect();
    mine.iter().any(|m| theirs.iter().any(|t| t == m || t.contains(m) || m.contains(t)))
}

impl Inner {
    /// `host.letters.file(filing)` → `{ letter, refreshed }`.
    pub(crate) async fn host_letters_file(&self, plugin: &'static Plugin, info: &CallInfo, args: &Value) -> KResult<Value> {
        if !plugin.manifest.requires.letters.file {
            return Err(denied("notRequested"));
        }
        // Only in a run: the user asked for it (not while drawing a page, not in an event).
        if info.pure || info.event || info.run_id.is_none() {
            return Err(denied("notInRun"));
        }
        let o = args.get(0).and_then(Value::as_object).ok_or_else(|| invalid_params("filing must be an object"))?;
        let subject = short(o.get("subject"), "subject", true)?;
        let src = o.get("source").and_then(Value::as_object).ok_or_else(|| invalid_params("source"))?;
        let system = short(src.get("system"), "source.system", false)?;
        let reference = short(src.get("ref"), "source.ref", false)?;
        let fetched = match src.get("fetchedAt") {
            None | Some(Value::Null) => now_ms(),
            Some(v) => v.as_i64().filter(|t| *t > 0).ok_or_else(|| invalid_params("source.fetchedAt"))?,
        };
        let pages_in = o.get("pages").and_then(Value::as_array).filter(|p| !p.is_empty() && p.len() <= MAX_PAGES).ok_or_else(|| invalid_params("pages"))?;

        // D563: what a run showed as “not kept” does not go in.
        let held: Vec<Value> = self.ephemeral.lock().unwrap().iter().map(|(_, v)| v.clone()).collect();
        if holds_not_kept(&Value::Object(o.clone()), &held) {
            return Err(denied("notKept"));
        }

        // The register, and the kinds its plugin files as.
        let register = self.filing_register(o.get("register").and_then(Value::as_str))?;
        let (owner, _) = crate::manifest::Registry::split(&register.kind).ok_or_else(|| invalid("noInbox"))?;
        let owner = self.registry.plugin(owner).ok_or_else(|| invalid("noInbox"))?;
        let kind_of = |f: &str| owner.manifest.contributes.kinds.iter().find(|k| k.filed.as_deref() == Some(f));
        let (Some(lk), Some(pk)) = (kind_of("letter"), kind_of("page")) else { return Err(invalid("noFiling")) };
        let (root_kind, page_kind) = (owner.full(&lk.id), owner.full(&pk.id));
        let files_field = pk.fields.iter().find(|(_, f)| f.ty == DeclType::Attachment && f.accept.iter().any(|a| a == "file")).map(|(n, _)| n.clone());

        // The pages, their files stored.
        let held_files: Vec<String> = self.held_files.lock().unwrap().iter().map(|(_, b)| crate::blobs::hash(b)).collect();
        let mut pages = Vec::new();
        let mut blobs = Vec::new();
        for p in pages_in {
            let name = short(p.get("name"), "pages.name", true)?;
            let mut body = match p.get("body") {
                None | Some(Value::Null) => Map::new(),
                Some(Value::Object(b)) => b.clone(),
                _ => return Err(invalid_params("pages.body")),
            };
            let files = match p.get("files") {
                None | Some(Value::Null) => vec![],
                Some(Value::Array(f)) if f.len() <= MAX_FILES => f.clone(),
                _ => return Err(invalid_params("pages.files")),
            };
            if !files.is_empty() {
                let field = files_field.clone().ok_or_else(|| invalid("noFiling"))?;
                let mut kept = Vec::new();
                for f in &files {
                    let given = short(f.get("name"), "files.name", false)?;
                    let (info, name) = if let Some(b) = f.get("blob").and_then(Value::as_str) {
                        let info = self.read(|c| crate::blobs::info(c, b))?.filter(|i| !i.r#type.is_empty()).ok_or_else(|| not_found("blob"))?;
                        (info, given)
                    } else {
                        let raw = f.get("path").and_then(Value::as_str).ok_or_else(|| invalid_params("files: give path or blob"))?;
                        let (grants, abs) = self.transfer_end(plugin, raw)?;
                        let real = crate::files::resolve(&grants, &abs)?;
                        let meta = std::fs::metadata(&real).map_err(|_| not_found("file"))?;
                        if meta.len() as usize > crate::blobs::MAX_BYTES {
                            return Err(err_p(ErrorCode::Invalid, &[("reason", "tooLarge"), ("max", &crate::blobs::MAX_BYTES.to_string())]));
                        }
                        let bytes = std::fs::read(&real).map_err(|_| not_found("file"))?;
                        let own = real.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                        let name = if given.is_empty() { own } else { given };
                        (crate::blobs::prepare_named(&self.ws.dir, &bytes, Some(&name))?, name)
                    };
                    // A “not kept” file output (D567) does not go in either.
                    if held_files.contains(&info.blob) {
                        return Err(denied("notKept"));
                    }
                    let mut a = json!({ "blob": info.blob, "type": info.r#type, "size": info.size });
                    if !name.is_empty() {
                        a["name"] = json!(name);
                    }
                    kept.push(a);
                    blobs.push(info);
                }
                body.insert(field, Value::Array(kept));
            }
            pages.push((name, body.into_iter().collect::<BTreeMap<_, _>>()));
        }

        let by = plugin.id.clone();
        let source = json!({ "system": system, "by": by, "fetchedAt": fetched, "ref": (!reference.is_empty()).then_some(reference.clone()) });
        // The same thing filed before (by the same plugin, from the same system, with the same reference): refreshed.
        let before: Option<String> = if reference.is_empty() {
            None
        } else {
            self.read(|c| {
                c.query_row(
                    "SELECT resource_id FROM letters WHERE dir = 'in' AND json_extract(extra_json, '$.source.by') = ?1
                       AND json_extract(extra_json, '$.source.system') = ?2 AND json_extract(extra_json, '$.source.ref') = ?3
                       AND resource_id IN (SELECT id FROM resources WHERE deleted_at IS NULL) LIMIT 1",
                    params![by, system, reference],
                    |r| r.get(0),
                )
                .optional()
            })?
        };
        let version = |k: &str| self.registry.kind(k).map(|(p, _)| p.version.clone());
        let plan = FilePlan {
            register: register.id.clone(),
            refresh: before.is_some(),
            root: before.unwrap_or_else(new_id),
            versions: (version(&root_kind), version(&page_kind)),
            root_kind,
            page_kind,
            subject,
            source,
            pages,
            blobs,
        };
        let refreshed = plan.refresh;
        let root = plan.root.clone();
        let reg_kind = register.kind.clone();
        self.execute(Actor::User, Command::FileLetter(Box::new(plan))).await?;
        // The register's plugin hears of it as of a letter received (its rules file it, §7.4).
        if !refreshed {
            if let Some((pid, _)) = crate::manifest::Registry::split(&reg_kind) {
                self.deliver(pid, crate::letters::EVENT_RECEIVED, json!({ "letter": root, "parent": register.id, "filed": true }));
            }
        }
        Ok(json!({ "letter": root, "refreshed": refreshed }))
    }

    /// Where a filing goes: the register named (it must take letters), else the only one, else the oldest.
    pub(crate) fn filing_register(&self, named: Option<&str>) -> KResult<Row> {
        let mut regs: Vec<Row> = Vec::new();
        for p in self.registry.plugins() {
            if !self.plugin_enabled(&p.id) {
                continue;
            }
            for k in p.manifest.contributes.kinds.iter().filter(|k| k.letters == crate::manifest::LetterPlace::Any) {
                regs.extend(self.read(|c| store::of_kind(c, &p.full(&k.id)))?);
            }
        }
        if let Some(id) = named {
            return regs.into_iter().find(|r| r.id == id).ok_or_else(|| invalid("noInbox"));
        }
        regs.sort_by(|a, b| a.created_at.cmp(&b.created_at).then_with(|| a.id.cmp(&b.id)));
        regs.into_iter().next().ok_or_else(|| invalid("noInbox"))
    }
}

impl Tx<'_> {
    /// A filing written: new (its root under the register, its pages as copies, its row in `letters`), or refreshed
    /// (the copies take the new content; the old is in their history; pages beyond the new ones go to the bin).
    pub(crate) fn file_letter(&mut self, plan: FilePlan) -> KResult<Outcome> {
        for b in &plan.blobs {
            self.tx
                .execute(
                    "INSERT INTO blobs (hash, type, size, width, height, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6) ON CONFLICT(hash) DO UPDATE SET type = excluded.type WHERE blobs.type = ''",
                    params![b.blob, b.r#type, b.size as i64, b.width, b.height, self.at],
                )
                .map_err(db_err)?;
        }
        let actor = self.actor.as_text();
        let mut rows_out = Vec::new();
        let old_pages: Vec<Row> = if plan.refresh {
            // Its pages, wherever they were filed since (§7.4): copies whose root is this filing; in the order filed.
            let mut st = self
                .tx
                .prepare(&format!("SELECT {} FROM resources WHERE origin = ?1 AND origin_ref = ?2 AND kind = ?3 AND deleted_at IS NULL", store::COLUMNS))
                .map_err(db_err)?;
            let mut kids: Vec<Row> = st.query_map(params![ORIGIN_COPY, plan.root, plan.page_kind], store::from_row).map_err(db_err)?.collect::<Result<_, _>>().map_err(db_err)?;
            drop(st);
            kids.sort_by(|a, b| a.created_at.cmp(&b.created_at).then_with(|| a.ord.cmp(&b.ord)).then_with(|| a.id.cmp(&b.id)));
            kids
        } else {
            let tree = self.rules.get(&plan.root_kind).and_then(|k| k.tree.clone()).or(Some(store::TREE_RESOURCES.to_string()));
            let ord = self.next_ord(tree.as_deref(), Some(&plan.register))?;
            let row = Row {
                id: plan.root.clone(),
                kind: plan.root_kind.clone(),
                plugin_version: plan.versions.0.clone(),
                tree,
                parent_id: Some(plan.register.clone()),
                ord,
                name: plan.subject.clone(),
                description: String::new(),
                tags: vec![],
                body: BTreeMap::new(),
                origin: "original".into(),
                origin_ref: None,
                state: "ok".into(),
                rev: 1,
                created_at: self.at,
                created_by: actor.clone(),
                updated_at: self.at,
                updated_by: actor.clone(),
                deleted_at: None,
                default_env: None,
                unit_root: self.unit_root_of(&plan.root_kind),
            };
            self.insert(&row)?;
            self.revision(&row, "file", &["*".to_string()])?;
            rows_out.push(row);
            vec![]
        };
        let mut page_ids = HashMap::new();
        for (i, (name, body)) in plan.pages.iter().enumerate() {
            if let Some(old) = old_pages.get(i) {
                let mut row = old.clone();
                if row.name == *name && row.body == *body {
                    page_ids.insert(row.id.clone(), row.id.clone());
                    continue;
                }
                row.name = name.clone();
                row.body = body.clone();
                row.rev += 1;
                row.updated_at = self.at;
                row.updated_by = actor.clone();
                row.plugin_version = plan.versions.1.clone();
                self.save(&row)?;
                self.revision(&row, "refresh", &["name".to_string(), "body".to_string()])?;
                self.refs_after(&row, None)?;
                page_ids.insert(row.id.clone(), row.id.clone());
                rows_out.push(row);
                continue;
            }
            let tree = self.rules.get(&plan.page_kind).and_then(|k| k.tree.clone()).or(Some(store::TREE_RESOURCES.to_string()));
            let row = Row {
                id: new_id(),
                kind: plan.page_kind.clone(),
                plugin_version: plan.versions.1.clone(),
                tree,
                parent_id: Some(plan.root.clone()),
                ord: crate::order_key::of_position(i as i64),
                name: name.clone(),
                description: String::new(),
                tags: vec![],
                body: body.clone(),
                origin: ORIGIN_COPY.into(),
                origin_ref: Some(plan.root.clone()),
                state: "ok".into(),
                rev: 1,
                created_at: self.at,
                created_by: actor.clone(),
                updated_at: self.at,
                updated_by: actor.clone(),
                deleted_at: None,
                default_env: None,
                unit_root: self.unit_root_of(&plan.page_kind),
            };
            self.insert(&row)?;
            self.revision(&row, "file", &["*".to_string()])?;
            self.refs_after(&row, None)?;
            page_ids.insert(row.id.clone(), row.id.clone());
            rows_out.push(row);
        }
        for old in old_pages.iter().skip(plan.pages.len()) {
            let mut row = old.clone();
            row.deleted_at = Some(self.at);
            row.rev += 1;
            row.updated_at = self.at;
            row.updated_by = actor.clone();
            self.save(&row)?;
            self.revision(&row, "delete", &[])?;
            rows_out.push(row);
        }
        let tasks: Vec<Value> = page_ids.keys().map(|p| json!({ "page": p, "task": "keep" })).collect();
        let extra = json!({ "source": plan.source, "filed": true }).to_string();
        let id = match self.tx.query_row("SELECT id FROM letters WHERE resource_id = ?1 AND dir = 'in'", [&plan.root], |r| r.get::<_, String>(0)).optional().map_err(db_err)? {
            Some(id) => {
                self.tx
                    .execute(
                        "UPDATE letters SET subject = ?2, tasks_json = ?3, pages_json = ?4, at = ?5, extra_json = ?6 WHERE id = ?1 AND dir = 'in'",
                        params![id, plan.subject, json!(tasks).to_string(), json!(page_ids).to_string(), self.at, extra],
                    )
                    .map_err(db_err)?;
                id
            }
            None => {
                let id = new_id();
                self.tx
                    .execute(
                        "INSERT INTO letters (id, dir, resource_id, peer_key, peer_name, subject, comment, due, to_json, tasks_json, pages_json, at, extra_json)
                         VALUES (?1, 'in', ?2, NULL, ?3, ?4, '', NULL, '[]', ?5, ?6, ?7, ?8)",
                        params![id, plan.root, plan.source["system"].as_str().unwrap_or_default(), plan.subject, json!(tasks).to_string(), json!(page_ids).to_string(), self.at, extra],
                    )
                    .map_err(db_err)?;
                id
            }
        };
        let l = letter_by_resource(self.tx, &plan.root).map_err(db_err)?.unwrap_or(LetterRow {
            id: id.clone(),
            dir: "in".into(),
            resource_id: plan.root.clone(),
            peer_key: None,
            peer_name: String::new(),
            subject: plan.subject.clone(),
            comment: String::new(),
            due: None,
            to: vec![],
            tasks: tasks.clone(),
            pages: page_ids.clone(),
            at: self.at,
        });
        let mut aux = crate::letters::letter_json(&l);
        aux["source"] = plan.source.clone();
        aux["filed"] = json!(true);
        self.aux_of(&plan.root, "letter", aux)?;
        self.audit(if plan.refresh { "letter.refresh" } else { "letter.file" }, &plan.root, &json!({ "letter": id, "by": plan.source["by"], "system": plan.source["system"], "pages": plan.pages.len() }))?;
        Ok(Outcome { id: Some(plan.root.clone()), changed: true, rows: rows_out, ..Default::default() })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn not_kept_values_are_found_in_what_is_filed() {
        let held = vec![json!({ "type": "table", "columns": [{ "key": "name", "label": "Name" }], "rows": [["Zhang Wei 13800138000"], ["ok"]] })];
        assert!(holds_not_kept(&json!({ "pages": [{ "body": { "who": "Zhang Wei 13800138000" } }] }), &held));
        // A part of a held value, or a value holding it.
        assert!(holds_not_kept(&json!({ "note": "call Zhang Wei 13800138000 first" }), &held));
        assert!(holds_not_kept(&json!({ "who": "Zhang Wei 13800138000" }), &[json!({ "type": "text", "text": "phone Zhang Wei 13800138000 (personal)" })]));
        // Short words and the output's shape are not values.
        assert!(!holds_not_kept(&json!({ "subject": "Monthly report", "name": "ok", "type": "table" }), &held));
    }
}
