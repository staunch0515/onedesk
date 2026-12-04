//! Embeds (`resource.embed`, `resource.embedAct`): what a resource shows where another one
//! embeds it, the checks of that view, and the cache of call results.

use std::collections::HashMap;

use onedesk_protocol::*;
use serde::Deserialize;
use serde_json::{json, Value};

use crate::kernel::Inner;
use crate::store;
use crate::util::*;

/// D481: an embed view, serialized, at most this many bytes.
const MAX_EMBED_BYTES: usize = 512 * 1024;
/// D487 §13 (K-e): the largest `args` an embed may be asked with (serialized).
pub const MAX_EMBED_ARGS: usize = 4 * 1024;
/// D487 §17 (K3): the longest inline answer, and how many results are kept.
pub const MAX_INLINE_TEXT: usize = 200;
pub const EMBED_CACHE_SIZE: usize = 1000;
/// D487 §19 (K11): buttons one embedded view may have.
pub const MAX_EMBED_ACTIONS: usize = 4;

/// D487 §17: results of calls, kept by everything they depend on; the oldest go first.
#[derive(Default)]
pub struct EmbedCache {
    map: HashMap<String, (u64, EmbedResult)>,
    tick: u64,
}

impl EmbedCache {
    pub fn get(&mut self, k: &str) -> Option<EmbedResult> {
        self.tick += 1;
        let t = self.tick;
        self.map.get_mut(k).map(|e| {
            e.0 = t;
            e.1.clone()
        })
    }

    pub fn put(&mut self, k: String, v: EmbedResult) {
        self.tick += 1;
        if self.map.len() >= EMBED_CACHE_SIZE {
            if let Some(old) = self.map.iter().min_by_key(|(_, e)| e.0).map(|(k, _)| k.clone()) {
                self.map.remove(&old);
            }
        }
        self.map.insert(k, (self.tick, v));
    }
}

impl Inner {
    /// D487 §17: `{{name}}` in a parameter value, filled from the environment `env` (as `host.params.get` finds it);
    /// a name that has no value stays as written.
    fn fill_env(&self, env: Option<&str>, value: &str) -> KResult<String> {
        let mut out = String::new();
        let mut rest = value;
        while let Some(i) = rest.find("{{") {
            out.push_str(&rest[..i]);
            let after = &rest[i + 2..];
            match after.find("}}") {
                Some(j) => {
                    let name = &after[..j];
                    let ok = !name.is_empty() && name.chars().count() <= 64 && name.chars().all(|c| c.is_alphanumeric() || matches!(c, '_' | '-' | '.'));
                    let found = if ok { self.resolve_param(ParamsResolveParams { env_id: env.map(String::from), name: name.to_string() }).ok().filter(|r| r.found) } else { None };
                    match found {
                        Some(r) => out.push_str(&r.value),
                        None => out.push_str(&rest[i..i + 2 + j + 2]),
                    }
                    rest = &after[j + 2..];
                }
                None => {
                    out.push_str(&rest[i..]);
                    rest = "";
                }
            }
        }
        out.push_str(rest);
        Ok(out)
    }

    /// D481 `resource.embed`: what `id` shows where another resource embeds it. Its plugin's `embed` (when the kind
    /// declares it and the plugin runs) gives a read-only view — text, table and link nodes only, at most
    /// `MAX_EMBED_BYTES`, in the environment of the tab it is shown on; otherwise only the card's facts come back.
    pub async fn resource_embed(&self, p: ResourceEmbedParams) -> KResult<EmbedResult> {
        // D487 §23 (K6): in a stamped resource, a reference shows what it showed then.
        if let Some(w) = p.within.as_deref() {
            if let Some(frozen) = self.frozen_embed(w, &p)? {
                return Ok(frozen);
            }
        }
        let row = self.visible_row(&p.id)?;
        if row.deleted_at.is_some() || !crate::refs::referenceable(&row) {
            return Err(not_found("resource"));
        }
        let meta = self.row_meta(&row);
        let mut out = EmbedResult {
            id: row.id.clone(),
            name: row.name.clone(),
            icon: meta.icon.clone(),
            kind_label: Some(meta.label.clone()),
            description: (!row.description.is_empty()).then(|| row.description.clone()),
            view: None,
            section_missing: None,
            refs: self.refs_outgoing(&row.id)?,
            path: self.read(|c| store::ancestors(c, &row))?.into_iter().map(|a| a.name).collect(),
            text: None,
            error: None,
            bad_params: None,
            args: None,
            actions: None,
            values: None,
        };
        // D487 §17 (K3): the parameters written after `|`, environment values filled in; given to the kind as `args`.
        let mut call_args: Option<serde_json::Map<String, Value>> = match &p.args {
            Some(Value::Object(m)) => Some(m.clone()),
            _ => None,
        };
        if let Some(raw) = p.params.as_deref().filter(|r| !r.trim().is_empty()) {
            let Some(list) = crate::refs::read_params(raw) else {
                out.bad_params = Some(true);
                return Ok(out);
            };
            let mut shown = std::collections::BTreeMap::new();
            let m = call_args.get_or_insert_with(Default::default);
            for (name, value) in list {
                let v = self.fill_env(p.env_id.as_deref(), &value)?;
                m.insert(name.clone(), Value::String(v.clone()));
                shown.insert(name, v);
            }
            out.args = Some(shown);
        }
        let inline = p.inline == Some(true);
        let Some((plugin, kind)) = self.registry.kind_at(&row.kind, row.plugin_version.as_deref()) else { return Ok(out) };
        if !kind.embed || meta.state != NodeState::Ok || !self.plugin_enabled(&plugin.id) {
            return Ok(out);
        }
        // D487 §17: calls are kept a while (same resource version, section, parameters, environment and language).
        let key = (inline || p.params.is_some()).then(|| {
            let epoch = self.read(|c| c.query_row(
                "SELECT COALESCE(MAX(updated_at), 0) || ':' || COUNT(*) || ':' || COALESCE(MAX(rev), 0) FROM resources WHERE kind IN (?1, ?2)",
                [store::KIND_ENV, store::KIND_CONFIG],
                |r| r.get::<_, String>(0),
            )).unwrap_or_default();
            format!(
                "{}|{}|{:?}|{:?}|{:?}|{:?}|{}|{}|{}|{}",
                row.id, row.rev, row.plugin_version, p.section, p.env_id, p.locale, inline, Value::Object(call_args.clone().unwrap_or_default()), epoch, plugin.version
            )
        });
        if let Some(k) = &key {
            if let Some(hit) = self.embed_cache.lock().unwrap().get(k) {
                return Ok(hit.clone());
            }
        }
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct EmbedOut {
            view: Vec<ViewNode>,
            #[serde(default, rename = "sectionMissing")]
            section_missing: bool,
            /// D487 §19 (K11).
            #[serde(default)]
            actions: Option<Vec<TableRowAction>>,
            #[serde(default)]
            values: Option<std::collections::BTreeMap<String, String>>,
        }
        // D487 §13 (K-e): the caller's arguments go to the kind as they are.
        if p.args.as_ref().is_some_and(|a| crate::runs::json_size(a) > MAX_EMBED_ARGS) {
            return Err(invalid_params("args: at most 4 KB"));
        }
        let resource = serde_json::to_value(self.resource(&row)?).map_err(internal)?;
        let resource = crate::deps::without_secrets(resource, &self.secret_fields(&row.kind, row.plugin_version.as_deref()));
        let ctx = json!({ "resource": resource, "envId": p.env_id, "locale": p.locale, "params": {} });
        let info = crate::sandbox::CallInfo { env_id: p.env_id.clone(), resource_id: Some(row.id.clone()), locale: p.locale.clone(), ..Default::default() };
        let bad = |why: String| {
            let mut e = err_p(ErrorCode::PluginError, &[("reason", "badOutput"), ("plugin", &plugin.id)]);
            e.detail = Some(format!("embed: {why}"));
            e
        };
        let args = call_args.map(Value::Object);
        let ask = if inline { json!({ "section": p.section, "args": args, "inline": true }) } else { json!({ "section": p.section, "args": args }) };
        let raw = self.call_version(plugin, "kinds", &kind.id, "embed", json!([ctx, ask]), info, None, None).await.map_err(|e| e.to_protocol())?;
        if inline {
            // D487 §17: an inline call answers one line.
            #[derive(Deserialize)]
            #[serde(deny_unknown_fields)]
            struct InlineOut {
                text: String,
                #[serde(default)]
                error: bool,
            }
            let answer: InlineOut = serde_json::from_value(raw).map_err(|e| bad(e.to_string()))?;
            if answer.text.contains('\n') || answer.text.chars().count() > MAX_INLINE_TEXT {
                return Err(bad("an inline answer is one line of at most 200 characters".into()));
            }
            out.text = Some(answer.text);
            out.error = answer.error.then_some(true);
            if let Some(k) = key {
                self.embed_cache.lock().unwrap().put(k, out.clone());
            }
            return Ok(out);
        }
        if serde_json::to_vec(&raw).map(|v| v.len()).unwrap_or(usize::MAX) > MAX_EMBED_BYTES {
            return Err(bad("too large".into()));
        }
        let mut answer: EmbedOut = serde_json::from_value(raw).map_err(|e| bad(e.to_string()))?;
        self.check_embed_view(plugin, &row.id, &mut answer.view, answer.actions.as_deref()).map_err(bad)?;
        self.check_tables(plugin, Some(&row.id), &mut answer.view)?;
        out.actions = answer.actions.filter(|a| !a.is_empty());
        out.values = answer.values.filter(|v| !v.is_empty());
        out.view = Some(answer.view);
        out.section_missing = answer.section_missing.then_some(true);
        if let Some(k) = key {
            self.embed_cache.lock().unwrap().put(k, out.clone());
        }
        Ok(out)
    }

    /// D487 §13, §19: what an embedded view may hold — text, tables, links, images, sequences, and (K11) forms whose
    /// fields are bound to nothing (their values stay with the embed); at most `MAX_EMBED_ACTIONS` buttons.
    fn check_embed_view(&self, _plugin: &crate::manifest::Plugin, _id: &str, view: &mut [ViewNode], actions: Option<&[TableRowAction]>) -> Result<(), String> {
        for n in view.iter() {
            match n {
                ViewNode::Text { .. } | ViewNode::Table { .. } | ViewNode::Link { .. } | ViewNode::Image { .. } | ViewNode::Sequence { .. } => {}
                ViewNode::Form { fields, .. } => {
                    if fields.iter().any(|f| f.bind.is_some()) {
                        return Err("a form in an embedded view binds nothing".into());
                    }
                }
                _ => return Err("only text, table, link, image, sequence and form nodes".into()),
            }
        }
        if let Some(a) = actions {
            if a.len() > MAX_EMBED_ACTIONS || a.iter().any(|x| x.id.is_empty()) {
                return Err(format!("at most {MAX_EMBED_ACTIONS} buttons, each with an id"));
            }
        }
        Ok(())
    }

    /// D487 §19 (K11) `resource.embedAct`: the reader clicked a button inside an embedded view. The kind's
    /// `embedAct(ctx, { section, args, action, values })` answers `{ view?, actions?, message? }`; as a user's act, it may
    /// write the plugin's own resources (audited as the plugin), as a page event may.
    pub async fn resource_embed_act(&self, p: ResourceEmbedActParams) -> KResult<EmbedActResult> {
        let row = self.visible_row(&p.id)?;
        if row.deleted_at.is_some() || !crate::refs::referenceable(&row) {
            return Err(not_found("resource"));
        }
        if p.action.is_empty() || p.values.len() > 200 || p.values.values().any(|v| v.chars().count() > 20_000) {
            return Err(invalid_params("action and values"));
        }
        let Some((plugin, kind)) = self.registry.kind_at(&row.kind, row.plugin_version.as_deref()) else { return Err(invalid("noEmbedAct")) };
        if !kind.embed || !self.plugin_enabled(&plugin.id) {
            return Err(invalid("noEmbedAct"));
        }
        let mut call_args: Option<serde_json::Map<String, Value>> = match &p.args {
            Some(Value::Object(m)) => Some(m.clone()),
            _ => None,
        };
        if let Some(raw) = p.params.as_deref().filter(|r| !r.trim().is_empty()) {
            let list = crate::refs::read_params(raw).ok_or_else(|| invalid("badParams"))?;
            let m = call_args.get_or_insert_with(Default::default);
            for (name, value) in list {
                let v = self.fill_env(p.env_id.as_deref(), &value)?;
                m.insert(name, Value::String(v));
            }
        }
        let resource = serde_json::to_value(self.resource(&row)?).map_err(internal)?;
        let resource = crate::deps::without_secrets(resource, &self.secret_fields(&row.kind, row.plugin_version.as_deref()));
        let ctx = json!({ "resource": resource, "envId": p.env_id, "locale": p.locale, "params": {} });
        let info = crate::sandbox::CallInfo { env_id: p.env_id.clone(), resource_id: Some(row.id.clone()), page_event: true, locale: p.locale.clone(), ..Default::default() };
        let ask = json!({ "section": p.section, "args": call_args.map(Value::Object), "action": p.action, "values": p.values });
        let bad = |why: String| {
            let mut e = err_p(ErrorCode::PluginError, &[("reason", "badOutput"), ("plugin", &plugin.id)]);
            e.detail = Some(format!("embedAct: {why}"));
            e
        };
        let raw = self.call_version(plugin, "kinds", &kind.id, "embedAct", json!([ctx, ask]), info, None, None).await.map_err(|e| e.to_protocol())?;
        if raw.is_null() {
            return Ok(EmbedActResult::default());
        }
        if serde_json::to_vec(&raw).map(|v| v.len()).unwrap_or(usize::MAX) > MAX_EMBED_BYTES {
            return Err(bad("too large".into()));
        }
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct ActOut {
            #[serde(default)]
            view: Option<Vec<ViewNode>>,
            #[serde(default)]
            actions: Option<Vec<TableRowAction>>,
            #[serde(default)]
            values: Option<std::collections::BTreeMap<String, String>>,
            #[serde(default)]
            message: Option<Label>,
        }
        let mut answer: ActOut = serde_json::from_value(raw).map_err(|e| bad(e.to_string()))?;
        if let Some(v) = answer.view.as_mut() {
            self.check_embed_view(plugin, &row.id, v, answer.actions.as_deref()).map_err(bad)?;
            self.check_tables(plugin, Some(&row.id), v)?;
        } else if let Some(a) = answer.actions.as_deref() {
            self.check_embed_view(plugin, &row.id, &mut [], Some(a)).map_err(bad)?;
        }
        Ok(EmbedActResult { view: answer.view, actions: answer.actions, values: answer.values, message: answer.message })
    }
}
