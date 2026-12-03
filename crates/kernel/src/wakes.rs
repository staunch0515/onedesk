//! Stage 6 §10.2 (补-28, D578): alarms. Each resource has at most one: “wake it at this time, on that device” (table
//! `wakes`, synced as the side record `wake`, so every copy knows it; only that device rings it). Only a kind whose
//! manifest says `wakes: true` may set one, and only for itself (`host.wake.set`), in a run of that resource, on its
//! page's event, or in the call the kernel makes right after the user saved it (its action `wake` with
//! `{ saved: true, now }`, pure but for `wake.set`).
//!
//! When it rings here, the kernel takes the alarm off and runs the resource's action `wake` with source `scheduled`, in
//! the resource's environment (the nearest one set along its place, D473) — without one it is refused (补-28). Input:
//! `{ at, now, missed }`; `missed` when it rings more than five minutes late (OneDesk was not open, the computer
//! slept): the page decides what to do (a schedule only notes it). The kernel knows no “every day”, nor what is done
//! once woken. A scheduled run has nobody at the page: `ui.ask` is refused; `ui.notify` may go to the system's
//! notifications (`{ system: true, target }`).

use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Weak};
use std::time::Duration;

use onedesk_formats::identity::compact;
use onedesk_protocol::*;
use rusqlite::OptionalExtension;
use serde_json::{json, Value};

use crate::kernel::Inner;
use crate::manifest::Plugin;
use crate::pipeline::{Actor, Command};
use crate::sandbox::CallInfo;
use crate::store::{self, Row};
use crate::util::*;

/// The action an alarm runs.
pub const WAKE_ACTION: &str = "wake";
/// Rung later than this after its time, it is a missed one.
pub const MISSED_AFTER_MS: i64 = 5 * 60 * 1000;
/// How often the kernel looks whether an alarm of this device is due.
const TICK: Duration = Duration::from_secs(1);
/// The call after a save: as long as any pure call.
const ARM_TIMEOUT: Duration = Duration::from_secs(5);

/// What time it is for the alarms (milliseconds since the epoch). The system clock; tests set their own.
#[derive(Clone)]
pub struct Clock(Arc<dyn Fn() -> i64 + Send + Sync>);

impl Default for Clock {
    fn default() -> Self {
        Clock(Arc::new(now_ms))
    }
}

impl std::fmt::Debug for Clock {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Clock")
    }
}

impl Clock {
    pub fn now(&self) -> i64 {
        (self.0)()
    }

    /// A clock that shows what the returned cell holds (tests move it).
    pub fn manual(start: i64) -> (Clock, Arc<AtomicI64>) {
        let cell = Arc::new(AtomicI64::new(start));
        let c = cell.clone();
        (Clock(Arc::new(move || c.load(Ordering::SeqCst))), cell)
    }

    /// The system clock moved by the number of milliseconds written in `file` (none or unreadable: not moved). For the
    /// interface tests (`ONEDESK_TEST_CLOCK_FILE` with `ONEDESK_TEST_HOOKS=1`).
    pub fn shifted_by_file(file: std::path::PathBuf) -> Clock {
        Clock(Arc::new(move || {
            let shift = std::fs::read_to_string(&file).ok().and_then(|s| s.trim().parse::<i64>().ok()).unwrap_or(0);
            now_ms() + shift
        }))
    }
}

impl Inner {
    /// The device alarms are set for and rung on: this person's device, or this computer's own id without a person.
    pub(crate) fn wake_device(&self) -> String {
        #[cfg(feature = "post")]
        if let Some(d) = self.this_device() {
            return d;
        }
        let dir = self.cfg.identity_dir.clone();
        self.read(|c| Ok(crate::journal::local_device(c, dir.as_deref()))).map(|d| compact(&d)).unwrap_or_default()
    }

    /// The plugin and kind declaration of `row` when its kind may wake (`wakes: true`).
    fn waking_kind(&self, row: &Row) -> Option<&'static Plugin> {
        let (p, k) = self.registry.kind_at(&row.kind, row.plugin_version.as_deref())?;
        k.wakes.then_some(p)
    }

    fn wake_row(&self, id: &str) -> KResult<Option<(i64, String)>> {
        self.read(|c| c.query_row("SELECT at, device FROM wakes WHERE resource = ?1", [id], |r| Ok((r.get(0)?, r.get(1)?))).optional())
    }

    /// `host.wake.get()` / `host.wake.set(at | null, { device? })`.
    pub(crate) async fn host_wake(&self, plugin: &'static Plugin, info: &CallInfo, op: &str, args: &Value) -> KResult<Value> {
        // Not in event handlers, pure computations or an AI's calls (the call after a save is the one pure call that may).
        if op == "set" && info.arming.is_none() && (info.event || info.pure || info.ai || (info.run_id.is_none() && !info.page_event)) {
            return Err(denied("notInteractive"));
        }
        // Its own resource: the one being armed, or the one the run, the page event or the drawing is about.
        let rid = info.arming.clone().or_else(|| info.resource_id.clone()).ok_or_else(|| denied("noResource"))?;
        let row = self.read(|c| store::get(c, &rid))?.filter(|r| r.deleted_at.is_none()).ok_or_else(|| not_found("resource"))?;
        if self.waking_kind(&row).is_none_or(|p| p.id != plugin.id) {
            return Err(denied("notWakes"));
        }
        let here = self.wake_device();
        match op {
            "get" => {
                let now = self.cfg.clock.now();
                Ok(match self.wake_row(&rid)? {
                    Some((at, device)) => json!({ "at": at, "device": device, "here": device == here, "now": now }),
                    None => json!({ "at": null, "now": now }),
                })
            }
            "set" => {
                // Only where the user acted on this very resource (补-28): its run, its page's event, the call after
                // its save. Not in event handlers, pure computations or an AI's calls.
                let allowed = info.arming.as_deref() == Some(rid.as_str())
                    || (!info.pure && !info.event && !info.ai && (info.run_id.is_some() || info.page_event) && info.resource_id.as_deref() == Some(rid.as_str()));
                if !allowed {
                    return Err(denied("notInteractive"));
                }
                let at = match args.get(0) {
                    None | Some(Value::Null) => None,
                    Some(v) => Some(v.as_f64().filter(|t| t.is_finite() && *t > 0.0 && *t < 1e15).ok_or_else(|| invalid_params("at"))? as i64),
                };
                let device = match args.get(1).and_then(|o| o.get("device")) {
                    None | Some(Value::Null) => self.wake_row(&rid)?.map(|(_, d)| d).unwrap_or_else(|| here.clone()),
                    Some(Value::String(d)) if d == "here" => here.clone(),
                    Some(Value::String(d)) if !d.is_empty() && d.len() <= 128 => compact(d),
                    Some(_) => return Err(invalid_params("device")),
                };
                // No environment, no scheduled run (补-28): said now, while the user is at the page.
                if at.is_some() && self.env_along(&row, true)?.is_none() {
                    return Err(invalid("noEnv"));
                }
                let audit = Some(if at.is_some() { "wake.set" } else { "wake.clear" }.to_string());
                self.execute(plugin.actor(), Command::Wake { resource: rid.clone(), at, device: device.clone(), audit }).await?;
                // An open page of it says when it wakes next: drawn again (after a ring, too).
                self.emit(format!("{}{rid}", topic::RESOURCE), None, None);
                Ok(json!({ "at": at, "device": device, "here": device == here }))
            }
            _ => Err(err_p(ErrorCode::UnknownMethod, &[("method", &format!("wake.{op}"))])),
        }
    }

    /// Right after the user saved `id`: when its kind may wake, its action `wake` with `{ saved: true, now }` sets the
    /// next alarm. Its failure never touches the save.
    pub(crate) async fn arm_wake(&self, id: &str) {
        let Ok(Some(row)) = self.read(|c| store::get(c, id)) else { return };
        let Some(plugin) = self.waking_kind(&row) else { return };
        if plugin.action(WAKE_ACTION).is_none() || !self.plugin_enabled(&plugin.id) {
            return;
        }
        let resource = match self.resource(&row).and_then(|r| serde_json::to_value(r).map_err(internal)) {
            Ok(r) => r,
            Err(_) => return,
        };
        let env = self.env_along(&row, true).ok().flatten().map(|(e, _)| e.id);
        let ctx = json!({ "target": format!("resource:{id}"), "resource": resource, "envId": env, "params": {}, "runId": null });
        let input = json!({ "saved": true, "now": self.cfg.clock.now() });
        let info = CallInfo { env_id: env, pure: true, resource_id: Some(id.to_string()), arming: Some(id.to_string()), ..Default::default() };
        match self.call_version(plugin, "actions", WAKE_ACTION, "", json!([ctx, input]), info, None, Some(ARM_TIMEOUT)).await {
            Ok(_) => self.emit(format!("{}{id}", topic::RESOURCE), None, None),
            Err(e) => eprintln!("onedesk: {} could not set its alarm after a save: {e}", row.kind),
        }
    }

    /// The alarm of `id` rings here: taken off, then the resource's `wake` runs (scheduled).
    async fn ring(&self, id: &str, at: i64, device: &str) {
        let now = self.cfg.clock.now();
        // Taken off first, so it never rings twice; the action sets the next one.
        let _ = self.pipeline.execute(Actor::Core, Command::Wake { resource: id.to_string(), at: None, device: device.to_string(), audit: None }).await;
        let Ok(Some(row)) = self.read(|c| store::get(c, id)) else { return };
        if row.deleted_at.is_some() {
            return;
        }
        let Some(plugin) = self.waking_kind(&row) else { return };
        let missed = now - at > MISSED_AFTER_MS;
        let refuse = |e: ProtocolError| Command::Refused { op: "wake".into(), object: id.to_string(), error: e };
        let Some(env) = self.env_along(&row, true).ok().flatten().map(|(e, _)| e.id) else {
            let _ = self.pipeline.execute(Actor::Core, refuse(invalid("noEnv"))).await;
            self.emit(topic2::AUDIT, None, None);
            return;
        };
        if missed {
            let _ = self.pipeline.execute(Actor::Core, Command::Audit { op: "wake.missed".into(), object: id.to_string(), summary: json!({ "at": at }) }).await;
        }
        let locale = self.config_param(crate::policy::UI_LANGUAGE).ok().flatten().map(|(_, v)| v).filter(|l| !l.is_empty());
        let p = RunStartParams {
            action: plugin.full(WAKE_ACTION),
            resource_id: Some(id.to_string()),
            target: format!("resource:{id}"),
            tab_id: String::new(),
            env_id: Some(env),
            input: [("at".to_string(), json!(at)), ("now".to_string(), json!(now)), ("missed".to_string(), json!(missed))].into_iter().collect(),
            params: Default::default(),
            locale,
            result_run: None,
        };
        if let Err(e) = self.run_start_from(p, None, None, true).await {
            let _ = self.pipeline.execute(Actor::Core, refuse(e)).await;
        }
        self.emit(topic2::AUDIT, None, None);
    }

    /// The alarms of this device due now (at most a few at a time).
    fn due_wakes(&self, now: i64) -> KResult<Vec<(String, i64, String)>> {
        let device = self.wake_device();
        self.read(|c| {
            let mut st = c.prepare_cached("SELECT resource, at, device FROM wakes WHERE device = ?1 AND at <= ?2 ORDER BY at LIMIT 20")?;
            let rows = st.query_map(rusqlite::params![device, now], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
            rows.collect::<Result<Vec<_>, _>>()
        })
    }

    /// Rings what is due now (the loop's step; tests call it after moving their clock).
    pub(crate) async fn ring_due(&self) -> usize {
        let _one = self.wake_lock.lock().await;
        let Ok(due) = self.due_wakes(self.cfg.clock.now()) else { return 0 };
        let mut rang = 0;
        for (id, at, device) in &due {
            // Still as it was (another ringing, or a sync, may have changed it meanwhile).
            if self.wake_row(id).ok().flatten().is_some_and(|(a, d)| a == *at && d == *device) {
                self.ring(id, *at, device).await;
                rang += 1;
            }
        }
        rang
    }
}

/// Rings the alarms of this device by themselves. Held weakly: it ends with the kernel.
pub(crate) async fn run(me: Weak<Inner>) {
    loop {
        tokio::time::sleep(TICK).await;
        let Some(k) = me.upgrade() else { return };
        k.ring_due().await;
    }
}
