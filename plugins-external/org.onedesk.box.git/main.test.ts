import { describe, expect, it } from "vitest";
// @ts-ignore plain JS module, no types
import plugin, { cloneDir, safeName } from "./main.js";
import { RENDER_KEYS, checkActionResult, checkView, onlyKeys, registry, t } from "../../plugins/_testing/view-check";

// git and the plugin's own folder, in memory: a "remote" of committed files shared by the clones.
function fakeGit() {
  const remote = new Map<string, string>();
  const work = new Map<string, string>();
  const dirs = new Set<string>();
  const runs: string[][] = [];
  let staged: string[] = [];
  let pushedFirst = 0;
  const host = {
    process: {
      run: async (o: { program: string; args: string[]; cwd?: string }) => {
        const a = o.args.slice(6);
        runs.push(a);
        const dir = o.cwd ?? "";
        const ok = { code: 0, stdout: "", stderr: "" };
        if (a[0] === "clone") {
          dirs.add(`${a[3]}/.git`);
          dirs.add(a[3]);
          for (const [k, v] of remote) work.set(`${a[3]}/${k}`, v);
          return ok;
        }
        if (a[0] === "ls-remote") return remote.size > 0 ? ok : { code: 2, stdout: "", stderr: "" };
        if (a[0] === "pull") {
          for (const [k, v] of remote) work.set(`${dir}/${k}`, v);
          return ok;
        }
        if (a[0] === "add") {
          staged.push(a[2]);
          return ok;
        }
        if (a[0] === "diff") return staged.length ? { code: 1, stdout: "", stderr: "" } : ok;
        if (a[0] === "rm") {
          work.delete(`${dir}/${a[3]}`);
          staged.push(`-${a[3]}`);
          return ok;
        }
        if (a[0] === "push") {
          if (pushedFirst > 0) {
            pushedFirst--;
            return { code: 1, stdout: "", stderr: "rejected" };
          }
          for (const s of staged) {
            if (s.startsWith("-")) remote.delete(s.slice(1));
            else remote.set(s, work.get(`${dir}/${s}`)!);
          }
          staged = [];
          return ok;
        }
        return ok;
      },
    },
    files: {
      stat: async (p: string) => {
        if (work.has(p) || dirs.has(p)) return {};
        throw new Error("notFound");
      },
      mkdir: async (p: string) => {
        dirs.add(p);
        return { path: p };
      },
      copy: async (from: string, to: string) => {
        if (!work.has(from)) throw new Error("notFound");
        work.set(to, work.get(from)!);
        return { path: to };
      },
      list: async (p: string) => {
        const names = new Map<string, boolean>();
        for (const k of work.keys()) if (k.startsWith(`${p}/`)) {
          const rest = k.slice(p.length + 1);
          names.set(rest.split("/")[0], rest.includes("/"));
        }
        return { entries: [...names.entries()].sort().map(([name, dir]) => ({ name, dir })), next: null };
      },
    },
  };
  return { host, remote, work, runs, rejectNextPush: () => (pushedFirst = 1) };
}

const ctxOf = (host: unknown) => ({ target: "resource:b1", locale: "en-US", host, t, resource: { id: "b1", body: { remote: "git@example.com:me/box.git", branch: "main" } } });

describe("git sync box", () => {
  it("implements the store actions and its page", async () => {
    const r = registry(plugin);
    expect(Object.keys(r.actions).sort()).toEqual(["about", "list", "read", "remove", "replace", "write", "writeOut"]);
    const out = await r.pages.box.render(ctxOf({}));
    expect(checkView(out.view)).toEqual([]);
    expect(onlyKeys(out, RENDER_KEYS)).toEqual([]);
    // Stage 6 §6.3: the mailbox kind, kept by the same actions, has its own page.
    const mb = await r.pages.mailbox.render(ctxOf({}));
    expect(checkView(mb.view)).toEqual([]);
    expect(mb.view[0].fields.map((f: any) => f.name)).toEqual(["remote", "branch", "auto", "every"]);
  });

  it("clones once, writes a new file once, pushes it, and lists and reads it back", async () => {
    const g = fakeGit();
    const a = registry(plugin).actions;
    g.work.set("tmp/out", "segment");
    const w = await a.write(ctxOf(g.host), { name: "u1/log/w1/0000000001-0000000002", from: "tmp/out" });
    expect(w.data).toEqual({ written: true });
    expect(checkActionResult(w)).toEqual([]);
    expect(g.remote.get("u1/log/w1/0000000001-0000000002")).toBe("segment");
    expect(g.runs.filter((r) => r[0] === "clone")).toHaveLength(1);
    g.work.set("tmp/out2", "other");
    expect((await a.write(ctxOf(g.host), { name: "u1/log/w1/0000000001-0000000002", from: "tmp/out2" })).data).toEqual({ written: false });
    expect((await a.list(ctxOf(g.host), { prefix: "u1/" })).data.names).toEqual(["u1/log/w1/0000000001-0000000002"]);
    expect((await a.read(ctxOf(g.host), { name: "u1/log/w1/0000000001-0000000002", to: "tmp/in" })).data).toEqual({ found: true });
    expect(g.work.get("tmp/in")).toBe("segment");
    expect(g.runs.filter((r) => r[0] === "clone")).toHaveLength(1);
  });

  it("when another computer pushed first, pulls and pushes again", async () => {
    const g = fakeGit();
    const a = registry(plugin).actions;
    g.rejectNextPush();
    g.work.set("tmp/t", "tips");
    await a.replace(ctxOf(g.host), { name: "tips/w1", from: "tmp/t" });
    expect(g.remote.get("tips/w1")).toBe("tips");
    expect(g.runs.filter((r) => r[0] === "push")).toHaveLength(2);
    await a.remove(ctxOf(g.host), { name: "tips/w1" });
    expect(g.remote.has("tips/w1")).toBe(false);
  });

  it("keeps out of .git and out of the clone", () => {
    expect(() => safeName(".git/config")).toThrow();
    expect(() => safeName("../x")).toThrow();
    expect(cloneDir({ id: "ab/../c" })).toBe("repo/abc");
  });
});
