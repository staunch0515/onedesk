//! Page events: an event of a page handed to the plugin that owns the page, and the checks of
//! what the plugin answers.

use std::collections::BTreeMap;

use onedesk_protocol::*;
use serde::Deserialize;
use serde_json::{json, Value};

use crate::kernel::Inner;
use crate::manifest::Plugin;
use crate::runs::{err_p_detail, json_size, MAX_INPUT_BYTES};
use crate::sandbox::CallInfo;
use crate::store;
use crate::util::*;

/// Review #5: most page parameters a page event may answer, and the longest value.
pub const MAX_EVENT_PARAMS: usize = 64;
pub const MAX_EVENT_PARAM_BYTES: usize = 4 * 1024;

/// `PageEventResult.params` as a plugin answered them: text values only, at most 64 keys of at
/// most 4 KB each; else `invalid/badParams` (with `detail`).
fn check_event_params(m: serde_json::Map<String, Value>) -> KResult<BTreeMap<String, String>> {
    let bad = |why: String| err_p_detail(ErrorCode::Invalid, "badParams", why);
    if m.len() > MAX_EVENT_PARAMS {
        return Err(bad(format!("{} keys", m.len())));
    }
    m.into_iter()
        .map(|(k, v)| match v {
            Value::String(s) if s.len() <= MAX_EVENT_PARAM_BYTES => Ok((k, s)),
            Value::String(_) => Err(bad(format!("{k}: longer than 4 KB"))),
            _ => Err(bad(format!("{k}: not text"))),
        })
        .collect()
}

impl Inner {
    pub(crate) async fn page_event(&self, p: PageEventParams, client: Option<String>) -> KResult<PageEventResult> {
        // Stage 7 §8 (D755): in a master copy, a member's event that is one of the kind's `acts` is handed in, not
        // done here; the host does it as this member.
        #[cfg(feature = "sync")]
        if let Some(id) = p.target.strip_prefix("resource:") {
            if let Some(unit) = self.act_handed_in(id, &p.event)? {
                let context = serde_json::to_value(p.context.clone().unwrap_or_default()).map_err(internal)?;
                Box::pin(self.submit_op(&unit, onedesk_formats::share::SubmitOp::Event { target: id.into(), event: p.event.clone(), context })).await?;
                return Ok(PageEventResult { changes: None, message: None, params: None, apply: None });
            }
        }
        Ok(self.page_event_as(p, client, None).await?.0)
    }

    /// A page event, done as `actor` (`ctx.actor`; none: this computer's person). With what the plugin refused, if it did.
    pub(crate) async fn page_event_as(&self, p: PageEventParams, client: Option<String>, actor: Option<(Value, String)>) -> KResult<(PageEventResult, Option<Value>)> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct EventOut {
            #[serde(default)]
            changes: Option<JsonMap>,
            #[serde(default)]
            message: Option<Label>,
            #[serde(default)]
            params: Option<serde_json::Map<String, Value>>,
            #[serde(default)]
            apply: Option<onedesk_protocol::PageApply>,
            /// Stage 7 (attachment B §4.3, D742): "this cannot be done" — `{ code, params?, message }`. Here, with the
            /// user at the page, it is shown as the message; a host posting what was handed in returns the item.
            #[serde(default)]
            refuse: Option<Value>,
        }
        let cx = p.context.unwrap_or_default();
        if json_size(&cx.draft) + json_size(&cx.params) > MAX_INPUT_BYTES {
            return Err(err_p(ErrorCode::InvalidParams, &[("reason", "tooLarge")]));
        }
        let (plugin, page, mut ctx) = self.page_owner(&p.target)?;
        if !self.plugin_enabled(&plugin.id) {
            return Err(err_p(ErrorCode::PluginError, &[("reason", "pluginDisabled")]));
        }
        let fields = match &ctx["resource"] {
            Value::Object(r) => self.secret_fields(
                r.get("kind").and_then(Value::as_str).unwrap_or_default(),
                r.get("pluginVersion").and_then(Value::as_str),
            ),
            _ => vec![],
        };
        ctx["draft"] = json!(crate::pages::strip(cx.draft.clone(), &fields));
        ctx["locale"] = json!(cx.locale);
        ctx["envId"] = json!(cx.env_id);
        ctx["params"] = crate::pages::ctx_params(&cx);
        // Stage 7 (D742): who is doing it.
        let (actor, acting_for) = match actor {
            Some((a, who)) => (Some(a), Some(who)),
            None => (None, None),
        };
        ctx["actor"] = actor.unwrap_or_else(|| self.actor_ctx());
        // D393: the row a row action was clicked on.
        if cx.row.as_ref().is_some_and(|r| r.chars().count() > crate::reach::MAX_ROW_KEY) {
            return Err(err_p(ErrorCode::InvalidParams, &[("reason", "tooLarge")]));
        }
        if let Some(row) = &cx.row {
            ctx["row"] = json!(row);
        }
        let resource_id = ctx["resource"]["id"].as_str().map(String::from);
        let info = CallInfo { client, env_id: cx.env_id.clone(), resource_id, page_event: true, clicked: true, locale: cx.locale.clone(), acting_for, ..Default::default() };
        let out = self
            .call_version(plugin, "pages", &page, "onEvent", json!([ctx, p.event]), info, None, None)
            .await
            .map_err(|e| e.to_protocol())?;
        let out = if out.is_null() { json!({}) } else { out };
        let e: EventOut = serde_json::from_value(out).map_err(|e| err_p_detail(ErrorCode::PluginError, "badOutput", e.to_string()))?;
        let params = e.params.map(check_event_params).transpose()?;
        // D294: only fields the page shows (bind paths of this render) may change.
        let changes = match e.changes {
            Some(ch) if !ch.is_empty() => {
                let shown = self.resolve(&p.target, PageContext { draft: cx.draft.clone(), ..cx.clone() }, None).await?;
                let binds = crate::pages::bind_paths(&shown.view);
                // D311: never the fields only the user may set (granting addresses, secret references).
                let protected: Vec<String> = self.page_protected(&p.target);
                Some(ch.into_iter().filter(|(k, _)| binds.contains(k) && !protected.contains(k)).collect())
            }
            other => other,
        };
        // D479: only the writing-help provider may put values into another page, and only into the fields
        // that page shows as editable text.
        let apply = match e.apply {
            None => None,
            Some(a) => {
                if self.assist_plugin().map(|x| x.id.as_str()) != Some(plugin.id.as_str()) {
                    return Err(err_p_detail(ErrorCode::PluginError, "badOutput", "apply: only the writing-help provider may apply".into()));
                }
                if !crate::pages::is_target(&a.target)
                    || a.tab_id.as_ref().is_some_and(|t| t.chars().count() > 200)
                    || a.label.as_ref().is_some_and(|t| t.chars().count() > 200)
                {
                    return Err(err_p_detail(ErrorCode::PluginError, "badOutput", "apply: bad target".into()));
                }
                let editable = self.editable_fields(&a.target, cx.env_id.clone(), cx.locale.clone()).await?;
                let values: JsonMap = a.values.into_iter().filter(|(k, v)| v.is_string() && editable.iter().any(|f| f.bind.as_deref() == Some(k.as_str()))).collect();
                (!values.is_empty()).then_some(onedesk_protocol::PageApply { values, ..a })
            }
        };
        let refuse = e.refuse.clone();
        let message = match (e.message, e.refuse.as_ref().and_then(|r| r.get("message")).cloned()) {
            (Some(m), _) => Some(m),
            (None, Some(m)) => Some(serde_json::from_value(m).map_err(|e| err_p_detail(ErrorCode::PluginError, "badOutput", e.to_string()))?),
            (None, None) => None,
        };
        Ok((PageEventResult { changes, message, params, apply }, refuse))
    }

    /// D479: the fields of a page the writing help may fill: bound, not a parameter, editable text
    /// (`text`, `longtext`, `code`), not read-only, not `assist.off`, not protected (D311). A read-only
    /// page has none.
    pub(crate) async fn editable_fields(&self, target: &str, env_id: Option<String>, locale: Option<String>) -> KResult<Vec<onedesk_protocol::ViewField>> {
        use onedesk_protocol::FieldKind;
        let shown = self.resolve(target, PageContext { env_id, locale, ..Default::default() }, None).await?;
        if shown.read_only {
            return Ok(vec![]);
        }
        let protected = self.page_protected(target);
        Ok(shown
            .view
            .into_iter()
            .filter_map(|n| match n {
                onedesk_protocol::ViewNode::Form { fields, .. } | onedesk_protocol::ViewNode::Flow { fields, .. } => Some(fields),
                _ => None,
            })
            .flatten()
            .filter(|f| {
                f.bind.as_ref().is_some_and(|b| !protected.contains(b))
                    && f.param != Some(true)
                    && matches!(f.kind, FieldKind::Text | FieldKind::Longtext | FieldKind::Code)
                    && f.read_only != Some(true)
                    && !f.assist.as_ref().is_some_and(|a| a.off == Some(true))
            })
            .collect())
    }

    /// `body.<key>` paths of the target's kind that only a user may change (D311).
    pub(crate) fn page_protected(&self, target: &str) -> Vec<String> {
        let kind = match crate::pages::parse_target(target) {
            crate::pages::Target::Resource(id) => self.read(|c| store::get(c, &id)).ok().flatten().map(|r| r.kind),
            crate::pages::Target::New { kind, .. } => Some(kind),
            _ => None,
        };
        kind.and_then(|k| self.rules.read().unwrap().get(&k).map(|r| r.protected.iter().map(|f| format!("body.{f}")).collect()))
            .unwrap_or_default()
    }

    /// The plugin page behind a target, with the base `ctx` for it.
    fn page_owner(&self, target: &str) -> KResult<(&'static Plugin, String, Value)> {
        use crate::pages::Target;
        match crate::pages::parse_target(target) {
            Target::Resource(id) => {
                let r = self.live_row(&id)?;
                let (p, k) = self.registry.kind_at(&r.kind, r.plugin_version.as_deref()).ok_or_else(|| not_found("page"))?;
                let declared = k.page.clone().ok_or_else(|| not_found("page"))?;
                // D357: a borrowed page's events go to its plugin, which reads the resource only
                // (without secret fields) and cannot write it.
                let (drawer, page) = self.page_plugin(p, &declared).ok_or_else(|| not_found("page"))?;
                let mut resource = serde_json::to_value(self.resource(&r)?).map_err(internal)?;
                if drawer.id != p.id {
                    self.kind_usable(&r.kind)?;
                    resource = crate::deps::without_secrets(resource, &self.secret_fields(&r.kind, r.plugin_version.as_deref()));
                    resource["readOnly"] = json!(true);
                }
                Ok((drawer, page, json!({ "target": target, "resource": resource })))
            }
            Target::New { kind, .. } => {
                let (p, k) = self.registry.kind(&kind).ok_or_else(|| not_found("page"))?;
                let declared = k.page.clone().ok_or_else(|| not_found("page"))?;
                let (drawer, page) = self.page_plugin(p, &declared).ok_or_else(|| not_found("page"))?;
                if drawer.id != p.id {
                    self.kind_usable(&kind)?;
                }
                Ok((drawer, page, json!({ "target": target })))
            }
            Target::Node { tree, key } => {
                let (p, t) = self.registry.tree(&tree).ok_or_else(|| not_found("page"))?;
                let page = t.page.clone().ok_or_else(|| not_found("page"))?;
                Ok((p, page, json!({ "target": target, "node": { "tree": tree, "key": key } })))
            }
            Target::Page { plugin, page } => {
                let p = self.standalone_page(&plugin, &page).ok_or_else(|| not_found("page"))?;
                Ok((p, page, json!({ "target": target })))
            }
            _ => Err(not_found("page")),
        }
    }
}
