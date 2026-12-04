// The schedule (日程, stage 6 §10.3, 书-25): a desk calendar. Its rows say when (once; every day, every working day,
// every week, every month at a time) and what (run a flow, or just a line to be reminded of). Its reminder sources are
// plugins that list things to do with a due date (`onedesk.task-source/1`): the person adds the ones they want. The
// page shows what is overdue, today, this week and what was missed.
//
// It keeps one alarm (the kernel's `host.wake`, 补-28): after each save it works out the next time and sets it; when
// it rings (`wake`, a scheduled run) it does what is due, reminds of what falls due, and sets the next one. Missed
// times are only noted, never caught up on.

import { bodyNow, NONE, refOf, say, str } from "./common.js";
import { runAction } from "./flow.js";

export const SOURCE = "onedesk.task-source/1";
const DAY = 24 * 3600 * 1000;
const MAX_MISSED = 50;
const REPEATS = ["once", "daily", "weekdays", "weekly", "monthly"];
export const DEFAULT_REMIND = "1,0";
export const DEFAULT_REMIND_AT = "09:00";

const pad = (n) => String(n).padStart(2, "0");

/** `HH:MM` → [hours, minutes], or null. */
export function parseTime(s) {
  const m = /^(\d{1,2}):(\d{2})$/.exec(str(s).trim());
  if (!m) return null;
  const h = Number(m[1]);
  const mi = Number(m[2]);
  return h < 24 && mi < 60 ? [h, mi] : null;
}

/** `YYYY-MM-DD` → [year, month (0-based), day], or null. */
export function parseDate(s) {
  const m = /^(\d{4})-(\d{2})-(\d{2})/.exec(str(s).trim());
  return m ? [Number(m[1]), Number(m[2]) - 1, Number(m[3])] : null;
}

const local = (y, mo, d, h = 0, mi = 0) => new Date(y, mo, d, h, mi, 0, 0).getTime();

/** The local day of a time, `YYYY-MM-DD`. */
export function dayOf(ms) {
  const d = new Date(ms);
  return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}`;
}

/** The local time of day, `HH:MM`. */
const timeOf = (ms) => {
  const d = new Date(ms);
  return `${pad(d.getHours())}:${pad(d.getMinutes())}`;
};

/** A row of the schedule as kept: what repeats, from which day, at what time, what to run, what to say. */
export function rowsOf(b) {
  return (Array.isArray(b && b.items) ? b.items : [])
    .filter((r) => r && typeof r === "object")
    .map((r) => ({ repeat: REPEATS.includes(r.repeat) ? r.repeat : "once", date: str(r.date), time: str(r.time), flow: refOf(r.flow), note: str(r.note) }));
}

/** What is wrong with a row, or "" (a word for the page). */
export function rowProblem(r) {
  if (!parseTime(r.time)) return "time";
  if ((r.repeat === "once" || r.repeat === "weekly" || r.repeat === "monthly") && !parseDate(r.date)) return "date";
  if (!r.flow && !r.note.trim()) return "what";
  return "";
}

/** The first time row `r` happens strictly after `after` (ms), or null. */
export function nextOf(r, after) {
  const t = parseTime(r.time);
  if (!t || rowProblem(r)) return null;
  const d0 = parseDate(r.date);
  if (r.repeat === "once") {
    const x = local(d0[0], d0[1], d0[2], t[0], t[1]);
    return x > after ? x : null;
  }
  const a = new Date(after);
  let day = [a.getFullYear(), a.getMonth(), a.getDate()];
  // Not before the day it starts from.
  if (d0 && local(d0[0], d0[1], d0[2]) > local(day[0], day[1], day[2])) day = d0;
  const weekday = d0 ? new Date(local(d0[0], d0[1], d0[2])).getDay() : -1;
  for (let i = 0; i < 400; i += 1) {
    const x = local(day[0], day[1], day[2] + i, t[0], t[1]);
    if (x <= after) continue;
    const d = new Date(x);
    if (r.repeat === "daily") return x;
    if (r.repeat === "weekdays" && d.getDay() >= 1 && d.getDay() <= 5) return x;
    if (r.repeat === "weekly" && d.getDay() === weekday) return x;
    if (r.repeat === "monthly" && d.getDate() === d0[2]) return x;
  }
  return null;
}

/** The days before a due day to remind on (`"1,0"`: the day before and the day itself). */
export function remindDays(b) {
  const raw = str(b && b.remind).trim() || DEFAULT_REMIND;
  const days = raw.split(/[,，\s]+/).map((x) => Number(x)).filter((n) => Number.isInteger(n) && n >= 0 && n <= 60);
  return days.length ? [...new Set(days)] : [0];
}

const remindAtOf = (b) => parseTime(str(b && b.remindAt)) || parseTime(DEFAULT_REMIND_AT);

/** The plugins chosen as reminder sources (a `multi` field: ids joined by commas). */
export const sourcesOf = (b) => str(b && b.sources).split(",").map((x) => x.trim()).filter(Boolean);

/** The next time reminders are looked at, after `after`: every day at the reminder time (when there are sources). */
function nextRemind(b, after) {
  if (!sourcesOf(b).length) return null;
  const [h, mi] = remindAtOf(b);
  const a = new Date(after);
  for (let i = 0; i < 2; i += 1) {
    const x = local(a.getFullYear(), a.getMonth(), a.getDate() + i, h, mi);
    if (x > after) return x;
  }
  return null;
}

/** The next time to wake after `after`: the nearest row, or the daily look at the reminders. */
export function nextWake(b, after) {
  const times = rowsOf(b).map((r) => nextOf(r, after)).concat([nextRemind(b, after)]).filter((x) => typeof x === "number");
  return times.length ? Math.min(...times) : null;
}

/** A due date as the local day `YYYY-MM-DD` (a source may give a day or a time). */
export function dueDay(due) {
  if (typeof due === "number" && Number.isFinite(due)) return dayOf(due);
  const s = str(due).trim();
  if (/^\d{4}-\d{2}-\d{2}$/.test(s)) return s;
  const t = Date.parse(s);
  return Number.isFinite(t) ? dayOf(t) : "";
}

/** Whole days from local day `from` to local day `to` (both `YYYY-MM-DD`). */
export function daysBetween(from, to) {
  const a = parseDate(from);
  const b = parseDate(to);
  if (!a || !b) return NaN;
  return Math.round((Date.UTC(b[0], b[1], b[2]) - Date.UTC(a[0], a[1], a[2])) / DAY);
}

/** Asks the chosen sources for what they have to do; only what has a due date. `{ plugin, label, tasks, error }` each. */
export async function askSources(ctx, b) {
  const out = [];
  for (const plugin of sourcesOf(b)) {
    try {
      const r = await ctx.host.interfaces.call(SOURCE, "list", {}, { plugin });
      const data = (r && r.data) || {};
      const tasks = (Array.isArray(data.tasks) ? data.tasks : [])
        .filter((x) => x && (typeof x.id === "string" || typeof x.id === "number") && typeof x.title === "string")
        .map((x) => ({ id: String(x.id), title: x.title.trim().slice(0, 300), due: dueDay(x.due), target: typeof x.target === "string" ? x.target : "" }))
        .filter((x) => x.due);
      out.push({ plugin, label: str(data.label) || plugin, tasks, error: str(data.error) });
    } catch {
      out.push({ plugin, label: plugin, tasks: [], error: "failed" });
    }
  }
  return out;
}

/** The plugins that can be reminder sources, as options. */
async function sourceOptions(ctx) {
  let list = [];
  try {
    list = await ctx.host.interfaces.list(SOURCE);
  } catch {
    list = [];
  }
  const opts = [];
  for (const s of Array.isArray(list) ? list : []) {
    if (!s || !s.plugin) continue;
    let label = str(s.name) || s.plugin;
    try {
      const r = await ctx.host.interfaces.call(SOURCE, "list", {}, { plugin: s.plugin });
      if (r && r.data && typeof r.data.label === "string" && r.data.label) label = r.data.label;
    } catch {
      // keep its id
    }
    opts.push({ value: s.plugin, label });
  }
  return opts;
}

/** What a row does, in words. */
async function whatOf(ctx, r) {
  if (r.flow) {
    let name = "";
    try {
      const f = await ctx.host.resources.get(r.flow);
      name = f ? f.name : "";
    } catch {
      name = "";
    }
    return say(ctx, "schedule.runs", { name: name || "—" });
  }
  return r.note;
}

const whenText = (ctx, ms, now) => {
  const d = dayOf(ms);
  const n = daysBetween(dayOf(now), d);
  if (n === 0) return say(ctx, "schedule.todayAt", { time: timeOf(ms) });
  if (n === 1) return say(ctx, "schedule.tomorrowAt", { time: timeOf(ms) });
  return `${d} ${timeOf(ms)}`;
};

/** The day alone: today, tomorrow, or the date. */
const dayText = (ctx, ms, now) => {
  const n = daysBetween(dayOf(now), dayOf(ms));
  return n === 0 ? say(ctx, "schedule.dayToday") : n === 1 ? say(ctx, "schedule.dayTomorrow") : dayOf(ms);
};

/** The schedule page. */
export async function renderSchedule(ctx) {
  const b = bodyNow(ctx);
  const res = ctx.resource || {};
  let wake = null;
  if (res.id) {
    try {
      wake = await ctx.host.wake.get();
    } catch {
      wake = null;
    }
  }
  const now = wake && typeof wake.now === "number" ? wake.now : Date.now();
  const options = await sourceOptions(ctx);
  const view = [];

  // When it wakes next, and where.
  if (res.id) {
    const env = res.defaultEnv || (res.inheritedEnv && res.inheritedEnv.envId);
    let head;
    if (!env) head = { text: say(ctx, "schedule.noEnv"), tone: "danger" };
    else if (wake && typeof wake.at === "number") head = { text: say(ctx, wake.here ? "schedule.nextHere" : "schedule.nextThere", { when: whenText(ctx, wake.at, now) }), tone: "muted" };
    else head = { text: say(ctx, "schedule.nothing"), tone: "muted" };
    view.push({ type: "text", id: "next", ...head });
  }

  view.push({
    type: "form",
    id: "items",
    layout: "stack",
    fields: [
      {
        name: "items",
        label: ctx.t("field.items"),
        kind: "rows",
        bind: "body.items",
        hint: ctx.t("field.items.hint"),
        columns: [
          { name: "repeat", label: ctx.t("col.repeat"), kind: "enum", options: REPEATS.map((v) => ({ value: v, label: ctx.t(`repeat.${v}`) })) },
          { name: "date", label: ctx.t("col.date"), kind: "date" },
          { name: "time", label: ctx.t("col.time"), kind: "text" },
          { name: "flow", label: ctx.t("col.flow"), kind: "ref", kinds: ["flow"] },
          { name: "note", label: ctx.t("col.note"), kind: "text" },
        ],
      },
    ],
  });
  const bad = rowsOf(b).map((r, i) => [i, rowProblem(r)]).filter(([, p]) => p);
  if (bad.length) view.push({ type: "text", id: "bad", text: bad.map(([i, p]) => say(ctx, `schedule.bad.${p}`, { n: i + 1 })).join("\n"), tone: "danger" });

  view.push({
    type: "form",
    id: "remind",
    layout: "stack",
    fields: [
      { name: "sources", label: ctx.t("field.sources"), kind: "multi", bind: "body.sources", options, hint: ctx.t(options.length ? "field.sources.hint" : "field.sources.none") },
      { name: "remind", label: ctx.t("field.remind"), kind: "text", bind: "body.remind", placeholder: DEFAULT_REMIND, hint: ctx.t("field.remind.hint") },
      { name: "remindAt", label: ctx.t("field.remindAt"), kind: "text", bind: "body.remindAt", placeholder: DEFAULT_REMIND_AT },
    ],
  });
  if (!res.id) return { view, actions: ["save"] };

  // Overdue, today, this week (own rows and the sources' due dates); missed.
  const today = dayOf(now);
  const lines = { overdue: [], today: [], week: [] };
  // A line that repeats is written once, under “Routine” (a desk calendar says “every day” once), so the deadlines and
  // the things that happen once stand out above it.
  const routine = [];
  for (const r of rowsOf(b)) {
    const x = nextOf(r, now - 60 * 1000);
    if (x === null) continue;
    const target = r.flow ? `resource:${r.flow}` : `resource:${res.id}`;
    if (r.repeat !== "once") {
      routine.push({ sort: x, cells: [say(ctx, "schedule.every", { repeat: say(ctx, `repeat.${r.repeat}`), time: timeOf(x), day: dayText(ctx, x, now) }), await whatOf(ctx, r), say(ctx, "schedule.mine")], target });
      continue;
    }
    const n = daysBetween(today, dayOf(x));
    if (n <= 7) lines[n === 0 ? "today" : "week"].push({ sort: x, cells: [whenText(ctx, x, now), await whatOf(ctx, r), say(ctx, "schedule.mine")], target });
  }
  const sources = await askSources(ctx, b);
  for (const s of sources) {
    for (const t of s.tasks) {
      const n = daysBetween(today, t.due);
      const where = n < 0 ? "overdue" : n === 0 ? "today" : n <= 7 ? "week" : null;
      if (where) lines[where].push({ sort: Date.parse(t.due) || 0, cells: [say(ctx, "schedule.due", { due: t.due }), t.title, s.label], target: t.target || `resource:${res.id}` });
    }
  }
  const failed = sources.filter((s) => s.error);
  if (failed.length) view.push({ type: "text", id: "sourceErrors", text: failed.map((s) => say(ctx, "schedule.sourceFailed", { name: s.label })).join("\n"), tone: "danger" });
  const cols = [{ key: "when", label: say(ctx, "col.when") }, { key: "what", label: say(ctx, "col.what") }, { key: "from", label: say(ctx, "col.from") }];
  for (const part of ["overdue", "today", "week"]) {
    const list = lines[part].sort((x, y) => x.sort - y.sort);
    view.push({ type: "text", id: `${part}Title`, text: `**${say(ctx, `schedule.${part}`)}**`, format: "markdown" });
    if (!list.length) view.push({ type: "text", id: `${part}Empty`, text: say(ctx, "schedule.none"), tone: "muted" });
    else view.push({ type: "table", id: part, columns: cols, rows: list.map((x) => x.cells), rowTargets: list.map((x) => x.target) });
  }
  if (routine.length) {
    const list = routine.sort((x, y) => x.sort - y.sort);
    view.push({ type: "text", id: "routineTitle", text: `**${say(ctx, "schedule.routine")}**`, format: "markdown" });
    view.push({ type: "table", id: "routine", columns: cols, rows: list.map((x) => x.cells), rowTargets: list.map((x) => x.target) });
  }
  const missed = Array.isArray(b.missed) ? b.missed : [];
  view.push({ type: "text", id: "missedTitle", text: `**${say(ctx, "schedule.missed")}**`, format: "markdown" });
  if (!missed.length) view.push({ type: "text", id: "missedEmpty", text: say(ctx, "schedule.none"), tone: "muted" });
  else
    view.push({
      type: "table",
      id: "missed",
      columns: [{ key: "when", label: say(ctx, "col.when") }, { key: "what", label: say(ctx, "col.what") }],
      rows: missed.slice().reverse().map((m) => [`${dayOf(Number(m.at) || 0)} ${timeOf(Number(m.at) || 0)}`, str(m.what)]),
    });
  return { view, actions: wake && typeof wake.at === "number" && !wake.here ? ["save", "here"] : ["save"] };
}

/** “Wake on this computer”: the alarm moves here. */
export async function scheduleEvent(ctx, event) {
  if (event !== "here") throw new Error(`unknown event ${event}`);
  const w = await ctx.host.wake.get();
  const at = w && typeof w.at === "number" ? w.at : nextWake(bodyNow(ctx), Date.now());
  await ctx.host.wake.set(at, { device: "here" });
  return { message: ctx.t("schedule.movedHere") };
}

/** What falls due at `at` among the sources' tasks (on a reminder day, at the reminder time). */
function remindersAt(b, at, sources) {
  const [h, mi] = remindAtOf(b);
  const d = new Date(at);
  if (d.getHours() !== h || d.getMinutes() !== mi) return [];
  const days = remindDays(b);
  const out = [];
  for (const s of sources) for (const t of s.tasks) if (days.includes(daysBetween(dayOf(at), t.due))) out.push({ ...t, source: s.label });
  return out;
}

/**
 * `wake`: after a save (`{ saved, now }`) only sets the next alarm. When it rings (`{ at, now, missed }`): the rows due
 * at that time are done (a flow run, or a line said in a notification), what falls due is reminded of; a missed time
 * is only noted. Then the next alarm.
 */
export async function wakeAction(ctx, input) {
  const res = ctx.resource;
  const b = (res && res.body) || {};
  const now = Number(input && input.now) || Date.now();
  const setNext = async () => {
    try {
      await ctx.host.wake.set(nextWake(b, now));
    } catch {
      // No environment: the page says so.
    }
  };
  if (input && input.saved) {
    await setNext();
    return { output: NONE };
  }
  const at = Number(input && input.at) || now;
  const due = rowsOf(b).filter((r) => nextOf(r, at - 60 * 1000) === at);
  const reminders = remindersAt(b, at, await askSources(ctx, b));
  const said = [];
  if (input && input.missed) {
    const what = [...(await Promise.all(due.map((r) => whatOf(ctx, r)))), ...reminders.map((t) => say(ctx, "schedule.dueOf", { title: t.title, due: t.due }))];
    if (what.length) {
      const missed = (Array.isArray(b.missed) ? b.missed : []).concat([{ at, what: what.join("；") }]).slice(-MAX_MISSED);
      await ctx.host.resources.update(res.id, { "body.missed": missed });
      said.push(say(ctx, "schedule.wasMissed", { n: what.length }));
    }
  } else {
    for (const r of due) {
      if (r.flow) {
        let flow = null;
        try {
          flow = await ctx.host.resources.get(r.flow);
        } catch {
          flow = null;
        }
        if (!flow) {
          said.push(say(ctx, "schedule.flowGone"));
          continue;
        }
        const out = await runAction({ ...ctx, resource: flow, params: {} });
        const text = out && out.output && out.output.text ? out.output.text : "";
        const line = say(ctx, "schedule.ran", { name: flow.name, result: text });
        said.push(line);
        await ctx.host.ui.notify(line, out && out.failed ? "warning" : "info", { system: true, target: `resource:${flow.id}` });
      } else {
        said.push(r.note);
        await ctx.host.ui.notify(r.note, "info", { system: true, target: `resource:${res.id}` });
      }
    }
    for (const t of reminders) {
      const line = say(ctx, "schedule.dueOf", { title: t.title, due: t.due });
      said.push(line);
      await ctx.host.ui.notify(line, "warning", { system: true, target: t.target || `resource:${res.id}` });
    }
  }
  await setNext();
  return { output: { type: "text", text: said.length ? said.join("\n") : say(ctx, "schedule.nothingDue") } };
}

/**
 * `onedesk.task-source/1` of the runbook: the runs of a flow waiting for someone to confirm a step. A step with a
 * time limit (`timeout`, hours) is due that long after it started waiting.
 */
export async function waitingTasks(ctx) {
  const tasks = [];
  for (const log of await ctx.host.resources.list({ kind: "log" })) {
    const lb = log.body || {};
    if (lb.status !== "waiting") continue;
    const entry = Object.entries(lb.steps || {}).find(([, r]) => r && r.state === "waiting");
    if (!entry) continue;
    const [stepId, rec] = entry;
    let hours = 0;
    try {
      const step = await ctx.host.resources.get(stepId);
      hours = Number(str(step && step.body && step.body.timeout).trim()) || 0;
    } catch {
      hours = 0;
    }
    const since = Number(rec.at) || Number(lb.started) || 0;
    tasks.push({
      id: log.id,
      title: say(ctx, "task.waiting", { log: log.name, step: str(rec.name) }),
      at: since ? new Date(since).toISOString() : "",
      ...(hours > 0 && since ? { due: since + hours * 3600 * 1000 } : {}),
      target: lb.flow ? `resource:${lb.flow}` : `resource:${log.id}`,
    });
  }
  return { output: NONE, data: { label: say(ctx, "task.label"), tasks } };
}
