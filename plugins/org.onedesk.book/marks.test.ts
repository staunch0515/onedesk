import { describe, expect, it } from "vitest";
// @ts-ignore plain JS module, no types
import { addMark, BOOKMARK, HIGHLIGHT, MARKS, marksByPage, markEvent, MOVE_EVERY_MS, moveReadUpTo, NOTE, readUpTo, renderMark, renderMarksList, selectionOf, wordsOf } from "./marks.js";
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
    storage: {
      get: async (k: string) => store.get(k) ?? null,
      set: async (k: string, v: string) => void store.set(k, v),
      remove: async (k: string) => void store.delete(k),
    },
    ui: { open: async (target: string) => void opened.push(target) },
  };
  const opened: string[] = [];
  return { host, rows, store, opened };
}

const ctxOf = (host: unknown, resource?: unknown, params?: Record<string, string>) => ({ locale: "en-US", host, t, resource, params });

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

  it("is a highlight and a note too, not read as pages either (§26)", () => {
    expect(OWN_ROLES.highlight.part).toBe("reader");
    expect(OWN_ROLES.note.part).toBe("reader");
  });

  it("takes the words the reader selected from view.sel, and nothing else", () => {
    const sel = { key: "p1", exact: "the cat", prefix: "Once ", suffix: " sat", start: 5, end: 12 };
    expect(selectionOf(ctxOf(null, null, { "view.sel": JSON.stringify(sel) }))).toEqual(sel);
    expect(selectionOf(ctxOf(null, null, { "view.sel": "" }))).toBeNull();
    expect(selectionOf(ctxOf(null, null, { "view.sel": "{bad" }))).toBeNull();
    expect(selectionOf(ctxOf(null, null, { "view.sel": JSON.stringify({ key: "p1", exact: "  " }) }))).toBeNull();
    expect(selectionOf(ctxOf(null, null, {}))).toBeNull();
  });

  it("puts highlights and notes in My notes and gives the reading view their marks by page", async () => {
    const { host, rows } = fakeHost();
    const ctx = ctxOf(host);
    const sel = { key: "p1", exact: "the cat sat on the mat today", prefix: "Once ", suffix: ".", start: 5, end: 33 };
    const h = await addMark(ctx, "b1", "highlight", sel);
    const n = await addMark(ctx, "b1", "note", { ...sel, key: "p2", exact: "dog" });
    expect(rows.get(h)).toMatchObject({ kind: HIGHLIGHT, name: "the cat sat on the m…", body: { page: "p1", color: "yellow", start: 5, end: 33 } });
    expect(rows.get(n)).toMatchObject({ kind: NOTE, body: { page: "p2", exact: "dog", text: "" } });
    expect([...rows.values()].filter((r) => r.kind === MARKS)).toHaveLength(1);
    const by = await marksByPage(ctx, "b1");
    expect(by.get("p1")).toEqual([{ id: h, exact: sel.exact, prefix: "Once ", suffix: ".", start: 5, end: 33, type: "highlight", color: "yellow" }]);
    expect(by.get("p2")![0]).toMatchObject({ id: n, type: "comment" });
  });

  it("finds a page's words without the Markdown marks", () => {
    expect(wordsOf({ text: "# Title\nSome **bold** and _it_ [[Other|that]] [link](http://x)." })).toBe("Title\nSome bold and it that link.");
  });

  it("My notes lists everything in the book's order; what lost its page or words goes under 'not found'", async () => {
    const { host, rows } = fakeHost();
    rows.set("p1", { id: "p1", kind: "org.onedesk.book:text", parentId: "b1", name: "One", body: { text: "The **cat** sat." } });
    rows.set("p2", { id: "p2", kind: "org.onedesk.book:text", parentId: "b1", name: "Two", body: { text: "A dog ran." } });
    const ctx = ctxOf(host);
    await moveReadUpTo(ctx, "b1", "p2", 5_000_000);
    await addMark(ctx, "b1", "highlight", { key: "p2", exact: "dog", prefix: "", suffix: "", start: 2, end: 5 });
    await addMark(ctx, "b1", "note", { key: "p1", exact: "cat sat", prefix: "", suffix: "", start: 4, end: 11 });
    await addMark(ctx, "b1", "note", { key: "p1", exact: "a mouse", prefix: "", suffix: "", start: 0, end: 7 });
    await addMark(ctx, "b1", "highlight", { key: "gone", exact: "x", prefix: "", suffix: "", start: 0, end: 1 });
    const marks = [...rows.values()].find((r) => r.kind === MARKS);
    const order = async () => [{ key: "p1", title: "1 One" }, { key: "p2", title: "2 Two" }];
    const out = await renderMarksList(ctxOf(host, { id: marks.id, parentId: "b1" }), order);
    expect(checkView(out.view)).toEqual([]);
    const here = out.view.find((v: any) => v.id === "marks");
    expect(here.rows.map((r: any) => [r[1], r[3]])).toEqual([["cat sat", "1 One"], ["bookmark.current", "2 Two"], ["dog", "2 Two"]]);
    const lost = out.view.find((v: any) => v.id === "lost");
    expect(lost.rows.map((r: any) => r[1])).toEqual(["a mouse", "x"]);
    const empty = await renderMarksList(ctxOf(fakeHost().host, { id: "none" }), order);
    expect(empty.view[0].id).toBe("empty");
  });

  it("a highlight's page shows its words and colour; 'Look in the book' opens the contents at its page", async () => {
    const { host, rows, store, opened } = fakeHost();
    rows.set("toc", { id: "toc", kind: "org.onedesk.book:toc", parentId: "b1", name: "Contents", body: {} });
    const h = await addMark(ctxOf(host), "b1", "highlight", { key: "p1", exact: "cat", prefix: "", suffix: "", start: 0, end: 3 });
    const res = rows.get(h);
    const out = await renderMark(ctxOf(host, res), "highlight");
    expect(checkView(out.view)).toEqual([]);
    expect(out.view[0].text).toBe("> cat");
    expect(out.view[1].fields[0]).toMatchObject({ bind: "body.color", kind: "enum" });
    const note = await renderMark(ctxOf(host, { body: { exact: "x" } }), "note");
    expect(note.view[1].fields[0]).toMatchObject({ bind: "body.text", kind: "longtext" });
    const tocPageOf = async () => ({ id: "toc" });
    expect(await markEvent(ctxOf(host, res), "inBook", tocPageOf)).toBeUndefined();
    expect(store.get("goto:toc")).toBe("p1");
    expect(opened).toEqual(["resource:toc"]);
    expect((await markEvent(ctxOf(host, res), "inBook", async () => null))?.message).toBeTruthy();
  });

});
