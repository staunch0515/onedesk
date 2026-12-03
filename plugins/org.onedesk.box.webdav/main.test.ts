import { describe, expect, it } from "vitest";
// @ts-ignore plain JS module, no types
import plugin, { baseOf, headersOf, parseMultistatus, pathOf, safeName } from "./main.js";
import { RENDER_KEYS, checkActionResult, checkView, onlyKeys, registry, t } from "../_testing/view-check";

// A WebDAV server in memory, reached through the host's network and transfer calls.
function fakeDav() {
  const files = new Map<string, string>();
  const dirs = new Set<string>(["/dav/box/"]);
  const own = new Map<string, string>();
  const seen: string[] = [];
  const path = (url: string) => decodeURIComponent(new URL(url).pathname);
  const host = {
    network: {
      request: async (r: { method: string; url: string; headers?: Record<string, string> }) => {
        seen.push(`${r.method} ${path(r.url)}`);
        const p = path(r.url);
        if (r.method === "PROPFIND") {
          if (!dirs.has(p)) return { status: 404, body: "" };
          const kids = [...dirs].filter((d) => d !== p && d.startsWith(p) && !d.slice(p.length, -1).includes("/"));
          const fs = [...files.keys()].filter((f) => f.startsWith(p) && !f.slice(p.length).includes("/"));
          const resp = (href: string, dir: boolean) => `<d:response><d:href>${encodeURI(href)}</d:href><d:propstat><d:prop><d:resourcetype>${dir ? "<d:collection/>" : ""}</d:resourcetype></d:prop></d:propstat></d:response>`;
          return { status: 207, body: `<?xml version="1.0"?><d:multistatus xmlns:d="DAV:">${resp(p, true)}${kids.map((d) => resp(d, true)).join("")}${fs.map((f) => resp(f, false)).join("")}</d:multistatus>` };
        }
        if (r.method === "MKCOL") {
          if (dirs.has(p)) return { status: 405 };
          dirs.add(p);
          return { status: 201 };
        }
        if (r.method === "DELETE") return { status: files.delete(p) ? 204 : 404 };
        return { status: 400 };
      },
    },
    transfer: {
      download: async (o: { url: string; to: string }) => {
        const p = path(o.url);
        if (!files.has(p)) return { status: 404 };
        own.set(o.to, files.get(p)!);
        return { status: 200 };
      },
      upload: async (o: { url: string; from: string; headers: Record<string, string> }) => {
        const p = path(o.url);
        seen.push(`PUT ${p} ${o.headers["If-None-Match"] ?? ""}`);
        if (o.headers["If-None-Match"] === "*" && files.has(p)) return { status: 412 };
        files.set(p, own.get(o.from)!);
        return { status: 201 };
      },
    },
  };
  return { host, files, own, seen };
}

const body = { url: "https://nas.example.com/dav/box", secret: { secret: "nas-login" }, authHeader: "Authorization" };
const ctxOf = (host: unknown) => ({ target: "resource:b1", locale: "en-US", host, t, resource: { id: "b1", body } });

describe("web address sync box", () => {
  it("implements the store actions and its page", () => {
    const r = registry(plugin);
    expect(Object.keys(r.actions).sort()).toEqual(["about", "list", "read", "remove", "replace", "write"]);
    expect(Object.keys(r.pages).sort()).toEqual(["box", "mailbox"]);
  });

  it("writes a new file once (If-None-Match), making its folders, and lists and reads it back", async () => {
    const { host, files, own, seen } = fakeDav();
    const a = registry(plugin).actions;
    own.set("tmp/out1", "segment");
    const w = await a.write(ctxOf(host), { name: "u1/log/w1/0000000001-0000000002", from: "tmp/out1" });
    expect(w.data).toEqual({ written: true });
    expect(checkActionResult(w)).toEqual([]);
    expect(seen.filter((s) => s.startsWith("MKCOL"))).toEqual(["MKCOL /dav/box/u1/", "MKCOL /dav/box/u1/log/", "MKCOL /dav/box/u1/log/w1/"]);
    own.set("tmp/out2", "other");
    expect((await a.write(ctxOf(host), { name: "u1/log/w1/0000000001-0000000002", from: "tmp/out2" })).data).toEqual({ written: false });
    expect(files.get("/dav/box/u1/log/w1/0000000001-0000000002")).toBe("segment");
    expect((await a.list(ctxOf(host), { prefix: "u1/" })).data.names).toEqual(["u1/log/w1/0000000001-0000000002"]);
    expect((await a.list(ctxOf(host), { prefix: "tips/" })).data.names).toEqual([]);
    expect((await a.read(ctxOf(host), { name: "u1/log/w1/0000000001-0000000002", to: "tmp/in" })).data).toEqual({ found: true });
    expect(own.get("tmp/in")).toBe("segment");
    expect((await a.read(ctxOf(host), { name: "nothing", to: "tmp/in2" })).data).toEqual({ found: false });
  });

  it("replaces and removes", async () => {
    const { host, files, own } = fakeDav();
    const a = registry(plugin).actions;
    own.set("tmp/t", "tips 1");
    await a.replace(ctxOf(host), { name: "tips/w1", from: "tmp/t" });
    own.set("tmp/t", "tips 2");
    await a.replace(ctxOf(host), { name: "tips/w1", from: "tmp/t" });
    expect(files.get("/dav/box/tips/w1")).toBe("tips 2");
    await a.remove(ctxOf(host), { name: "tips/w1" });
    await a.remove(ctxOf(host), { name: "tips/w1" });
    expect(files.has("/dav/box/tips/w1")).toBe(false);
  });

  it("checks the address, sends the sign-in as a secret placeholder, refuses names that climb out", () => {
    expect(baseOf({ url: "https://h/x" })).toBe("https://h/x/");
    expect(baseOf({ url: "http://127.0.0.1:8080/dav/" })).toBe("http://127.0.0.1:8080/dav/");
    expect(() => baseOf({ url: "http://nas.example.com/dav/" })).toThrow("badUrl");
    expect(() => baseOf({ url: "" })).toThrow("noUrl");
    expect(headersOf(body)).toEqual({ Authorization: "{{secret:nas-login}}" });
    expect(headersOf({})).toEqual({});
    expect(() => safeName("../x")).toThrow();
    expect(pathOf("https://nas:8443/dav/box/?x=1")).toBe("/dav/box/");
    expect(pathOf("https://nas")).toBe("/");
    expect(parseMultistatus('<D:multistatus><D:response><D:href>/a/b</D:href><D:resourcetype><D:collection/></D:resourcetype></D:response></D:multistatus>')).toEqual([{ href: "/a/b", dir: true }]);
  });

  it("renders its page", async () => {
    const out = await registry(plugin).pages.box.render(ctxOf({}));
    expect(checkView(out.view)).toEqual([]);
    expect(onlyKeys(out, RENDER_KEYS)).toEqual([]);
  });
});
