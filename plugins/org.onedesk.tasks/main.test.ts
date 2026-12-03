import { readFileSync } from "node:fs";
import { describe, expect, it, vi } from "vitest";
// @ts-ignore plain JS module, no types
import plugin, { dayOf, MAX_TASKS, OWN, SOURCE, tasksOf } from "./main.js";
import { registry, t } from "../_testing/view-check";

const load = (f: string) => JSON.parse(readFileSync(new URL(`./locales/${f}.json`, import.meta.url), "utf8")) as Record<string, string>;

function ctxOf(answers: Record<string, unknown>, list = [{ plugin: "test.fake", label: "Fake system" }], pending: unknown[] = []) {
  const call = vi.fn(async (_i: string, _a: string, _in: unknown, o: { plugin: string }) => {
    const a = answers[o.plugin];
    if (a instanceof Error) throw a;
    return { data: a };
  });
  return { ctx: { tree: "org.onedesk.tasks:tasks", locale: "en-US", t, host: { interfaces: { list: vi.fn(async () => list), call }, proposals: { pending: vi.fn(async () => pending) } } }, call };
}

describe("to do: what other systems want done, by source (stage 4.5 §12.2)", () => {
  it("top level: one node per source with how many it has; nothing installed says so", async () => {
    const { trees } = registry(plugin);
    const { ctx, call } = ctxOf({ "test.fake": { label: "Fake system", tasks: [{ id: "1", title: "Approve order 7" }, { id: "2", title: "Approve order 8" }] } });
    const top = await trees.tasks.children(ctx, null, 0);
    expect(top.nodes).toEqual([
      { key: OWN, label: "source.proposals", icon: "git-pull-request", expandable: true },
      { key: "test.fake", label: "Fake system", icon: "inbox", expandable: true, badge: "2" },
    ]);
    expect(call).toHaveBeenCalledWith(SOURCE, "list", {}, { plugin: "test.fake" });
    const none = await trees.tasks.children(ctxOf({}, []).ctx, null, 0);
    expect(none.nodes[1]).toMatchObject({ key: "none", label: "source.none", expandable: false });
  });

  it("a source's tasks open where the source keeps them; newest first", async () => {
    const { trees } = registry(plugin);
    const { ctx } = ctxOf({
      "test.fake": {
        tasks: [
          { id: "a", title: "Older", at: "2026-12-01T10:00:00Z", target: "node:test.fake:fake/a" },
          { id: "b", title: "Newer", system: "Sales", at: "2026-12-02T10:00:00Z", target: "node:test.fake:fake/b" },
          { id: "c", title: "  " },
        ],
      },
    });
    const kids = await trees.tasks.children(ctx, "test.fake", 0);
    expect(kids.nodes).toEqual([
      { key: "test.fake\nb", label: "Newer · Sales", icon: "circle-dot", expandable: false, target: "node:test.fake:fake/b" },
      { key: "test.fake\na", label: "Older", icon: "circle-dot", expandable: false, target: "node:test.fake:fake/a" },
    ]);
    expect(await trees.tasks.path(ctx, "test.fake\nb")).toEqual(["test.fake", "test.fake\nb"]);
  });

  it("with a due date: soonest first, the date said, overdue ones said so with their own icon (stage 6 §10.4)", async () => {
    const { trees } = registry(plugin);
    const today = dayOf(Date.now());
    const { ctx } = ctxOf({
      "test.fake": {
        tasks: [
          { id: "n", title: "No date", at: "2026-12-02T10:00:00Z" },
          { id: "f", title: "Later", due: "2999-01-02" },
          { id: "o", title: "Late", due: "2000-01-01" },
          { id: "t", title: "By time", due: Date.parse("2999-01-01T12:00:00") },
        ],
      },
    });
    const kids = await trees.tasks.children(ctx, "test.fake", 0);
    expect(kids.nodes.map((n: any) => [n.label, n.icon])).toEqual([
      ["Late · task.overdue", "calendar-x"],
      ["By time · task.due", "calendar-clock"],
      ["Later · task.due", "calendar-clock"],
      ["No date", "circle-dot"],
    ]);
    expect(tasksOf({ tasks: [{ id: "x", title: "x", due: "nonsense" }] })[0].due).toBe("");
    expect(today).toMatch(/^\d{4}-\d{2}-\d{2}$/);
  });

  it("a source that is not signed in says so in its words; one that fails or has nothing too", async () => {
    const { trees } = registry(plugin);
    const said = await trees.tasks.children(ctxOf({ "test.fake": { error: "Sign in to Fake first." } }).ctx, "test.fake", 0);
    expect(said.nodes[0]).toMatchObject({ label: "Sign in to Fake first.", expandable: false });
    expect(said.nodes[0].target).toBeUndefined();
    const failed = await trees.tasks.children(ctxOf({ "test.fake": new Error("boom") }).ctx, "test.fake", 0);
    expect(failed.nodes[0].label).toBe("source.failed");
    const empty = await trees.tasks.children(ctxOf({ "test.fake": { tasks: [] } }).ctx, "test.fake", 0);
    expect(empty.nodes[0].label).toBe("source.empty");
  });

  it("OneDesk's own changes to review are a source: each opens on the proposal's page", async () => {
    const { trees } = registry(plugin);
    const pending = [{ id: "p1", title: "Tighten chapter 2", at: 2, proposer: "ai", items: 3 }, { id: "p2", title: "Fix a typo", at: 1, proposer: "user", items: 1 }];
    const { ctx } = ctxOf({}, [], pending);
    const top = await trees.tasks.children(ctx, null, 0);
    expect(top.nodes[0]).toMatchObject({ key: OWN, badge: "2" });
    const kids = await trees.tasks.children(ctx, OWN, 0);
    expect(kids.nodes.map((n: { target: string }) => n.target)).toEqual(["resource:p1", "resource:p2"]);
    expect(kids.nodes[0].label).toBe("proposal.label");
    expect(kids.nodes[1].label).toBe("Fix a typo");
    const none = await trees.tasks.children(ctxOf({}, []).ctx, OWN, 0);
    expect(none.nodes[0].label).toBe("source.empty");
  });

  it("cleans what a source answers: titles only, at most MAX_TASKS", () => {
    const many = Array.from({ length: MAX_TASKS + 5 }, (_, i) => ({ id: i, title: `t${i}` }));
    expect(tasksOf({ tasks: many })).toHaveLength(MAX_TASKS);
    expect(tasksOf({ tasks: [{ id: {}, title: "x" }, null, { id: "1", title: 3 }] })).toEqual([]);
    expect(tasksOf(null)).toEqual([]);
  });

  it("the manifest uses the interface and has one provided tree; the three languages have the same keys", () => {
    const m = JSON.parse(readFileSync(new URL("./manifest.json", import.meta.url), "utf8"));
    expect(m.uses).toEqual([SOURCE]);
    expect(m.contributes.trees).toEqual([{ id: "tasks", label: "tree.tasks", icon: "list-todo", source: "provided" }]);
    const en = Object.keys(load("en-US")).sort();
    expect(Object.keys(load("zh-CN")).sort()).toEqual(en);
    expect(Object.keys(load("ja-JP")).sort()).toEqual(en);
  });
});
