//! Plugin interfaces (`ctx.host.interfaces`): who implements an interface, the resources of the
//! implementers, and one plugin calling another through an interface. Interface names are
//! strings the kernel compares; it knows none of them.

use onedesk_protocol::*;
use serde_json::{json, Value};

use crate::kernel::Inner;
use crate::manifest::Plugin;
use crate::sandbox::CallInfo;
use crate::store;
use crate::util::*;

impl Inner {
    /// The enabled plugins implementing `interface`, by id.
    pub(crate) fn implementers(&self, interface: &str) -> Vec<&'static Plugin> {
        let mut ids = self.registry.ids();
        ids.sort();
        ids.iter()
            .filter_map(|id| self.registry.plugin(id))
            .filter(|p| p.manifest.implements.contains_key(interface) && self.plugin_enabled(&p.id))
            .collect()
    }

    pub(crate) async fn host_interfaces(&self, p: &'static Plugin, info: &CallInfo, op: &str, args: &Value) -> KResult<Value> {
        let interface = args.get(0).and_then(Value::as_str).ok_or_else(|| invalid_params("interface must be a string"))?.to_string();
        match op {
            "list" => {
                if !p.manifest.uses.contains(&interface) {
                    return Err(err_p(ErrorCode::Denied, &[("reason", "notUsed"), ("interface", &interface)]));
                }
                let list: Vec<Value> = self
                    .implementers(&interface)
                    .into_iter()
                    .map(|i| {
                        let kind = i.manifest.implements[&interface].kind.as_deref().map(|k| i.full(k));
                        json!({ "plugin": i.id, "kind": kind, "label": i.manifest.name })
                    })
                    .collect();
                Ok(Value::Array(list))
            }
            // Review #1 (D444): the connections of the implementers, without secrets; `uses` is the permission.
            "resources" => {
                if !p.manifest.uses.contains(&interface) {
                    return Err(err_p(ErrorCode::Denied, &[("reason", "notUsed"), ("interface", &interface)]));
                }
                let mut out = Vec::new();
                for i in self.implementers(&interface) {
                    let Some(k) = i.manifest.implements[&interface].kind.as_deref().map(|k| i.full(k)) else { continue };
                    for r in self.read(|c| store::of_kind(c, &k))? {
                        if r.deleted_at.is_some() {
                            continue;
                        }
                        let secret = self.secret_fields(&r.kind, r.plugin_version.as_deref());
                        let fields: serde_json::Map<String, Value> =
                            r.body.iter().filter(|(n, v)| !secret.contains(&format!("body.{n}")) && n.as_str() != crate::params::PARAMS_KEY && v.get("secret").is_none()).map(|(n, v)| (n.clone(), v.clone())).collect();
                        out.push(json!({ "id": r.id, "name": r.name, "kind": r.kind, "fields": fields }));
                    }
                }
                out.sort_by(|a, b| a["name"].as_str().cmp(&b["name"].as_str()).then(a["id"].as_str().cmp(&b["id"].as_str())));
                Ok(Value::Array(out))
            }
            "call" => self.interface_call(p, info, &interface, args).await,
            _ => Err(err_p(ErrorCode::UnknownMethod, &[("method", &format!("interfaces.{op}"))])),
        }
    }

    async fn interface_call(&self, p: &'static Plugin, info: &CallInfo, interface: &str, args: &Value) -> KResult<Value> {
        if !p.manifest.uses.iter().any(|u| u == interface) {
            return Err(err_p(ErrorCode::Denied, &[("reason", "notUsed"), ("interface", interface)]));
        }
        // D487 §13 (K-f): outside a run (a page, an embed, a placement) the callee computes only: it may read, never write.
        let run = info.run_id.clone();
        let action_name = args.get(1).and_then(Value::as_str).ok_or_else(|| invalid_params("action must be a string"))?.to_string();
        let input = args.get(2).cloned().unwrap_or(Value::Null);
        let full = format!("{interface}:{action_name}");
        let impls = self.implementers(interface);
        if impls.is_empty() {
            return Err(invalid("noImplementation"));
        }
        let given = args.get(3).and_then(|o| o.get("resource"));
        // D487 §13 (K-f): `{ plugin }` names the implementer.
        let named = args.get(3).and_then(|o| o.get("plugin")).filter(|v| !v.is_null());
        // D445: an interface without a connection kind needs no resource: its implementer is called as it is.
        let anchorless = match named {
            Some(v) => {
                let id = v.as_str().ok_or_else(|| invalid_params("plugin must be a plugin id"))?;
                Some(impls.iter().copied().find(|i| i.id == id).ok_or_else(|| invalid("noImplementation"))?)
            }
            None if given.is_none_or(Value::is_null) => impls.iter().copied().find(|i| i.manifest.implements[interface].kind.is_none()),
            None => None,
        };
        let (callee, resource) = match anchorless {
            Some(callee) => (callee, None),
            None => {
                let rid = given.and_then(Value::as_str).ok_or_else(|| invalid_params("resource must be a resource id"))?;
                let resource = self.read(|c| store::get(c, rid))?.filter(|r| r.deleted_at.is_none()).ok_or_else(|| not_found("resource"))?;
                // The resource is handled by the version it is bound to (§7.6), whoever implements.
                let owner = self.registry.kind_at(&resource.kind, resource.plugin_version.as_deref()).map(|(o, _)| o);
                let short = crate::manifest::Registry::split(&resource.kind).map(|(_, k)| k.to_string()).unwrap_or_default();
                let Some(callee) = owner.filter(|o| o.manifest.implements.get(interface).is_some_and(|i| i.anchors(&short))) else {
                    return Err(invalid("wrongInterface"));
                };
                (callee, Some(resource))
            }
        };
        let imp = &callee.manifest.implements[interface];
        if !self.plugin_enabled(&callee.id) || !imp.actions.contains(&action_name) {
            let mut e = invalid("noImplementation");
            e.params.insert("action".into(), action_name);
            return Err(e);
        }
        let action = callee.action(&action_name).ok_or_else(|| invalid("noImplementation"))?;
        if let (Some(kinds), Some(resource)) = (&action.kinds, &resource) {
            if !kinds.iter().any(|k| callee.kind_ref(k) == resource.kind) {
                return Err(err_p(ErrorCode::Denied, &[("reason", "wrongKind"), ("action", &full)]));
            }
        }
        let mut callers = info.callers.clone();
        callers.push(p.id.clone());
        if callers.len() > crate::calls::MAX_DEPTH {
            return Err(err_p(ErrorCode::Denied, &[("reason", "callDepth"), ("action", &full)]));
        }
        // D564: back into a plugin already on the chain (a connection asks the connector that called it how to sign in)
        // only computes — a pure call, even inside a run — so a cycle can write nothing; the depth above still ends it.
        let reenters = callers.iter().any(|c| c == &callee.id);
        // The caller's own budget waits (like a program): the callee has one of its own.
        let _hold = info.hold.enter_wait();
        match run {
            Some(run) if !reenters => self.invoke_callee(p, info, run, callee, action, resource, callers, input, "interfaces.call", full).await,
            _ => self.invoke_pure(p, info, callee, action, resource, callers, input, full).await,
        }
    }

    /// `ViewField.kinds` entries `@implements:<interface>`: the kinds through which the plugins implementing
    /// it are reached (its `kind` and, D581, its further `kinds`) — only for a page of a plugin that `uses` the interface.
    pub(crate) fn expand_implements(&self, plugin: &Plugin, kinds: &[String]) -> Vec<String> {
        let mut out = Vec::new();
        for k in kinds {
            match k.strip_prefix("@implements:") {
                Some(i) if plugin.manifest.uses.iter().any(|u| u == i) => {
                    for p in self.implementers(i) {
                        let imp = &p.manifest.implements[i];
                        out.extend(imp.kind.iter().chain(imp.kinds.iter()).map(|k| p.full(k)));
                    }
                }
                Some(_) => {}
                None => out.push(k.clone()),
            }
        }
        out
    }
}
