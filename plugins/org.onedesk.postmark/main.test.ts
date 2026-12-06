import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
// @ts-ignore plain JS module, no types
import plugin, { checkAction, entryOf, headText, logRoot, sha256, slipText, toHex, utf8, witnessAction } from "./main.js";

const locale = (f: string) => JSON.parse(readFileSync(new URL(`./locales/${f}.json`, import.meta.url), "utf8"));
const EN = locale("en-US");
const ROOT = "ab".repeat(32);
/** The stand-in registry's “signature”: what the stand-in `util.verify` accepts (the real check: the kernel's tests). */
const fakeSign = (key: string, text: string) => `${key.slice(0, 4)}${toHex(sha256(utf8(text)))}`;

/** A registry (its log of slips), what the plugin keeps, and the host it sees; `online: false` answers nothing. */
function world(opts: { registry?: string | null } = {}) {
  const log: any[] = [];
  let online = true;
  let headCache: any = null;
  const store = new Map<string, any>();
  const registryKey = "cd".repeat(32);
  const url = opts.registry === undefined ? "http://127.0.0.1:47830" : opts.registry;
  const sides = { forged: false, retired: false };
  const head = () => {
    const h: any = { format: 1, registry: registryKey, size: log.length, root: logRoot(log.map(entryOf)), at: 1000 + log.length };
    return { ...h, signature: sides.forged ? "00" : fakeSign(registryKey, headText(h)) };
  };
  const host = {
    network: {
      async registry() { return { url }; },
      async request(o: { url: string; method?: string; body?: string }) {
        if (!online) throw Object.assign(new Error("refused"), { code: "invalid", params: { reason: "connect" } });
        const u = new URL(o.url);
        if (u.pathname === "/v1/postmark") {
          const b = JSON.parse(o.body!);
          const slip = { format: 1, registry: registryKey, hash: b.hash, root: b.root, at: 5000 + log.length, index: log.length, signature: "00" };
          log.push(slip);
          return { status: 200, body: JSON.stringify(slip) };
        }
        if (u.pathname === "/v1/log/head") {
          headCache = headCache && headCache.size === log.length ? headCache : head();
          return { status: 200, body: JSON.stringify(headCache) };
        }
        if (u.pathname === "/v1/log/entries") {
          const from = Number(u.searchParams.get("from"));
          const count = Number(u.searchParams.get("count"));
          return { status: 200, body: JSON.stringify({ from, entries: log.slice(from, from + count) }) };
        }
        return { status: 404, body: "" };
      },
    },
    util: { async verify(key: string, text: string, sig: string) { return key.includes(":") ? "tooNew" : sig !== fakeSign(key, text) ? "bad" : sides.retired ? "retired" : "valid"; } },
    storage: {
      async get(k: string) { return structuredClone(store.get(k) ?? null); },
      async set(k: string, v: any) { store.set(k, structuredClone(v)); },
    },
  };
  const ctx = { host, locale: "en-US", t: (k: string) => EN[k] ?? k } as any;
  return { ctx, log, store, sides, setOnline: (v: boolean) => (online = v), registryKey, dropHead: () => (headCache = null) };
}

describe("postmark: the hashes", () => {
  it("SHA-256 as everyone computes it", () => {
    // Known values (computed with another SHA-256).
    const want: [string, string][] = [
      ["", "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"],
      ["abc", "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"],
      ["onedesk-postmark/1\nregistry x", "77285fa36fed725f6f8119f1ef91e4256c055d84030743af186c5f3409b37a21"],
      ["é 中文 🙂", "08f7d4e27802a7d930d2d27a4d62277315840745cf34ef94ceaf2e5947c2fac4"],
      ["x".repeat(1000), "44f8354494a5ba03ba1792a8d3e9c534c47a9181980fde7a3f44b06ef2ae7c7f"],
    ];
    for (const [s, h] of want) expect(toHex(sha256(utf8(s)))).toBe(h);
  });

  it("an entry is the SHA-256 of the slip's text; the log's root is RFC 6962 (as the format library: spec §27)", () => {
    const s = { registry: "aa", hash: "sha256", root: ROOT, at: 7, index: 2 };
    expect(slipText(s)).toBe(`onedesk-postmark/1\nregistry aa\nroot sha256 ${ROOT}\nat 7\nindex 2`);
    expect(entryOf(s)).toBe("84d3a33e0ca7af3448ef584cc400b1125c48fb228233e9e1d31d3488bafae180");
    expect(logRoot([])).toBe("e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855");
    const e = ["01", "02", "03"].map((x) => x.repeat(32));
    expect(logRoot(e)).toBe("df896896c799531f1fd1e556cea26a6989ab06853bcbfdd3e4f5097a611f658f");
    expect(logRoot([e[0]])).toBe("dcffe786ded16d283c663846ad0c4ff26558fccde36ca9d30b2ea19eade9fc0e");
  });
});

describe("postmark: asking and checking", () => {
  it("a head its registry's key did not sign is not kept, and said so (D770)", async () => {
    const w = world();
    await witnessAction(w.ctx, { hash: "sha256", root: ROOT });
    expect(headText({ registry: "aa", size: 2, root: ROOT, at: 9 })).toBe(`onedesk-log/1\nregistry aa\nsize 2\nroot ${ROOT}\nat 9`);
    expect((await checkAction(w.ctx)).data).toMatchObject({ state: "ok", size: 1 });
    const kept = w.store.get(`log:${w.registryKey}`).head;
    await witnessAction(w.ctx, { hash: "sha256", root: ROOT });
    w.sides.forged = true;
    w.dropHead();
    expect((await checkAction(w.ctx)).data).toMatchObject({ state: "badHead", why: "bad", size: 2 });
    expect(w.store.get(`log:${w.registryKey}`).head).toEqual(kept);
    // Signed, but with a lock the table here has retired: not kept either, said apart.
    w.sides.forged = false;
    w.sides.retired = true;
    w.dropHead();
    expect((await checkAction(w.ctx)).data).toMatchObject({ state: "badHead", why: "retired", size: 2 });
    expect(w.store.get(`log:${w.registryKey}`).head).toEqual(kept);
    w.sides.retired = false;
    // Signed again: kept.
    w.sides.forged = false;
    w.dropHead();
    expect((await checkAction(w.ctx)).data).toMatchObject({ state: "ok", size: 2 });
    expect(w.store.get(`log:${w.registryKey}`).head.size).toBe(2);
  });

  it("asks for a postmark: only the fingerprint is sent; the slip comes back as a witness and its place is kept", async () => {
    const w = world();
    const r = await witnessAction(w.ctx, { hash: "sha256", root: ROOT });
    expect(r.data.witness).toMatchObject({ kind: "postmark", slip: { root: ROOT, index: 0 }, name: "Registry postmark (127.0.0.1:47830)" });
    expect(Object.keys(w.log[0]).sort()).toEqual(["at", "format", "hash", "index", "registry", "root", "signature"]);
    expect(w.store.get(`log:${w.registryKey}`).slips).toEqual([{ index: 0, entry: entryOf(w.log[0]), at: w.log[0].at }]);
    expect((await witnessAction(w.ctx, { root: "nope" })).data.error.code).toBe("badRoot");
  });

  it("says why there is no postmark: no registry set, no answer", async () => {
    expect((await witnessAction(world({ registry: null }).ctx, { root: ROOT })).data.error.code).toBe("notSet");
    const w = world();
    w.setOnline(false);
    expect((await witnessAction(w.ctx, { root: ROOT })).data.error.code).toBe("offline");
    expect((await checkAction(w.ctx)).data.error.code).toBe("offline");
  });

  it("the log checks while it only grows; a slip changed afterwards (back-dated) is found, and stays found", async () => {
    const w = world();
    await witnessAction(w.ctx, { root: ROOT });
    await witnessAction(w.ctx, { root: "ef".repeat(32) });
    expect((await checkAction(w.ctx)).data).toMatchObject({ state: "ok", size: 2 });
    await witnessAction(w.ctx, { root: "12".repeat(32) });
    expect((await checkAction(w.ctx)).data).toMatchObject({ state: "ok", size: 3 });
    // The registry moves the time of the first slip back a day.
    w.log[0] = { ...w.log[0], at: w.log[0].at - 86_400_000 };
    expect((await checkAction(w.ctx)).data.state).toBe("changed");
    w.log[0] = { ...w.log[0], at: w.log[0].at + 86_400_000 };
    expect((await checkAction(w.ctx)).data.state).toBe("changed");
  });

  it("a log that shrank, or lost an entry someone else got, is found too", async () => {
    const w = world();
    await witnessAction(w.ctx, { root: ROOT });
    expect((await checkAction(w.ctx)).data.state).toBe("ok");
    w.log.push({ format: 1, registry: w.registryKey, hash: "sha256", root: "34".repeat(32), at: 9, index: 1, signature: "00" });
    expect((await checkAction(w.ctx)).data.state).toBe("ok");
    w.log.splice(1, 1);
    expect((await checkAction(w.ctx)).data.state).toBe("changed");
  });

  it("registers both actions", () => {
    const handled: string[] = [];
    plugin.activate({ actions: { handle: (id: string) => handled.push(id) } });
    expect(handled).toEqual(["witness", "check"]);
  });
});
