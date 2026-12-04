import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
// @ts-ignore plain JS module, no types
import plugin, { renderImport, runImport } from "./main.js";
import { RENDER_KEYS, checkActionResult, checkView, onlyKeys, registry } from "../../plugins/_testing/view-check";

const load = (dir: string, f: string) => JSON.parse(readFileSync(new URL(`${dir}/locales/${f}.json`, import.meta.url), "utf8"));
const EN = load(".", "en-US");
const t = (k: string) => EN[k] ?? k;
const PIC = "9".repeat(64);

/** A granted folder `/v` in memory, a workspace, and the book plugin answering `build`. */
function world(files: Record<string, string>, opts: { failCreateAt?: number } = {}) {
  const res = new Map<string, any>();
  const storage = new Map<string, string>();
  const imported: string[] = [];
  const calls: any[] = [];
  let n = 0;
  /** The book plugin's `build`, as it answers (its own tests check it builds; here: what is handed to it). */
  const state = new Map<string, any>();
  const build = async (input: any) => {
    const made = (s: any) => {
      n++;
      if (opts.failCreateAt && n === opts.failCreateAt) throw new Error("disk full");
      const id = `r${n}`;
      res.set(id, { ...s, id, deleted: false });
      return id;
    };
    const takeBack = (x: string) => {
      res.get(x).deleted = true;
      for (const r of res.values()) if (r.parentId === x) takeBack(r.id);
    };
    if (input.step === "start") {
      const book = made({ kind: "book", name: `${input.name} (import not finished)`, parentId: null, body: {} });
      made({ kind: "cover", name: "cover", parentId: book, body: {} });
      made({ kind: "toc", name: "toc", parentId: book, body: {} });
      state.set(book, { name: input.name, keys: {}, groups: {}, pages: 0, chapters: 0 });
      return { output: { type: "none" }, data: { book } };
    }
    const s = state.get(input.book);
    if (input.step === "abandon") return takeBack(input.book), { output: { type: "none" }, data: {} };
    try {
      if (input.step === "add") {
        const add = (nodes: any[], parent: string, path: string[]) => {
          for (const x of nodes) {
            if (x.group) {
              const id = made({ kind: "group", name: x.name, parentId: parent, body: {} });
              s.chapters++;
              s.groups[x.key] = { id, path: [...path, x.name] };
              add(x.children, id, [...path, x.name]);
            } else {
              const id = made({ kind: "page", name: x.name, parentId: parent, tags: x.tags, description: x.description, body: { text: x.text } });
              s.pages++;
              s.keys[x.key] = { id, path: [...path, x.name] };
            }
          }
        };
        const under = input.under ? s.groups[input.under] : null;
        add(input.nodes, under ? under.id : input.book, under ? under.path : []);
        return { output: { type: "none" }, data: {} };
      }
      res.get(input.book).name = s.name;
      for (const { id } of Object.values<any>(s.keys)) {
        const r = res.get(id);
        r.body.text = r.body.text.replace(/\[\[@([\w.-]+)(?:#([^\]]+))?\]\]/g, (_: string, k: string, sec: string) => {
          const at = s.keys[k];
          return at ? `[[${[s.name, ...at.path].join("/")}${sec ? `#${sec}` : ""}]]` : k;
        });
      }
      return { output: { type: "none" }, data: { book: input.book, name: s.name, pages: s.pages, chapters: s.chapters } };
    } catch (e) {
      takeBack(input.book);
      throw e;
    }
  };
  const record = { id: "imp1", kind: "org.onedesk.import.markdown:import", name: "Markdown import", body: { folder: "", split: false } as Record<string, any> };
  const host = {
    files: {
      roots: async () => [{ path: "/v" }],
      addRoot: async () => null,
      async list(p: string) {
        const pre = `${p}/`;
        const names = new Map<string, boolean>();
        for (const f of Object.keys(files)) {
          if (!f.startsWith(pre)) continue;
          const rest = f.slice(pre.length);
          const i = rest.indexOf("/");
          names.set(i < 0 ? rest : rest.slice(0, i), i >= 0);
        }
        return { entries: [...names].map(([name, dir]) => ({ name, dir, path: `${pre}${name}`, size: 1, modifiedAt: 0, hidden: name.startsWith(".") })), next: null };
      },
      async readText(p: string) {
        if (!(p in files)) throw new Error("notFound");
        return { text: files[p], basis: "" };
      },
      async importBlob(p: string) {
        imported.push(p);
        if (p.endsWith("bad.png")) throw Object.assign(new Error("notAnImage"), { code: "invalid" });
        return { blob: PIC, type: "image/png", size: 3 };
      },
    },
    resources: {
      list: async () => [record],
      async update(_id: string, c: Record<string, any>) {
        for (const [k, v] of Object.entries(c)) record.body[k.slice(5)] = v;
        return { rev: 2 };
      },
    },
    actions: {
      async call(id: string, input: any) {
        calls.push({ id, input });
        expect(id).toBe("org.onedesk.book:build");
        return build(input);
      },
    },
  };
  const ctx = { t, locale: "en-US", host, resource: record };
  const live = () => [...res.values()].filter((r) => !r.deleted);
  const tree = (parent: string | null, d = 0): string[] =>
    live()
      .filter((r) => r.parentId === parent)
      .flatMap((r) => [`${"  ".repeat(d)}${r.kind.split(":").pop()} ${r.name}`, ...tree(r.id, d + 1)]);
  return { ctx, record, res, live, tree, imported, calls };
}

const FOLDER = {
  "/v/README.md": "# Field Notes\n\nWhat this is. Next: [[2-walking|walking]].",
  "/v/1-basics/README.md": "# Basics\n\nStart. ![map](../pics/map.png) ![x](../pics/bad.png)",
  "/v/1-basics/2-walking.md": "---\ntitle: Walking\ntags: [walk]\n---\nBack [home](../README.md). Broken: [[nowhere]].",
  "/v/pics/map.png": "PNG",
  "/v/pics/bad.png": "PNG",
  "/v/notes.pdf": "%PDF",
  "/v/.git/HEAD": "ref",
};

describe("Markdown folder import (stage 6 §13)", () => {
  // The book itself is made by the book plugin's `build` (its tests: plugins/org.onedesk.book/build.test.ts; the
  // two together: e2e/s6-import.spec.ts). Here a stand-in answers as it does.
  it("manifest: one kind on the New menu, its page, the action; it depends on the book; texts in three languages", () => {
    const m = JSON.parse(readFileSync(new URL("./manifest.json", import.meta.url), "utf8"));
    expect(m.contributes.menus.new).toEqual(["import"]);
    expect(m.requires).toEqual({ files: true, contents: true });
    expect(m.depends[0].id).toBe("org.onedesk.book");
    const en = Object.keys(EN).sort();
    for (const loc of ["zh-CN", "ja-JP"]) expect(Object.keys(load(".", loc)).sort()).toEqual(en);
    const reg = registry(plugin);
    expect(Object.keys(reg.pages)).toEqual(["import"]);
    expect(Object.keys(reg.actions)).toEqual(["run"]);
  });

  it("a folder becomes a book through the book's own build; the record says what came of it", async () => {
    const w = world(FOLDER);
    const r = await runImport(w.ctx);
    expect(checkActionResult(r)).toEqual([]);
    expect(r.failed).toBeUndefined();
    expect(w.tree(null)).toEqual(["book Field Notes", "  cover cover", "  toc toc", "  page Field Notes", "  group Basics", "    page Basics", "    page Walking"]);
    const page = (name: string) => w.live().find((x) => x.name === name && x.kind === "page");
    expect(page("Field Notes").body.text).toBe("What this is. Next: walking（[[Field Notes/Basics/Walking]]）.");
    expect(page("Walking").body.text).toBe("Back home（[[Field Notes/Field Notes]]）. Broken: nowhere.");
    expect(page("Walking").tags).toEqual(["walk"]);
    expect(page("Basics").body.text).toBe(`Start. ![map](blob:${PIC}) x`);
    // Pictures were stored by path; the plugin never read them.
    expect(w.imported).toEqual(["/v/pics/map.png", "/v/pics/bad.png"]);
    const b = w.record.body;
    expect([b.bookName, b.pages, b.chapters, b.images, b.unfinished]).toEqual(["Field Notes", 3, 1, 1, false]);
    expect(b.skipped).toEqual(["notes.pdf", "pics/bad.png"]);
    expect(b.broken).toEqual([{ page: "1-basics/2-walking.md", link: "[[nowhere]]" }]);
    const view = await renderImport(w.ctx);
    onlyKeys(view, RENDER_KEYS);
    checkView(view.view);
    expect(JSON.stringify(view.view)).toContain(`resource:${b.book}`);
  });

  it("anything going wrong while the book is made leaves no half book, and the record says it did not finish", async () => {
    const w = world(FOLDER, { failCreateAt: 6 });
    const r = await runImport(w.ctx);
    expect(r.failed.message).toContain("disk full");
    expect(w.live()).toEqual([]);
    expect(w.record.body.unfinished).toBe(true);
    const view = await renderImport(w.ctx);
    checkView(view.view);
    expect(JSON.stringify(view.view)).not.toContain("resource:");
  });

  it("importing the same folder again makes another book", async () => {
    const w = world(FOLDER);
    await runImport(w.ctx);
    // An earlier record of the same folder.
    w.ctx.host.resources.list = async () => [w.record, { id: "imp0", body: { from: "/v", book: "r1" } }];
    await runImport(w.ctx);
    expect(w.live().filter((x) => x.kind === "book").map((x) => x.name)).toEqual(["Field Notes", "Field Notes (import 2)"]);
  });

  it("no folder allowed, no Markdown, too many files: says so, makes nothing", async () => {
    const w = world({ "/v/a.txt": "x" });
    expect((await runImport(w.ctx)).failed.message).toBe(EN["import.noPages"].replace("{folder}", "/v"));
    w.ctx.host.files.roots = async () => [];
    expect((await runImport(w.ctx)).failed.message).toBe(EN["import.pickFolder"]);
    const many: Record<string, string> = {};
    for (let i = 0; i < 5001; i++) many[`/v/${i}.md`] = "x";
    const big = world(many);
    expect((await runImport(big.ctx)).failed.message).toContain("5000");
    expect(big.live()).toEqual([]);
  });
});
