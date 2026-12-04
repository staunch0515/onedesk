import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
// @ts-ignore plain JS modules, no types
import plugin from "./main.js";
// @ts-ignore
import { daysBetween, dueDay, nextOf, nextWake, remindDays, rowProblem } from "./schedule.js";
import { checkView, registry } from "../../plugins/_testing/view-check";

const locale = (f: string) => JSON.parse(readFileSync(new URL(`./locales/${f}.json`, import.meta.url), "utf8"));
const ZH = locale("zh-CN");
const EN = locale("en-US");
const t = (key: string) => ({ "en-US": EN[key] ?? key, "zh-CN": ZH[key] ?? key });
const R = "org.onedesk.runbook";
const k = (s: string) => `${R}:${s}`;
const at = (y: number, mo: number, d: number, h = 0, mi = 0) => new Date(y, mo - 1, d, h, mi).getTime();
const row = (o: Record<string, string>) => ({ repeat: "once", date: "", time: "", flow: "", note: "", ...o });

describe("when a schedule's rows happen (stage 6 §10.3)", () => {
  // 2026-12-04 is a Friday.
  const fri10 = at(2026, 12, 4, 10, 0);

  it("once, every day, every working day, every week, every month", () => {
    expect(nextOf(row({ repeat: "once", date: "2026-12-05", time: "09:00", note: "x" }), fri10)).toBe(at(2026, 12, 5, 9));
    expect(nextOf(row({ repeat: "once", date: "2026-12-03", time: "09:00", note: "x" }), fri10)).toBeNull();
    expect(nextOf(row({ repeat: "daily", time: "09:00", note: "x" }), fri10)).toBe(at(2026, 12, 5, 9));
    expect(nextOf(row({ repeat: "daily", time: "11:30", note: "x" }), fri10)).toBe(at(2026, 12, 4, 11, 30));
    // Saturday and Sunday skipped.
    expect(nextOf(row({ repeat: "weekdays", time: "09:00", note: "x" }), fri10)).toBe(at(2026, 12, 7, 9));
    // 2026-12-01 is a Tuesday.
    expect(nextOf(row({ repeat: "weekly", date: "2026-12-01", time: "09:00", note: "x" }), fri10)).toBe(at(2026, 12, 8, 9));
    expect(nextOf(row({ repeat: "monthly", date: "2026-11-25", time: "09:00", note: "x" }), fri10)).toBe(at(2026, 12, 25, 9));
    // Not before the day it starts from.
    expect(nextOf(row({ repeat: "daily", date: "2026-12-10", time: "09:00", note: "x" }), fri10)).toBe(at(2026, 12, 10, 9));
    // The 31st: months without one are skipped.
    expect(nextOf(row({ repeat: "monthly", date: "2026-10-31", time: "09:00", note: "x" }), at(2026, 11, 1))).toBe(at(2026, 12, 31, 9));
  });

  it("a row with something missing says what, and never wakes", () => {
    expect(rowProblem(row({ repeat: "daily", time: "9", note: "x" }))).toBe("time");
    expect(rowProblem(row({ repeat: "weekly", time: "09:00", note: "x" }))).toBe("date");
    expect(rowProblem(row({ repeat: "daily", time: "09:00" }))).toBe("what");
    expect(nextOf(row({ repeat: "daily", time: "09:00" }), fri10)).toBeNull();
  });

  it("the next wake: the nearest row, or the daily look at the deadlines when there are sources", () => {
    const b = { items: [row({ repeat: "daily", time: "18:00", note: "x" })], sources: "", remindAt: "09:00" };
    expect(nextWake(b, fri10)).toBe(at(2026, 12, 4, 18));
    expect(nextWake({ ...b, sources: "org.onedesk.inbox" }, at(2026, 12, 4, 20))).toBe(at(2026, 12, 5, 9));
    expect(nextWake({ items: [], sources: "" }, fri10)).toBeNull();
  });

  it("deadlines: a day or a time, days between, the days to remind on", () => {
    expect(dueDay("2026-12-31")).toBe("2026-12-31");
    expect(dueDay(at(2026, 12, 31, 15))).toBe("2026-12-31");
    expect(dueDay("")).toBe("");
    expect(daysBetween("2026-12-30", "2027-01-01")).toBe(2);
    expect(remindDays({ remind: "3, 1，0" })).toEqual([3, 1, 0]);
    expect(remindDays({})).toEqual([1, 0]);
  });
});

/** A schedule, a flow in a book with one step, a source with one task due, and the calls the host received. */
function world(body: Record<string, any>, now: number) {
  const res = new Map<string, any>([
    ["sc", { id: "sc", kind: k("schedule"), name: "Desk", parentId: null, body: { items: [], sources: "", remind: "1,0", remindAt: "09:00", missed: [], ...body }, defaultEnv: "env1" }],
    ["bk", { id: "bk", kind: "org.onedesk.book:book", name: "Checks", parentId: null, body: {} }],
    ["fl", { id: "fl", kind: k("flow"), name: "Morning check", parentId: "bk", body: {} }],
    ["s1", { id: "s1", kind: k("step"), name: "Look", parentId: "bk", body: { text: "look" } }],
  ]);
  const wake: { at: number | null; device?: string } = { at: null };
  const notes: any[] = [];
  const updates: any[] = [];
  let next = 0;
  const host = {
    wake: {
      async get() { return wake.at === null ? { at: null, now } : { at: wake.at, here: true, now }; },
      async set(v: number | null, o?: any) { wake.at = v; wake.device = o?.device; return { at: v }; },
    },
    ui: { async notify(m: string, tone: string, o: any) { notes.push({ m, tone, ...o }); } },
    interfaces: {
      async list() { return [{ plugin: "org.onedesk.inbox" }]; },
      async call(_i: string, action: string) {
        if (action === "entries") return { data: { items: [{ key: "s1", title: "1 Look", level: 1, resource: "s1" }] } };
        return { data: { label: "Inbox", tasks: [{ id: "a", title: "Reply to the bank", due: "2026-12-05", target: "resource:l1" }, { id: "b", title: "No deadline" }] } };
      },
    },
    storage: { get: async () => null, set: async () => {} },
    params: { async get() { return { found: false }; } },
    runs: { async call() { return { status: "ok", output: { type: "text", text: "fine" }, ms: 1 }; } },
    resources: {
      async get(id: string) { return res.has(id) ? structuredClone(res.get(id)) : null; },
      async search(o: { ids: string[] }) { return o.ids.map((id) => res.get(id)).filter(Boolean).map((r) => ({ id: r.id, name: r.name, kind: r.kind, parent: r.parentId })); },
      async list(o: { kind: string }) { return [...res.values()].filter((r) => r.kind === k(o.kind)).map((r) => structuredClone(r)); },
      async tree(id: string) { return { nodes: [...res.values()].filter((r) => r.parentId === id).map((r) => ({ id: r.id, kind: r.kind, name: r.name, depth: 1 })), next: null }; },
      async create(o: any) {
        const id = `n${++next}`;
        res.set(id, { id, kind: k(o.kind), name: o.name ?? o.kind, parentId: o.parent ?? null, body: structuredClone(o.body ?? {}) });
        return structuredClone(res.get(id));
      },
      async update(id: string, changes: Record<string, any>) {
        updates.push([id, changes]);
        for (const [key, v] of Object.entries(changes)) res.get(id).body[key.slice(5)] = structuredClone(v);
        return { rev: 2 };
      },
    },
  };
  const ctx = (id: string, extra: Record<string, any> = {}) => ({ t, locale: "en-US", host, params: {}, envId: "env1", resource: structuredClone(res.get(id)), ...extra });
  return { res, ctx, wake, notes, updates };
}

describe("the schedule's alarm (stage 6 §10.3)", () => {
  const { actions, pages } = registry(plugin);
  const fri10 = at(2026, 12, 4, 10, 0);

  it("after a save it sets the next time, and nothing else", async () => {
    const w = world({ items: [row({ repeat: "daily", time: "18:00", note: "Go home" })] }, fri10);
    await actions.wake(w.ctx("sc"), { saved: true, now: fri10 });
    expect(w.wake.at).toBe(at(2026, 12, 4, 18));
    expect(w.notes).toEqual([]);
    expect(w.updates).toEqual([]);
  });

  it("rung: runs the flow due, says the line due, reminds of the deadline tomorrow, sets the next", async () => {
    const nine = at(2026, 12, 4, 9, 0);
    const w = world({ items: [row({ repeat: "daily", time: "09:00", flow: "fl" }), row({ repeat: "daily", time: "09:00", note: "Water the plants" }), row({ repeat: "daily", time: "12:00", note: "Lunch" })], sources: "org.onedesk.inbox" }, nine);
    const out = await actions.wake(w.ctx("sc"), { at: nine, now: nine, missed: false });
    expect(w.notes.map((n) => n.m)).toEqual(["Ran “Morning check”: " + w.notes[0].m.split(": ").slice(1).join(": "), "Water the plants", "Deadline: Reply to the bank (due 2026-12-05)"]);
    expect(w.notes.every((n) => n.system === true)).toBe(true);
    expect(w.notes[0].target).toBe("resource:fl");
    expect(w.notes[2].target).toBe("resource:l1");
    // A log of the flow was made.
    expect([...w.res.values()].some((r) => r.kind === k("log"))).toBe(true);
    expect(w.wake.at).toBe(at(2026, 12, 4, 12));
    expect(out.output.text).toContain("Water the plants");
  });

  it("missed: only noted, nothing run or said; the next one set", async () => {
    const nine = at(2026, 12, 4, 9, 0);
    const later = at(2026, 12, 4, 13, 0);
    const w = world({ items: [row({ repeat: "daily", time: "09:00", note: "Water the plants" })] }, later);
    await actions.wake(w.ctx("sc"), { at: nine, now: later, missed: true });
    expect(w.notes).toEqual([]);
    expect(w.res.get("sc").body.missed).toEqual([{ at: nine, what: "Water the plants" }]);
    expect(w.wake.at).toBe(at(2026, 12, 5, 9));
  });

  it("the page: when it wakes next, the rows, the sources to choose, what is today and this week", async () => {
    const w = world({ items: [row({ repeat: "daily", time: "18:00", note: "Go home" })], sources: "org.onedesk.inbox" }, fri10);
    w.wake.at = at(2026, 12, 4, 18);
    const page = await pages.schedule.render(w.ctx("sc"));
    expect(checkView(page.view)).toEqual([]);
    const text = (id: string) => page.view.find((n: any) => n.id === id);
    expect(text("next").text).toBe("Wakes next today 18:00, on this computer.");
    const remind = text("remind").fields.find((f: any) => f.name === "sources");
    expect(remind.kind).toBe("multi");
    expect(remind.options).toEqual([{ value: "org.onedesk.inbox", label: "Inbox" }]);
    // The daily line once, under “Routine”; the week holds only the deadline (a desk calendar says “every day” once).
    expect(text("routine").rows).toEqual([["Every day 18:00, next today", "Go home", "This schedule"]]);
    expect(text("todayEmpty")).toBeTruthy();
    expect(text("week").rows).toEqual([["due 2026-12-05", "Reply to the bank", "Inbox"]]);
    expect(text("week").rowTargets[0]).toBe("resource:l1");
    // A line that happens once stays one line on its day.
    const once = await pages.schedule.render(world({ items: [row({ repeat: "once", date: "2026-12-06", time: "09:00", note: "Dentist" })] }, fri10).ctx("sc"));
    expect(once.view.find((n: any) => n.id === "week").rows).toEqual([["2026-12-06 09:00", "Dentist", "This schedule"]]);
    expect(once.view.find((n: any) => n.id === "routine")).toBeUndefined();
    // Without an environment it says so.
    w.res.get("sc").defaultEnv = null;
    const bare = await pages.schedule.render(w.ctx("sc"));
    expect(bare.view[0].text).toContain("no environment");
  });

  it("as a source of things to do: runs waiting for a confirmation, due after the step's hours", async () => {
    const w = world({}, fri10);
    w.res.get("s1").body.timeout = "4";
    w.res.set("lg", { id: "lg", kind: k("log"), name: "Checks #3", parentId: null, body: { flow: "fl", status: "waiting", started: fri10, steps: { s1: { name: "Look", state: "waiting", at: fri10 } } } });
    const r = await actions.list(w.ctx("sc"), {});
    expect(r.data.tasks).toEqual([{ id: "lg", title: "Checks #3: waiting for a confirmation at “Look”", at: new Date(fri10).toISOString(), due: fri10 + 4 * 3600 * 1000, target: "resource:fl" }]);
  });
});
