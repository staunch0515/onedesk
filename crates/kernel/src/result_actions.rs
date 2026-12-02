//! Result-area actions: the buttons a finished run's result offers (whatever manifests declare),
//! the checks of a run started from one, and `ctx.host.runs.read` for the action that was clicked.

use onedesk_protocol::*;
use serde_json::{json, Value};

use crate::kernel::Inner;
use crate::manifest::{OutputType, Plugin};
use crate::pipeline::Command;
use crate::sandbox::CallInfo;
use crate::store::{self, RunRow};
use crate::util::*;

fn output_type_of(row: &RunRow) -> Option<OutputType> {
    match row.output.as_ref()?.get("type")?.as_str()? {
        "table" => Some(OutputType::Table),
        "text" => Some(OutputType::Text),
        "link" => Some(OutputType::Link),
        "file" => Some(OutputType::File),
        "none" => Some(OutputType::None),
        _ => None,
    }
}

/// A run whose result a result-area action may be given: finished well, with an output.
pub(crate) fn usable_result(row: &RunRow) -> Option<OutputType> {
    (row.status == "success").then(|| output_type_of(row)).flatten()
}

impl Inner {
    /// `result.actions`: the buttons of a finished run's result area.
    pub fn result_actions(&self, p: ResultActionsParams) -> KResult<Vec<ResultAction>> {
        let row = self.read(|c| store::run_get(c, &p.run_id))?.ok_or_else(|| not_found("run"))?;
        let Some(ty) = usable_result(&row) else { return Ok(vec![]) };
        let env = row.env_id.as_deref();
        let off = |name: &str| self.read(|c| Ok(crate::policy::deny_layer(c, name, env)?.is_some())).unwrap_or(false);
        let reason = if off(crate::policy::READONLY) {
            Some("readonly")
        } else if off(crate::policy::NO_EXPORT) {
            Some("noExport")
        } else {
            None
        };
        let mut ids = self.registry.ids();
        ids.sort();
        let mut out = Vec::new();
        for id in ids {
            let Some(pl) = self.registry.plugin(&id) else { continue };
            if pl.manifest.contributes.result_actions.is_empty()
                || !self.plugin_enabled(&pl.id)
                || !self.version_deps_met(pl)
                || !self.version_confirmed(pl)
            {
                continue;
            }
            for r in pl.manifest.contributes.result_actions.iter().filter(|r| r.output_types.contains(&ty)) {
                out.push(ResultAction {
                    plugin: pl.id.clone(),
                    id: r.id.clone(),
                    action: pl.full(&r.action),
                    label: pl.text(&r.label, p.locale.as_deref()),
                    icon: r.icon.clone(),
                    enabled: reason.is_none(),
                    disabled_reason: reason.map(String::from),
                });
            }
        }
        Ok(out)
    }

    /// `run.start` with `resultRun`: the action must be a declared result-area action, the run a
    /// finished one of a type it accepts, and the policies must let a result go to a plugin.
    pub(crate) fn check_result_run(&self, source: &str, plugin: Option<&Plugin>, action_id: Option<&str>) -> KResult<()> {
        let not_result = || invalid("notResultAction");
        let (plugin, action_id) = plugin.zip(action_id).ok_or_else(not_result)?;
        let decls: Vec<_> = plugin.manifest.contributes.result_actions.iter().filter(|r| r.action == action_id).collect();
        if decls.is_empty() {
            return Err(not_result());
        }
        let row = self.read(|c| store::run_get(c, source))?.ok_or_else(|| not_found("run"))?;
        let ty = usable_result(&row).ok_or_else(|| invalid("badResultRun"))?;
        if !decls.iter().any(|d| d.output_types.contains(&ty)) {
            return Err(invalid("badResultRun"));
        }
        self.read(|c| Ok(crate::policy::check(c, crate::policy::NO_EXPORT, row.env_id.as_deref())))?
    }

    /// `ctx.host.runs.read(runId)`: only for the plugin whose result-area action is running,
    /// and only the run that was clicked.
    pub(crate) async fn host_runs_read(&self, p: &'static Plugin, info: &CallInfo, args: &Value) -> KResult<Value> {
        let id = args.get(0).and_then(Value::as_str).ok_or_else(|| invalid_params("runId must be a string"))?;
        let allowed = info.run_id.as_deref().is_some_and(|r| {
            self.runs_active.lock().unwrap().get(r).is_some_and(|a| a.plugin == p.id && a.read_run.as_deref() == Some(id))
        });
        if !allowed {
            return Err(denied("notInResultAction"));
        }
        let row = self.read(|c| store::run_get(c, id))?.ok_or_else(|| not_found("run"))?;
        if usable_result(&row).is_none() {
            return Err(invalid("badResultRun"));
        }
        let mut output = row.output.clone().unwrap_or(Value::Null);
        let mut rows = None;
        if let Some(r) = output.get_mut("rows").and_then(Value::as_array_mut) {
            r.truncate(crate::runs::MAX_ROWS);
            rows = Some(r.len());
        }
        let mut meta = json!({ "plugin": row.plugin, "at": row.ended_at });
        if let Some(k) = &row.resource_kind {
            meta["kind"] = json!(k);
        }
        if let Some(r) = &row.resource_id {
            meta["resource"] = json!(r);
        }
        let summary = match rows {
            Some(n) => json!({ "rows": n }),
            None => json!({}),
        };
        let _ = self.pipeline.execute(p.actor(), Command::Audit { op: "runs.read".into(), object: id.into(), summary }).await;
        Ok(json!({ "output": output, "meta": meta }))
    }
}
