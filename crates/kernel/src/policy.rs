//! Prohibition policies and the parameters the kernel itself interprets (kernel-design §6.3, D327).
//!
//! A prohibition is a boolean parameter; any layer that says true forbids. The layers are every
//! configuration node, then (for a save or a run that carries a tab's environment) the
//! environment's parent chain from the root down.

use onedesk_protocol::{KnownParam, ParamType, PolicyMerge};
use rusqlite::Connection;

use crate::store::{self, KIND_CONFIG, KIND_ENV};
use crate::util::{err_p, KResult};

pub const READONLY: &str = "protection.readonly";
/// The hosts a plugin may reach / the programs it may run (the network and process modules read them; listed here).
pub const NETWORK_ALLOW: &str = "network.allow";
pub const PROCESS_ALLOW: &str = "process.allow";
pub use crate::mcp_params::*;
pub const NO_EXPORT: &str = "protection.no_export";
pub const UI_LANGUAGE: &str = "ui.language";

/// `denied` reason of each prohibition (and the value of `PageDescriptor.restrictions`).
pub fn reason(name: &str) -> &'static str {
    if name == READONLY {
        "readonly"
    } else {
        "noExport"
    }
}

pub fn truthy(v: &str) -> bool {
    matches!(v.trim().to_ascii_lowercase().as_str(), "true" | "1" | "yes" | "on")
}

/// The first layer that forbids `name`: configuration nodes, then `env` and its ancestors.
pub fn deny_layer(conn: &Connection, name: &str, env: Option<&str>) -> rusqlite::Result<Option<String>> {
    // Stage 4 §12.10: a rule another copy lifted holds here until the user here agrees (`pending_loosen`).
    let held = |r: &store::Row| -> bool {
        conn.prepare_cached("SELECT 1 FROM pending_loosen WHERE resource_id = ?1 AND field = ?2")
            .and_then(|mut st| st.exists(rusqlite::params![r.id, format!("params.{name}")]))
            .unwrap_or(false)
    };
    let says = |r: &store::Row| crate::params::get(r, name).is_some_and(|p| truthy(&p.value)) || held(r);
    let mut configs = store::of_kind(conn, KIND_CONFIG)?;
    configs.sort_by_key(|r| r.parent_id.is_some());
    if let Some(r) = configs.iter().find(|r| says(r)) {
        return Ok(Some(r.id.clone()));
    }
    if let Some(e) = env.map(|e| store::get(conn, e)).transpose()?.flatten().filter(|r| r.kind == KIND_ENV) {
        let mut chain = store::ancestors(conn, &e)?;
        chain.push(e);
        if let Some(r) = chain.iter().find(|r| r.deleted_at.is_none() && says(r)) {
            return Ok(Some(r.id.clone()));
        }
    }
    Ok(None)
}

/// `denied` with `reason` and the layer that forbids (§6.3).
pub fn check(conn: &Connection, name: &str, env: Option<&str>) -> KResult<()> {
    match deny_layer(conn, name, env).map_err(crate::util::internal)? {
        Some(layer) => {
            // Round 14 (todo, round 8): the layer's name too, so the interface can say which one forbids.
            let lname = store::get(conn, &layer).ok().flatten().map(|r| r.name).unwrap_or_default();
            Err(err_p(onedesk_protocol::ErrorCode::Denied, &[("reason", reason(name)), ("layer", &layer), ("layerName", &lname)]))
        }
        None => Ok(()),
    }
}

/// `PageDescriptor.restrictions` for a page shown with `env`.
pub fn restrictions(conn: &Connection, env: Option<&str>) -> rusqlite::Result<Vec<String>> {
    let mut out = Vec::new();
    for name in [READONLY, NO_EXPORT] {
        if deny_layer(conn, name, env)?.is_some() {
            out.push(reason(name).to_string());
        }
    }
    Ok(out)
}

/// `params.known` (D327).
pub fn known() -> Vec<KnownParam> {
    let p = |name: &str, ty: ParamType, merge: PolicyMerge, layers: &[&str]| KnownParam {
        name: name.into(),
        param_type: ty,
        merge,
        layers: layers.iter().map(|s| s.to_string()).collect(),
    };
    vec![
        p(UI_LANGUAGE, ParamType::Text, PolicyMerge::Plain, &["config"]),
        p(NETWORK_ALLOW, ParamType::List, PolicyMerge::AllowList, &["config", "env"]),
        p(PROCESS_ALLOW, ParamType::List, PolicyMerge::AllowList, &["config", "env"]),
        p(READONLY, ParamType::Boolean, PolicyMerge::Deny, &["config", "env"]),
        p(NO_EXPORT, ParamType::Boolean, PolicyMerge::Deny, &["config", "env"]),
        // Round 19 (D448): what the kernel lets an AI client do (MCP); workspace configuration only.
        p(MCP_ENABLED, ParamType::Boolean, PolicyMerge::Plain, &["config"]),
        p(MCP_RATE, ParamType::Number, PolicyMerge::Plain, &["config"]),
        p(MCP_MAX_ROWS, ParamType::Number, PolicyMerge::Plain, &["config"]),
        p(MCP_FREE_QUERY, ParamType::Boolean, PolicyMerge::Plain, &["config"]),
        p(MCP_ENV, ParamType::Ref, PolicyMerge::Plain, &["config"]),
        p(MCP_PROPOSE, ParamType::Boolean, PolicyMerge::Plain, &["config"]),
    ]
}

/// The names in an allow-list parameter (`network.allow`, `process.allow`): one per line or separated by commas.
pub fn allow_list(value: &str) -> Vec<String> {
    value.split(['\n', ',']).map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect()
}

/// The `host:port`s a `grants: "network"` field's value names: an address, or (D629) a list of addresses or of rows
/// whose `url` is one.
pub fn granted_in(v: &serde_json::Value) -> Vec<String> {
    use serde_json::Value;
    match v {
        Value::String(s) => host_port_of(s).into_iter().collect(),
        Value::Array(a) => a
            .iter()
            .filter_map(|x| match x {
                Value::String(s) => Some(s.as_str()),
                Value::Object(o) => o.get("url").and_then(Value::as_str),
                _ => None,
            })
            .filter_map(host_port_of)
            .collect(),
        _ => vec![],
    }
}

/// `host:port` of an address (the default port of its scheme when none is written).
pub fn host_port_of(url: &str) -> Option<String> {
    let u = url::Url::parse(url.trim()).ok()?;
    let host = u.host_str()?.trim_matches(['[', ']']).to_ascii_lowercase();
    let port = u.port_or_known_default()?;
    Some(format!("{host}:{port}"))
}

impl crate::kernel::Inner {
    /// Hosts a resource body grants (its kind's `"grants": "network"` fields): a permission change is audited even on a
    /// device without the network module.
    pub fn grant_hosts_of(&self, kind: &str, version: Option<&str>, body: &onedesk_protocol::JsonMap) -> std::collections::BTreeSet<String> {
        let Some((_, k)) = self.registry.kind_at(kind, version) else { return Default::default() };
        k.fields
            .iter()
            .filter(|(_, f)| f.grants.as_deref() == Some("network"))
            .flat_map(|(n, _)| body.get(n).map(granted_in).unwrap_or_default())
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn truthy_values() {
        for v in ["true", "TRUE", " 1", "yes", "on"] {
            assert!(truthy(v), "{v}");
        }
        for v in ["false", "0", "", "no", "maybe"] {
            assert!(!truthy(v), "{v}");
        }
    }
}
