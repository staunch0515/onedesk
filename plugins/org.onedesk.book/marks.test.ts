import { describe, expect, it } from "vitest";
// @ts-ignore plain JS module, no types
import { BOOKMARK, MARKS, MOVE_EVERY_MS, moveReadUpTo, readUpTo, renderMarks } from "./marks.js";
// @ts-ignore
import { OWN_ROLES } from "./roles.js";
import { checkView, t } from "../_testing/view-check";

// Resources in memory with the host calls the reader's layer uses.
function fakeHost() {
  const rows = new Map<string, any>();
  const store = new Map<string, string>();
  let n = 0;
  rows.set("b1", { id: "b1", kind: "org.onedesk.book:book", parentId: null, body: {} });
  const host = {
    resources: {
      tree: async (id: string) => ({ nodes: [...rows.values()].filter((r) => r.parentId === id).map((r) => ({ ...r, parent: r.parentId })) }),
      get: async (id: string) => rows.get(id) ?? null,
      create: async (o: any) => {
        const id = `r${++n}`;
        rows.set(id, { id, kind: `org.onedesk.book:${o.kind}`, parentId: o.parent, name: o.name ?? "", body: o.body ?? {} });
        return id;
      },
      update: async (id: string, ch: Record<string, unknown>) => {
        const r = rows.get(id);
        for (const [k, v] of Object.entries(ch)) r.body[k.replace(/^body\./, "")] = v;
      },
    },
    storage: { get: async (k: string) => store.get(k) ?? null, set: async (k: string, v: string) => void store.set(k, v) },
  };
  return { host, rows };
}

const ctxOf = (host: unknown, resource?: unknown) => ({ locale: "en-US", host, t, resource });

describe("the reader's layer (书-21)", () => {
  it("is not read as part of the book", () => {
    expect(OWN_ROLES.marks.part).toBe("reader");
    expect(OWN_ROLES.bookmark.part).toBe("reader");
  });

  it("keeps 'read up to here' as one bookmark in My notes, moved at most once a minute", async () => {
    const { host, rows } = fakeHost();
    const ctx = ctxOf(host);
    expect(await readUpTo(ctx, "b1")).toBeNull();
    expect(await moveReadUpTo(ctx, "b1", "p3", 1_000_000)).toBe(true);
    expect(await readUpTo(ctx, "b1")).toBe("p3");
    const marks = [...rows.values()].filter((r) => r.kind === MARKS);
    expect(marks).toHaveLength(1);
    expect(marks[0].parentId).toBe("b1");
    // Turned again within the minute: not written.
    expect(await moveReadUpTo(ctx, "b1", "p4", 1_000_000 + 1000)).toBe(false);
    expect(await readUpTo(ctx, "b1")).toBe("p3");
    expect(await moveReadUpTo(ctx, "b1", "p5", 1_000_000 + MOVE_EVERY_MS)).toBe(true);
    expect(await readUpTo(ctx, "b1")).toBe("p5");
    expect([...rows.values()].filter((r) => r.kind === BOOKMARK)).toHaveLength(1);
    expect([...rows.values()].filter((r) => r.kind === MARKS)).toHaveLength(1);
  });

  it("My notes lists the bookmarks as links to where they point", async () => {
    const { host, rows } = fakeHost();
    await moveReadUpTo(ctxOf(host), "b1", "p7", 5_000_000);
    const marks = [...rows.values()].find((r) => r.kind === MARKS);
    const out = await renderMarks(ctxOf(host, { id: marks.id }));
    expect(checkView(out.view)).toEqual([]);
    expect(out.view.find((v: any) => v.type === "link")).toMatchObject({ target: "resource:p7" });
    const empty = await renderMarks(ctxOf(fakeHost().host, { id: "none" }));
    expect(empty.view[0].id).toBe("empty");
  });
});
