import { describe, expect, it } from "vitest";
// @ts-ignore plain JS module, no types
import plugin from "./main.js";
// @ts-ignore plain JS module, no types
import { canonical, fileName } from "./mirror.js";
import { readFileSync } from "node:fs";
import { RENDER_KEYS, checkActionResult, checkView, onlyKeys, registry } from "../../plugins/_testing/view-check";

const EN: Record<string, string> = JSON.parse(readFileSync(new URL("./locales/en-US.json", import.meta.url), "utf8"));
const t = (k: string) => EN[k] ?? k;

const PIC = "b".repeat(64);

/** A book in a granted folder `/m` that git keeps: files in memory, git's commands recorded. */
function world(opts: { repo?: boolean; ask?: boolean; snapshot?: (o: any) => any; sources?: boolean } = {}) {
  const files = new Map<string, string>();
  const removed: string[] = [];
  const git: string[][] = [];
  const calls: any[] = [];
  const updates: any[] = [];
  let repo = opts.repo !== false;
  const rows = [
    { id: "bk", kind: "org.onedesk.book:book", parent: null, pos: 0, name: "Maths", description: "", tags: [], body: {} },
    { id: "c1", kind: "org.onedesk.book:page", parent: "bk", pos: 1, name: "Lesson 1", description: "", tags: [], body: { text: "One" } },
  ];
  const host = {
    files: {
      roots: async () => [{ path: "/m" }],
      addRoot: async () => null,
      stat: async (p: string) => {
        if (files.has(p) || (p === "/m/.git" && repo)) return {};
        throw new Error("notFound");
      },
      mkdir: async () => ({}),
      readText: async (p: string) => {
        if (!files.has(p)) throw new Error("notFound");
        // As the host answers (D583 fix): the text and its basis, not the bare text.
        return { text: files.get(p)!, basis: "" };
      },
      writeText: async (p: string, text: string) => {
        files.set(p, text);
        return { path: p };
      },
      remove: async (p: string) => {
        removed.push(p);
        files.delete(p);
        return null;
      },
      writeBlob: async (blob: string, p: string) => {
        files.set(`${p}.png`, `blob ${blob}`);
        return { path: `${p}.png` };
      },
    },
    process: {
      run: async (o: { args: string[] }) => {
        const a = o.args.filter((x, i, all) => x !== "-c" && all[i - 1] !== "-c");
        git.push(a);
        if (a[0] === "init") repo = true;
        if (a[0] === "diff") return { code: 1, stdout: "", stderr: "" };
        if (a[0] === "config") return { code: 0, stdout: "Ann\n", stderr: "" };
        return { code: 0, stdout: "", stderr: "" };
      },
    },
    resources: {
      tree: async () => ({ nodes: [{ id: "tc", depth: 1, kind: "org.onedesk.book:toc" }, { id: "c1", depth: 1, kind: "org.onedesk.book:page" }, { id: "man", depth: 1, kind: "org.onedesk.program:manifest" }] }),
      get: async () => {
        throw Object.assign(new Error("denied"), { code: "denied", params: { reason: "foreignKind" } });
      },
      snapshot: async (root: string, o: any) => {
        calls.push(["snapshot", root, o]);
        return opts.snapshot ? opts.snapshot(o) : { rows, total: 2, next: null, left: [{ id: "c1", field: "answer", reason: "withheld" }] };
      },
      update: async (id: string, changes: any) => updates.push([id, changes]),
    },
    actions: {
      call: async (name: string, input: any, o: any) => {
        calls.push([name, input, o]);
        if (input.offset === 0) return { data: { name: "Maths", edition: 2, text: `# Maths\n\n## Lesson 1\n\nOne (<images/${PIC.slice(0, 16)}>)`, images: [{ blob: PIC, path: `images/${PIC.slice(0, 16)}` }], next: 1 } };
        return { data: { name: "Maths", edition: 2, text: `## Lesson 2\n\nAgain (<images/${PIC.slice(0, 16)}>)`, images: [{ blob: PIC, path: `images/${PIC.slice(0, 16)}` }], next: null } };
      },
    },
    interfaces: {
      list: async () => [{ plugin: "org.onedesk.book", kind: "page" }, { plugin: "org.onedesk.program", kind: "manifest" }],
      call: async (_i: string, action: string, _in: any, o: any) => {
        calls.push(["iface", action, o]);
        if (opts.sources === false) throw new Error("notExported");
        return { data: { files: { "manifest.json": "{}\n", "main.js": "export default {};\n" } } };
      },
    },
    ui: { ask: async () => (opts.ask === false ? null : { values: {} }) },
  };
  const ctx = (body: any = {}) => ({ locale: "en-US", t, host, resource: { id: "mi", body: { book: { ref: "bk" }, folder: "", mode: "commit", withData: true, ...body } } });
  return { host, files, removed, git, calls, updates, ctx };
}

describe("readable mirror (stage 6 §12.4)", () => {
  it("its page: which book, which folder, after writing, with data, the author", async () => {
    const r = registry(plugin);
    const out = await r.pages.mirror.render({ locale: "en-US", t, resource: { id: "mi", body: { lastAt: 1, lastFiles: 3 } } });
    expect(checkView(out.view)).toEqual([]);
    expect(onlyKeys(out, RENDER_KEYS)).toEqual([]);
    expect(out.view[0].fields.map((f: any) => f.name)).toEqual(["book", "folder", "mode", "withData", "author"]);
  });

  it("writes the book's Markdown with its picture, each page's data the same way every time, the program's sources; commits", async () => {
    const w = world();
    const res = await registry(plugin).actions.writeOut(w.ctx(), {});
    expect(checkActionResult(res)).toEqual([]);
    expect(res.failed).toBeUndefined();
    const md = w.files.get("/m/Maths.md")!;
    expect(md).toContain(`(<images/${PIC.slice(0, 16)}.png>)`);
    expect(md).toContain("## Lesson 2");
    expect([...w.files.keys()].filter((f) => f.endsWith(".png"))).toHaveLength(1);
    expect(w.files.get("/m/data/c1.json")).toBe(canonical({ id: "c1", kind: "org.onedesk.book:page", parent: "bk", pos: 1, name: "Lesson 1", description: "", tags: [], body: { text: "One" } }));
    expect(w.files.get("/m/data/c1.json")!.indexOf('"body"')).toBeLessThan(w.files.get("/m/data/c1.json")!.indexOf('"id"'));
    expect(w.files.get("/m/source/main.js")).toBe("export default {};\n");
    const list = JSON.parse(w.files.get("/m/.onedesk-mirror.json")!);
    expect(list.files).toContain("data/bk.json");
    expect(list.left).toEqual([{ id: "c1", field: "answer", reason: "withheld" }]);
    // The book's own export, handed over in parts; only the book picked on the page is read.
    expect(w.calls.filter((c) => c[0] === "org.onedesk.book:export").map((c) => c[1].offset)).toEqual([0, 1]);
    expect(w.calls.find((c) => c[0] === "snapshot")[1]).toBe("bk");
    const commit = w.git.find((a) => a[0] === "commit")!;
    expect(commit[commit.length - 1]).toMatch(/^“Maths” edition 2 · written out \d{4}-\d\d-\d\d \d\d:\d\d$/);
    expect(w.git.some((a) => a[0] === "push")).toBe(false);
    expect(res.output.text).toContain("1 fields were left out");
  });

  it("clears only what it wrote last time; pushes when asked; asks before making a repository", async () => {
    const w = world({ repo: false });
    await registry(plugin).actions.writeOut(w.ctx({ mode: "push" }), {});
    expect(w.git.map((a) => a[0])).toContain("init");
    expect(w.git.some((a) => a[0] === "push")).toBe(true);
    w.files.set("/m/notes.txt", "mine");
    await registry(plugin).actions.writeOut(w.ctx(), {});
    expect(w.removed).toContain("/m/data/c1.json");
    expect(w.removed).not.toContain("/m/notes.txt");
    expect(w.files.get("/m/notes.txt")).toBe("mine");

    const no = world({ repo: false, ask: false });
    const r = await registry(plugin).actions.writeOut(no.ctx(), {});
    expect(r.failed).toBeTruthy();
    expect(no.files.size).toBe(0);
  });

  it("without raw data, only the Markdown; only files: no git", async () => {
    const w = world({ repo: false });
    await registry(plugin).actions.writeOut(w.ctx({ withData: false, mode: "files" }), {});
    expect([...w.files.keys()].some((f) => f.startsWith("/m/data/"))).toBe(false);
    expect(w.git).toEqual([]);
    expect(w.calls.some((c) => c[0] === "snapshot")).toBe(false);
  });

  it("names are safe file names; JSON keys in order at every level", () => {
    expect(fileName("a/b:c")).toBe("a-b-c");
    expect(fileName("..x")).toBe("x");
    expect(canonical({ b: 1, a: { d: [{ z: 1, y: 2 }], c: 0 } })).toBe('{\n  "a": {\n    "c": 0,\n    "d": [\n      {\n        "y": 2,\n        "z": 1\n      }\n    ]\n  },\n  "b": 1\n}\n');
  });
});
