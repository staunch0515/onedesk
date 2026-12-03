//! Stage 6 §10.7 (补-28, D578): alarms — at most one per resource; only a kind that says `wakes` sets one, for itself,
//! where the user acted on it; it rings on its device only, at its time, as a scheduled run of the resource's `wake` in
//! the resource's environment; late by more than five minutes it is a missed one; it travels with the journal.

mod common;
#[path = "common/devices.rs"]
mod devices;

use std::sync::atomic::Ordering;
use std::time::Duration;

use common::*;
use onedesk_kernel::wakes::Clock;
use serde_json::{json, Value};

const ALARM: &str = r#"
export default { activate(host) {
  host.pages.handle("clock", {
    async render(ctx) {
      if (!ctx.resource || !ctx.resource.id) return { view: [] };
      let got, set;
      try { got = await ctx.host.wake.get(); } catch (e) { got = { error: e.params && e.params.reason }; }
      try { await ctx.host.wake.set(1); set = "yes"; } catch (e) { set = e.params && e.params.reason; }
      return { view: [{ type: "text", id: "w", text: JSON.stringify({ got, set }) }] };
    },
  });
  host.actions.handle("wake", async (ctx, input) => {
    if (input.saved) {
      // The call after a save: pure, but for this resource's alarm.
      let wrote = "yes";
      try { await ctx.host.storage.set("x", "1"); } catch (e) { wrote = e.params && e.params.reason; }
      const at = ctx.resource.body.at;
      await ctx.host.wake.set(at ? Number(at) : null);
      await ctx.host.wake.set(at ? Number(at) : null).catch(() => {});
      return { output: { type: "none" }, data: { wrote } };
    }
    let asked = "yes";
    try { await ctx.host.ui.ask({ title: "Sure?", fields: [{ name: "a", label: "A" }] }); } catch (e) { asked = e.params && e.params.reason; }
    await ctx.host.ui.notify({ "en-US": "Time for " + ctx.resource.name }, "info", { system: true, target: "resource:" + ctx.resource.id });
    const next = ctx.resource.body.next;
    if (next) await ctx.host.wake.set(Number(next));
    return { output: { type: "text", text: JSON.stringify({ input, scheduled: !!ctx.scheduled, env: ctx.envId, asked }) } };
  });
  host.actions.handle("set", async (ctx, input) => {
    let r;
    try { r = await ctx.host.wake.set(input.at === null ? null : Number(input.at), input.device ? { device: input.device } : undefined); } catch (e) { r = e.params && e.params.reason; }
    let system;
    try { await ctx.host.ui.notify("x", null, { system: true }); system = "yes"; } catch (e) { system = e.params && e.params.reason; }
    return { output: { type: "text", text: JSON.stringify({ r, system }) } };
  });
  host.events.on("resource.changed", async (ctx, e) => {
    let r = "yes";
    try { await ctx.host.wake.set(5); } catch (err) { r = err.params && err.params.reason; }
    await ctx.host.storage.set("event:" + e.id, r);
  });
} };
"#;

fn alarm() -> Value {
    json!({
        "kinds": [
            { "id": "clock", "label": "Clock", "icon": "alarm-clock", "tree": "resources", "page": "clock", "wakes": true, "defaults": { "at": "", "next": "" } },
            { "id": "plain", "label": "Plain", "icon": "box", "tree": "resources", "page": "clock", "defaults": {} }
        ],
        "pages": [{ "id": "clock", "actions": [] }],
        "actions": [
            { "id": "wake", "label": "Wake", "kinds": ["clock"], "output": "text" },
            { "id": "set", "label": "Set", "kinds": ["clock", "plain"], "output": "text" }
        ],
        "events": ["resource.changed"]
    })
}

const T0: i64 = 1_800_000_000_000;
const MIN: i64 = 60_000;

struct One {
    env: Env,
    c: Client,
    clock: std::sync::Arc<std::sync::atomic::AtomicI64>,
}

async fn one() -> One {
    let tmp = tempfile::tempdir().unwrap();
    let plugins = plugins_with(tmp.path(), &[("t.alarm", alarm(), ALARM)]);
    let (clock, cell) = Clock::manual(T0);
    let env = open_with(tmp, &plugins, onedesk_kernel::KernelConfig { clock, ..config_for(&plugins) });
    let c = Client::in_proc(env.kernel.clone());
    c.hello().await;
    One { env, c, clock: cell }
}

async fn default_env(c: &Client) -> String {
    c.ok("tree.children", json!({ "tree": "env" })).await["nodes"][0]["key"].as_str().unwrap().to_string()
}

async fn make(c: &Client, kind: &str, changes: Value) -> String {
    c.ok("page.save", json!({ "target": format!("new:t.alarm:{kind}"), "changes": changes })).await["page"]["resourceId"].as_str().unwrap().to_string()
}

async fn shown(c: &Client, id: &str) -> Value {
    let p = c.ok("page.resolve", json!({ "target": format!("resource:{id}"), "context": {} })).await;
    let text = p["view"].as_array().unwrap().iter().find(|n| n["id"] == "w").unwrap()["text"].as_str().unwrap().to_string();
    serde_json::from_str(&text).unwrap()
}

async fn run_action(c: &Client, id: &str, input: Value) -> Value {
    let run = c
        .ok("run.start", json!({ "action": "t.alarm:set", "resourceId": id, "target": format!("resource:{id}"), "tabId": "t", "input": input }))
        .await;
    let rid = run["id"].as_str().or(run.as_str()).unwrap().to_string();
    let r = ended(c, &rid).await;
    serde_json::from_str(r["output"]["text"].as_str().unwrap()).unwrap()
}

async fn ended(c: &Client, id: &str) -> Value {
    for _ in 0..200 {
        let r = c.ok("run.get", json!({ "id": id })).await;
        if r["status"] != "running" {
            return r;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    panic!("run {id} never ended");
}

async fn scheduled(c: &Client, id: &str) -> Vec<Value> {
    let list = c.ok("run.listFor", json!({ "id": id })).await;
    let runs = list.as_array().cloned().or_else(|| list["runs"].as_array().cloned()).unwrap_or_default();
    let mut out = Vec::new();
    for r in runs.into_iter().filter(|r| r["source"] == "scheduled") {
        out.push(ended(c, r["id"].as_str().unwrap()).await);
    }
    out
}

fn audit_ops(env: &Env) -> Vec<(String, String)> {
    let db = rusqlite::Connection::open(env.kernel.db_path()).unwrap();
    let mut st = db.prepare("SELECT op, object FROM audit ORDER BY rowid").unwrap();
    st.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap().map(Result::unwrap).collect()
}

#[tokio::test]
async fn saving_sets_the_alarm_and_it_rings_at_its_time_as_a_scheduled_run_in_the_page_environment() {
    let o = one().await;
    let env = default_env(&o.c).await;
    let id = make(&o.c, "clock", json!({ "name": "Daily", "defaultEnv": env, "body.at": (T0 + 10 * MIN).to_string(), "body.next": (T0 + 24 * 60 * MIN).to_string() })).await;
    // Saved: the kernel called `wake` with `{ saved }` and it set the alarm (and could write nothing else).
    let w = shown(&o.c, &id).await;
    assert_eq!(w["got"]["at"], json!(T0 + 10 * MIN));
    assert_eq!(w["got"]["here"], json!(true));
    assert_eq!(w["got"]["now"], json!(T0));
    // Drawing the page is not where the user acted: no setting there.
    assert_eq!(w["set"], "notInteractive");

    // Not yet.
    o.clock.store(T0 + 9 * MIN, Ordering::SeqCst);
    assert_eq!(o.env.kernel.ring_due_for_test().await, 0);
    // 10:00 — it rings once.
    o.clock.store(T0 + 10 * MIN, Ordering::SeqCst);
    assert_eq!(o.env.kernel.ring_due_for_test().await, 1);
    assert_eq!(o.env.kernel.ring_due_for_test().await, 0);
    let runs = scheduled(&o.c, &id).await;
    assert_eq!(runs.len(), 1, "{runs:?}");
    let out: Value = serde_json::from_str(runs[0]["output"]["text"].as_str().unwrap()).unwrap();
    assert_eq!(out["scheduled"], json!(true));
    assert_eq!(out["env"], json!(env));
    assert_eq!(out["input"]["at"], json!(T0 + 10 * MIN));
    assert_eq!(out["input"]["missed"], json!(false));
    // Nobody at the page to answer.
    assert_eq!(out["asked"], "scheduled");
    assert_eq!(runs[0]["envId"], json!(env));
    // The action set the next one.
    assert_eq!(shown(&o.c, &id).await["got"]["at"], json!(T0 + 24 * 60 * MIN));
    let ops = audit_ops(&o.env);
    assert!(ops.iter().any(|(op, obj)| op == "wake.set" && obj == &id), "{ops:?}");
}

#[tokio::test]
async fn an_alarm_of_another_device_does_not_ring_here() {
    let o = one().await;
    let env = default_env(&o.c).await;
    let id = make(&o.c, "clock", json!({ "name": "Elsewhere", "defaultEnv": env })).await;
    let r = run_action(&o.c, &id, json!({ "at": T0 + MIN, "device": "the-other-mac" })).await;
    assert_eq!(r["r"]["device"], "the-other-mac");
    assert_eq!(r["r"]["here"], json!(false));
    o.clock.store(T0 + 60 * MIN, Ordering::SeqCst);
    assert_eq!(o.env.kernel.ring_due_for_test().await, 0);
    assert!(scheduled(&o.c, &id).await.is_empty());
    // Moved here, it rings.
    run_action(&o.c, &id, json!({ "at": T0 + 61 * MIN, "device": "here" })).await;
    o.clock.store(T0 + 61 * MIN, Ordering::SeqCst);
    assert_eq!(o.env.kernel.ring_due_for_test().await, 1);
}

#[tokio::test]
async fn opened_ten_minutes_late_the_alarm_rings_as_a_missed_one() {
    let o = one().await;
    let env = default_env(&o.c).await;
    let id = make(&o.c, "clock", json!({ "name": "Late", "defaultEnv": env, "body.at": (T0 + 10 * MIN).to_string() })).await;
    o.clock.store(T0 + 20 * MIN, Ordering::SeqCst);
    assert_eq!(o.env.kernel.ring_due_for_test().await, 1);
    let runs = scheduled(&o.c, &id).await;
    let out: Value = serde_json::from_str(runs[0]["output"]["text"].as_str().unwrap()).unwrap();
    assert_eq!(out["input"]["missed"], json!(true));
    assert_eq!(out["input"]["at"], json!(T0 + 10 * MIN));
    assert!(audit_ops(&o.env).iter().any(|(op, obj)| op == "wake.missed" && obj == &id));
}

#[tokio::test]
async fn without_an_environment_no_alarm_is_set_and_none_rings() {
    let o = one().await;
    // Saved without an environment: the call after the save cannot set it.
    let id = make(&o.c, "clock", json!({ "name": "No env", "body.at": (T0 + MIN).to_string() })).await;
    assert_eq!(shown(&o.c, &id).await["got"]["at"], Value::Null);
    let r = run_action(&o.c, &id, json!({ "at": T0 + MIN })).await;
    assert_eq!(r["r"], "noEnv");
    // Set with one, then the environment taken away: refused when it rings, nothing runs.
    let env = default_env(&o.c).await;
    o.c.ok("page.save", json!({ "target": format!("resource:{id}"), "changes": { "defaultEnv": env } })).await;
    assert_eq!(shown(&o.c, &id).await["got"]["at"], json!(T0 + MIN));
    o.c.ok("page.save", json!({ "target": format!("resource:{id}"), "changes": { "defaultEnv": "", "body.at": (T0 + 2 * MIN).to_string() } })).await;
    // That save could not move it (no environment); the one there rings and is refused.
    o.clock.store(T0 + MIN, Ordering::SeqCst);
    assert_eq!(o.env.kernel.ring_due_for_test().await, 1);
    assert!(scheduled(&o.c, &id).await.is_empty());
    assert!(audit_ops(&o.env).iter().any(|(op, obj)| op == "wake" && obj == &id), "{:?}", audit_ops(&o.env));
}

#[tokio::test]
async fn only_a_kind_that_wakes_sets_one_and_only_where_the_user_acted() {
    let o = one().await;
    let env = default_env(&o.c).await;
    let plain = make(&o.c, "plain", json!({ "name": "Plain", "defaultEnv": env })).await;
    let r = run_action(&o.c, &plain, json!({ "at": T0 + MIN })).await;
    assert_eq!(r["r"], "notWakes");
    // The system's notification only from a scheduled run.
    assert_eq!(r["system"], "notScheduled");
    // An event handler (the resource changed) may not set it.
    let id = make(&o.c, "clock", json!({ "name": "Evented", "defaultEnv": env })).await;
    let mut seen: Option<String> = None;
    for _ in 0..200 {
        let db = rusqlite::Connection::open(o.env.kernel.db_path()).unwrap();
        seen = db.query_row("SELECT value FROM plugin_storage WHERE plugin = 't.alarm' AND key = ?1", [format!("event:{id}")], |r| r.get(0)).ok();
        if seen.is_some() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert_eq!(seen.as_deref(), Some("\"notInteractive\""));
    // The call after a save writes nothing but the alarm.
    let ops = audit_ops(&o.env);
    assert!(!ops.iter().any(|(op, _)| op == "plugin.storage"), "{ops:?}");
}

#[tokio::test]
async fn an_alarm_set_on_one_computer_is_known_on_the_other_which_does_not_ring_it() {
    let (clock, cell) = Clock::manual(T0);
    let (ds, _plugins) = devices::devices_with(2, &[("t.alarm", alarm(), ALARM)], Some(clock)).await;
    let (a, b) = (&ds[0], &ds[1]);
    let env = default_env(&a.c).await;
    let id = make(&a.c, "clock", json!({ "name": "Shared", "defaultEnv": env, "body.at": (T0 + 10 * MIN).to_string() })).await;
    devices::settle_all(&ds).await;
    let on_b = shown(&b.c, &id).await;
    assert_eq!(on_b["got"]["at"], json!(T0 + 10 * MIN));
    assert_eq!(on_b["got"]["here"], json!(false));
    cell.store(T0 + 10 * MIN, Ordering::SeqCst);
    assert_eq!(b.kernel().ring_due_for_test().await, 0);
    assert_eq!(a.kernel().ring_due_for_test().await, 1);
    // A took it off to ring it: B hears that too.
    devices::settle_all(&ds).await;
    assert_eq!(shown(&b.c, &id).await["got"]["at"], Value::Null);
}

#[test]
fn a_kind_that_wakes_needs_its_wake_action_and_is_a_permission() {
    let tmp = tempfile::tempdir().unwrap();
    let mut bad = alarm();
    bad["actions"] = json!([{ "id": "set", "label": "Set", "kinds": ["clock"], "output": "text" }]);
    let plugins = plugins_with(tmp.path(), &[("t.alarm", bad, ALARM), ("t.alarm2", alarm(), ALARM)]);
    let reg = onedesk_kernel::manifest::Registry::scan(&plugins);
    let rejected = reg.rejected();
    assert!(rejected.iter().any(|r| r.reason == "wakesWithoutAction"), "{rejected:?}");
    let good = reg.plugin("t.alarm2").unwrap();
    assert!(good.permissions().iter().any(|a| a == "wakes:t.alarm2:clock"), "{:?}", good.permissions());
}
