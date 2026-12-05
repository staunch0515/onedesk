import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
// @ts-ignore plain JS module, no types
import plugin, { isDue, nextWake, rulesOf } from "./main.js";
import { checkView, registry } from "../_testing/view-check";

const locale = (f: string) => JSON.parse(readFileSync(new URL(`./locales/${f}.json`, import.meta.url), "utf8"));
const EN = locale("en-US");
const ZH = locale("zh-CN");
const t = (key: string) => ({ "en-US": EN[key] ?? key, "zh-CN": ZH[key] ?? key });
const P = "org.onedesk.evidence";
const k = (s: string) => `${P}:${s}`;
const at = (y: number, mo: number, d: number, h = 0, mi = 0) => new Date(y, mo - 1, d, h, mi).getTime();
const hex = (c: string) => c.repeat(64);

/** A register, three originals not yet in a volume, and what the host was asked. */
function world(body: Record<string, any> = {}, opts: { identity?: boolean; roots?: string[] } = {}) {
  const res = new Map<string, any>([
    ["rg", { id: "rg", kind: k("register"), name: "Register", parentId: null, body: { rules: [{ what: "all", every: "day" }], time: "09:00", last: {}, ...body }, defaultEnv: "env1" }],
  ]);
  const originals = [
    { digest: hex("a"), what: "letter-in", ref: "l1", at: 1, size: 10, here: true, volumes: [] as string[] },
    { digest: hex("b"), what: "stamp", ref: "p1", at: 2, size: 10, here: true, volumes: [] as string[] },
    { digest: hex("c"), what: "package-out", ref: "b1", at: 3, size: 10, here: true, volumes: [] as string[] },
  ];
  const volumes = new Map<string, any>();
  const wake: { at: number | null } = { at: null };
  const notes: any[] = [];
  const calls: any[] = [];
  let next = 0;
  const host = {
    wake: {
      async get() { return { at: wake.at, here: true, now: 0 }; },
      async set(v: number | null) { wake.at = v; return { at: v }; },
    },
    ui: { async notify(m: string, tone: string, o: any) { notes.push({ m, tone, ...o }); } },
    files: {
      async roots() { return (opts.roots ?? ["/tmp/out"]).map((path) => ({ path })); },
      async addRoot() { calls.push(["addRoot"]); },
    },
    evidence: {
      async originals(q: { unproven?: boolean; what?: string[] }) {
        calls.push(["originals", q]);
        return originals.filter((o) => (!q.unproven || o.volumes.length === 0) && (!q.what || q.what.includes(o.what)));
      },
      async volume(q: { digests: string[]; journal?: boolean }) {
        calls.push(["volume", q]);
        const id = `v${volumes.size + 1}`;
        const leaves = q.digests.map((d) => ({ digest: d, what: originals.find((o) => o.digest === d)!.what, ref: originals.find((o) => o.digest === d)!.ref }));
        if (q.journal) leaves.push({ digest: hex("d"), what: "journal", ref: "unit u1" });
        for (const o of originals) if (q.digests.includes(o.digest)) o.volumes.push(id);
        volumes.set(id, { id, hash: "sha256", root: hex("e"), made: at(2026, 12, 5, 9), by: "me", count: leaves.length, leaves, witnesses: [] as any[] });
        return { id, root: hex("e"), count: leaves.length };
      },
      async attest(id: string) {
        calls.push(["attest", id]);
        if (opts.identity === false) throw Object.assign(new Error("noIdentity"), { code: "invalid" });
        volumes.get(id).witnesses.push({ kind: "sig", name: "Mac mini", at: at(2026, 12, 5, 9, 1), valid: true, taken: true, self: true });
        return volumes.get(id);
      },
      async status(q: any) { return structuredClone(volumes.get(q.volume)); },
      async export(digest: string, stem: string) {
        calls.push(["export", digest, stem]);
        return { original: `${stem}.odletter`, proofs: [`${stem}.odproof`] };
      },
    },
    resources: {
      async list(o: { kind: string; parent?: string }) {
        return [...res.values()].filter((r) => r.kind === k(o.kind) && (o.parent === undefined || r.parentId === o.parent)).map((r) => structuredClone(r));
      },
      async create(o: any) {
        const id = `n${++next}`;
        res.set(id, { id, kind: k(o.kind), name: o.name ?? o.kind, parentId: o.parent ?? null, body: structuredClone(o.body ?? {}) });
        return structuredClone(res.get(id));
      },
      async update(id: string, changes: Record<string, any>) {
        for (const [key, v] of Object.entries(changes)) res.get(id).body[key.slice(5)] = structuredClone(v);
        return { rev: 2 };
      },
    },
  };
  const ctx = (id: string, extra: Record<string, any> = {}) => ({ t, locale: "en-US", host, params: {}, resource: structuredClone(res.get(id)), ...extra });
  return { res, ctx, wake, notes, calls, volumes, originals };
}

describe("the rules (7-0 §7.8)", () => {
  it("a half filled row counts as everything every day", () => {
    expect(rulesOf({ rules: [{ what: "stamps", every: "week" }, { what: "?" }, null] })).toEqual([
      { what: "stamps", every: "week" },
      { what: "all", every: "day" },
    ]);
    expect(rulesOf({})).toEqual([]);
  });

  it("due once a day, a week, a month", () => {
    const fri = at(2026, 12, 4, 9);
    expect(isDue({ what: "all", every: "day" }, undefined, fri)).toBe(true);
    expect(isDue({ what: "all", every: "day" }, at(2026, 12, 4, 8), fri)).toBe(false);
    expect(isDue({ what: "all", every: "day" }, at(2026, 12, 3, 9), fri)).toBe(true);
    expect(isDue({ what: "all", every: "week" }, at(2026, 12, 1, 9), fri)).toBe(false);
    expect(isDue({ what: "all", every: "week" }, at(2026, 11, 27, 9), fri)).toBe(true);
    expect(isDue({ what: "all", every: "month" }, at(2026, 12, 1, 9), fri)).toBe(false);
    expect(isDue({ what: "all", every: "month" }, at(2026, 11, 30, 9), fri)).toBe(true);
  });

  it("wakes each day at its time", () => {
    expect(nextWake({ time: "09:00" }, at(2026, 12, 4, 8))).toBe(at(2026, 12, 4, 9));
    expect(nextWake({ time: "09:00" }, at(2026, 12, 4, 9))).toBe(at(2026, 12, 5, 9));
    expect(nextWake({ time: "nonsense" }, at(2026, 12, 4, 10))).toBe(at(2026, 12, 5, 9));
  });
});

describe("the register's alarm", () => {
  const { actions } = registry(plugin);

  it("after a save it only sets the next time", async () => {
    const w = world();
    await actions.wake(w.ctx("rg"), { saved: true, now: at(2026, 12, 4, 10) });
    expect(w.wake.at).toBe(at(2026, 12, 5, 9));
    expect(w.calls).toEqual([]);
  });

  it("rung: puts the new originals into a volume, signs it, puts its page under the book, sets the next", async () => {
    const w = world();
    const nine = at(2026, 12, 5, 9);
    const out = await actions.wake(w.ctx("rg"), { at: nine, now: nine, missed: false });
    expect(w.calls.find((c) => c[0] === "volume")[1]).toEqual({ digests: [hex("a"), hex("b"), hex("c")], journal: true });
    expect(w.calls.some((c) => c[0] === "attest" && c[1] === "v1")).toBe(true);
    const page = [...w.res.values()].find((r) => r.kind === k("volume"));
    expect(page.parentId).toBe("rg");
    expect(page.body).toEqual({ volume: "v1" });
    expect(page.name).toBe("2026-12-05 (4)");
    expect(w.res.get("rg").body.last).toEqual({ "all/day": nine });
    expect(w.wake.at).toBe(at(2026, 12, 6, 9));
    expect(out.output.text).toBe("Made 1 volume of 4 items.");
    expect(w.notes[0].system).toBe(true);
    // Again the same day: not due, nothing made.
    const again = await actions.wake(w.ctx("rg"), { at: nine, now: nine + 60_000, missed: false });
    expect(again.output.text).toBe("Nothing new to put in a volume.");
    expect(w.volumes.size).toBe(1);
  });

  it("rules by kind take only theirs; nothing new makes no volume", async () => {
    const w = world({ rules: [{ what: "stamps", every: "day" }, { what: "letters", every: "week" }] });
    const nine = at(2026, 12, 5, 9);
    await actions.wake(w.ctx("rg"), { at: nine, now: nine, missed: false });
    const vols = w.calls.filter((c) => c[0] === "volume").map((c) => c[1]);
    expect(vols).toEqual([{ digests: [hex("b")], journal: false }, { digests: [hex("a")], journal: false }]);
    const w2 = world({ rules: [{ what: "books", every: "day" }] });
    w2.originals.forEach((o) => o.volumes.push("old"));
    await actions.wake(w2.ctx("rg"), { at: nine, now: nine, missed: false });
    expect(w2.volumes.size).toBe(0);
  });

  it("without an identity the volume is made and waits to be signed", async () => {
    const w = world({}, { identity: false });
    const { pages: p } = registry(plugin);
    await p.register.onEvent(w.ctx("rg"), "now");
    expect(w.volumes.get("v1").witnesses).toEqual([]);
    const vol = [...w.res.values()].find((r) => r.kind === k("volume"));
    const page = await p.volume.render(w.ctx(vol.id));
    expect(checkView(page.view)).toEqual([]);
    expect(page.view[0].tone).toBe("muted");
    expect(page.actions).toEqual(["attest"]);
  });
});

describe("counting and fingerprints", () => {
  it("one and more; a fingerprint in groups of eight", async () => {
    // @ts-ignore plain JS module
    const { counted, grouped } = await import("./main.js");
    const ctx = { t, locale: "en-US" };
    expect(counted(ctx, "n.items", 1)).toBe("1 item");
    expect(counted(ctx, "n.items", 0)).toBe("0 items");
    expect(counted({ t, locale: "zh-CN" }, "n.volumes", 2)).toBe("2 卷");
    expect(grouped("0123456789abcdef01")).toBe("01234567 89abcdef 01");
  });
});

describe("the pages", () => {
  const { pages } = registry(plugin);

  it("the register: next time, rules, what waits, the volumes", async () => {
    const w = world();
    w.wake.at = at(2026, 12, 5, 9);
    let page = await pages.register.render(w.ctx("rg"));
    expect(checkView(page.view)).toEqual([]);
    const node = (id: string) => page.view.find((n: any) => n.id === id);
    expect(node("next").text).toBe("Next volume: 2026-12-05 09:00, on this computer.");
    expect(node("rules").fields[0].kind).toBe("rows");
    expect(node("waiting").text).toBe("Not in any volume yet: 3.");
    expect(node("volumesEmpty")).toBeTruthy();
    await pages.register.onEvent(w.ctx("rg"), "now");
    page = await pages.register.render(w.ctx("rg"));
    expect(checkView(page.view)).toEqual([]);
    expect(node("waiting")).toBeTruthy();
    const vols = page.view.find((n: any) => n.id === "volumes");
    expect(vols.rows[0][1]).toBe("4");
    expect(vols.rows[0][2]).toBe("Mac mini");
    expect(vols.rowTargets[0]).toMatch(/^resource:n/);
    // Without an environment it says so.
    w.res.get("rg").defaultEnv = null;
    const bare = await pages.register.render(w.ctx("rg"));
    expect(bare.view[0].tone).toBe("danger");
  });

  it("a volume: proven time, signatures, items; export one with its proof", async () => {
    const w = world();
    await pages.register.onEvent(w.ctx("rg"), "now");
    const vol = [...w.res.values()].find((r) => r.kind === k("volume"));
    const page = await pages.volume.render(w.ctx(vol.id));
    expect(checkView(page.view)).toEqual([]);
    expect(page.view[0].text).toBe("4 items, each proven to exist no later than 2026-12-05 09:01.");
    expect(page.actions).toEqual([]);
    const leaves = page.view.find((n: any) => n.id === "leaves");
    expect(leaves.rows.map((r: string[]) => r[0])).toEqual(["Letter received", "Stamp", "Book printed", "Account page"]);
    expect(leaves.rowTargets).toEqual(["resource:l1", "resource:p1", "resource:b1", null]);
    const out = await pages.volume.onEvent(w.ctx(vol.id, { row: hex("a") }), "export");
    expect(w.calls.find((c) => c[0] === "export")).toEqual(["export", hex("a"), "/tmp/out/Letter received aaaaaaaa"]);
    expect(out.message).toBe("Written: /tmp/out/Letter received aaaaaaaa.odproof");
  });

  it("export without a folder asks for one first", async () => {
    const w = world({}, { roots: [] });
    await pages.register.onEvent(w.ctx("rg"), "now");
    const vol = [...w.res.values()].find((r) => r.kind === k("volume"));
    const out = await pages.volume.onEvent(w.ctx(vol.id, { row: hex("a") }), "export");
    expect(w.calls.some((c) => c[0] === "addRoot")).toBe(true);
    expect(w.calls.some((c) => c[0] === "export")).toBe(false);
    expect(out.message).toBe(EN["export.pickFolder"]);
  });
});
