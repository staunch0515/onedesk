import { readFileSync, readdirSync } from "node:fs";
import { describe, expect, it, vi } from "vitest";
// @ts-ignore plain JS module, no types
import plugin from "./main.js";
// @ts-ignore plain JS module, no types
import { check, trust, fileOf } from "./place.js";
// @ts-ignore plain JS module, no types
import { get, missingFor } from "./items.js";
// @ts-ignore plain JS module, no types
import { PACKAGE_FILE, loadLocal, scan } from "./local.js";
// @ts-ignore plain JS module, no types
import { fileName } from "./listing.js";
// @ts-ignore plain JS module, no types
import { callCounts, takeAnyway, takeCalls } from "./calls.js";
// @ts-ignore plain JS module, no types
import { compareVersions, itemAddress, listAddress, newerApp, statusOf } from "./shared.js";
import { RENDER_KEYS, TREE_NODE_KEYS, checkActionResult, checkView, hostError, onlyKeys, registry } from "../_testing/view-check";

const manifest = JSON.parse(readFileSync(new URL("./manifest.json", import.meta.url), "utf8"));
const locale = (l: string) => JSON.parse(readFileSync(new URL(`./locales/${l}.json`, import.meta.url), "utf8")) as Record<string, string>;
const tt = (key: string) => ({ "en-US": locale("en-US")[key] ?? key, "zh-CN": locale("zh-CN")[key] ?? key });
const reg = registry(plugin);
const ROOT = "/Users/me/out";
const SHA = "a".repeat(64);
const SHA2 = "b".repeat(64);

const list = (over: Record<string, unknown> = {}) => ({
  title: "Mine",
  description: "",
  publisher: { name: "Zhang", root: "R1" },
  serial: 3,
  updatedAt: 10,
  items: [
    { type: "copy", file: "book-1.1-teacher.odpack", bytes: 5, sha256: SHA, root: "b1", title: "Book", edition: 1, printing: 1, variant: "teacher", requires: [{ id: "org.x.ledger", version: "0.2.0" }], changed: "first" },
    { type: "plugin", file: "org.x.ledger-0.2.0.odplugin", bytes: 7, sha256: SHA2, id: "org.x.ledger", version: "0.2.0", name: { "en-US": "Ledger", "zh-CN": "账簿" }, depends: [], permissions: ["files"], programs: false },
    { type: "app", version: "9.0.0", platform: "macos", minOS: "11.3", page: "https://example.org/" },
  ],
  withdrawn: [{ file: "book-0.1-teacher.odpack", reason: "wrong", at: 1 }],
  ...over,
});

/** A fake host: files by path (with size and SHA-256), a release list to read, plugins installed, requests answered. */
function fakeHost(o: { files?: Record<string, { size: number; sha256: string }>; read?: any; installed?: any[]; answer?: any } = {}): any {
  const files = o.files ?? {};
  return {
    files: {
      roots: vi.fn(async () => [{ path: ROOT, name: "out" }]),
      stat: vi.fn(async (p: string) => {
        // A folder's list is there unless the test says otherwise (`/nowhere`).
        if (p.endsWith("/releases.json") && !p.startsWith("/nowhere")) return { name: "releases.json", path: p, dir: false, size: 1, modifiedAt: 0, hidden: false };
        if (!(p in files)) throw hostError("notFound");
        return { name: p.split("/").pop(), path: p.startsWith("/") ? p : `/data/${p}`, dir: false, size: files[p]!.size, modifiedAt: 0, hidden: false, sha256: files[p]!.sha256 };
      }),
      list: vi.fn(async () => ({ entries: [] })),
      remove: vi.fn(async () => undefined),
      mkdir: vi.fn(async () => undefined),
    },
    listing: {
      read: vi.fn(async () => o.read ?? { list: list(), signer: { fingerprint: "R1" }, relation: "same" }),
      write: vi.fn(async () => ({ path: `${ROOT}/releases.json`, serial: 4, items: 2, skipped: [{ file: "x.odpack", reason: "unsigned" }] })),
      official: vi.fn(async () => ({ url: null, root: null, appVersion: "1.1.0" })),
      identities: vi.fn(async () => [{ root: "R1", name: "Zhang", kind: "person" }]),
    },
    transfer: { download: vi.fn(async (opts: any) => ({ status: 200, bytes: 5, path: `/data/${opts.to}`, sha256: SHA })) },
    plugins: { list: vi.fn(async () => o.installed ?? []), requestInstall: vi.fn(async () => ({ outcome: "installed", id: "org.x.ledger", version: "0.2.0" })) },
    packages: { requestImport: vi.fn(async () => o.answer ?? { outcome: "imported", root: "b1" }), publish: vi.fn(async () => ({ path: "", resources: 1 })), reprint: vi.fn(async () => ({ path: "", resources: 1 })) },
    resources: { update: vi.fn(async () => undefined), search: vi.fn(async () => ({ items: [] })), list: vi.fn(async () => []), get: vi.fn(async () => null) },
    storage: (() => {
      const m = new Map<string, string>();
      return { get: vi.fn(async (k: string) => m.get(k) ?? null), set: vi.fn(async (k: string, v: string) => void m.set(k, v)) };
    })(),
  };
}
const ctxOf = (host: any, extra: Record<string, unknown> = {}) => ({ locale: "en-US", host, t: tt, params: {}, ...extra });

describe("distribution: manifest", () => {
  it("asks for what it does and declares the two kinds, the market tree and the pages", () => {
    expect(manifest.requires.packages).toEqual({ import: true, publishAny: true, listing: true });
    expect(manifest.requires.network).toEqual({ hosts: [], fromResources: true });
    expect(manifest.contributes.kinds.map((k: any) => k.id)).toEqual(["listing", "subscription"]);
    expect(manifest.contributes.kinds[1].fields.address).toEqual({ type: "text", grants: "network" });
    expect(Object.keys(reg.pages).sort()).toEqual(["browse", "listing", "subscription"]);
    expect(Object.keys(reg.actions).sort()).toEqual(["check", "checkAll", "generate", "listings", "refresh"]);
    // Stage 6.5 (D714): calls a subscription brings are screened by the inbox and taken by the kernel.
    expect(manifest.requires.letters).toEqual({ receive: true });
    expect(manifest.uses).toEqual(["onedesk.screen/1"]);
    expect(manifest.implements).toEqual({ "onedesk.release/1": { actions: ["listings", "refresh"], kinds: ["listing"] } });
    expect(Object.keys(reg.trees)).toEqual(["market"]);
    // Both are made from New (原-19).
    expect(manifest.contributes.menus).toEqual({ new: ["listing", "subscription"] });
  });

  it("has the same locale keys in every language and every key it uses is defined", () => {
    const en = Object.keys(locale("en-US")).sort();
    expect(Object.keys(locale("zh-CN")).sort()).toEqual(en);
    expect(Object.keys(locale("ja-JP")).sort()).toEqual(en);
    const dir = new URL(".", import.meta.url);
    const used = new Set<string>();
    for (const f of readdirSync(dir).filter((f) => f.endsWith(".js"))) {
      const src = readFileSync(new URL(f, dir), "utf8");
      for (const m of src.matchAll(/"((?:action|app|as|badge|calls|col|error|field|list|listing|market|message|node|publisher|reason|skip|status|tree|type|variant|withdrawn|file)\.[A-Za-z.]+|edition|checkedAt)"/g)) used.add(m[1]!);
    }
    for (const k of used) expect(en, k).toContain(k);
    for (const s of JSON.stringify(manifest).matchAll(/"(?:label|newName|name|description)": "([a-z]+\.[A-Za-z.]+)"/g)) expect(en).toContain(s[1]);
  });
});

describe("distribution: addresses and versions", () => {
  it("finds the list and its files in a web folder or a folder here", () => {
    expect(listAddress("https://x.github.io/rel")).toBe("https://x.github.io/rel/releases.json");
    expect(listAddress("https://x.github.io/rel/releases.json")).toBe("https://x.github.io/rel/releases.json");
    expect(itemAddress("https://x.github.io/rel/", "手册 1.odpack")).toBe("https://x.github.io/rel/%E6%89%8B%E5%86%8C%201.odpack");
    expect(itemAddress("/Users/me/rel/", "a.odpack")).toBe("/Users/me/rel/a.odpack");
    expect(compareVersions("0.10.0", "0.9.1")).toBe(1);
    expect(statusOf({ id: "a", version: "0.2.0" }, [{ id: "a", versions: ["0.1.0"], active: "0.1.0" }])).toEqual({ kind: "update", version: "0.1.0" });
    expect(newerApp(list(), "1.1.0")).toMatchObject({ version: "9.0.0" });
    expect(newerApp(list(), "9.0.0")).toBeNull();
    expect(fileName("a/b: c", 2, 1)).toBe("a-b- c-2.1.odpack");
    expect(PACKAGE_FILE.test("org.x.y-0.1.0.odplugin")).toBe(true);
  });
});

describe("distribution: checking a place (L4, L5, L6)", () => {
  const folder = "/Users/me/rel";
  const here = { [`${folder}/book-1.1-teacher.odpack`]: { size: 5, sha256: SHA }, [`${folder}/org.x.ledger-0.2.0.odplugin`]: { size: 7, sha256: "0".repeat(64) } };

  it("asks to confirm the publisher first and brings nothing until then", async () => {
    const host = fakeHost({ files: here, read: { list: list(), signer: { fingerprint: "R1" }, relation: null } });
    const s = await check(ctxOf(host), { address: folder }, "k");
    expect(s.pending).toMatchObject({ root: "R1", relation: "first" });
    expect(s.files).toBeUndefined();
    const t = trust(s);
    expect([t.root, t.pending]).toEqual(["R1", null]);
  });

  it("brings what matches the list (size and SHA-256) and leaves out what does not", async () => {
    const host = fakeHost({ files: here });
    const s = await check(ctxOf(host), { address: folder, root: "R1" }, "k");
    expect(s.error).toBe("");
    expect(host.listing.read).toHaveBeenCalledWith({ path: `${folder}/releases.json`, root: "R1" });
    expect(fileOf(s, list().items[0])).toBe(`${folder}/book-1.1-teacher.odpack`);
    expect(fileOf(s, list().items[1])).toBe(""); // its SHA-256 is not the list's
  });

  it("refuses another publisher and an older list; a key change with a proof asks again", async () => {
    let s = await check(ctxOf(fakeHost({ read: { list: list(), signer: {}, relation: "other" } })), { address: folder, root: "R0" }, "k");
    expect(s.error).toBe("otherPublisher");
    s = await check(ctxOf(fakeHost({ files: here })), { address: folder, root: "R1", serial: 5 }, "k");
    expect(s.error).toBe("olderListing");
    s = await check(ctxOf(fakeHost({ files: here })), { address: folder, root: "R1", serial: 3, listSha: "3:9" }, "k");
    expect(s.error).toBe("olderListing");
    s = await check(ctxOf(fakeHost({ read: { list: list(), signer: {}, relation: "rotated" } })), { address: folder, root: "R0" }, "k");
    expect(s.pending).toMatchObject({ relation: "rotated", root: "R1" });
  });

  it("hands the algorithm status table a list names to the kernel with the list read again (7-5 §8.2)", async () => {
    const withTable = list({ items: [...list().items, { type: "algorithms", file: "algorithms.json", bytes: 9, sha256: SHA }] });
    const host = fakeHost({ files: here, read: { list: withTable, signer: { fingerprint: "R1" }, relation: "same", algorithms: "taken" } });
    const s = await check(ctxOf(host), { address: folder, root: "R1" }, "k");
    expect(host.listing.read).toHaveBeenLastCalledWith({ path: `${folder}/releases.json`, root: "R1", algorithms: `${folder}/algorithms.json` });
    expect(s.algorithms).toBe("taken");
    // Without one: nothing more.
    const plain = fakeHost({ files: here });
    expect((await check(ctxOf(plain), { address: folder, root: "R1" }, "k")).algorithms).toBe("");
    expect(plain.listing.read).toHaveBeenCalledTimes(1);
  });

  it("downloads from a web address into its own folder and keeps only files whose SHA-256 is right", async () => {
    const host = fakeHost();
    const s = await check(ctxOf(host), { address: "https://x.github.io/rel", root: "R1" }, "k");
    expect(host.transfer.download).toHaveBeenCalledWith({ url: "https://x.github.io/rel/releases.json", to: "dl/list-k.json", overwrite: true });
    expect(host.transfer.download).toHaveBeenCalledWith({ url: "https://x.github.io/rel/book-1.1-teacher.odpack", to: `dl/${SHA}.odpack`, overwrite: true });
    expect(fileOf(s, list().items[0])).toBe(`/data/dl/${SHA}.odpack`);
    // The plugin came back with another SHA-256 (the fake answers SHA for everything): removed, not kept.
    expect(fileOf(s, list().items[1])).toBe("");
    expect(host.files.remove).toHaveBeenCalledWith(`dl/${SHA2}.odplugin`);
  });

  it("a place without a list yet says so (a web address answering 404, a folder without releases.json)", async () => {
    const host = fakeHost();
    host.transfer.download = vi.fn(async () => ({ status: 404, headers: {}, bytes: 0 }));
    expect((await check(ctxOf(host), { address: "https://x.github.io/rel/", root: "R1" }, "k")).error).toBe("noList");
    expect(host.listing.read).not.toHaveBeenCalled();
    expect((await check(ctxOf(fakeHost()), { address: "/nowhere", root: "R1" }, "k")).error).toBe("noList");
  });

  it("an address that cannot be reached or a list that does not hold is said, not thrown", async () => {
    const host = fakeHost();
    host.listing.read = vi.fn(async () => {
      throw hostError("invalid", { reason: "badSignature" });
    });
    expect((await check(ctxOf(host), { address: "/x", root: "R1" }, "k")).error).toBe("badSignature");
    expect((await check(ctxOf(host), { address: "" }, "k")).error).toBe("noAddress");
  });
});

describe("distribution: getting an item (插-23, 插-29)", () => {
  const state = { root: "R1", list: list(), files: { [SHA]: "/data/dl/book.odpack", [SHA2]: "/data/dl/ledger.odplugin" } };

  it("a book first asks for the plugins it needs (each confirmed), then the import", async () => {
    const host = fakeHost();
    const msg = (await get(ctxOf(host), state, "book-1.1-teacher.odpack")).message;
    expect(host.plugins.requestInstall).toHaveBeenCalledWith({ folder: "/data/dl/ledger.odplugin" });
    expect(host.packages.requestImport).toHaveBeenCalledWith({ path: "/data/dl/book.odpack" });
    expect(msg).toBe("Imported.");
  });

  it("nothing extra when the plugins are here; a plugin already installed needs nothing", async () => {
    const host = fakeHost({ installed: [{ id: "org.x.ledger", versions: ["0.2.0"], active: "0.2.0" }] });
    expect(missingFor(list().items[0], await host.plugins.list())).toEqual([]);
    await get(ctxOf(host), state, "book-1.1-teacher.odpack");
    expect(host.plugins.requestInstall).not.toHaveBeenCalled();
    expect((await get(ctxOf(host), state, "org.x.ledger-0.2.0.odplugin")).message).toContain("Nothing to install");
  });

  it("an item not brought here yet, a refusal and a cooldown are said", async () => {
    const host = fakeHost({ answer: { outcome: "declined" } });
    expect((await get(ctxOf(host), { ...state, files: {} }, "book-1.1-teacher.odpack")).message).toContain("Check");
    expect(await get(ctxOf(fakeHost({ installed: [{ id: "org.x.ledger", versions: ["0.2.0"] }], answer: { outcome: "declined" } })), state, "book-1.1-teacher.odpack")).toEqual({ message: "Cancelled." });
    host.packages.requestImport = vi.fn(async () => {
      throw hostError("conflict", { reason: "cooldown", seconds: "12" });
    });
    host.plugins.list = vi.fn(async () => [{ id: "org.x.ledger", versions: ["0.2.0"] }]);
    expect((await get(ctxOf(host), state, "book-1.1-teacher.odpack")).message).toContain("12 s");
  });
});

describe("distribution: pages", () => {
  it("a subscription shows the publisher to confirm, then its items and what was withdrawn", async () => {
    const host = fakeHost();
    const pending = { id: "s1", body: { address: "/x", pending: { root: "R1", name: "Zhang", relation: "first", fingerprint: "R1" } } };
    let out = await reg.pages.subscription.render(ctxOf(host, { resource: pending }));
    expect(onlyKeys(out, RENDER_KEYS)).toEqual([]);
    expect(checkView(out.view)).toEqual([]);
    expect(JSON.stringify(out.view)).toContain("Confirm the publisher");
    const ev = await reg.pages.subscription.onEvent(ctxOf(host, { resource: pending }), "trust");
    expect(host.resources.update).toHaveBeenCalledWith("s1", expect.objectContaining({ "body.root": "R1", "body.pending": null }));
    expect(ev.message).toContain("Confirmed");
    const confirmed = { id: "s1", body: { address: "/x", root: "R1", name: "Zhang", list: list(), files: { [SHA]: "/p" } } };
    out = await reg.pages.subscription.render(ctxOf(host, { resource: confirmed }));
    expect(checkView(out.view)).toEqual([]);
    const table = out.view.find((n: any) => n.type === "table");
    expect(table.rowKeys).toEqual(["s|book-1.1-teacher.odpack", "s|org.x.ledger-0.2.0.odplugin"]);
    expect(table.rows[0]).toEqual(["Book", "Copy (read-only)", "Edition 1, printing 1 · teacher's edition", "Needs org.x.ledger 0.2.0"]);
    expect(table.rows[1][3]).toContain("Not fetched yet");
    expect(JSON.stringify(out.view)).toContain("withdrew book-0.1-teacher.odpack: wrong");
  });

  it("the check run writes what it found on the subscription", async () => {
    const host = fakeHost({ files: { "/x/book-1.1-teacher.odpack": { size: 5, sha256: SHA } } });
    const res = await reg.actions.check(ctxOf(host, { resource: { id: "s1", body: { address: "/x", root: "R1" } } }));
    expect(checkActionResult(res)).toEqual([]);
    const [, changes] = host.resources.update.mock.calls[0];
    expect(changes["body.serial"]).toBe(3);
    expect(changes["body.files"]).toEqual({ [SHA]: "/x/book-1.1-teacher.odpack" });
  });

  it("a listing made by 0.1.0 is taken over: the empty signer becomes “Myself”, an organisation stays", () => {
    expect(reg.kinds.listing.migrate({ folder: "/x", as: "" }, "0.1.0")).toEqual({ folder: "/x", as: "me" });
    expect(reg.kinds.listing.migrate({ folder: "/x" }, "0.1.0")).toEqual({ folder: "/x", as: "me" });
    expect(reg.kinds.listing.migrate({ as: "F1BB" }, "0.1.0")).toEqual({ as: "F1BB" });
  });

  it("“Myself” is a value the dropdown can choose, and signs in the user's own name", async () => {
    const host = fakeHost();
    const out = await reg.pages.listing.render(ctxOf(host, { resource: { id: "l1", body: { folder: ROOT } } }));
    const as = (out.view as any[]).find((n) => n.type === "form").fields.find((f: any) => f.name === "as");
    expect(as.options.every((o: any) => o.value !== "")).toBe(true);
    await reg.actions.generate(ctxOf(host, { resource: { id: "l1", name: "Mine", body: { folder: ROOT, as: "me" } } }));
    expect(host.listing.write).toHaveBeenCalledWith(expect.objectContaining({ as: "" }));
  });

  it("a listing makes the release list through the kernel and keeps what it said", async () => {
    const host = fakeHost();
    const res = await reg.actions.generate(ctxOf(host, { resource: { id: "l1", name: "Mine", body: { folder: ROOT, title: "T", serial: 3, appVersion: "1.2.0", withdrawn: [{ file: "a.odpack", reason: "r", at: 1 }] } } }));
    expect(checkActionResult(res)).toEqual([]);
    expect(host.listing.write).toHaveBeenCalledWith({ folder: ROOT, title: "T", description: "", as: "", withdrawn: [{ file: "a.odpack", reason: "r", at: 1 }], serial: 3, app: { version: "1.2.0", platform: "macos", minOS: "11.3" } });
    expect(host.resources.update).toHaveBeenCalledWith("l1", expect.objectContaining({ "body.serial": 4 }));
    const out = await reg.pages.listing.render(ctxOf(host, { resource: { id: "l1", body: { folder: ROOT, result: { serial: 4, items: 2, skipped: [{ file: "x.odpack", reason: "unsigned" }], at: 0 } } } }));
    expect(checkView(out.view)).toEqual([]);
    expect(JSON.stringify(out.view)).toContain("x.odpack — not signed");
  });

  it("a listing publishes a resource that is not a book on its row, and withdrawing needs a reason", async () => {
    const host = fakeHost();
    host.resources.search = vi.fn(async () => ({ items: [{ id: "n1", name: "Note" }] }));
    const res = { id: "l1", body: { folder: ROOT, items: [{ resource: "n1", starter: false, history: [] }] } };
    const ev = await reg.pages.listing.onEvent(ctxOf(host, { resource: res, row: "n1" }), "publish");
    expect(host.packages.publish).toHaveBeenCalledWith("n1", { edition: 1, printing: 1, variant: "teacher", starter: false, path: `${ROOT}/Note-1.1.odpack` });
    expect(ev.message).toContain("Note-1.1.odpack");
    expect((await reg.pages.listing.onEvent(ctxOf(host, { resource: res, row: "n1" }), "reprint")).message).toContain("Publish a new edition first");
    expect((await reg.pages.listing.onEvent(ctxOf(host, { resource: res, row: "a.odpack" }), "withdraw")).message).toContain("reason");
    await reg.pages.listing.onEvent(ctxOf(host, { resource: res, row: "a.odpack", params: { reason: "wrong" } }), "withdraw");
    expect(host.resources.update).toHaveBeenLastCalledWith("l1", { "body.withdrawn": [expect.objectContaining({ file: "a.odpack", reason: "wrong" })] });
  });

  it("the market shows the official place, the newer OneDesk and the plugin packages in authorized folders", async () => {
    const host = fakeHost();
    host.listing.official = vi.fn(async () => ({ url: "https://x.github.io/rel", root: "R1", appVersion: "1.1.0" }));
    await host.storage.set("official", JSON.stringify({ list: list(), files: { [SHA]: "/p" } }));
    const out = await reg.pages.browse.render(ctxOf(host, { target: "node:org.onedesk.distribution:market/all" }));
    expect(checkView(out.view)).toEqual([]);
    expect(out.view[0].text).toContain("OneDesk 9.0.0");
    const table = out.view.find((n: any) => n.type === "table");
    expect(table.rowKeys).toEqual(["official|book-1.1-teacher.odpack", "official|org.x.ledger-0.2.0.odplugin"]);
    expect(table.rows[0][3]).toBe("OneDesk official");
    const tree = await reg.trees.market.children(ctxOf(host), null);
    expect(onlyKeys(tree.nodes[0], TREE_NODE_KEYS)).toEqual([]);
    expect(tree.nodes[0].badge).toBe("New OneDesk");
  });
});

describe("distribution: plugin packages in authorized folders (the local market, 插-30)", () => {
  const files: Record<string, string> = {
    [`${ROOT}/hello/manifest.json`]: JSON.stringify({ id: "com.example.hello", version: "0.1.0", apiVersion: "2", name: "n", icon: "box", main: "main.js", requires: { programs: [{ name: "psql", source: "system" }] } }),
    [`${ROOT}/org.x.y-0.2.0.odplugin`]: "zip",
  };
  const local = () => {
    const host = fakeHost();
    const children = (dir: string) => [...new Set(Object.keys(files).filter((p) => p.startsWith(dir + "/")).map((p) => p.slice(dir.length + 1).split("/")[0]!))];
    host.files.list = vi.fn(async (dir: string) => ({ entries: children(dir).map((n) => ({ name: n, path: `${dir}/${n}`, dir: !files[`${dir}/${n}`], size: 1, modifiedAt: 0, hidden: false })) }));
    host.files.readText = vi.fn(async (p: string) => {
      if (!(p in files)) throw hostError("notFound");
      return { text: files[p], basis: "b" };
    });
    return host;
  };

  it("finds package folders and package files, marks programs, and offers them through the framework", async () => {
    const host = local();
    const found = await scan(ctxOf(host), [{ path: ROOT }]);
    expect(found.packages.map((p: any) => p.id).sort()).toEqual(["com.example.hello", "org.x.y"]);
    const l = await loadLocal(ctxOf(host));
    expect(l.rows.find((r: any) => r.version === "0.1.0").status).toContain("Runs programs");
    const out = await reg.pages.browse.render(ctxOf(host));
    expect(out.view.find((n: any) => n.type === "table").rowKeys).toContain(`local|${ROOT}/org.x.y-0.2.0.odplugin`);
    const ev = await reg.pages.browse.onEvent(ctxOf(host, { params: { "view.pick": `local|${ROOT}/org.x.y-0.2.0.odplugin` } }), "get");
    expect(host.plugins.requestInstall).toHaveBeenCalledWith({ folder: `${ROOT}/org.x.y-0.2.0.odplugin` });
    expect(ev).toMatchObject({ params: { "view.pick": "" } });
    expect(ev.message).toContain("Installed");
    expect((await reg.pages.browse.onEvent(ctxOf(host), "get")).message).toContain("Choose an item");
    await expect(reg.pages.browse.onEvent(ctxOf(host), "nope")).rejects.toThrow();
  });
});

describe("distribution: calls a subscription brings (stage 6.5 §7.5)", () => {
  const folder = "/Users/me/rel";
  const SHA3 = "c".repeat(64);
  const call = { version: 1, who: { kind: "anyone" }, tags: ["中文教育"], answer: { anonymous: "open" } };
  const letters = [
    { type: "letter", file: "survey.odletter", bytes: 9, sha256: SHA3, id: "L1", subject: "Tokyo survey", due: "2999-12-31", publishedAt: 1, call },
    { type: "letter", file: "osaka.odletter", bytes: 9, sha256: SHA3, id: "L2", subject: "Osaka survey", due: "", publishedAt: 1, call },
    { type: "letter", file: "old.odletter", bytes: 9, sha256: SHA3, id: "L3", subject: "Old one", due: "2001-01-01", publishedAt: 1, call },
    { type: "letter", file: "gone.odletter", bytes: 9, sha256: SHA3, id: "L4", subject: "Withdrawn", due: "", publishedAt: 1, call },
  ];
  const state = (calls: Record<string, unknown> = {}) => ({ address: folder, root: "R1", name: "Zhang", list: list({ items: letters, withdrawn: [{ file: "gone.odletter", reason: "x", at: 1 }] }), calls });
  const hostWith = (answers: Record<string, string>, receive?: (o: any) => Promise<unknown>) => {
    const host = fakeHost({ files: Object.fromEntries(letters.map((l) => [`${folder}/${l.file}`, { size: 9, sha256: SHA3 }])) });
    host.interfaces = { call: vi.fn(async (_i: string, _a: string, input: any) => ({ data: { result: answers[input.subject] ?? "no", why: `why ${input.subject}` } })) };
    host.letters = { receive: vi.fn(receive ?? (async () => ({ resource: "in1" }))) };
    return host;
  };

  it("screens each call before fetching; takes what matches, keeps why for the rest, skips closed and withdrawn ones", async () => {
    const host = hostWith({ "Tokyo survey": "yes", "Osaka survey": "no" });
    const calls = await takeCalls(ctxOf(host), state());
    expect(host.interfaces.call).toHaveBeenCalledTimes(2);
    expect(host.interfaces.call.mock.calls[0]).toEqual(["onedesk.screen/1", "screen", { call, subject: "Tokyo survey", from: { name: "Zhang", fingerprint: "R1" }, via: { listing: folder } }]);
    // Only the matching one is handed to the kernel, with the publisher this subscription confirmed (L7).
    expect(host.letters.receive).toHaveBeenCalledTimes(1);
    expect(host.letters.receive).toHaveBeenCalledWith({ path: `${folder}/survey.odletter`, publisher: "R1" });
    expect(calls.L1).toMatchObject({ state: "taken", subject: "Tokyo survey" });
    expect(calls.L2).toMatchObject({ state: "unmatched", result: "no", why: "why Osaka survey" });
    expect(calls.L3).toMatchObject({ state: "closed" });
    expect(calls.L4).toBeUndefined();
    expect(callCounts({ calls })).toEqual({ all: 3, taken: 1, unmatched: 1, closed: 1, failed: 0 });
    // Checked again: nothing screened or fetched again.
    const again = await takeCalls(ctxOf(host), state(calls));
    expect(host.interfaces.call).toHaveBeenCalledTimes(2);
    expect(host.letters.receive).toHaveBeenCalledTimes(1);
    expect(again).toEqual(calls);
  });

  it("a file that is not what the list says is not taken and is tried again; one taken before counts as taken", async () => {
    const host = hostWith({ "Tokyo survey": "yes" });
    host.files.stat = vi.fn(async (p: string) => ({ path: p, size: 9, sha256: "0".repeat(64) }));
    const calls = await takeCalls(ctxOf(host), state());
    expect(calls.L1).toMatchObject({ state: "failed", error: "mismatch" });
    expect(host.letters.receive).not.toHaveBeenCalled();
    const h2 = hostWith({ "Tokyo survey": "yes" }, async () => {
      throw hostError("alreadyReceived");
    });
    const again = await takeCalls(ctxOf(h2), state(calls));
    // Not screened again (it matched; the others were answered), fetched and handed over again.
    expect(h2.interfaces.call).not.toHaveBeenCalled();
    expect(again.L1).toMatchObject({ state: "taken" });
  });

  it("without an inbox it is unsure, not taken; “Take it anyway” takes one", async () => {
    const host = hostWith({});
    host.interfaces.call = vi.fn(async () => {
      throw hostError("noImplementation");
    });
    const calls = await takeCalls(ctxOf(host), state());
    expect(calls.L1).toMatchObject({ state: "unmatched", result: "unsure", why: "No inbox to screen it" });
    const r = await takeAnyway(ctxOf(host), state(calls), "L2");
    expect(r.calls.L2.state).toBe("taken");
    expect(r.message).toContain("inbox");
    expect((await takeAnyway(ctxOf(host), state(calls), "nope")).message).toBe(locale("en-US")["message.nothing"]);
  });

  it("the subscription page shows calls apart, with what was not taken and why; the check keeps them", async () => {
    const host = hostWith({ "Tokyo survey": "yes" });
    host.listing.read = vi.fn(async () => ({ list: state().list, signer: { fingerprint: "R1" }, relation: "same" }));
    await reg.actions.check(ctxOf(host, { resource: { id: "s1", body: { address: folder, root: "R1", name: "Zhang" } } }));
    const changes = host.resources.update.mock.calls[0][1];
    expect(Object.keys(changes["body.calls"])).toEqual(["L1", "L2", "L3"]);
    const out = await reg.pages.subscription.render(ctxOf(host, { resource: { id: "s1", body: { ...state(changes["body.calls"]) } } }));
    expect(checkView(out.view)).toEqual([]);
    expect(out.view.find((n: any) => n.id === "calls").text).toContain("Calls: 3, taken 1, not matched 1");
    const left = out.view.find((n: any) => n.id === "callsLeft");
    expect(left.rowKeys).toEqual(["L2", "L3"]);
    expect(left.rows[0]).toEqual(["Osaka survey", "—", "why Osaka survey"]);
    expect(left.rows[1][1]).toContain("closed");
    const ev = await reg.pages.subscription.onEvent(ctxOf(host, { resource: { id: "s1", body: state(changes["body.calls"]) }, row: "L2" }), "takeCall");
    expect(ev.message).toContain("Taken");
    expect(host.resources.update.mock.calls.at(-1)[1]["body.calls"].L2.state).toBe("taken");
  });

  it("the listing page lists the calls in its folder; the release interface lists listings and makes a list again", async () => {
    const host = fakeHost();
    host.files.list = vi.fn(async () => ({ entries: [{ name: "a.odpack", dir: false }, { name: "survey.odletter", dir: false }, { name: "new.odletter", dir: false }] }));
    host.listing.read = vi.fn(async () => ({ list: { items: [letters[0]] } }));
    const out = await reg.pages.listing.render(ctxOf(host, { resource: { id: "l1", body: { folder: ROOT, withdrawn: [] } } }));
    expect(checkView(out.view)).toEqual([]);
    expect(out.view.find((n: any) => n.id === "files").rowKeys).toEqual(["a.odpack"]);
    const t = out.view.find((n: any) => n.id === "calls");
    expect(t.rowKeys).toEqual(["new.odletter", "survey.odletter"]);
    expect(t.rows[1]).toEqual(["Tokyo survey", "2999-12-31", "Offered"]);
    expect(t.rows[0][2]).toContain("Not in the list yet");
    host.resources.list = vi.fn(async () => [{ id: "l1", name: "Mine", body: { folder: ROOT, title: "My place" } }, { id: "l2", name: "Empty", body: { folder: "" } }]);
    const ls = await reg.actions.listings(ctxOf(host));
    expect(checkActionResult(ls)).toEqual([]);
    expect(ls.data).toEqual({ listings: [{ id: "l1", name: "My place", folder: ROOT }] });
    const r = await reg.actions.refresh(ctxOf(host, { resource: { id: "l1", name: "Mine", body: { folder: ROOT, as: "me" } } }));
    expect(r.data).toEqual({ serial: 4, items: 2, skipped: [{ file: "x.odpack", reason: "unsigned" }] });
    host.listing.write = vi.fn(async () => {
      throw hostError("notInteractive");
    });
    expect((await reg.actions.refresh(ctxOf(host, { resource: { id: "l1", name: "Mine", body: { folder: ROOT } } }))).data).toEqual({ error: "notInteractive" });
  });
});
