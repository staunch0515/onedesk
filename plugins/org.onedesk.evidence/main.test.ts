import { readFileSync } from "node:fs";
import { afterEach, describe, expect, it, vi } from "vitest";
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

/** A time-stamp service's answer: granted (status 0) with a token, or refused (status 2). */
const TOKEN = "3003020105";
const tsaAnswer = (status: number) => (status === 0 ? `300a3003020100${TOKEN}` : "30053003020102");

type Opts = { table?: any[]; identity?: boolean; roots?: string[]; tsa?: "ok" | "offline" | "no"; registry?: "ok" | "offline" | "none"; mailbox?: boolean };

/** A register, three originals not yet in a volume, the witnesses' sides, and what the host was asked. */
function world(body: Record<string, any> = {}, opts: Opts = {}) {
  const res = new Map<string, any>([
    ["rg", { id: "rg", kind: k("register"), name: "Register", parentId: null, body: { rules: [{ what: "all", every: "day" }], time: "09:00", last: {}, witnesses: [], ...body }, defaultEnv: "env1" }],
  ]);
  const store = new Map<string, any>();
  const letters = new Map<string, any>();
  const sides = { tsa: opts.tsa ?? "ok", registry: opts.registry ?? "ok", log: "ok" };
  const people = [
    { key: "me", kind: "sig", name: "Ann", source: "self", trusted: true },
    { key: "fp-bo", kind: "sig", name: "Bo", source: "contact", trusted: true },
  ];
  const originals = [
    { digest: hex("a"), what: "letter-in", ref: "l1", at: 1, size: 10, here: true, volumes: [] as string[] },
    { digest: hex("b"), what: "stamp", ref: "p1", at: 2, size: 10, here: true, volumes: [] as string[] },
    { digest: hex("c"), what: "package-out", ref: "b1", at: 3, size: 10, here: true, volumes: [] as string[] },
  ];
  const volumes = new Map<string, any>();
  let journalTaken = false;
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
      async volume(q: { digests?: string[]; journal?: boolean; renew?: string[]; hash?: string }) {
        calls.push(["volume", q]);
        const id = `v${volumes.size + 1}`;
        if (q.renew) {
          const count = q.renew.reduce((n, v) => n + volumes.get(v).count, 0);
          volumes.set(id, { id, hash: q.hash, root: hex("f"), made: at(2026, 12, 5, 9), by: "me", count, leaves: [], witnesses: [] as any[] });
          return { id, root: hex("f"), count };
        }
        q.digests = q.digests ?? [];
        const leaves = q.digests.map((d) => ({ digest: d, what: originals.find((o) => o.digest === d)!.what, ref: originals.find((o) => o.digest === d)!.ref }));
        // The account page is new once (until something changes again); nothing new at all is refused, as the kernel does.
        if (q.journal && !journalTaken) leaves.push({ digest: hex("d"), what: "journal", ref: "unit u1" });
        if (q.journal) journalTaken = true;
        if (!leaves.length) throw Object.assign(new Error("empty"), { code: "invalid", params: { reason: "empty" } });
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
      async status(q: any) {
        if (q.algorithms) return { items: opts.table ?? [], now: 0 };
        const v = volumes.get(q.volume);
        return v && { ...structuredClone(v), statementSha256: "0f".repeat(32) };
      },
      async trusted() { return structuredClone(people); },
      async trust(o: any) {
        calls.push(["trust", o.key]);
        const p = people.find((x) => x.key === o.key);
        if (p) p.trusted = true;
        else people.push({ key: o.key, kind: o.kind, name: o.name, source: "added", trusted: true });
        return people;
      },
      async distrust(o: any) { calls.push(["distrust", o.key]); people.find((p) => p.key === o.key)!.trusted = false; return people; },
      async witness(id: string, w: any) {
        calls.push(["witness", id, w.kind]);
        const name = w.kind === "rfc3161" ? w.name : w.kind === "postmark" ? w.name : "Bo";
        volumes.get(id).witnesses.push({ kind: w.kind, name, at: at(2026, 12, 5, 9, 2), valid: true, taken: true, self: false });
        return volumes.get(id);
      },
      async attestFor(o: any) { calls.push(["attestFor", o.root]); return { kind: "sig", seal: { root: o.root } }; },
      async export(digest: string, stem: string) {
        calls.push(["export", digest, stem]);
        return { original: `${stem}.odletter`, proofs: [`${stem}.odproof`] };
      },
    },
    storage: {
      async get(key: string) { return structuredClone(store.get(key) ?? null); },
      async set(key: string, v: any) { store.set(key, structuredClone(v)); },
    },
    network: {
      async request(o: any) {
        calls.push(["network", o.url, o.bodyHex ? o.bodyHex.slice(0, 10) : null]);
        if (sides.tsa === "offline") throw Object.assign(new Error("connect"), { code: "invalid", params: { reason: "connect" } });
        return { status: 200, body: "", bodyHex: tsaAnswer(sides.tsa === "ok" ? 0 : 2) };
      },
    },
    interfaces: {
      async list() { return sides.registry === "none" ? [] : [{ plugin: "org.onedesk.postmark" }]; },
      async call(_i: string, action: string, input: any) {
        calls.push(["registry", action]);
        if (action === "check") return { data: sides.log === "ok" ? { state: "ok", size: 3 } : sides.log === "badHead" || sides.log === "retired" ? { state: "badHead", why: sides.log === "retired" ? "retired" : "bad", size: 3 } : { state: "changed", since: at(2026, 12, 4, 9) } };
        if (sides.registry === "offline") return { data: { error: { code: "offline" } } };
        return { data: { witness: { kind: "postmark", slip: { root: input.root }, name: "Registry postmark (127.0.0.1)" } } };
      },
    },
    letters: {
      async mailboxes() { return opts.mailbox === false ? [] : [{ id: "mb", name: "Office" }]; },
      async info(id: string) { return structuredClone(letters.get(id) ?? null); },
      async write(id: string, o: any) {
        calls.push(["letter", id, o.reply ? o.reply.response : o.to]);
        if (!o.reply) letters.set(id, { dir: "out", replies: [] });
        return { path: "post:mb" };
      },
    },
    resources: {
      async get(id: string) { return structuredClone(res.get(id) ?? null); },
      async delete(id: string) { res.delete(id); },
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
  return { res, ctx, wake, notes, calls, volumes, originals, store, letters, sides, people };
}

describe("the rules (7-0 §7.8)", () => {
  it("a half filled row counts as everything every day", () => {
    expect(rulesOf({ rules: [{ what: "stamps", every: "week" }, { what: "?" }, null] })).toEqual([
      { what: "stamps", every: "week", min: 1 },
      { what: "all", every: "day", min: 1 },
    ]);
    expect(rulesOf({ rules: [{ what: "all", every: "day", min: "0" }, { min: 3 }, { min: -1 }, { min: "x" }] }).map((r: any) => r.min)).toEqual([0, 3, 1, 1]);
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
    expect(page.body).toEqual({ volume: "v1", min: 1 });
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

describe("renewing before a lock retires (7-5 §9.3)", () => {
  const { actions } = registry(plugin);
  const nine = at(2026, 12, 5, 9);
  const table = (sha256: any) => [
    { name: "ed25519", kind: "sign", status: "inUse", since: 0 },
    { name: "sha256", kind: "hash", ...sha256 },
    { name: "test-sha256", kind: "hash", status: "inUse", since: 0 },
  ];

  it("within 90 days of sha256 retiring every volume is renewed once, with a digest still in use", async () => {
    const w = world({}, { table: table({ status: "retired", since: nine + 30 * 24 * 3600 * 1000 }) });
    await actions.wake(w.ctx("rg"), { at: nine, now: nine, missed: false });
    const vols = w.calls.filter((c) => c[0] === "volume").map((c) => c[1]);
    expect(vols[1]).toEqual({ renew: ["v1"], hash: "test-sha256" });
    expect(w.calls.some((c) => c[0] === "attest" && c[1] === "v2")).toBe(true);
    const pages = [...w.res.values()].filter((r) => r.kind === k("volume")).map((r) => r.name);
    expect(pages).toEqual(["2026-12-05 (4)", "2026-12-05 renewal (4)"]);
    expect(Object.keys(w.res.get("rg").body.renewed)).toEqual([`sha256@${nine + 30 * 24 * 3600 * 1000}`]);
    // The next day: already renewed for it.
    await actions.wake(w.ctx("rg"), { at: nine + 86_400_000, now: nine + 86_400_000, missed: false });
    expect(w.calls.filter((c) => c[0] === "volume" && c[1].renew).length).toBe(1);
  });

  it("further off than the days set, or already retired: nothing; the days set can only be more than 90", async () => {
    const far = world({}, { table: table({ status: "retired", since: nine + 120 * 24 * 3600 * 1000 }) });
    await actions.wake(far.ctx("rg"), { at: nine, now: nine, missed: false });
    expect(far.calls.some((c) => c[0] === "volume" && c[1].renew)).toBe(false);
    const longer = world({ renewDays: 150 }, { table: table({ status: "retired", since: nine + 120 * 24 * 3600 * 1000 }) });
    await actions.wake(longer.ctx("rg"), { at: nine, now: nine, missed: false });
    expect(longer.calls.some((c) => c[0] === "volume" && c[1].renew)).toBe(true);
    const shorter = world({ renewDays: 10 }, { table: table({ status: "retired", since: nine + 30 * 24 * 3600 * 1000 }) });
    await actions.wake(shorter.ctx("rg"), { at: nine, now: nine, missed: false });
    expect(shorter.calls.some((c) => c[0] === "volume" && c[1].renew)).toBe(true);
    const past = world({}, { table: table({ status: "retired", since: nine - 1 }) });
    await actions.wake(past.ctx("rg"), { at: nine, now: nine, missed: false });
    expect(past.calls.some((c) => c[0] === "volume" && c[1].renew)).toBe(false);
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
    // This computer's own signature proves no time to anyone else (7-0 §8.3).
    expect(page.view[0].text).toBe("4 items, signed by your own computer on 2026-12-05 09:01; that proves no time to anyone else until a witness besides you signs.");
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

describe("the witnesses (7-0 §8)", () => {
  afterEach(() => vi.useRealTimers());
  const { pages, actions } = registry(plugin);
  const TSA = { kind: "tsa", name: "Test TSA", url: "http://127.0.0.1:9/tsr" };
  const REG = { kind: "registry", name: "" };
  const BO = { kind: "colleague", name: "", who: "fp-bo" };

  it("a request to a time-stamp service is the format library's bytes; the token comes out of a granted answer only", async () => {
    // @ts-ignore plain JS module
    const { tsaRequest, tokenOfResponse } = await import("./tsa.js");
    const want = `303c020101` + `3031300d06096086480165030402010500` + `0420${"07".repeat(32)}` + `02012a` + `0101ff`;
    expect(tsaRequest("07".repeat(32), "000000000000002a")).toBe(want);
    expect(tsaRequest("07".repeat(31), "2a")).toBeNull();
    expect(tsaRequest("07".repeat(32), "80")).toContain("0202" + "0080");
    expect(tokenOfResponse(tsaAnswer(0))).toEqual({ token: TOKEN });
    expect(tokenOfResponse(tsaAnswer(2))).toEqual({ error: "refused" });
    expect(tokenOfResponse("zz")).toEqual({ error: "bad" });
  });

  it("the list, and what is sent to whom, said plainly", async () => {
    // @ts-ignore plain JS module
    const { witnessesOf } = await import("./witnesses.js");
    // @ts-ignore plain JS module
    const { sentText } = await import("./main.js");
    const list = witnessesOf({ witnesses: [TSA, { kind: "tsa", url: "ftp://x" }, REG, REG, BO, { kind: "colleague" }, { kind: "fax" }] });
    expect(list.map((w: any) => w.id)).toEqual(["tsa:http://127.0.0.1:9/tsr", "registry", "colleague:fp-bo"]);
    const ctx = { t, locale: "en-US" };
    const people = [{ key: "fp-bo", name: "Bo", source: "contact" }];
    expect(sentText(ctx, list, people)).toEqual([
      "Test TSA (127.0.0.1:9): the SHA-256 of each volume's statement, nothing else, once per volume.",
      "The registry (the registry this computer uses): each volume's fingerprint, nothing else, once per volume.",
      "Bo: each volume's fingerprint, in a letter through the mailbox; their computer signs it back if they witness for others.",
    ]);
    expect(sentText(ctx, [], people)).toEqual(["Nobody is asked: only this computer signs."]);
  });

  it("offline: the volume waits and says why; a quarter of an hour later it is asked again and fills in", async () => {
    const w = world({ rules: [{ what: "all", every: "day", min: 2 }], witnesses: [TSA, REG] }, { tsa: "offline" });
    const nine = at(2026, 12, 5, 9);
    // The pages write a time of the same day without the date: the page's clock is that morning, not the real one.
    vi.useFakeTimers({ toFake: ["Date"] });
    vi.setSystemTime(nine + 60_000);
    await actions.wake(w.ctx("rg"), { at: nine, now: nine, missed: false });
    // The registry answered; the service did not: the alarm comes back in 15 minutes.
    expect(w.volumes.get("v1").witnesses.map((x: any) => x.kind)).toEqual(["sig", "postmark"]);
    expect(w.wake.at).toBe(nine + 15 * 60_000);
    const vol = [...w.res.values()].find((r) => r.kind === k("volume"));
    const page = await pages.volume.render(w.ctx(vol.id));
    expect(checkView(page.view)).toEqual([]);
    expect(page.view.find((n: any) => n.id === "state").text).toBe("Waiting (1 of 2): Test TSA: no answer (no network?); tries again at 09:15");
    expect(page.actions).toEqual(["ask"]);
    let reg = await pages.register.render(w.ctx("rg"));
    expect(checkView(reg.view)).toEqual([]);
    expect(reg.view.find((n: any) => n.id === "volumesWaiting").text).toBe("1 volume waiting for witnesses; each says what for.");
    // Back online: at the retry the service answers; nothing is asked twice.
    w.sides.tsa = "ok";
    await actions.wake(w.ctx("rg"), { at: nine + 15 * 60_000, now: nine + 15 * 60_000, missed: false });
    expect(w.volumes.get("v1").witnesses.map((x: any) => x.kind)).toEqual(["sig", "postmark", "rfc3161"]);
    expect(w.calls.filter((c) => c[0] === "registry" && c[1] === "witness").length).toBe(1);
    expect(w.wake.at).toBe(at(2026, 12, 6, 9));
    reg = await pages.register.render(w.ctx("rg"));
    expect(reg.view.find((n: any) => n.id === "volumes").rows[0][3]).toBe("Done (2 besides you).");
    // The time proven is the witnesses' (when it was filled in), not this computer's.
    expect((await pages.volume.render(w.ctx(vol.id))).view[0].text).toBe("4 items, each proven to exist no later than 2026-12-05 09:02.");
    expect(reg.view.find((n: any) => n.id === "volumesWaiting")).toBeUndefined();
  });

  it("a service that says no is asked again the next day, not before; “Ask the witnesses now” asks at once", async () => {
    const w = world({ witnesses: [TSA] }, { tsa: "no" });
    const nine = at(2026, 12, 5, 9);
    await pages.register.onEvent(w.ctx("rg"), "now");
    const rec = [...w.store.entries()].find(([key]) => key.startsWith("w:"))![1];
    expect(rec["tsa:http://127.0.0.1:9/tsr"]).toMatchObject({ state: "waiting", why: "refused" });
    const vol = [...w.res.values()].find((r) => r.kind === k("volume"));
    const before = w.calls.filter((c) => c[0] === "network").length;
    await actions.wake(w.ctx("rg"), { at: nine, now: Date.now() + 60_000, missed: false });
    expect(w.calls.filter((c) => c[0] === "network").length).toBe(before);
    w.sides.tsa = "ok";
    const out = await pages.volume.onEvent(w.ctx(vol.id), "ask");
    expect(out.message).toBe("Witnesses: 1 of 1 asked answered.");
  });

  it("a colleague is asked by a letter through the mailbox; their signature, when it comes back, counts", async () => {
    const w = world({ witnesses: [BO] });
    await pages.register.onEvent(w.ctx("rg"), "now");
    const ask = [...w.res.values()].find((r) => r.kind === k("ask"));
    expect(ask.parentId).toBe("rg");
    expect(ask.body).toEqual({ hash: "sha256", root: hex("e"), volume: "v1" });
    expect(w.calls.find((c) => c[0] === "letter")).toEqual(["letter", ask.id, ["fp-bo"]]);
    const vol = [...w.res.values()].find((r) => r.kind === k("volume"));
    let page = await pages.volume.render(w.ctx(vol.id));
    expect(page.view.find((n: any) => n.id === "state").text).toMatch(/^Waiting \(0 of 1\): Bo: asked by letter, no answer yet; sent /);
    w.letters.get(ask.id).replies.push({ from: { name: "Bo" }, response: { witness: { kind: "sig", seal: {} } } });
    await pages.volume.onEvent(w.ctx(vol.id), "ask");
    page = await pages.volume.render(w.ctx(vol.id));
    expect(page.view.find((n: any) => n.id === "state").text).toBe("Done (1 besides you).");
    // Without a mailbox the request waits and says so.
    const w2 = world({ witnesses: [BO] }, { mailbox: false });
    await pages.register.onEvent(w2.ctx("rg"), "now");
    const v2 = [...w2.res.values()].find((r) => r.kind === k("volume"));
    expect((await pages.volume.render(w2.ctx(v2.id))).view.find((n: any) => n.id === "state").text).toContain("no mailbox set up");
  });

  it("a shared book's members (D850): each person its members list names is asked as a colleague, this person and the ones listed already left out", async () => {
    // @ts-ignore plain JS module
    const { witnessesOf, expandMembers, nameOf } = await import("./witnesses.js");
    const list = witnessesOf({ witnesses: [BO, { kind: "members", book: "book1" }, { kind: "members", book: "book1" }, { kind: "members" }, { kind: "members", book: "nobook" }] });
    expect(list.map((w: any) => w.id)).toEqual(["colleague:fp-bo", "members:book1", "members:nobook"]);
    expect(nameOf({ t, locale: "en-US" }, list[1], [])).toBe("Members of book1…");
    const get = vi.fn(async (id: string) => {
      if (id !== "book1") throw new Error("notShared");
      return { custodian: { person: "FP-ME" }, rows: [{ who: { person: "FP-BO" } }, { who: { person: "fp-cy" } }, { who: {} }, null] };
    });
    const ctx = { t, locale: "en-US", actor: { person: "fp-me" }, host: { units: { members: { get } } } };
    const out = await expandMembers(ctx, list);
    expect(out.map((w: any) => w.id)).toEqual(["colleague:fp-bo", "colleague:fp-cy"]);
    expect(out[1]).toMatchObject({ kind: "colleague", who: "fp-cy", from: "members:book1" });
  });

  it("a volume with as many witnesses as its rule wants is not asked about again, not even by witnesses added later", async () => {
    const w = world({ witnesses: [BO] });
    await pages.register.onEvent(w.ctx("rg"), "now");
    const ask = [...w.res.values()].find((r) => r.kind === k("ask"));
    w.letters.get(ask.id).replies.push({ from: { name: "Bo" }, response: { witness: { kind: "sig", seal: {} } } });
    const vol = [...w.res.values()].find((r) => r.kind === k("volume"));
    await pages.volume.onEvent(w.ctx(vol.id), "ask");
    expect((await pages.volume.render(w.ctx(vol.id))).view.find((n: any) => n.id === "state").text).toBe("Done (1 besides you).");
    // A time-stamp service put on the list afterwards is for the volumes to come.
    w.res.get("rg").body.witnesses = [BO, TSA];
    await pages.register.onEvent(w.ctx("rg"), "now");
    expect(w.calls.filter((c) => c[0] === "network").length).toBe(0);
    expect(w.calls.filter((c) => c[0] === "letter").length).toBe(1);
  });

  it("requests from colleagues: “no” while witnessing for others is off; signed when it is on", async () => {
    for (const on of [false, true]) {
      const w = world({ forOthers: on });
      w.res.set("q1", { id: "q1", kind: k("ask"), name: "From Bo", parentId: "rg", body: { hash: "sha256", root: hex("9") } });
      w.letters.set("q1", { dir: "in" });
      let page = await pages.register.render(w.ctx("rg"));
      expect(page.view.find((n: any) => n.id === "asks").text).toBe(on ? "1 request from colleagues, to be signed at the next wake or with “Make a volume now”." : "1 request from colleagues, to be answered “no” at the next wake (witnessing for others is off).");
      const out = await pages.register.onEvent(w.ctx("rg"), "now");
      expect(out.message).toContain("Answered 1 request.");
      const reply = w.calls.find((c) => c[0] === "letter" && c[1] === "q1")[2];
      expect(reply).toEqual(on ? { witness: { kind: "sig", seal: { root: hex("9") } } } : { declined: true });
      expect(w.calls.some((c) => c[0] === "attestFor")).toBe(on);
      page = await pages.register.render(w.ctx("rg"));
      expect(page.view.find((n: any) => n.id === "asks")).toBeUndefined();
      // Answered once only.
      await pages.register.onEvent(w.ctx("rg"), "now");
      expect(w.calls.filter((c) => c[0] === "letter" && c[1] === "q1").length).toBe(1);
      const askPage = await pages.ask.render(w.ctx("q1"));
      expect(checkView(askPage.view)).toEqual([]);
      expect(askPage.view[1].text).toBe(on ? "Signed and sent back." : "Answered “no” (witnessing for others is off).");
    }
  });

  it("a witness not known here is counted, or no longer, right from the volume's page (D772)", async () => {
    const w = world();
    await pages.register.onEvent(w.ctx("rg"), "now");
    const vol = [...w.res.values()].find((r) => r.kind === k("volume"));
    const ws = w.volumes.get("v1").witnesses;
    ws.push({ kind: "postmark", key: "rk-x", name: "Other registry", at: at(2026, 12, 5, 9, 3), valid: true, taken: false, self: false });
    ws.push({ kind: "sig", key: "fp-cy", name: "Cy", at: at(2026, 12, 5, 9, 4), valid: true, taken: false, self: false });
    ws.push({ kind: "rfc3161", key: "bad", name: "", at: null, valid: false, taken: false, self: false });
    const page = await pages.volume.render(w.ctx(vol.id));
    expect(checkView(page.view)).toEqual([]);
    const tbl = page.view.find((n: any) => n.id === "witnesses");
    expect(tbl.rowKeys).toEqual(["0:", "1:rk-x", "2:fp-cy", "3:bad"]);
    expect(tbl.rowActions.map((a: any) => a.id)).toEqual(["toggle"]);
    const toggle = (row: string) => pages.volume.onEvent(w.ctx(vol.id, { row }), "toggle").then((o: any) => o.message);
    expect(await toggle("0:")).toBe("Your own computers always count.");
    // A registry that checks out joins the register's list; clicked again, it no longer counts.
    expect(await toggle("1:rk-x")).toBe("Other registry now counts as a witness.");
    expect(w.calls.filter((c) => c[0] === "trust")).toEqual([["trust", "rk-x"]]);
    expect((await pages.register.render(w.ctx("rg"))).view.find((n: any) => n.id === "trusted").rowKeys).toContain("rk-x");
    expect(await toggle("1:rk-x")).toBe("Other registry no longer counts as a witness.");
    // A person not checked: their card first. One that does not check out: never.
    expect(await toggle("2:fp-cy")).toBe("Cy is not a contact you checked. Check their card in your contacts first; then they count.");
    expect(await toggle("3:bad")).toBe("Time-stamp service does not check out, so it cannot be counted.");
    // A row that no longer matches the volume does nothing.
    expect(await toggle("1:other")).toBe("This volume is not on this computer.");
    expect(w.calls.filter((c) => c[0] === "trust" || c[0] === "distrust").length).toBe(2);
  });

  it("whom the person takes as a witness: listed; a contact taken off and put back; their own computers always count", async () => {
    const w = world();
    const page = await pages.register.render(w.ctx("rg"));
    const tbl = page.view.find((n: any) => n.id === "trusted");
    expect(tbl.rows).toEqual([["Ann (this person)", "You", "Counted"], ["Bo", "Checked contact", "Counted"]]);
    expect(tbl.rowKeys).toEqual(["me", "fp-bo"]);
    expect((await pages.register.onEvent(w.ctx("rg", { row: "me" }), "toggle")).message).toBe("Your own computers always count.");
    expect((await pages.register.onEvent(w.ctx("rg", { row: "fp-bo" }), "toggle")).message).toBe("Bo no longer counts as a witness.");
    expect((await pages.register.onEvent(w.ctx("rg", { row: "fp-bo" }), "toggle")).message).toBe("Bo counts as a witness again.");
    expect(w.calls.filter((c) => c[0] === "distrust" || c[0] === "trust").map((c) => c[0])).toEqual(["distrust", "trust"]);
    expect((await pages.register.onEvent(w.ctx("rg", { row: "me" }), "toggle")).message).toBe("Your own computers always count.");
    // The switch is a form field of its own, bound to the register.
    const others = page.view.find((n: any) => n.id === "others");
    expect(others.fields[0]).toMatchObject({ kind: "boolean", bind: "body.forOthers" });
    const wit = page.view.find((n: any) => n.id === "rules").fields.find((f: any) => f.name === "witnesses");
    expect(wit.columns.find((c: any) => c.name === "who").options).toEqual([{ value: "fp-bo", label: "Bo" }]);
  });

  it("a registry whose public log changed is said loudly, once notified", async () => {
    const w = world({ witnesses: [REG] });
    w.sides.log = "changed";
    const nine = at(2026, 12, 5, 9);
    await actions.wake(w.ctx("rg"), { at: nine, now: nine, missed: false });
    await actions.wake(w.ctx("rg"), { at: nine, now: nine + 60_000, missed: false });
    expect(w.notes.filter((n) => n.tone === "danger").length).toBe(1);
    const page = await pages.register.render(w.ctx("rg"));
    expect(page.view.find((n: any) => n.id === "logChanged")).toMatchObject({ tone: "danger" });
    // A head not signed by the registry afterwards does not hide that the log changed.
    w.sides.log = "badHead";
    await actions.wake(w.ctx("rg"), { at: nine, now: nine + 120_000, missed: false });
    expect((await pages.register.render(w.ctx("rg"))).view.find((n: any) => n.id === "logChanged")).toBeTruthy();
  });

  it("a registry log head not signed by the registry's key is said, once notified; a signed one later clears it (D770)", async () => {
    const w = world({ witnesses: [REG] });
    w.sides.log = "badHead";
    const nine = at(2026, 12, 5, 9);
    await actions.wake(w.ctx("rg"), { at: nine, now: nine, missed: false });
    await actions.wake(w.ctx("rg"), { at: nine, now: nine + 60_000, missed: false });
    expect(w.notes.filter((n) => n.tone === "danger").map((n) => n.m)).toEqual([
      "The registry's log head is not signed by the registry's key, so it was not kept. Someone between this computer and the registry may have changed it; the check is tried again at the next volume.",
    ]);
    let page = await pages.register.render(w.ctx("rg"));
    expect(page.view.find((n: any) => n.id === "logBadHead")).toMatchObject({ tone: "danger" });
    expect(page.view.find((n: any) => n.id === "logChanged")).toBeUndefined();
    // Signed with a lock retired here: said apart, and notified again.
    w.sides.log = "retired";
    await actions.wake(w.ctx("rg"), { at: nine, now: nine + 90_000, missed: false });
    expect(w.notes.filter((n) => n.tone === "danger").length).toBe(2);
    page = await pages.register.render(w.ctx("rg"));
    expect(page.view.find((n: any) => n.id === "logBadHead").text).toMatch(/^The registry signed its log head with a signature method retired on this computer/);
    w.sides.log = "ok";
    await actions.wake(w.ctx("rg"), { at: nine, now: nine + 120_000, missed: false });
    page = await pages.register.render(w.ctx("rg"));
    expect(page.view.find((n: any) => n.id === "logBadHead")).toBeUndefined();
  });
});
