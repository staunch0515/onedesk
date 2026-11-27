//! Writing help (AI assist): which plugin provides it, and what that plugin alone may read of
//! the page it helps with — the fields of a page, what its embeds show, a resource's latest result.
//! The kernel knows no particular plugin here: the provider is whoever implements the interface.

use serde_json::{json, Value};

use crate::kernel::Inner;
use crate::manifest::Plugin;
use crate::pipeline::Command;
use crate::result_actions::usable_result;
use crate::sandbox::CallInfo;
use crate::store;
use crate::util::*;

/// D479: the command of the writing-help provider that opens the conversation about a page.
pub const ASSIST_COMMAND: &str = "openChat";

/// D481: embeds read for the writing help in one field.
const MAX_EMBEDS_READ: usize = 50;

/// D479: rows of a result `runs.latest` hands over.
const LATEST_ROWS: usize = 1000;

impl Inner {
    /// D462/D479: the plugin offering writing help: enabled, implements `ASSIST_INTERFACE` without a
    /// connection kind, with the command `openChat` (the first by id when several do).
    pub(crate) fn assist_plugin(&self) -> Option<&'static Plugin> {
        let iface = onedesk_protocol::ASSIST_INTERFACE;
        self.implementers(iface).into_iter().find(|p| p.manifest.implements[iface].kind.is_none() && p.command(ASSIST_COMMAND).is_some())
    }

    pub fn assist_provider(&self) -> onedesk_protocol::AssistProvider {
        match self.assist_plugin() {
            Some(p) => onedesk_protocol::AssistProvider {
                available: true,
                plugin: Some(p.id.clone()),
                label: Some(p.label(&p.manifest.name)),
                command: Some(p.full(ASSIST_COMMAND)),
            },
            None => onedesk_protocol::AssistProvider { available: false, plugin: None, label: None, command: None },
        }
    }

    /// D479: what the writing-help provider (only it) may read of a page it helps with: a resource the user
    /// let AI see, or a new page (`new:<kind>`, nothing saved yet). Returns
    /// `{ target, name, description, kind, kindLabel, fields: [{ name, label, kind, language, hint, format,
    /// value, editable }] }` — bound fields that are not parameters and not secrets.
    pub(crate) async fn host_pages_fields(&self, p: &'static Plugin, info: &CallInfo, args: &Value) -> KResult<Value> {
        self.assist_reader(p)?;
        let target = args.get(0).and_then(Value::as_str).ok_or_else(|| invalid_params("target must be a string"))?.to_string();
        let env_id = match args.get(1) {
            Some(Value::String(e)) => Some(e.clone()),
            _ => info.env_id.clone(),
        };
        let (name, description) = match crate::pages::parse_target(&target) {
            crate::pages::Target::Resource(id) => {
                let row = self.live_row(&id)?;
                self.ai_readable(&id)?;
                (row.name, row.description)
            }
            crate::pages::Target::New { .. } => (String::new(), String::new()),
            _ => return Err(invalid("badTarget")),
        };
        let shown = self.resolve(&target, onedesk_protocol::PageContext { env_id: env_id.clone(), ..Default::default() }, None).await?;
        let editable = self.editable_fields(&target, env_id.clone(), None).await?;
        let secret = |f: &onedesk_protocol::ViewField| f.kind == onedesk_protocol::FieldKind::Secret;
        let source = match crate::pages::parse_target(&target) {
            crate::pages::Target::Resource(id) => Some(id),
            _ => None,
        };
        let mut fields: Vec<Value> = shown
            .view
            .iter()
            .filter_map(|n| match n {
                onedesk_protocol::ViewNode::Form { fields, .. } | onedesk_protocol::ViewNode::Flow { fields, .. } => Some(fields),
                _ => None,
            })
            .flatten()
            .filter(|f| f.bind.is_some() && f.param != Some(true) && !secret(f))
            .map(|f| {
                let bind = f.bind.clone().unwrap_or_default();
                json!({
                    "name": bind,
                    "label": f.label,
                    "kind": f.kind,
                    "language": f.language,
                    "hint": f.assist.as_ref().and_then(|a| a.hint.clone()).or_else(|| f.hint.clone()),
                    "format": f.assist.as_ref().and_then(|a| a.format.clone()),
                    "value": shown.values.get(&bind).cloned().unwrap_or(Value::Null),
                    "editable": editable.iter().any(|e| e.bind.as_deref() == Some(bind.as_str())),
                })
            })
            .collect();
        // D481: what the `![[…]]` lines of a field show, beside the text as written (which an edit keeps).
        if let Some(src) = &source {
            for f in fields.iter_mut() {
                let Some(text) = f["value"].as_str().map(String::from) else { continue };
                let embeds = self.embedded_texts(src, &text, env_id.clone()).await;
                if !embeds.is_empty() {
                    f["embeds"] = Value::Array(embeds);
                }
            }
        }
        Ok(json!({ "target": target, "name": name, "description": description, "kindLabel": shown.kind_label, "title": shown.title, "fields": fields }))
    }

    /// D481: for every line of `text` that is only `![[name#section]]` (outside fenced code), what that embed shows as
    /// text — `{ mark, name, section?, text }` — when its target exists and the user let AI see it. One level: marks
    /// inside an embedded text stay as they are. At most `MAX_EMBEDS_READ` of them.
    pub(crate) async fn embedded_texts(&self, source: &str, text: &str, env: Option<String>) -> Vec<Value> {
        let Ok(rows) = self.read(|c| crate::refs::rows_of(c, source)) else { return vec![] };
        let mut out = Vec::new();
        let mut fence = false;
        for line in text.lines() {
            let t = line.trim();
            if t.starts_with("```") || t.starts_with("~~~") {
                fence = !fence;
            }
            if fence || !t.starts_with("![[") || !t.ends_with("]]") || out.len() >= MAX_EMBEDS_READ {
                continue;
            }
            let inner = &t[3..t.len() - 2];
            if inner.is_empty() || inner.contains("[[") || inner.contains("]]") {
                continue;
            }
            let Some(target) = rows.iter().find(|r| r.text == inner).and_then(|r| r.target.clone()) else { continue };
            if !self.read(|c| store::is_ai_visible(c, &target)).unwrap_or(false) {
                continue;
            }
            let section = crate::refs::parse(inner).section;
            let p = onedesk_protocol::ResourceEmbedParams { id: target, section: section.clone(), env_id: env.clone(), locale: None, args: None, params: None, inline: None, within: Some(source.to_string()) };
            let Ok(e) = self.resource_embed(p).await else { continue };
            let body: Vec<String> = e
                .view
                .unwrap_or_default()
                .into_iter()
                .filter_map(|n| match n {
                    onedesk_protocol::ViewNode::Text { text, .. } => Some(text),
                    _ => None,
                })
                .collect();
            let body = if body.is_empty() { e.description.unwrap_or_default() } else { body.join("\n\n") };
            out.push(json!({ "mark": t, "name": e.name, "section": section, "text": body }));
        }
        out
    }

    /// D479: the result of the last successful run of a resource the user let AI see — in `envId` when
    /// given (`null`: any environment). `{ runId, output, meta }` like `runs.read`, or `null`.
    pub(crate) async fn host_runs_latest(&self, p: &'static Plugin, info: &CallInfo, args: &Value) -> KResult<Value> {
        self.assist_reader(p)?;
        let id = args.get(0).and_then(Value::as_str).ok_or_else(|| invalid_params("resourceId must be a string"))?.to_string();
        let env = match args.get(1) {
            Some(Value::String(e)) => Some(e.clone()),
            Some(Value::Null) => None,
            _ => info.env_id.clone(),
        };
        self.live_row(&id)?;
        self.ai_readable(&id)?;
        let rows = self.read(|c| store::runs_where(c, "resource_id = ?1 AND status = 'success' AND output IS NOT NULL", &id, 50))?;
        let Some(row) = rows.into_iter().find(|r| usable_result(r).is_some() && (env.is_none() || r.env_id == env)) else { return Ok(Value::Null) };
        let mut output = row.output.clone().unwrap_or(Value::Null);
        if let Some(r) = output.get_mut("rows").and_then(Value::as_array_mut) {
            r.truncate(LATEST_ROWS);
        }
        let meta = json!({ "plugin": row.plugin, "at": row.ended_at, "env": row.env_name, "action": row.action });
        let _ = self.pipeline.execute(p.actor(), Command::Audit { op: "runs.latest".into(), object: row.id.clone(), summary: json!({}) }).await;
        Ok(json!({ "runId": row.id, "output": output, "meta": meta }))
    }

    pub(crate) fn assist_reader(&self, p: &'static Plugin) -> KResult<()> {
        if !p.manifest.requires.resources {
            return Err(denied("notRequested"));
        }
        if self.assist_plugin().map(|x| x.id.as_str()) != Some(p.id.as_str()) {
            return Err(denied("notAssistProvider"));
        }
        Ok(())
    }

    fn ai_readable(&self, id: &str) -> KResult<()> {
        if self.read(|c| store::is_ai_visible(c, id))? {
            Ok(())
        } else {
            Err(denied("notAiVisible"))
        }
    }
}
