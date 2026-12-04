import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
// @ts-ignore plain JS module, no types
import plugin from "./main.js";
// @ts-ignore
import { BUILD_LIMITS, buildBook, refName } from "./build.js";
// @ts-ignore
import { onBookCreated } from "./book.js";
import { checkActionResult, registry } from "../_testing/view-check";

const EN = JSON.parse(readFileSync(new URL("./locales/en-US.json", import.meta.url), "utf8"));
const t = (key: string) => EN[key] ?? key;
const B = "org.onedesk.book";

/** A workspace in memory; `failAt`: the create that throws (to see that nothing half-made is left). */
function world(failAt = 0) {
  const res = new Map<string, any>();
  const storage = new Map<string, string>();
  let n = 0;
  const host = {
    resources: {
      async create(s: any) {
        n++;
        if (failAt && n === failAt) throw new Error("disk full");
        const id = `r${n}`;
        const kind = s.kind.includes(":") ? s.kind : `${B}:${s.kind}`;
        res.set(id, { id, kind, name: s.name ?? EN[`kind.${s.kind}.new`] ?? "", parentId: s.parent ?? null, body: s.body ?? {}, tags: s.tags ?? [], description: s.description ?? "", deleted: false });
        return res.get(id);
      },
      async get(id: string) {
        return res.get(id) ?? null;
      },
      async list(o: { kind?: string; parent?: string }) {
        return [...res.values()].filter((r) => !r.deleted && (o.kind === undefined || r.kind === o.kind) && (o.parent === undefined || r.parentId === o.parent));
      },
      async update(id: string, changes: Record<string, any>) {
        const r = res.get(id);
        for (const [k, v] of Object.entries(changes)) {
          if (k.startsWith("body.")) r.body[k.slice(5)] = v;
          else r[k] = v;
        }
        return { rev: 2 };
      },
      async remove(id: string) {
        const gone = (x: string) => {
          res.get(x).deleted = true;
          for (const c of res.values()) if (c.parentId === x) gone(c.id);
        };
        gone(id);
        return null;
      },
    },
    storage: {
      get: async (k: string) => storage.get(k) ?? null,
      set: async (k: string, v: string) => void storage.set(k, v),
      remove: async (k: string) => void storage.delete(k),
    },
  };
  const ctx = { t, locale: "en-US", host, resource: null };
  const live = () => [...res.values()].filter((r) => !r.deleted);
  const tree = (parent: string | null, depth = 0): string[] =>
    live()
      .filter((r) => r.parentId === parent)
      .flatMap((r) => [`${"  ".repeat(depth)}${r.kind.split(":").pop()} ${r.name}`, ...tree(r.id, depth + 1)]);
  return { res, storage, ctx, live, tree };
}

const outline: any[] = [
  { key: "p1", name: "Welcome", text: "Start here, then [[@p3]] and [[@p2#Setup]]. Not a page: [[@zz]].", tags: ["intro"] },
  {
    group: true,
    key: "g1",
    name: "Basics",
    children: [
      { key: "p2", name: "Install", text: "Steps. ![map](blob:" + "a".repeat(64) + ")" },
      { group: true, key: "g2", name: "A/B", children: [{ key: "p3", name: "Deep #1", text: "Back to [[@p1]]." }] },
    ],
  },
];

describe("building a book from an outline (stage 6 §13, D587)", () => {
  it("is an exported action with its texts; build is registered", () => {
    const m = JSON.parse(readFileSync(new URL("./manifest.json", import.meta.url), "utf8"));
    expect(m.exports.actions).toContain("build");
    expect(m.contributes.actions.find((a: any) => a.id === "build")).toMatchObject({ output: "none" });
    for (const loc of ["en-US", "zh-CN", "ja-JP"]) {
      const L = JSON.parse(readFileSync(new URL(`./locales/${loc}.json`, import.meta.url), "utf8"));
      for (const k of ["action.build", "build.unfinished", "build.badOutline", "build.tooManyPages"]) expect(L[k], `${loc} ${k}`).toBeTruthy();
    }
    const reg = registry(plugin);
    expect(reg.actions.build).toBeTypeOf("function");
  });

  it("start, add in parts, finish: cover and contents first, chapters, pages, references by place", async () => {
    const w = world();
    const start = await buildBook(w.ctx, { step: "start", name: "Field Notes" });
    expect(checkActionResult(start)).toEqual([]);
    const book = start.data.book;
    expect(w.res.get(book).name).toBe("Field Notes (import not finished)");
    // Two parts: the first page, then the chapter (with its own chapter inside).
    await buildBook(w.ctx, { step: "add", book, nodes: [outline[0]] });
    await buildBook(w.ctx, { step: "add", book, nodes: [{ ...outline[1], children: [outline[1].children[0]] }] });
    await buildBook(w.ctx, { step: "add", book, under: "g1", nodes: [outline[1].children[1]] });
    const done = await buildBook(w.ctx, { step: "finish", book });
    expect(done.data).toEqual({ book, name: "Field Notes", pages: 3, chapters: 2 });
    expect(w.tree(null)).toEqual([
      "book Field Notes",
      "  cover " + EN["kind.cover.new"],
      "  toc " + EN["kind.toc.new"],
      "  page Welcome",
      "  group Basics",
      "    page Install",
      "    group A/B",
      "      page Deep #1",
    ]);
    const page = (name: string) => w.live().find((r) => r.name === name);
    expect(page("Welcome").body.text).toBe("Start here, then [[Field Notes/Basics/A\\/B/Deep \\#1]] and [[Field Notes/Basics/Install#Setup]]. Not a page: zz.");
    expect(page("Deep #1").body.text).toBe("Back to [[Field Notes/Welcome]].");
    expect(page("Install").body.text).toContain("](blob:");
    expect(page("Welcome").tags).toEqual(["intro"]);
    expect(w.res.get(book).body.building).toBeNull();
    expect(w.storage.size).toBe(0);
    expect(refName("a/b#c|d")).toBe("a\\/b\\#c\\|d");
  });

  it("a book being built does not also get the cover and contents the “new book” event makes", async () => {
    const w = world();
    const start = await buildBook(w.ctx, { step: "start", name: "X" });
    await onBookCreated(w.ctx, { change: "created", kind: `${B}:book`, id: start.data.book });
    expect(w.tree(null).filter((l) => l.includes("cover") || l.includes("toc"))).toHaveLength(2);
  });

  it("a book that comes with its cover and contents (a starter imported) gets no second ones (D591)", async () => {
    const w = world();
    const start = await buildBook(w.ctx, { step: "start", name: "X" });
    await w.ctx.host.resources.update(start.data.book, { "body.building": false });
    await onBookCreated(w.ctx, { change: "created", kind: `${B}:book`, id: start.data.book });
    expect(w.tree(null).filter((l) => l.includes("cover") || l.includes("toc"))).toHaveLength(2);
  });

  it("something going wrong half-way leaves no half book: it goes to the recycle bin and the step fails", async () => {
    // The 6th create fails: book, cover, contents, Welcome, Basics … then Install.
    const w = world(6);
    const { data } = await buildBook(w.ctx, { step: "start", name: "Field Notes" });
    await expect(buildBook(w.ctx, { step: "add", book: data.book, nodes: outline })).rejects.toThrow("disk full");
    expect(w.live()).toEqual([]);
    expect(w.storage.size).toBe(0);
    // And it is forgotten: going on with it is refused.
    await expect(buildBook(w.ctx, { step: "finish", book: data.book })).rejects.toThrow(EN["build.unknown"]);
  });

  it("the outline is checked before anything is made: too many, too deep, too long, nameless, keys twice", async () => {
    const w = world();
    const { data } = await buildBook(w.ctx, { step: "start", name: "B" });
    const tooMany = Array.from({ length: BUILD_LIMITS.part + 1 }, (_, i) => ({ name: `p${i}` }));
    await expect(buildBook(w.ctx, { step: "add", book: data.book, nodes: tooMany })).rejects.toThrow("at most 500");
    // Each refusal took the book back: start again for the next.
    let deep: any = { name: "leaf" };
    for (let i = 0; i <= BUILD_LIMITS.depth; i++) deep = { group: true, name: `c${i}`, children: [deep] };
    for (const [nodes, words] of [
      [[deep], "levels deep"],
      [[{ name: "big", text: "x".repeat(BUILD_LIMITS.text + 1) }], "too long"],
      [[{ name: "  " }], "no name"],
      [[{ key: "k", name: "a" }, { key: "k", name: "b" }], "not one a book"],
    ] as const) {
      const again = await buildBook(w.ctx, { step: "start", name: "B" });
      await expect(buildBook(w.ctx, { step: "add", book: again.data.book, nodes })).rejects.toThrow(words);
    }
    expect(w.live()).toEqual([]);
  });

  it("abandon sends the half-made book to the recycle bin", async () => {
    const w = world();
    const { data } = await buildBook(w.ctx, { step: "start", name: "B" });
    await buildBook(w.ctx, { step: "add", book: data.book, nodes: [{ name: "p" }] });
    await buildBook(w.ctx, { step: "abandon", book: data.book });
    expect(w.live()).toEqual([]);
  });
});
