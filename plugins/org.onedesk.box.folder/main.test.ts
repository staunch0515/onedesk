import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
// @ts-ignore plain JS module, no types
import plugin, { pickFolder, safeName } from "./main.js";
import { RENDER_KEYS, checkActionResult, checkView, onlyKeys, registry, t } from "../_testing/view-check";

const manifest = JSON.parse(readFileSync(new URL("./manifest.json", import.meta.url), "utf8"));

// A folder tree in memory, with the host's file calls on it (paths are absolute; `own:` is the plugin's own folder).
function fakeFiles(roots: string[] = ["/Box"]) {
  const files = new Map<string, string>();
  const dirs = new Set<string>(["/Box", "own:tmp"]);
  const parent = (p: string) => p.slice(0, p.lastIndexOf("/"));
  const host = {
    files: {
      roots: async () => roots.map((path) => ({ path })),
      addRoot: async () => null,
      stat: async (p: string) => {
        if (files.has(p)) return { dir: false };
        if (dirs.has(p)) return { dir: true };
        throw new Error("notFound");
      },
      list: async (p: string, o: { offset?: number; limit?: number }) => {
        if (!dirs.has(p)) throw new Error("notFound");
        const names = new Map<string, boolean>();
        for (const f of files.keys()) if (parent(f) === p) names.set(f.slice(p.length + 1), false);
        for (const d of dirs) if (parent(d) === p) names.set(d.slice(p.length + 1), true);
        const all = [...names.entries()].sort().map(([name, dir]) => ({ name, dir }));
        const from = o.offset || 0;
        const page = all.slice(from, from + (o.limit || 500));
        return { entries: page, next: from + page.length < all.length ? from + page.length : null };
      },
      mkdir: async (p: string) => {
        let d = p;
        while (d && d !== "/") {
          dirs.add(d);
          d = parent(d);
        }
        return { path: p };
      },
      copy: async (from: string, to: string, o: { conflict: string }) => {
        const src = from.startsWith("tmp/") ? `own:${from}` : from;
        const dst = to.startsWith("tmp/") ? `own:${to}` : to;
        if (!files.has(src)) throw new Error("notFound");
        if (files.has(dst) && o.conflict === "fail") throw new Error("exists");
        files.set(dst, files.get(src)!);
        return { path: dst };
      },
      move: async (from: string, to: string, o: { conflict: string }) => {
        if (files.has(to) && o.conflict === "fail") throw new Error("exists");
        files.set(to, files.get(from)!);
        files.delete(from);
        return { path: to };
      },
      remove: async (p: string) => {
        files.delete(p);
      },
    },
  };
  return { host, files };
}

const ctxOf = (host: unknown, folder = "/Box") => ({ target: "resource:b1", locale: "en-US", host, t, resource: { id: "b1", body: { folder } } });

describe("folder sync box", () => {
  it("implements the store actions, choose and its page", () => {
    const r = registry(plugin);
    expect(Object.keys(r.actions).sort()).toEqual(["about", "choose", "list", "read", "remove", "replace", "write"]);
    expect(Object.keys(r.pages).sort()).toEqual(["box", "mailbox"]);
  });

  it("writes a new file whole, never over one that is there, and lists and reads it back", async () => {
    const { host, files } = fakeFiles();
    const a = registry(plugin).actions;
    files.set("own:tmp/out1", "segment bytes");
    const w = await a.write(ctxOf(host), { name: "u1/log/w1/0000000001-0000000002", from: "tmp/out1" });
    expect(w.data).toEqual({ written: true });
    expect(checkActionResult(w)).toEqual([]);
    files.set("own:tmp/out2", "other bytes");
    expect((await a.write(ctxOf(host), { name: "u1/log/w1/0000000001-0000000002", from: "tmp/out2" })).data).toEqual({ written: false });
    expect(files.get("/Box/u1/log/w1/0000000001-0000000002")).toBe("segment bytes");
    // No temporary file is left; temporary files are never listed.
    expect([...files.keys()].some((k) => k.includes(".tmp-"))).toBe(false);
    files.set("/Box/u1/log/w1/.tmp-half", "half");
    expect((await a.list(ctxOf(host), { prefix: "u1/log/" })).data.names).toEqual(["u1/log/w1/0000000001-0000000002"]);
    expect((await a.list(ctxOf(host), { prefix: "tips/" })).data.names).toEqual([]);
    expect((await a.read(ctxOf(host), { name: "u1/log/w1/0000000001-0000000002", to: "tmp/in1" })).data).toEqual({ found: true });
    expect(files.get("own:tmp/in1")).toBe("segment bytes");
    expect((await a.read(ctxOf(host), { name: "u1/nothing", to: "tmp/in2" })).data).toEqual({ found: false });
  });

  it("replaces its own files and removes", async () => {
    const { host, files } = fakeFiles();
    const a = registry(plugin).actions;
    files.set("own:tmp/t1", "tips 1");
    await a.replace(ctxOf(host), { name: "tips/w1", from: "tmp/t1" });
    files.set("own:tmp/t2", "tips 2");
    await a.replace(ctxOf(host), { name: "tips/w1", from: "tmp/t2" });
    expect(files.get("/Box/tips/w1")).toBe("tips 2");
    await a.remove(ctxOf(host), { name: "tips/w1" });
    await a.remove(ctxOf(host), { name: "tips/w1" });
    expect(files.has("/Box/tips/w1")).toBe(false);
  });

  it("refuses names that climb out of the box, and a box without a folder", async () => {
    expect(() => safeName("../x")).toThrow();
    expect(() => safeName("/abs")).toThrow();
    expect(() => safeName("a//b")).toThrow();
    expect(safeName("u/log/w/1-2")).toBe("u/log/w/1-2");
    expect(() => pickFolder({ body: { folder: "" } }, [])).toThrow();
    expect(pickFolder({ body: { folder: "" } }, [{ path: "/Box/" }])).toBe("/Box");
    // The folder a resource names counts only when it was given to the plugin here (another computer's path is not).
    expect(pickFolder({ body: { folder: "/Other" } }, [{ path: "/Box" }, { path: "/Other" }])).toBe("/Other");
    expect(pickFolder({ body: { folder: "/Users/someone-else/Box" } }, [{ path: "/Box" }])).toBe("/Box");
    // Another computer: the same shared folder under another home is found by its name, not the first given.
    expect(pickFolder({ body: { folder: "/Users/ann/Nutstore/Stock box" } }, [{ path: "/Users/host/Nutstore/Sync" }, { path: "/Users/host/Nutstore/Stock box" }])).toBe("/Users/host/Nutstore/Stock box");
  });

  it("renders its page with the granted folders to pick from", async () => {
    const { host } = fakeFiles(["/Users/me/iCloud/OneDesk"]);
    const out = await registry(plugin).pages.box.render(ctxOf(host));
    expect(checkView(out.view)).toEqual([]);
    expect(onlyKeys(out, RENDER_KEYS)).toEqual([]);
    const form = out.view.find((v: any) => v.type === "form");
    expect(form.fields[0].options).toEqual([{ value: "/Users/me/iCloud/OneDesk", label: "/Users/me/iCloud/OneDesk" }]);
    const none = await registry(plugin).pages.box.render(ctxOf(fakeFiles([]).host));
    expect(none.view[0].id).toBe("none");
  });

  it("a mailbox (stage 6 §6.3): the same folder kept the same way, its own page without the sync box's settings", async () => {
    const { host } = fakeFiles(["/Users/me/Shared/Mailbox"]);
    const out = await registry(plugin).pages.mailbox.render(ctxOf(host));
    expect(checkView(out.view)).toEqual([]);
    const form = out.view.find((v: any) => v.type === "form");
    expect(form.fields.map((f: any) => f.name)).toEqual(["folder", "auto", "every"]);
    expect(manifest.implements["onedesk.store/1"]).toMatchObject({ kind: "box", kinds: ["mailbox"] });
  });
});
