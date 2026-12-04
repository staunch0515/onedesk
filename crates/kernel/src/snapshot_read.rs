//! Stage 6 §12.4 (D583): `host.resources.snapshot(root, { offset?, limit? })` — the raw rows of one subtree the user
//! chose, read in pages: what a plugin needs to write a readable copy elsewhere (a folder, a git repository).
//!
//! Only the subtree the calling resource's own `ref` field names (the user picked it on that page, as a folder is
//! granted); only in a run (the user acted); read only. Never carried: withheld fields (D487 §21), values shown as not
//! to be kept (D563), read-only copies of other people's work (their publisher has not said they may be passed on).
//! What is left out is said in `left`.

use onedesk_protocol::*;
use serde_json::{json, Value};

use crate::filing::holds_not_kept;
use crate::kernel::Inner;
use crate::manifest::{DeclType, Plugin};
use crate::sandbox::CallInfo;
use crate::store::{self, ORIGIN_COPY};
use crate::util::*;

/// Most rows one subtree may have to be read this way.
pub const MAX_SNAPSHOT_ROWS: usize = 20_000;
/// Rows a page gives when the call does not say.
pub const SNAPSHOT_PAGE: usize = 200;
/// Most rows one page may give.
pub const MAX_SNAPSHOT_PAGE: usize = 500;

impl Inner {
    pub(crate) fn host_snapshot(&self, plugin: &'static Plugin, info: &CallInfo, args: &Value) -> KResult<Value> {
        if info.event || info.pure || info.ai || info.run_id.is_none() {
            return Err(denied("notInRun"));
        }
        if !plugin.manifest.requires.snapshot {
            return Err(denied("notRequested"));
        }
        let root_id = args.get(0).and_then(Value::as_str).ok_or_else(|| invalid_params("root must be a string"))?;
        let o = args.get(1).cloned().unwrap_or(Value::Null);
        let offset = o.get("offset").and_then(Value::as_u64).unwrap_or(0) as usize;
        let limit = o.get("limit").and_then(Value::as_u64).map(|n| n as usize).unwrap_or(SNAPSHOT_PAGE);
        if limit == 0 || limit > MAX_SNAPSHOT_PAGE {
            return Err(invalid_params("limit: 1 to 500"));
        }
        // The root is the one the user chose in a reference field of the resource being run.
        if !self.chosen_by(info.resource_id.as_deref(), root_id)? {
            return Err(denied("notChosen"));
        }
        let root = self.read(|c| store::get(c, root_id))?.ok_or_else(|| not_found("resource"))?;
        if root.origin == ORIGIN_COPY {
            return Err(denied("readOnlyCopy"));
        }
        let rows = self.snapshot_rows(&root)?;
        if rows.len() > MAX_SNAPSHOT_ROWS {
            return Err(err_p(ErrorCode::Invalid, &[("reason", "tooLarge"), ("max", &MAX_SNAPSHOT_ROWS.to_string())]));
        }
        let total = rows.len();
        let held: Vec<Value> = self.ephemeral.lock().unwrap().iter().map(|(_, v)| v.clone()).collect();
        let mut out = Vec::new();
        let mut left = Vec::new();
        for mut r in rows.into_iter().skip(offset).take(limit) {
            let origin = self.read(|c| store::get(c, &r.id))?.map(|x| x.origin).unwrap_or_default();
            if origin == ORIGIN_COPY {
                left.push(json!({ "id": r.id, "name": r.name, "reason": "copy" }));
                continue;
            }
            if let Some((_, decl)) = self.registry.kind(&r.kind) {
                for (k, f) in &decl.fields {
                    if f.withheld && r.body.remove(k).is_some() {
                        left.push(json!({ "id": r.id, "field": k, "reason": "withheld" }));
                    }
                }
            }
            if !held.is_empty() {
                let gone: Vec<String> = r.body.iter().filter(|(_, v)| holds_not_kept(v, &held)).map(|(k, _)| k.clone()).collect();
                for k in gone {
                    r.body.remove(&k);
                    left.push(json!({ "id": r.id, "field": k, "reason": "notKept" }));
                }
                if holds_not_kept(&Value::String(r.description.clone()), &held) {
                    r.description.clear();
                    left.push(json!({ "id": r.id, "field": "description", "reason": "notKept" }));
                }
                if holds_not_kept(&Value::String(r.name.clone()), &held) {
                    r.name.clear();
                    left.push(json!({ "id": r.id, "field": "name", "reason": "notKept" }));
                }
            }
            out.push(serde_json::to_value(&r).unwrap_or(Value::Null));
        }
        let next = (offset + limit < total).then_some(offset + limit);
        Ok(json!({ "rows": out, "total": total, "next": next, "left": left }))
    }

    /// Whether `root` is what a single-reference field of `resource` (its saved body) points at.
    fn chosen_by(&self, resource: Option<&str>, root: &str) -> KResult<bool> {
        let Some(id) = resource else { return Ok(false) };
        let Some(row) = self.read(|c| store::get(c, id))? else { return Ok(false) };
        let Some((_, decl)) = self.registry.kind(&row.kind) else { return Ok(false) };
        Ok(decl
            .fields
            .iter()
            .filter(|(_, f)| f.ty == DeclType::Ref)
            .any(|(k, _)| row.body.get(k).and_then(crate::refs::ref_id) == Some(root)))
    }
}
