//! Stage 5 §7.3 (同-32): a sync box kept by a plugin implementing `onedesk.store/1`. The kernel calls the plugin's
//! actions with the box's resource; file contents never enter the sandbox — the kernel puts what is to be written
//! into a file in the plugin's own data folder (`from`), or names one there for what is read (`to`), and the plugin
//! has the host copy it (or send it, or fetch it). Those files are removed after each call.

use std::path::PathBuf;

use serde_json::{json, Value};

use super::{BoxStore, Fut};
use crate::kernel::Inner;
use crate::manifest::Plugin;
use crate::sandbox::{CallInfo, SandboxError};
use crate::store::Row;
use crate::util::*;

pub const INTERFACE: &str = "onedesk.store/1";

pub struct PluginStore<'a> {
    inner: &'a Inner,
    row: Row,
    plugin: &'static Plugin,
    /// The plugin's own data folder (what `from` and `to` are relative to) and the files' folder in it.
    own: PathBuf,
    /// A run the calls belong to while the store is in use (stage 5 §25.4): `host.transfer` works only in one. It has
    /// no record (nothing in the run history) and goes with the store.
    run: String,
}

impl Drop for PluginStore<'_> {
    fn drop(&mut self) {
        self.inner.runs_active.lock().unwrap().remove(&self.run);
    }
}

fn open_run(inner: &Inner, plugin: &'static Plugin) -> String {
    let id = format!("sync-{}", new_id());
    inner.runs_active.lock().unwrap().insert(
        id.clone(),
        crate::runs::ActiveRun {
            plugin: plugin.id.clone(),
            token: crate::sandbox::CancelToken::default(),
            last_progress: None,
            stopped: None,
            secrets: vec![],
            handed: vec![],
            partial: None,
            declared: crate::manifest::OutputType::None,
            partial_sent: None,
            partial_queued: false,
            once: Default::default(),
            read_run: None,
        },
    );
    id
}

impl Inner {
    /// The sync box standing for resource `box_id`, kept by the plugin that implements `onedesk.store/1` for its kind.
    pub(crate) fn plugin_store(&self, box_id: &str) -> KResult<PluginStore<'_>> {
        let row = self.read(|c| crate::store::get(c, box_id))?.filter(|r| r.deleted_at.is_none()).ok_or_else(|| not_found("box"))?;
        let (plugin, _) = self.registry.kind_at(&row.kind, row.plugin_version.as_deref()).ok_or_else(|| invalid("noImplementation"))?;
        let short = crate::manifest::Registry::split(&row.kind).map(|(_, k)| k.to_string()).unwrap_or_default();
        if !plugin.manifest.implements.get(INTERFACE).is_some_and(|i| i.anchors(&short)) || !self.plugin_enabled(&plugin.id) {
            return Err(invalid("noImplementation"));
        }
        let own = self.plugin_data_dir(&plugin.id)?;
        std::fs::create_dir_all(own.join("tmp")).map_err(internal)?;
        let run = open_run(self, plugin);
        Ok(PluginStore { inner: self, row, plugin, own, run })
    }
}

impl Inner {
    /// A sync box of kind `kind` before this copy has a resource for it (joining, stage 5 §11.2): the plugin is
    /// called with a resource that is not stored (its folder, its address come from what is given here).
    pub(crate) fn plugin_store_of_kind(&self, kind: &str) -> KResult<PluginStore<'_>> {
        let (plugin, _) = self.registry.kind(kind).ok_or_else(|| invalid("noImplementation"))?;
        let short = crate::manifest::Registry::split(kind).map(|(_, k)| k.to_string()).unwrap_or_default();
        if !plugin.manifest.implements.get(INTERFACE).is_some_and(|i| i.anchors(&short)) || !self.plugin_enabled(&plugin.id) {
            return Err(invalid("noImplementation"));
        }
        let row = Row {
            id: "joining".into(),
            kind: kind.into(),
            plugin_version: Some(plugin.manifest.version.clone()),
            tree: None,
            parent_id: None,
            ord: String::new(),
            name: String::new(),
            description: String::new(),
            tags: vec![],
            body: Default::default(),
            origin: "original".into(),
            origin_ref: None,
            state: "ok".into(),
            rev: 1,
            created_at: now_ms(),
            created_by: "core".into(),
            updated_at: now_ms(),
            updated_by: "core".into(),
            deleted_at: None,
            default_env: None,
            unit_root: false,
        };
        let own = self.plugin_data_dir(&plugin.id)?;
        std::fs::create_dir_all(own.join("tmp")).map_err(internal)?;
        let run = open_run(self, plugin);
        Ok(PluginStore { inner: self, row, plugin, own, run })
    }
}

impl PluginStore<'_> {
    async fn call(&self, action: &str, input: Value) -> KResult<Value> {
        let imp = &self.plugin.manifest.implements[INTERFACE];
        if !imp.actions.iter().any(|a| a == action) {
            return Err(invalid("noImplementation"));
        }
        let def = self.plugin.action(action).ok_or_else(|| invalid("noImplementation"))?;
        let ctx = json!({
            "target": "core:none",
            "resource": serde_json::to_value(self.inner.resource(&self.row)?).map_err(internal)?,
            "envId": Value::Null, "params": {}, "runId": self.run, "caller": "core",
        });
        let info = CallInfo { resource_id: Some(self.row.id.clone()), run_id: Some(self.run.clone()), ..Default::default() };
        let res = self.inner.call_version(self.plugin, "actions", &def.id, "", json!([ctx, input]), info, None, Some(self.inner.cfg.action_timeout)).await;
        match res {
            Ok(v) => Ok(v.get("data").cloned().unwrap_or(Value::Null)),
            Err(SandboxError::Host(e)) => Err(e),
            Err(other) => {
                let mut e = err_p(onedesk_protocol::ErrorCode::PluginError, &[("reason", "boxFailed"), ("action", action)]);
                e.detail = Some(other.to_string().lines().next().unwrap_or_default().to_string());
                Err(e)
            }
        }
    }

    /// A new file in the plugin's own `tmp/`: (its path relative to the plugin's folder, its full path).
    fn scratch(&self, what: &str) -> (String, PathBuf) {
        let rel = format!("tmp/sync-{what}-{}", new_id());
        let full = self.own.join(&rel);
        (rel, full)
    }
}

impl BoxStore for PluginStore<'_> {
    fn list<'a>(&'a self, prefix: &'a str) -> Fut<'a, Vec<String>> {
        Box::pin(async move {
            let v = self.call("list", json!({ "prefix": prefix })).await?;
            Ok(v["names"].as_array().into_iter().flatten().filter_map(|n| n.as_str().map(String::from)).filter(|n| n.starts_with(prefix)).collect())
        })
    }

    fn read<'a>(&'a self, name: &'a str) -> Fut<'a, Option<Vec<u8>>> {
        Box::pin(async move {
            let (rel, full) = self.scratch("in");
            let v = self.call("read", json!({ "name": name, "to": rel })).await;
            let out = match v {
                Ok(v) if v["found"] == false => Ok(None),
                // Found, and what the plugin was to hand over is not here: an error, not "not in the box" (§25.14
                // item 4) — a file taken for missing would be written again, or a box taken for empty.
                Ok(_) => std::fs::read(&full).map(Some).map_err(|e| {
                    let mut err = err_p(onedesk_protocol::ErrorCode::PluginError, &[("reason", "boxUnreadable"), ("action", "read")]);
                    err.detail = Some(format!("{name}: {e}"));
                    err
                }),
                Err(e) => Err(e),
            };
            let _ = std::fs::remove_file(&full);
            out
        })
    }

    fn write<'a>(&'a self, name: &'a str, bytes: Vec<u8>) -> Fut<'a, bool> {
        Box::pin(async move {
            let (rel, full) = self.scratch("out");
            std::fs::write(&full, &bytes).map_err(internal)?;
            let v = self.call("write", json!({ "name": name, "from": rel })).await;
            let _ = std::fs::remove_file(&full);
            Ok(v?["written"] != false)
        })
    }

    fn replace<'a>(&'a self, name: &'a str, bytes: Vec<u8>) -> Fut<'a, ()> {
        Box::pin(async move {
            let (rel, full) = self.scratch("out");
            std::fs::write(&full, &bytes).map_err(internal)?;
            let v = self.call("replace", json!({ "name": name, "from": rel })).await;
            let _ = std::fs::remove_file(&full);
            v.map(|_| ())
        })
    }

    fn remove<'a>(&'a self, name: &'a str) -> Fut<'a, ()> {
        Box::pin(async move { self.call("remove", json!({ "name": name })).await.map(|_| ()) })
    }
}
