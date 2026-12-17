import { readFileSync } from "node:fs";
import { describe, expect, it, vi } from "vitest";
// @ts-ignore plain JS modules, no types
import plugin from "./main.js";
import { shortNumber } from "./registers.js";
// @ts-ignore
import { entriesOf, nextNumber, ROLES, settle } from "./numbers.js";
// @ts-ignore
import { callOf } from "./call.js";
import { checkView, registry } from "../../plugins/_testing/view-check";

const manifest = JSON.parse(readFileSync(new URL("./manifest.json", import.meta.url), "utf8"));
const locale = (f: string) => JSON.parse(readFileSync(new URL(`./locales/${f}.json`, import.meta.url), "utf8"));
const ZH = locale("zh-CN");
const EN = locale("en-US");
const t = (key: string) => ({ "en-US": EN[key] ?? key, "zh-CN": ZH[key] ?? key });
const I = "org.onedesk.inbox";
const k = (s: string) => `${I}:${s}`;
const NOW = Date.now();

type Res = { id: string; kind: string; name: string; parentId: string | null; body: Record<string, any>; createdAt: number; stamps?: any[] };

/** A workspace, what the kernel knows of letters, and pages whose roles answer `onedesk.letter/1`. */
function world(spec: Array<[string, string, string, string | null, Record<string, any>?]>, letters: Record<string, any> = {}, roles: Record<string, any> = {}, boxes: Array<{ id: string; name: string }> = []) {
  const res = new Map<string, Res>();
  let clock = 0;
  for (const [id, kind, name, parent, body] of spec) res.set(id, { id, kind, name, parentId: parent, body: body ?? {}, createdAt: ++clock });
  const files = new Set<string>();
  const written: any[] = [];
  const stamps: any[] = [];
  const placed: any[] = [];
  const filings: any[] = [];
  const opened: string[] = [];
  const deleted: string[] = [];
  const acted: any[] = [];
  const pending: any[] = [];
  const ballots: Record<string, any> = {};
  const host = {
    ui: {
      async open(target: string) {
        opened.push(target);
      },
    },
    resources: {
      async get(id: string) {
        return res.get(id) ?? null;
      },
      async list(o: { kind: string; parent?: string }) {
        return [...res.values()].filter((r) => r.kind === k(o.kind) && (o.parent === undefined || r.parentId === o.parent));
      },
      async update(id: string, changes: Record<string, any>) {
        const r = res.get(id)!;
        for (const [key, v] of Object.entries(changes)) r.body[key.slice(5)] = v;
        return { rev: 2 };
      },
      async tree(id: string) {
        return { nodes: [...res.values()].filter((r) => r.parentId === id).map((r) => ({ id: r.id, name: r.name, kind: r.kind, depth: 1 })), next: null };
      },
      async stamp(id: string, s: any) {
        stamps.push({ id, ...s });
        return { stamps: [s] };
      },
      async create(o: { kind: string; name?: string; parent?: string; body?: Record<string, any> }) {
        const id = `new${++clock}`;
        const r = { id, kind: k(o.kind), name: o.name ?? "", parentId: o.parent ?? null, body: o.body ?? {}, createdAt: clock };
        res.set(id, r);
        return r;
      },
      async delete(id: string) {
        deleted.push(id);
        res.delete(id);
      },
    },
    letters: {
      async info(id: string) {
        return letters[id] ?? null;
      },
      async write(root: string, o: any) {
        written.push({ root, ...o });
        if (o.route.file) files.add(o.route.file);
        return { path: o.route.file ?? `post:${o.route.post}`, letter: "L1" };
      },
      async mailboxes() {
        return boxes;
      },
      async place(page: string, parent: string) {
        placed.push({ page, parent });
        const r = res.get(page);
        if (r) r.parentId = parent;
        const to = res.get(parent);
        if (!to) throw Object.assign(new Error("notFound"), { code: "notFound" });
        return { name: to.name };
      },
      async contacts() {
        return [{ id: "c1", name: "某某商店", fingerprint: "F", checked: true, canEncrypt: true }];
      },
      async file(o: any) {
        filings.push(o);
        return { letter: "F1", refreshed: false };
      },
      // Stage 6.5: strangers' letters waiting, blocking, the ballot of a letter received.
      async pending() {
        return pending;
      },
      async accept(id: string) {
        acted.push(["accept", id]);
      },
      async decline(id: string) {
        acted.push(["decline", id]);
      },
      async block(fp: string, on: boolean) {
        acted.push(["block", fp, on]);
      },
      async ballot(id: string) {
        return ballots[id] ?? { state: "none", needed: false };
      },
    },
    interfaces: {
      async call(_i: string, action: string, input: any, o: { resource: string }) {
        const r = roles[o.resource];
        if (!r || !r[action]) throw new Error("noImplementation");
        return { data: r[action](input) };
      },
    },
    files: {
      async roots() {
        return [{ path: "/out", name: "out" }];
      },
      async stat(p: string) {
        if (!files.has(p)) throw new Error("notFound");
        return {};
      },
    },
  };
  const ctx = (id: string | null, extra: Record<string, any> = {}) => ({ t, locale: "zh-CN", host, params: {}, resource: id ? res.get(id) : null, ...extra });
  return { res, ctx, written, stamps, files, placed, filings, opened, deleted, acted, pending, ballots, host };
}

const SLIP = { facts: { issuer: "某某商店", number: "CK-003", date: "2026-12-20", amount: "1280.00", currency: "JPY" }, text: "# 出库单 CK-003" };
const roles = {
  k1: { tasks: () => ({ tasks: [{ task: "keep", label: "留存" }] }), keep: () => SLIP },
  k0: { tasks: () => ({ tasks: [{ task: "keep", label: "留存" }] }) },
  p1: { tasks: () => ({ tasks: [{ task: "answer", label: "作答" }] }), todo: () => ({ state: "done", summary: "8/10" }), reply: () => ({ data: { score: 8 }, summary: "8/10" }) },
  p2: { tasks: () => ({ tasks: [{ task: "sign", label: "审签" }, { task: "read", label: "阅" }] }), todo: () => ({ state: "todo" }), reply: () => ({}) },
};

describe("the manifest (D487 §35)", () => {
  it("seven kinds; the register of letters received takes letters; three languages", () => {
    expect(manifest.contributes.kinds.map((x: any) => x.id)).toEqual(["inbox", "letter", "voucher", "outbox", "sent", "routing", "call"]);
    expect(manifest.contributes.kinds[0].letters).toBe(true);
    expect(manifest.uses).toEqual(["onedesk.letter/1", "onedesk.match/1", "onedesk.release/1"]);
    expect(manifest.implements["onedesk.screen/1"]).toEqual({ actions: ["screen"] });
    for (const f of ["en-US", "ja-JP"]) expect(Object.keys(locale(f)).sort(), f).toEqual(Object.keys(ZH).sort());
  });
});

describe("a letter to send", () => {
  it("asks what each page's role offers; sends the signed letter to the granted folder, then is fixed", async () => {
    const w = world([
      ["out", k("outbox"), "发文簿", null],
      ["s", k("sent"), "作业一", "out", { subject: "第一次作业", comment: "周五前", due: "2026-12-01", to: [{ who: "c1" }], pages: [{ page: "p1", task: "answer" }] }],
    ]);
    const { pages, actions } = registry(plugin);
    const v = await pages.sent.render(w.ctx("s"));
    checkView(v.view);
    const pagesField = v.view[0].fields.find((f: any) => f.name === "pages");
    // Not hard-coded: whoever implements the interface (its kinds), and the tasks the chosen pages offer.
    expect(pagesField.columns[0].kinds).toEqual(["@implements:onedesk.letter/1"]);
    const w2 = world(
      [["s", k("sent"), "作业一", null, { subject: "第一次作业", comment: "周五前", due: "2026-12-01", to: [{ who: "c1" }], pages: [{ page: "p1", task: "answer" }, { page: "p2" }] }]],
      {},
      roles,
    );
    const v2 = await pages.sent.render(w2.ctx("s"));
    expect(v2.view[0].fields.find((f: any) => f.name === "pages").columns[1].options.map((o: any) => o.value)).toEqual(["answer", "sign", "read"]);
    const r = await actions.send(w2.ctx("s"), {});
    expect(r.output.text).toContain("/out/第一次作业.odletter");
    expect(w2.written[0]).toMatchObject({ root: "s", pages: ["p1", "p2"], to: ["c1"], subject: "第一次作业", due: "2026-12-01", rootKind: "letter", route: { file: "/out/第一次作业.odletter" } });
    // A page without a task chosen gets the first it offers.
    expect(w2.written[0].tasks).toEqual([{ page: "p1", task: "answer", label: "作答" }, { page: "p2", task: "sign", label: "审签" }]);
    expect(w2.res.get("s")!.body.sentAt).toBeGreaterThan(0);
    expect(w2.stamps).toEqual([{ id: "s", label: ZH["stamp.sent"], signer: "" }]);
    expect((await actions.send(w2.ctx("s"), {})).failed.message).toBe(ZH["sent.already"]);
  });

  it("refuses without a subject, without pages, or with a page nothing can be asked of", async () => {
    const { actions } = registry(plugin);
    const run = async (body: any) => (await actions.send(world([["s", k("sent"), "x", null, body]], {}, roles).ctx("s"), {})).failed?.message;
    expect(await run({ subject: "", pages: [{ page: "p1" }] })).toBe(ZH["sent.noSubject"]);
    expect(await run({ subject: "a", pages: [] })).toBe(ZH["sent.noPages"]);
    expect(await run({ subject: "a", pages: [{ page: "nobody" }] })).toBe(ZH["sent.cannotAsk"]);
  });

  it("without the recipient's card it says whose card is needed (D571: letters are sealed)", async () => {
    const { actions } = registry(plugin);
    const w = world([["s", k("sent"), "x", null, { subject: "a", to: [{ who: "c1" }], pages: [{ page: "p1" }] }]], {}, roles);
    w.ctx("s").host.letters.write = async () => {
      throw Object.assign(new Error("invalid"), { code: "invalid", params: { reason: "noCard", name: "王老师" } });
    };
    const r = await actions.send(w.ctx("s"), {});
    expect(r.failed.message).toBe(ZH["sent.noCard"].split("{name}").join("王老师"));
    expect(w.res.get("s")!.body.sentAt).toBeUndefined();
  });

  it("once sent: who answered, when, what came back", async () => {
    const info = {
      s: {
        dir: "out",
        to: [{ fingerprint: "AAAA", name: "李明" }, { fingerprint: "BBBB", name: "王芳" }],
        replies: [{ from: { name: "李明", fingerprint: "AAAA", known: "checked" }, at: NOW, pages: [{ page: "p1", summary: "8/10" }], response: { agree: "agree", comment: "好" } }],
      },
    };
    const w = world([["s", k("sent"), "作业一", null, { subject: "第一次作业", sentAt: NOW, file: "/out/a.odletter" }]], info);
    const v = await registry(plugin).pages.sent.render(w.ctx("s"));
    checkView(v.view);
    expect(v.readOnly).toBe(true);
    const table = v.view.find((n: any) => n.id === "answers");
    expect(table.rows[0][0]).toBe("李明");
    expect(table.rows[0][2]).toBe("8/10；同意；“好”");
    expect(table.rows[1]).toEqual(["王芳", ZH["sent.waiting"], ""]);
  });
});

describe("a letter for people without OneDesk (D598)", () => {
  it("is signed as a readable letter to anyone, each page to keep with what it is; then fixed with when and its check number", async () => {
    const { pages, actions } = registry(plugin);
    const w = world([["s", k("sent"), "出库单", null, { subject: "出库单 CK-003", pages: [{ page: "k1" }, { page: "p1" }] }]], {}, roles);
    w.ctx("s").host.letters.write = async (root: string, o: any) => {
      w.written.push({ root, ...o });
      return { path: o.route.file, letter: "L1", code: "KST7-72Z6-2Y9D" };
    };
    const v = await pages.sent.render(w.ctx("s"));
    expect(v.actions).toEqual(["send", "readable", "save"]);
    const r = await actions.readable(w.ctx("s"), {});
    expect(w.written[0]).toMatchObject({ root: "s", pages: ["k1", "p1"], to: [], receipt: false, route: { readable: true, file: "/out/出库单 CK-003.pdf" } });
    expect(w.written[0].tasks).toEqual([{ page: "k1", task: "keep", label: ZH["readable.keep"] }]);
    expect(w.written[0].kept).toEqual([{ page: "k1", facts: SLIP.facts, text: SLIP.text }]);
    expect(r.output.text).toContain("KST7-72Z6-2Y9D");
    // The page with no readable form is named in the result.
    expect(r.output.text).toContain(ZH["readable.bare"].split("{n}").join("1"));
    const b = w.res.get("s")!.body;
    expect(b.readableCode).toBe("KST7-72Z6-2Y9D");
    expect(b.readableAt).toBeGreaterThan(0);
    expect(b.sentAt).toBe(b.readableAt);
    expect(w.stamps).toEqual([{ id: "s", label: ZH["stamp.sent"], signer: "" }]);
    const after = await pages.sent.render(w.ctx("s"));
    checkView(after.view);
    expect(after.view[0].text).toContain("KST7-72Z6-2Y9D");
    expect((await actions.readable(w.ctx("s"), {})).failed.message).toBe(ZH["sent.already"]);
  });

  it("not for a letter to chosen people; the web version and a run without a window say why", async () => {
    const { pages, actions } = registry(plugin);
    const to = world([["s", k("sent"), "x", null, { subject: "a", to: [{ who: "c1" }], pages: [{ page: "k1" }] }]], {}, roles);
    expect((await pages.sent.render(to.ctx("s"))).actions).toEqual(["send", "save"]);
    expect((await actions.readable(to.ctx("s"), {})).failed.message).toBe(ZH["readable.hasTo"]);
    for (const [reason, key] of [["notHere", "readable.notHere"], ["noWindow", "readable.noWindow"]]) {
      const w = world([["s", k("sent"), "x", null, { subject: "a", pages: [{ page: "k1" }] }]], {}, roles);
      w.ctx("s").host.letters.write = async () => {
        throw Object.assign(new Error("denied"), { code: "denied", params: { reason } });
      };
      expect((await actions.readable(w.ctx("s"), {})).failed.message).toBe(ZH[key]);
      expect(w.res.get("s")!.body.sentAt).toBeUndefined();
    }
    // An older OneDesk gives no check number: not taken as made.
    const old = world([["s", k("sent"), "x", null, { subject: "a", pages: [{ page: "k1" }] }]], {}, roles);
    expect((await actions.readable(old.ctx("s"), {})).failed.message).toBe(ZH["readable.update"]);
    expect(old.res.get("s")!.body.sentAt).toBeUndefined();
  });

  it("asks before it runs, and the setting says how it goes", () => {
    const a = manifest.contributes.actions.find((x: any) => x.id === "readable");
    expect(a.confirm).toBe("readable.confirm");
    expect(manifest.contributes.settings[0]).toMatchObject({ name: "outsiders", default: "pdf" });
    for (const key of ["action.readable", "readable.confirm", "setting.outsiders", "setting.outsiders.pdf"]) expect([EN[key], ZH[key]].every(Boolean)).toBe(true);
  });
});

describe("a letter received", () => {
  const info = {
    l: { dir: "in", subject: "第一次作业", comment: "周五前", due: "2000-01-01", at: NOW, from: { name: "张老师", fingerprint: "F", known: "checked" }, tasks: [{ page: "p1", task: "answer", label: "作答" }, { page: "p2", task: "sign", label: "审签" }] },
  };
  it("shows who sent it, what is asked and whether it is done; overdue when not answered in time", async () => {
    const w = world([["l", k("letter"), "第一次作业", "in", {}], ["p1", "x:test", "测验", "l"], ["p2", "y:doc", "文书", "l"]], info, roles);
    const v = await registry(plugin).pages.letter.render(w.ctx("l"));
    checkView(v.view);
    expect(v.view[0].text).toContain("张老师（签名有效，已核对）");
    expect(v.view[0].text).toContain(ZH["letter.overdue"].replace("{due}", "2000-01-01"));
    const tasks = v.view.find((n: any) => n.id === "tasks");
    expect(tasks.rows).toEqual([["测验", "作答", "已做：8/10"], ["文书", "审签", ZH["todo.todo"]]]);
    expect(tasks.rowTargets).toEqual(["resource:p1", "resource:p2"]);
    // The sender asked no receipt: no "say it arrived" (D593).
    expect(v.actions).toEqual(["reply", "file", "save"]);
  });
  it("the reply carries what each page's role gives back and the response; what is not done stays out", async () => {
    const w = world([["l", k("letter"), "第一次作业", "in", { "response.agree": "agree", "response.comment": "按时", "response.read": true }]], info, roles);
    const r = await registry(plugin).actions.reply(w.ctx("l"), {});
    expect(w.written[0]).toMatchObject({ root: "l", route: { file: "/out/第一次作业-回件.odletter" }, reply: { pages: [{ page: "p1", task: "answer", data: { score: 8 }, summary: "8/10" }], response: { read: true, agree: "agree", comment: "按时" } } });
    expect(r.output.text).toContain(ZH["letter.notDone"].replace("{what}", "审签"));
    expect(w.res.get("l")!.body.repliedAt).toBeGreaterThan(0);
  });
});

describe("keeping (stage 6 §7)", () => {
  const boxes = [{ id: "m1", name: "和商店" }];
  it("a page to keep goes with what it is and a receipt asked; one that cannot say is refused", async () => {
    const { actions } = registry(plugin);
    const w = world([["s", k("sent"), "出库单", null, { subject: "出库单 CK-003", to: [{ who: "c1" }], pages: [{ page: "k1", task: "keep" }] }]], {}, roles, boxes);
    await actions.send(w.ctx("s"), {});
    expect(w.written[0]).toMatchObject({ tasks: [{ page: "k1", task: "keep", label: "留存" }], kept: [{ page: "k1", ...SLIP }], receipt: true, route: { post: "m1" } });
    const w2 = world([["s", k("sent"), "x", null, { subject: "x", receipt: false, to: [{ who: "c1" }], pages: [{ page: "k0", task: "keep" }] }]], {}, roles, boxes);
    expect((await actions.send(w2.ctx("s"), {})).failed.message).toBe(ZH["sent.cannotKeep"]);
  });
  it("compose: a letter to send from a page, in the register of letters sent (made when there is none)", async () => {
    const { actions } = registry(plugin);
    const w = world([["k1", "x:issue", "出库单 CK-003", null]], {}, roles);
    const r = await actions.compose(w.ctx(null), { page: "k1", task: "keep", to: "c1" });
    const sent = w.res.get(r.data.sent)!;
    expect(sent.kind).toBe(k("sent"));
    expect(w.res.get(sent.parentId!)!.kind).toBe(k("outbox"));
    expect(sent.body).toMatchObject({ subject: "出库单 CK-003", to: [{ who: "c1" }], pages: [{ page: "k1", task: "keep" }], receipt: true });
    const again = await actions.compose(w.ctx(null), { page: "k1" });
    expect(w.res.get(again.data.sent)!.parentId).toBe(sent.parentId);
    // Another plugin's page is not readable here: the caller names it.
    const named = await actions.compose(w.ctx(null), { page: "elsewhere", name: "出库单 CK-009" });
    expect(w.res.get(named.data.sent)!.body.subject).toBe("出库单 CK-009");
  });
  const kept = (page: string, facts: Record<string, string>) => ({ dir: "in", subject: "出库单", at: NOW, from: { name: "某某商店", fingerprint: "F", known: "checked" }, tasks: [{ page, task: "keep", label: "留存" }], pages: [{ id: page, sent: "x" }], kept: [{ page, facts, text: `# ${facts.number}` }], receipt: true, stamps: [{ page, stamps: [{ label: "记账", signer: "王", verified: "valid", signedBy: { name: "某某商店" } }] }] });
  const info = {
    a: kept("pa", { issuer: "某某商店", number: "CK-001", amount: "500" }),
    b: kept("pb", { issuer: "某某商店", number: "CK-005", amount: "-500", reverses: "CK-001" }),
    c: { dir: "in", subject: "作业", at: NOW, from: { name: "张老师" }, tasks: [{ page: "q", task: "answer" }], due: "" },
  };
  it("the register: issuer, number, amount; kept slips are not to do; a reversal marks both", async () => {
    const w = world([["in", k("inbox"), "收文簿", null], ["a", k("letter"), "出库单", "in"], ["b", k("letter"), "红字", "in"], ["c", k("letter"), "作业", "in"]], info);
    const v = await registry(plugin).pages.inbox.render(w.ctx("in"));
    checkView(v.view);
    expect(v.view[0].text).toBe(ZH["inbox.count"].replace("{n}", "3").replace("{todo}", "1"));
    // The state right after the subject; the due column, empty in every row, left out.
    expect(v.view[1].columns.map((c: any) => c.key)).toEqual(["inNo", "at", "from", "subject", "state", "issuer", "number", "amount"]);
    const byNumber = Object.fromEntries(v.view[1].rows.map((r: string[]) => [r[6], r]));
    expect(byNumber["CK-001"].slice(5, 8)).toEqual(["某某商店", "CK-001", "500"]);
    expect(byNumber["CK-001"][4]).toBe(ZH["state.reversedBy"].replace("{number}", "CK-005"));
    expect(byNumber["CK-005"][4]).toBe(ZH["state.reverses"].replace("{number}", "CK-001"));
    expect(v.view.find((n: any) => n.id === "settings").fields.map((f: any) => f.name)).toEqual(["receipt", "rules", "strategy", "unmatchedDays"]);
  });
  it("a reversal's state names the other slip by a short number", () => {
    expect(shortNumber("CK-2026-0002")).toBe("CK-…0002");
    expect(shortNumber("CK-001")).toBe("CK-001");
    expect(shortNumber("A1")).toBe("A1");
  });
  it("the letter: the issuer's stamp, what it is, readable; nothing to answer; filed by hand", async () => {
    const w = world([["in", k("inbox"), "收文簿", null], ["a", k("letter"), "出库单", "in", { fileTo: "book" }], ["b", k("letter"), "红字", "in"], ["pa", "x:issue", "CK-001", "a"], ["book", "org.onedesk.book:book", "票据册", null]], info);
    const { pages, actions } = registry(plugin);
    const v = await pages.letter.render(w.ctx("a"));
    checkView(v.view);
    expect(v.view.find((n: any) => n.id === "tasks").rows[0][2]).toBe(ZH["todo.kept"]);
    const slip = v.view.find((n: any) => n.id === "kept0").text;
    expect(slip).toContain(ZH["keep.stampValid"].replace("{label}", "记账").replace("{who}", "某某商店"));
    expect(slip).toContain(ZH["keep.reversedBy"].replace("{number}", "CK-005"));
    expect(v.view.find((n: any) => n.id === "keptText0").text).toBe("# CK-001");
    expect(v.view.find((n: any) => n.id === "response")).toBeUndefined();
    // A receipt asked and not yet said: the button is there; said, it goes (D593).
    expect(v.actions).toEqual(["reply", "file", "receipt", "save"]);
    w.res.get("a")!.body.receiptAt = NOW;
    expect((await pages.letter.render(w.ctx("a"))).actions).toEqual(["reply", "file", "save"]);
    delete w.res.get("a")!.body.receiptAt;
    const r = await actions.file(w.ctx("a"), {});
    expect(w.placed).toEqual([{ page: "pa", parent: "book" }]);
    expect(r.output.text).toBe(ZH["keep.filed"].replace("{n}", "1").replace("{where}", "票据册"));
    expect(w.res.get("a")!.body.filedTo).toBe("票据册");
    // Filed, the page is no longer below the letter: its name comes from what the letter knows.
    (info.a as any).pages = [{ id: "pa", sent: "x", name: "出库单 CK-001" }];
    const after = await pages.letter.render(w.ctx("a"));
    expect(after.view.find((n: any) => n.id === "tasks").rows[0][0]).toBe("出库单 CK-001");
  });
  it("when it arrives: the first rule that matches files it; a receipt goes back through the mailbox by itself", async () => {
    const rules = [{ from: "c2", to: "x" }, { issuer: "商店", to: "book" }, { to: "other" }];
    const w = world([["in", k("inbox"), "收文簿", null, { rules }], ["a", k("letter"), "出库单", "in"], ["pa", "x:issue", "CK-001", "a"], ["book", "org.onedesk.book:book", "票据册", null], ["other", "core:group", "其他", null]], info, {}, boxes);
    await registry(plugin).events["letter.received"](w.ctx(null), { letter: "a", parent: "in" });
    expect(w.placed).toEqual([{ page: "pa", parent: "book" }]);
    expect(w.res.get("a")!.body).toMatchObject({ filedTo: "票据册", filedBy: "rule" });
    expect(w.written[0]).toMatchObject({ root: "a", reply: { pages: [], response: { received: true } }, route: { post: "m1" } });
    expect(w.res.get("a")!.body.receiptAt).toBeGreaterThan(0);
    // "Let me say it": nothing by itself; the letter's button says it, once.
    const w2 = world([["in", k("inbox"), "收文簿", null, { receipt: "ask" }], ["a", k("letter"), "出库单", "in"]], info, {}, boxes);
    await registry(plugin).events["letter.received"](w2.ctx(null), { letter: "a", parent: "in" });
    expect(w2.written).toEqual([]);
    const r = await registry(plugin).actions.receipt(w2.ctx("a"), {});
    expect(r.output.text).toBe(ZH["receipt.sent"].replace("{name}", "和商店"));
    expect((await registry(plugin).actions.receipt(w2.ctx("a"), {})).failed.message).toBe(ZH["receipt.already"]);
  });
  it("the sender sees it arrived", async () => {
    const info = { s: { dir: "out", to: [{ fingerprint: "F", name: "客户" }], replies: [{ from: { name: "客户", fingerprint: "F" }, at: NOW, pages: [], response: { received: true } }] } };
    const w = world([["s", k("sent"), "出库单", null, { subject: "出库单", sentAt: NOW }]], info);
    const v = await registry(plugin).pages.sent.render(w.ctx("s"));
    expect(v.view.find((n: any) => n.id === "answers").rows[0][1]).toMatch(/已收到/);
  });
});

describe("through a mailbox (stage 6 §6.3)", () => {
  const boxes = [{ id: "m1", name: "和王老师" }, { id: "m2", name: "和科室" }];
  // A fresh body each time: sending marks it sent.
  const fresh = () => ({ subject: "第一次作业", to: [{ who: "c1" }], pages: [{ page: "p1" }] });
  it("a letter for someone goes through the first mailbox, or the one chosen; a file when asked, or when it is for anyone", async () => {
    const { pages, actions } = registry(plugin);
    const w = world([["s", k("sent"), "作业一", null, fresh()]], {}, roles, boxes);
    const v = await pages.sent.render(w.ctx("s"));
    checkView(v.view);
    const via = v.view[0].fields.find((f: any) => f.name === "via");
    expect(via.options.map((o: any) => o.value)).toEqual(["m1", "m2", "file"]);
    expect(v.view.find((n: any) => n.id === "hint").text).toBe(ZH["sent.hintMailbox"].replace("{name}", "和王老师"));
    const r = await actions.send(w.ctx("s"), {});
    expect(w.written[0].route).toEqual({ post: "m1" });
    expect(r.output.text).toBe(ZH["sent.posted"].replace("{name}", "和王老师"));
    expect(w.res.get("s")!.body.file).toBe(ZH["via.mailbox"].replace("{name}", "和王老师"));

    const w2 = world([["s", k("sent"), "作业一", null, { ...fresh(), via: "m2" }]], {}, roles, boxes);
    await actions.send(w2.ctx("s"), {});
    expect(w2.written[0].route).toEqual({ post: "m2" });
    const w3 = world([["s", k("sent"), "作业一", null, { ...fresh(), via: "file" }]], {}, roles, boxes);
    await actions.send(w3.ctx("s"), {});
    expect(w3.written[0].route).toEqual({ file: "/out/第一次作业.odletter" });
    const w4 = world([["s", k("sent"), "作业一", null, { ...fresh(), to: [] }]], {}, roles, boxes);
    await actions.send(w4.ctx("s"), {});
    expect(w4.written[0].route).toEqual({ file: "/out/第一次作业.odletter" });
  });
  it("without a mailbox there is no choice; the reply goes back through one when there is", async () => {
    const { pages, actions } = registry(plugin);
    const w = world([["s", k("sent"), "作业一", null, fresh()]], {}, roles);
    expect((await pages.sent.render(w.ctx("s"))).view[0].fields.find((f: any) => f.name === "via")).toBeUndefined();
    const info = { l: { dir: "in", subject: "第一次作业", at: NOW, from: { name: "张老师", fingerprint: "F", known: "checked" }, tasks: [{ page: "p1", task: "answer", label: "作答" }] } };
    const wl = world([["l", k("letter"), "第一次作业", "in", {}]], info, roles, boxes);
    const v = await pages.letter.render(wl.ctx("l"));
    checkView(v.view);
    expect(v.view.find((n: any) => n.id === "response").fields.map((f: any) => f.name)).toContain("via");
    const r = await actions.reply(wl.ctx("l"), {});
    expect(wl.written[0].route).toEqual({ post: "m1" });
    expect(r.output.text).toContain(ZH["letter.posted"].replace("{name}", "和王老师"));
  });
});

describe("old and new locks (8-0 §8.3, D867)", () => {
  const boxes = [{ id: "m1", name: "和王老师" }];
  const told = { weak: [{ person: "R", personName: "王五", device: "D1", deviceName: "旧笔记本" }], skipped: [{ person: "R", personName: "王五", device: "D2", deviceName: "旧台式机" }] };
  const one = (key: string, device: string) => ZH[key].split("{devices}").join(ZH["sealed.device"].split("{person}").join("王五").split("{device}").join(device));
  it("after sending, says which computers got the old lock and which were left out; nothing when all got the new one", async () => {
    const { actions } = registry(plugin);
    const w = world([["s", k("sent"), "作业一", null, { subject: "第一次作业", to: [{ who: "c1" }], pages: [{ page: "p1" }] }]], {}, roles, boxes);
    w.ctx("s").host.letters.write = async (root: string, o: any) => {
      w.written.push({ root, ...o });
      return { path: `post:${o.route.post}`, letter: "L1", ...told };
    };
    const r = await actions.send(w.ctx("s"), {});
    expect(r.output.text).toBe([ZH["sent.posted"].replace("{name}", "和王老师"), one("sealed.weak", "旧笔记本"), one("sealed.skipped", "旧台式机")].join("\n"));
    const plain = world([["s", k("sent"), "作业一", null, { subject: "第一次作业", to: [{ who: "c1" }], pages: [{ page: "p1" }] }]], {}, roles, boxes);
    expect((await actions.send(plain.ctx("s"), {})).output.text).toBe(ZH["sent.posted"].replace("{name}", "和王老师"));
  });
  it("a reply says it too", async () => {
    const { actions } = registry(plugin);
    const info = { l: { dir: "in", subject: "第一次作业", at: NOW, from: { name: "张老师", fingerprint: "F", known: "checked" }, tasks: [{ page: "p1", task: "answer", label: "作答" }] } };
    const wl = world([["l", k("letter"), "第一次作业", "in", {}]], info, roles, boxes);
    wl.ctx("l").host.letters.write = async () => ({ path: "post:m1", letter: "L2", weak: told.weak });
    const r = await actions.reply(wl.ctx("l"), {});
    expect(r.output.text).toContain(one("sealed.weak", "旧笔记本"));
    expect(r.output.text).not.toContain(one("sealed.skipped", "旧台式机"));
  });
});

describe("the registers", () => {
  it("received: date, from, subject, due, state", async () => {
    const info = { a: { dir: "in", at: NOW, from: { name: "张老师", known: "unchecked" }, subject: "作业", due: "" }, b: { dir: "in", at: NOW, from: { name: "科室", known: "checked" }, subject: "审签", due: "2000-01-01" } };
    const w = world([["in", k("inbox"), "收文簿", null], ["a", k("letter"), "作业", "in", { repliedAt: NOW }], ["b", k("letter"), "审签", "in"]], info);
    const v = await registry(plugin).pages.inbox.render(w.ctx("in"));
    checkView(v.view);
    expect(v.view[0].text).toBe(ZH["inbox.count"].replace("{n}", "2").replace("{todo}", "1"));
    const rows = v.view[1].rows;
    // No slip kept: issuer, number and amount left out; the due date there.
    expect(v.view[1].columns.map((c: any) => c.key)).toEqual(["inNo", "at", "from", "subject", "state", "due"]);
    expect(rows.map((r: string[]) => r[4])).toEqual([ZH["state.overdue"], ZH["state.replied"]]);
  });
  it("sent: subject, recipients, answered", async () => {
    const info = { s: { dir: "out", to: [{ fingerprint: "A" }, { fingerprint: "B" }], replies: [{}] } };
    const w = world([["out", k("outbox"), "发文簿", null], ["s", k("sent"), "作业", "out", { subject: "作业", sentAt: NOW, due: "" }], ["d", k("sent"), "草稿", "out", { subject: "" }]], info);
    const v = await registry(plugin).pages.outbox.render(w.ctx("out"));
    checkView(v.view);
    const rows = v.view[0].rows;
    expect(rows.find((r: string[]) => r[2] === "作业").slice(3, 5)).toEqual(["2", "1"]);
    expect(rows.find((r: string[]) => r[5] === ZH["state.draft"])).toBeTruthy();
  });
});

describe("收文号 and 发文号: given once by the register, never changed (书-29, D588, D589)", () => {
  const at = (y: number, m: number, d: number) => new Date(y, m - 1, d, 10).getTime();
  const changed = (w: any, id: string, change: string) => registry(plugin).events["resource.changed"](w.ctx(null), { id, kind: w.res.get(id)?.kind ?? k("letter"), change });
  const rowsOf = async (w: any, id: string, table: string) => (await registry(plugin).pages[table === "letters" ? "inbox" : "outbox"].render(w.ctx(id))).view.find((x: any) => x.id === table);
  it("the next number goes on from the year's highest; a number two computers both gave: the first keeps it, the later gets -2", () => {
    expect(nextNumber([{ no: "2026-0003" }, { no: "2026-0007-2" }, { no: "2025-0040" }] as any, 2026)).toBe("2026-0008");
    expect(nextNumber([], 2027)).toBe("2027-0001");
    const s = settle([
      { id: "x", no: "2026-0005", at: 20 },
      { id: "y", no: "2026-0005", at: 10 },
      { id: "z", no: "2026-0006", at: 30 },
    ] as any);
    expect(Object.fromEntries(s)).toEqual({ y: "2026-0005", x: "2026-0005-2", z: "2026-0006" });
  });
  it("received: entered when it comes in, by year, in the register's own record (not on the letter); the letter shows it", async () => {
    const info = { a: { dir: "in", at: NOW, from: { name: "甲" }, subject: "一" }, b: { dir: "in", at: NOW, from: { name: "乙" }, subject: "二" }, c: { dir: "in", at: NOW, from: { name: "丙" }, subject: "三" } };
    const w = world([["in", k("inbox"), "收文簿", null, { receipt: "auto", rules: [] }], ["a", k("letter"), "一", "in"], ["b", k("letter"), "二", "in"], ["c", k("letter"), "三", "in"]], info);
    w.res.get("a")!.createdAt = at(2026, 12, 30);
    w.res.get("b")!.createdAt = at(2026, 12, 31);
    w.res.get("c")!.createdAt = at(2027, 1, 1);
    // Before anything is entered (letters from before 0.7.0): listed, no number.
    expect((await rowsOf(w, "in", "letters")).rows.map((r: string[]) => r[0])).toEqual(["", "", ""]);
    // One event enters every letter not entered yet, in time order.
    await changed(w, "c", "created");
    const table = await rowsOf(w, "in", "letters");
    expect(table.columns[0].label).toBe("收文号");
    expect(table.rows.map((r: string[]) => [r[0], r[3]])).toEqual([["2027-0001", "三"], ["2026-0002", "二"], ["2026-0001", "一"]]);
    expect(entriesOf(w.res.get("in")).map((e: any) => [e.id, e.no, e.subject])).toEqual([["a", "2026-0001", "一"], ["b", "2026-0002", "二"], ["c", "2027-0001", "三"]]);
    expect(JSON.stringify(w.res.get("b")!.body)).not.toContain("2026-0002");
    const l = await registry(plugin).pages.letter.render(w.ctx("b"));
    expect(l.view[0].text).toContain(ZH["letter.inNo"].replace("{no}", "2026-0002"));
  });
  it("deleted, restored, purged: the number stays; a new letter goes on after the highest, the gap is not filled", async () => {
    const w = world([["in", k("inbox"), "收文簿", null], ["a", k("letter"), "一", "in", { subject: "一" }], ["b", k("letter"), "二", "in", { subject: "二" }]], {
      a: { dir: "in", at: NOW, from: { name: "甲" }, subject: "一" },
      b: { dir: "in", at: NOW, from: { name: "乙" }, subject: "二" },
      n: { dir: "in", at: NOW, from: { name: "丙" }, subject: "新" },
    });
    w.res.get("a")!.createdAt = at(2026, 12, 1);
    w.res.get("b")!.createdAt = at(2026, 12, 2);
    await changed(w, "b", "created");
    const b = w.res.get("b")!;
    // To the recycle bin: the row stays, marked deleted, with its number.
    w.res.delete("b");
    let rows = (await rowsOf(w, "in", "letters")).rows;
    expect(rows.map((r: string[]) => [r[0], r[3], r[4]])).toEqual([["2026-0002", "二", ZH["state.deleted"]], ["2026-0001", "一", ZH["state.todo"]]]);
    // Back from the recycle bin: the same number.
    w.res.set("b", b);
    await changed(w, "b", "restored");
    expect((await rowsOf(w, "in", "letters")).rows[0][0]).toBe("2026-0002");
    // Purged: the row stays with number, date and subject; marked purged.
    w.res.delete("b");
    await registry(plugin).events["resource.changed"](w.ctx(null), { id: "b", kind: k("letter"), change: "purged" });
    rows = (await rowsOf(w, "in", "letters")).rows;
    expect(rows[0].slice(0, 5)).toEqual(["2026-0002", "2026-12-02", "", "二", ZH["state.purged"]]);
    expect(entriesOf(w.res.get("in")).find((e: any) => e.id === "b")).toMatchObject({ no: "2026-0002", subject: "二", purged: true });
    // A new letter: 0003, not 0002 again.
    w.res.set("n", { id: "n", kind: k("letter"), name: "新", parentId: "in", body: {}, createdAt: at(2026, 12, 3) });
    await changed(w, "n", "created");
    expect((await rowsOf(w, "in", "letters")).rows.map((r: string[]) => r[0])).toEqual(["2026-0003", "2026-0002", "2026-0001"]);
    // Entering again changes nothing.
    const before = JSON.stringify(w.res.get("in")!.body);
    await changed(w, "a", "updated");
    expect(JSON.stringify(w.res.get("in")!.body)).toBe(before);
  });
  it("moved elsewhere: the row stays and opens it; the letter keeps the number this register gave", async () => {
    const w = world([["in", k("inbox"), "收文簿", null], ["box2", k("inbox"), "另一本", null], ["a", k("letter"), "一", "in", { subject: "一" }]], { a: { dir: "in", at: NOW, from: { name: "甲" }, subject: "一" } });
    w.res.get("a")!.createdAt = at(2026, 5, 1);
    await changed(w, "a", "created");
    w.res.get("a")!.parentId = "box2";
    const t = await rowsOf(w, "in", "letters");
    expect([t.rows[0][0], t.rows[0][4], t.rowTargets[0]]).toEqual(["2026-0001", ZH["state.moved"], "resource:a"]);
    const l = await registry(plugin).pages.letter.render(w.ctx("a"));
    expect(l.view[0].text).toContain("2026-0001");
  });
  it("two computers offline gave the same number: shown settled at once, written down when the register next enters one", async () => {
    const w = world([["out", k("outbox"), "发文簿", null], ["s1", k("sent"), "甲", "out", { subject: "甲", sentAt: at(2026, 12, 4) }], ["s2", k("sent"), "乙", "out", { subject: "乙", sentAt: at(2026, 12, 5) }]], { s1: { dir: "out", to: [], replies: [] }, s2: { dir: "out", to: [], replies: [] }, s3: { dir: "out", to: [], replies: [] } });
    // As sync brings them: each computer entered its own letter as 2026-0001.
    const out = w.res.get("out")!;
    out.body["no-s1"] = { no: "2026-0001", at: at(2026, 12, 4), subject: "甲" };
    out.body["no-s2"] = { no: "2026-0001", at: at(2026, 12, 5), subject: "乙" };
    const shown = async () => Object.fromEntries((await rowsOf(w, "out", "sent")).rows.map((r: string[]) => [r[2], r[0]]));
    expect(await shown()).toEqual({ 甲: "2026-0001", 乙: "2026-0001-2" });
    w.res.set("s3", { id: "s3", kind: k("sent"), name: "丙", parentId: "out", body: { subject: "丙", sentAt: at(2026, 12, 6) }, createdAt: 9 });
    await changed(w, "s3", "updated");
    expect(out.body["no-s2"]).toMatchObject({ no: "2026-0001-2", was: "2026-0001" });
    expect(await shown()).toEqual({ 甲: "2026-0001", 乙: "2026-0001-2", 丙: "2026-0002" });
  });
  it("sent: entered when it goes out; a draft has none; the sent letter shows its number", async () => {
    const w = world(
      [
        ["out", k("outbox"), "发文簿", null],
        ["s2", k("sent"), "后", "out", { subject: "后", sentAt: at(2026, 12, 5) }],
        ["s1", k("sent"), "先", "out", { subject: "先", sentAt: at(2026, 12, 4) }],
        ["d", k("sent"), "草稿", "out", { subject: "草稿" }],
      ],
      { s1: { dir: "out", to: [], replies: [] }, s2: { dir: "out", to: [], replies: [] } },
    );
    await changed(w, "s2", "updated");
    await changed(w, "d", "updated");
    const v = await rowsOf(w, "out", "sent");
    expect(v.columns[0].label).toBe("发文号");
    expect(Object.fromEntries(v.rows.map((r: string[]) => [r[2], r[0]]))).toEqual({ 后: "2026-0002", 先: "2026-0001", 草稿: "" });
    const s = await registry(plugin).pages.sent.render(w.ctx("s2"));
    expect(s.view[0].text).toContain(ZH["sent.outNo"].replace("{no}", "2026-0002"));
  });
  it("in a book: the registers are registers at the back, letters are their pages; vouchers and slips stay body", async () => {
    const { actions } = registry(plugin);
    const r = await actions.roles(world([]).ctx(null), {});
    expect(r.data).toEqual(ROLES);
    expect(ROLES.kinds.map((x: any) => `${x.kind}:${x.role}:${x.part}`)).toEqual(["inbox:register:back", "outbox:register:back", "letter:letter:none", "sent:letter:none"]);
    const impl = manifest.implements["onedesk.book/1"];
    expect([impl.kind, ...impl.kinds].sort()).toEqual(ROLES.kinds.map((x: any) => x.kind).sort());
    for (const a of impl.actions) expect(manifest.exports.actions).toContain(a);
    expect((await actions.outline(world([]).ctx(null), {})).data).toEqual({ headings: [], figures: [], cites: [], terms: [] });
  });
});

describe("a source of things to do (stage 6 §10.4)", () => {
  it("letters to answer, with their due day; sent ones not all answered by theirs; nothing for what is only kept or answered", async () => {
    const info = {
      a: { dir: "in", at: NOW, from: { name: "张老师", known: "unchecked" }, subject: "作业", due: "2026-12-31", tasks: [{ page: "p1", task: "answer" }] },
      b: { dir: "in", at: NOW, from: { name: "科室", known: "checked" }, subject: "审签", due: "" },
      c: { dir: "in", at: NOW, from: { name: "店", known: "checked" }, subject: "出库单", tasks: [{ page: "k1", task: "keep" }] },
      d: { dir: "in", at: NOW, subject: "回过的" },
      s: { dir: "out", to: [{ fingerprint: "A" }, { fingerprint: "B" }], replies: [{}] },
      t: { dir: "out", to: [{ fingerprint: "A" }], replies: [{}] },
    };
    const w = world(
      [["in", k("inbox"), "收文簿", null], ["a", k("letter"), "作业", "in"], ["b", k("letter"), "审签", "in"], ["c", k("letter"), "出库单", "in"], ["d", k("letter"), "回过的", "in", { repliedAt: NOW }],
       ["out", k("outbox"), "发文簿", null], ["s", k("sent"), "通知", "out", { subject: "通知", sentAt: NOW, due: "2026-12-20" }], ["t", k("sent"), "都回了", "out", { subject: "都回了", sentAt: NOW, due: "2026-12-20" }], ["u", k("sent"), "没期限", "out", { subject: "没期限", sentAt: NOW, due: "" }]],
      info,
    );
    const r = await registry(plugin).actions.list(w.ctx(null), {});
    expect(r.data.label).toBe(ZH["task.label"]);
    expect(r.data.tasks.map((x: any) => [x.id, x.due, x.target])).toEqual([
      ["in:a", "2026-12-31", "resource:a"],
      ["in:b", undefined, "resource:b"],
      ["out:s", "2026-12-20", "resource:s"],
    ]);
    expect(r.data.tasks[0].title).toBe(ZH["task.answer"].replace("{subject}", "作业"));
    expect(r.data.tasks[2].title).toBe(ZH["task.chase"].replace("{subject}", "通知").replace("{got}", "1").replace("{asked}", "2"));
  });
});

describe("outside vouchers (stage 6 §8.2–§8.4)", () => {
  const SOURCE = { system: "jabiz", by: "org.onedesk.jabiz", fetchedAt: new Date(2026, 11, 20, 10, 2).getTime(), ref: "INV-9" };
  const MINE = { system: "", by: I, fetchedAt: new Date(2026, 11, 21, 9, 30).getTime() };
  const BILL = { issuer: "电力公司", number: "E-2026-12", date: "2026-12-20", amount: "86.40", currency: "CNY", reverses: "", lines: [{ item: "电费", qty: "120", price: "0.72", amount: "86.40" }], note: "", original: [{ blob: "h1", name: "bill.pdf", type: "application/pdf", size: 2048 }] };
  const filing = (source: any) => ({ dir: "in", subject: "电力公司 E-2026-12", at: NOW, from: null, tasks: [{ page: "v", task: "keep" }], pages: [{ id: "v", name: "电力公司 E-2026-12" }], kept: [], source, filed: true });

  it("the manifest: a filing is the letter kind, its pages are vouchers whose originals take files; it may file", () => {
    const kinds = Object.fromEntries(manifest.contributes.kinds.map((x: any) => [x.id, x]));
    expect(kinds.letter.filed).toBe("letter");
    expect(kinds.voucher.filed).toBe("page");
    expect(kinds.voucher.fields.original).toEqual({ type: "attachment", accept: ["file"], label: "field.original" });
    expect(manifest.requires.letters).toBe(true);
    expect(manifest.implements["onedesk.letter/1"]).toEqual({ actions: ["tasks", "todo", "keep", "call"], kinds: ["voucher", "routing", "call"] });
  });

  it("its page: not signed, where it came from, the facts and lines, the originals to save", async () => {
    const w = world([["in", k("inbox"), "收文簿", null], ["f", k("letter"), "电力公司 E-2026-12", "in"], ["v", k("voucher"), "电力公司 E-2026-12", "f", BILL]], { f: filing(SOURCE) });
    const { pages } = registry(plugin);
    const v = await pages.voucher.render(w.ctx("v"));
    checkView(v.view);
    expect(v.view[0].text).toContain("**未签名**");
    expect(v.view[0].text).toContain("从 jabiz 取来，2026-12-20 10:02");
    expect(v.view[1].text).toContain("金额: 86.40 CNY");
    expect(v.view[1].text).toContain("| 电费 | 120 | 0.72 | 86.40 |");
    expect(v.view[2].fields[0]).toMatchObject({ kind: "attachment", accept: "file", bind: "body.original", readOnly: true });
  });

  it("kept through onedesk.letter/1 with its own facts", async () => {
    const w = world([["v", k("voucher"), "电力公司 E-2026-12", null, BILL]]);
    const { actions } = registry(plugin);
    expect((await actions.tasks(w.ctx("v"))).data.tasks).toEqual([{ task: "keep", label: "留存" }]);
    expect((await actions.todo(w.ctx("v"))).data.state).toBe("done");
    const r = await actions.keep(w.ctx("v"));
    expect(r.data.facts).toEqual({ issuer: "电力公司", number: "E-2026-12", date: "2026-12-20", amount: "86.40", currency: "CNY" });
    expect(r.data.text).toContain("电费");
    const two = await actions.keep(world([["v2", k("voucher"), "x", null, { ...BILL, note: "期间：2026-11\n行数：12" }]]).ctx("v2"));
    expect(two.data.text).toContain("期间：2026-11  \n行数：12");
  });

  it("the register: a filing's row says where it came from, not signed, with the voucher's facts; the letter says so too", async () => {
    const w = world([["in", k("inbox"), "收文簿", null], ["f", k("letter"), "电力公司 E-2026-12", "in"], ["v", k("voucher"), "电力公司 E-2026-12", "f", BILL]], { f: filing(MINE) });
    const { pages } = registry(plugin);
    const v = await pages.inbox.render(w.ctx("in"));
    checkView(v.view);
    const row = v.view.find((n: any) => n.id === "letters").rows[0];
    expect(row.slice(2, 8)).toEqual(["我自己登记（未签名）", "电力公司 E-2026-12", "留存", "电力公司", "E-2026-12", "86.40 CNY"]);
    const l = await pages.letter.render(w.ctx("f"));
    checkView(l.view);
    expect(l.view[0].text).toContain("**未签名** · 我自己登记（从文件 bill.pdf），2026-12-21 09:30");
    expect(l.view.some((n: any) => typeof n.text === "string" && n.text.includes("编号: E-2026-12"))).toBe(true);
  });

  it("registering by hand: needs the file; files it into this register with the facts, empties the form, opens it", async () => {
    const reg = { regIssuer: "电力公司", regNumber: "E-2026-12", regDate: "2026-12-20", regAmount: "86.40", regCurrency: "CNY", regNote: "十二月" };
    const w = world([["in", k("inbox"), "收文簿", null, { ...reg, regOriginal: [] }]]);
    const { pages, actions } = registry(plugin);
    // Closed: only the list, and “Register a voucher…” on the toolbar.
    const closed = await pages.inbox.render(w.ctx("in"));
    checkView(closed.view);
    expect(closed.view.find((n: any) => n.id === "register")).toBeUndefined();
    expect(closed.actions).toEqual(["registerOpen", "save"]);
    // Opened: the form above the list; “Register” and “Cancel”.
    const opened = pages.inbox.onEvent(w.ctx("in"), "registerOpen");
    const open = { params: opened.params };
    const v = await pages.inbox.render(w.ctx("in", open));
    checkView(v.view);
    expect(v.actions).toEqual(["register", "registerCancel", "save"]);
    expect(v.view[0].id).toBe("regTitle");
    const form = v.view.find((n: any) => n.id === "register");
    expect(form.fields.map((f: any) => f.bind)).toEqual(["body.regOriginal", "body.regIssuer", "body.regNumber", "body.regDate", "body.regAmount", "body.regCurrency", "body.regNote"]);
    expect(form.fields[0]).toMatchObject({ kind: "attachment", accept: "file" });
    expect((await actions.register(w.ctx("in"))).failed.message).toBe("先添加单据的文件。");
    w.res.get("in")!.body.regOriginal = BILL.original;
    const r = await actions.register(w.ctx("in"));
    expect(r.failed).toBeUndefined();
    expect(w.filings).toEqual([
      {
        subject: "电力公司 E-2026-12",
        source: { system: "" },
        register: "in",
        pages: [{ name: "电力公司 E-2026-12", body: { issuer: "电力公司", number: "E-2026-12", date: "2026-12-20", amount: "86.40", currency: "CNY", lines: [], note: "十二月" }, files: [{ blob: "h1", name: "bill.pdf" }] }],
      },
    ]);
    expect(w.res.get("in")!.body.regOriginal).toEqual([]);
    expect(w.res.get("in")!.body.regIssuer).toBe("");
    expect(w.res.get("in")!.body.regNote).toBe("");
    expect(w.opened).toEqual(["resource:F1"]);
    // Registered: the form is closed again, even in the tab that opened it.
    expect((await pages.inbox.render(w.ctx("in", open))).actions).toEqual(["registerOpen", "save"]);
  });

  it("cancelling the form empties it and closes it", () => {
    const w = world([["in", k("inbox"), "收文簿", null, { regIssuer: "电力公司" }]]);
    const { pages } = registry(plugin);
    const r = pages.inbox.onEvent(w.ctx("in", { params: { "view.reg": "5" } }), "registerCancel");
    expect(r.params).toEqual({ "view.reg": "" });
    expect(r.changes["body.regIssuer"]).toBe("");
    expect(r.changes["body.regOriginal"]).toEqual([]);
  });

  it("when a filing arrives the register's rules file it by the issuer", async () => {
    const w = world(
      [["in", k("inbox"), "收文簿", null, { rules: [{ from: "", issuer: "电力", subject: "", to: "book" }] }], ["book", "org.onedesk.book:book", "水电", null], ["f", k("letter"), "电力公司 E-2026-12", "in"], ["v", k("voucher"), "电力公司 E-2026-12", "f", BILL]],
      { f: filing(SOURCE) },
    );
    const { events } = registry(plugin);
    await events["letter.received"](w.ctx(null), { letter: "f", parent: "in", filed: true });
    expect(w.placed).toEqual([{ page: "v", parent: "book" }]);
    expect(w.res.get("f")!.body.filedTo).toBe("水电");
  });
});

describe("a routing slip (stage 6 §11, D581)", () => {
  const { actions, pages, events } = registry(plugin);
  const people = [
    { id: "c1", name: "Bo", fingerprint: "FB", checked: true, canEncrypt: true },
    { id: "c2", name: "Cy", fingerprint: "FC", checked: true, canEncrypt: true },
    { id: "c3", name: "Di", fingerprint: "FD", checked: true, canEncrypt: true },
  ];
  const slipRows = [{ who: "c1", task: "sign" }, { who: "c2", task: "sign" }, { who: "c3", task: "read" }];
  const setup = (slip: Record<string, any>, sent: Record<string, any> = {}, letters: Record<string, any> = {}, boxes = [{ id: "mb", name: "Shared" }]) => {
    const w = world(
      [
        ["ob", k("outbox"), "发文簿", null],
        ["s1", k("sent"), "会签", "ob", { subject: "采购申请会签", pages: [{ page: "p2", task: "sign" }, { page: "rs" }], via: "mb", ...sent }],
        ["p2", "org.onedesk.document:document", "采购申请", null],
        ["rs", k("routing"), "传阅单", null, { rows: slipRows, onNo: "stop", status: [], ...slip }],
      ],
      letters,
      roles,
      boxes,
    );
    (w as any).ctx("s1").host.letters.contacts = async () => people;
    return w;
  };
  const info = (sent: string[], replies: any[]) => ({ s1: { dir: "out", chain: { order: ["FB", "FC", "FD"], sent }, replies, to: [] } });

  it("“Send…” goes to the first person only, in the slip's order, asking what that row asks; no receipt", async () => {
    const w = setup({});
    const out = await actions.send(w.ctx("s1"), {});
    expect(out.failed).toBeUndefined();
    expect(w.written).toHaveLength(1);
    const x = w.written[0];
    expect([x.root, x.to, x.chain, x.pages, x.receipt, x.route]).toEqual(["s1", ["c1"], { order: ["c1", "c2", "c3"] }, ["p2", "rs"], false, { post: "mb" }]);
    expect(x.tasks).toEqual([{ page: "p2", task: "sign", label: "审签" }]);
    expect(w.res.get("s1")!.body.sentAt).toBeTypeOf("number");
  });

  it("a slip needs two people, each once, and a letter takes one slip", async () => {
    expect((await actions.send(setup({ rows: [{ who: "c1", task: "sign" }] }).ctx("s1"), {})).failed.message).toBe(ZH["routing.tooFew"]);
    expect((await actions.send(setup({ rows: [{ who: "c1" }, { who: "c1" }] }).ctx("s1"), {})).failed.message).toBe(ZH["routing.twice"]);
    const w = setup({}, { pages: [{ page: "p2", task: "sign" }, { page: "rs" }, { page: "rs" }] });
    expect((await actions.send(w.ctx("s1"), {})).failed.message).toBe(ZH["routing.oneOnly"]);
  });

  it("a reply comes: written onto the slip, and the letter goes on to the next by itself through the mailbox", async () => {
    const w = setup({}, { sentAt: NOW }, info(["FB"], [{ from: { fingerprint: "FB" }, at: NOW, pages: [{ page: "p2", data: { agree: "agree", comment: "同意采购" } }], response: {} }]));
    await events["letter.replied"](w.ctx(null), { letter: "s1", from: { fingerprint: "FB" } });
    expect(w.written.map((x) => [x.to, x.chain, x.route, x.tasks[0].task])).toEqual([[["c2"], { order: ["c1", "c2", "c3"] }, { post: "mb" }, "sign"]]);
    expect(w.res.get("rs")!.body.status.map((s: any) => [s.name, s.state, s.comment])).toEqual([["Bo", "agree", "同意采购"], ["Cy", "notYet", ""], ["Di", "notYet", ""]]);
    // A receipt alone is no answer: nothing more goes.
    const r = setup({}, { sentAt: NOW }, info(["FB"], [{ from: { fingerprint: "FB" }, at: NOW, pages: [], response: { received: true } }]));
    await events["letter.replied"](r.ctx(null), { letter: "s1" });
    expect(r.written).toEqual([]);
  });

  it("someone disagrees: it stops and the letter says who and why; or goes on when the slip says so", async () => {
    const replies = [{ from: { fingerprint: "FB" }, at: NOW, pages: [], response: { agree: "disagree", comment: "价格太高" } }];
    const w = setup({}, { sentAt: NOW }, info(["FB"], replies));
    await events["letter.replied"](w.ctx(null), { letter: "s1" });
    expect(w.written).toEqual([]);
    const page = await pages.sent.render(w.ctx("s1"));
    expect(checkView(page.view)).toEqual([]);
    const s = page.view.find((n: any) => n.id === "standing");
    expect([s.text, s.tone]).toEqual(["停下了：Bo 不同意——价格太高", "danger"]);
    expect(page.actions).toEqual([]);
    const go = setup({ onNo: "go" }, { sentAt: NOW }, info(["FB"], replies));
    await events["letter.replied"](go.ctx(null), { letter: "s1" });
    expect(go.written.map((x) => x.to)).toEqual([["c2"]]);
  });

  it("no mailbox: nothing goes by itself; the letter waits for “Send to the next…”, which writes a file", async () => {
    const w = setup({}, { sentAt: NOW, via: "" }, info(["FB"], [{ from: { fingerprint: "FB" }, at: NOW, pages: [], response: { agree: "agree" } }]), []);
    await events["letter.replied"](w.ctx(null), { letter: "s1" });
    expect(w.written).toEqual([]);
    const page = await pages.sent.render(w.ctx("s1"));
    expect(page.view.find((n: any) => n.id === "standing").text).toBe("等你寄给 Cy。");
    expect(page.actions).toEqual(["sendNext"]);
    const out = await actions.sendNext(w.ctx("s1"), {});
    expect(out.failed).toBeUndefined();
    expect(w.written.map((x) => [x.to, x.route])).toEqual([[["c2"], { file: "/out/采购申请会签-Cy.odletter" }]]);
  });

  it("the to-do list (and a schedule) shows a routing that stopped or waits for you; not one that is under way", async () => {
    const titles = async (w: any) => ((await actions.list(w.ctx(null), {})).data.tasks as any[]).filter((t) => t.id === "route:s1").map((t) => t.title);
    const no = [{ from: { fingerprint: "FB" }, at: NOW, pages: [], response: { agree: "disagree", comment: "价格太高" } }];
    expect(await titles(setup({}, { sentAt: NOW }, info(["FB"], no)))).toEqual([ZH["routing.todo.stopped"].replace("{subject}", "采购申请会签").replace("{name}", "Bo")]);
    const yes = [{ from: { fingerprint: "FB" }, at: NOW, pages: [], response: { agree: "agree" } }];
    expect(await titles(setup({}, { sentAt: NOW, via: "" }, info(["FB"], yes), []))).toEqual([ZH["routing.todo.next"].replace("{subject}", "采购申请会签").replace("{name}", "Cy")]);
    expect(await titles(setup({}, { sentAt: NOW }, info(["FB", "FC"], yes)))).toEqual([]);
  });

  it("all answered: all done, nothing to send", async () => {
    const replies = ["FB", "FC", "FD"].map((f, i) => ({ from: { fingerprint: f }, at: NOW, pages: [], response: i === 2 ? { read: true } : { agree: "agree" } }));
    const w = setup({}, { sentAt: NOW }, info(["FB", "FC", "FD"], replies));
    const page = await pages.sent.render(w.ctx("s1"));
    expect(page.view.find((n: any) => n.id === "standing").text).toBe("全部办完。");
    const table = page.view.find((n: any) => n.id === "status");
    expect(table.rows.map((r: any) => r[3].split(" ")[0])).toEqual(["同意", "同意", "已阅"]);
    expect(page.actions).toEqual([]);
  });

  it("the slip's page: who, what, by when, in order; the tasks are what the letter's other pages offer", async () => {
    const w = setup({ rows: [] });
    const page = await pages.routing.render(w.ctx("rs"));
    expect(checkView(page.view)).toEqual([]);
    const rowsField = page.view[0].fields.find((f: any) => f.name === "rows");
    expect(rowsField.columns.find((c: any) => c.name === "task").options).toEqual([{ value: "sign", label: "审签" }, { value: "read", label: "阅" }]);
    expect(page.view.find((n: any) => n.id === "hint").text).toBe(ZH["routing.hint"]);
    // As a copy in a letter: the status written on it, read only.
    const c = setup({ status: [{ who: "c1", name: "Bo", task: "sign", state: "agree", at: NOW, comment: "好" }] });
    (c.res.get("rs") as any).origin = "subscribed";
    const copy = await pages.routing.render(c.ctx("rs"));
    expect(copy.readOnly).toBe(true);
    expect(copy.view.find((n: any) => n.id === "status").rows[0].slice(1, 3)).toEqual(["Bo", "审签"]);
  });

  it("a letter that is a step: which step, what those before said, whose signature does not hold", async () => {
    const chain = {
      step: 3,
      ofTotal: 3,
      before: [
        { name: "Bo", verified: false, at: NOW, response: { agree: "agree", comment: "Fiine by me" }, pages: [] },
        { name: "Cy", verified: true, at: NOW, response: {}, pages: [{ page: "lp", task: "sign", summary: "同意" }] },
      ],
    };
    const w = world([["l1", k("letter"), "会签", null]], { l1: { dir: "in", subject: "采购申请会签", from: { name: "Ann", known: "checked" }, at: NOW, tasks: [], pages: [], chain } }, {});
    const page = await pages.letter.render(w.ctx("l1"));
    expect(checkView(page.view)).toEqual([]);
    expect(page.view.find((n: any) => n.id === "chainHead").text).toBe("**传阅：第 3 位，共 3 位**");
    const t = page.view.find((n: any) => n.id === "chain");
    expect(t.rows.map((r: any) => [r[0], r[1], r[3].slice(0, 2)])).toEqual([["Bo", "同意", "无效"], ["Cy", "同意", "有效"]]);
    expect(page.view.find((n: any) => n.id === "chainBad").tone).toBe("danger");
  });
});

describe("a call (stage 6.5 §6, D695)", () => {
  const contacts = [{ id: "c1", fingerprint: "F" }, { id: "o1", fingerprint: "ORG" }];
  const slip = { text: "面向在东京教中文的老师", tags: [{ tag: "中文教育" }, { tag: "" }], places: [{ place: "日本 / 东京" }], orgs: [{ org: "o1" }], facts: [{ key: "职业", any: "教师，讲师" }], who: "", signed: true, anonymous: true, due: "", returnNote: "请寄到 zhang@example.com" };

  it("the slip says whom it is for, who may answer and how; anonymous follows from who (anyone: any number, else one each)", () => {
    expect(callOf(slip, { contacts, due: "2026-12-31", mailbox: "科室" })).toEqual({
      for: { text: "面向在东京教中文的老师", tags: ["中文教育"], places: ["日本/东京"], orgs: ["ORG"], facts: [{ key: "职业", any: ["教师", "讲师"] }] },
      who: { kind: "anyone" },
      answer: { signed: true, anonymous: "open" },
      due: "2026-12-31",
      returnTo: [{ post: "科室" }, { file: "请寄到 zhang@example.com" }],
    });
    // A letter with recipients: they may answer, one each; an organisation: its members, one each.
    expect(callOf({ ...slip, returnNote: "" }, { to: ["c1"], contacts })).toMatchObject({ who: { kind: "list", list: ["c1"] }, answer: { anonymous: "ballot" } });
    expect(callOf({ ...slip, who: "org", whoOrg: "o1", anonymous: false }, { contacts })).toMatchObject({ who: { kind: "org", org: "ORG" }, answer: { signed: true, anonymous: "no" } });
    expect(callOf({}, {})).toEqual({ for: {}, who: { kind: "anyone" }, answer: { signed: true, anonymous: "open" } });
  });

  it("its page: the fields, and what an anonymous answer means for who may answer", async () => {
    const w = world([["cs", k("call"), "征集单", null, { ...slip }]]);
    const { pages } = registry(plugin);
    const v = await pages.call.render(w.ctx("cs"));
    checkView(v.view);
    expect(v.view[0].fields.map((f: any) => f.name)).toEqual(["text", "tags", "places", "orgs", "facts", "who", "signed", "anonymous", "due", "returnNote"]);
    expect(v.view.find((n: any) => n.id === "way").text).toBe(ZH["call.hint.open"]);
    const org = await pages.call.render(w.ctx("cs", { draft: { "body.who": "org" } }));
    expect(org.view[0].fields.map((f: any) => f.name)).toContain("whoOrg");
    expect(org.view.find((n: any) => n.id === "way").text).toBe(ZH["call.hint.ballot"]);
    // It asks nothing of anyone by itself: the letter's other pages do.
    w.res.get("cs")!.kind = k("call");
    expect((await registry(plugin).actions.tasks(w.ctx("cs"), {})).data).toEqual({ tasks: [] });
  });

  it("“Send…” with a call slip: the call goes with the letter (no receipt), the slip among its pages but asked nothing", async () => {
    const callRoles = { ...roles, cs: { call: (i: any) => ({ call: callOf(slip, { to: i.to, contacts, due: i.due, mailbox: i.mailbox }) }) } };
    const w = world([["cs", k("call"), "征集单", null, slip], ["s", k("sent"), "调查", null, { subject: "居家办公调查", due: "2026-12-31", to: [], pages: [{ page: "p1" }, { page: "cs" }], receipt: true }]], {}, callRoles);
    const { pages, actions } = registry(plugin);
    const v = await pages.sent.render(w.ctx("s"));
    expect(v.view.find((n: any) => n.id === "callHint").text).toBe(ZH["call.attached"].replace("{name}", "征集单"));
    const r = await actions.send(w.ctx("s"), {});
    expect(r.failed).toBeUndefined();
    expect(w.written[0]).toMatchObject({ pages: ["p1", "cs"], to: [], receipt: false, tasks: [{ page: "p1", task: "answer" }], call: { who: { kind: "anyone" }, answer: { anonymous: "open" }, due: "2026-12-31" } });
    // At most one slip, and not with a routing slip.
    const w2 = world([["cs", k("call"), "征集单", null, slip], ["c2", k("call"), "征集单二", null, slip], ["s", k("sent"), "调查", null, { subject: "调查", pages: [{ page: "p1" }, { page: "cs" }, { page: "c2" }] }]], {}, callRoles);
    expect((await actions.send(w2.ctx("s"), {})).failed.message).toBe(ZH["call.oneOnly"]);
    const w3 = world([["cs", k("call"), "征集单", null, slip], ["rt", k("routing"), "传阅单", null, { rows: [] }], ["s", k("sent"), "调查", null, { subject: "调查", pages: [{ page: "p1" }, { page: "cs" }, { page: "rt" }] }]], {}, callRoles);
    expect((await actions.send(w3.ctx("s"), {})).failed.message).toBe(ZH["call.notWithRouting"]);
    // The kernel holds it to the rules and says which.
    const w4 = world([["cs", k("call"), "征集单", null, slip], ["s", k("sent"), "调查", null, { subject: "调查", pages: [{ page: "p1" }, { page: "cs" }] }]], {}, callRoles);
    w4.host.letters.write = async () => {
      throw Object.assign(new Error("invalid"), { params: { reason: "callList" } });
    };
    expect((await actions.send(w4.ctx("s"), {})).failed.message).toBe(ZH["call.bad.callList"]);
  });

  it("“via my release place”: offered for a call to anyone; written into its folder, then the list is made again (D714)", async () => {
    const callRoles = { ...roles, cs: { call: (i: any) => ({ call: callOf(slip, { to: i.to, contacts, due: i.due, mailbox: i.mailbox }) }) } };
    const w = world([["cs", k("call"), "征集单", null, slip], ["s", k("sent"), "调查", null, { subject: "居家办公调查", due: "2026-12-31", to: [], pages: [{ page: "p1" }, { page: "cs" }], via: "listing:L1" }]], {}, callRoles);
    const asked: any[] = [];
    const inner = w.host.interfaces.call;
    w.host.interfaces.call = async (i: string, action: string, input: any, o?: { resource: string }) => {
      if (i !== "onedesk.release/1") return inner(i, action, input, o as any);
      asked.push([action, o?.resource ?? null]);
      return action === "listings" ? { data: { listings: [{ id: "L1", name: "我的发行处", folder: "/out/rel" }] } } : { data: { serial: 7, items: 3, skipped: [] } };
    };
    const { pages, actions } = registry(plugin);
    const v = await pages.sent.render(w.ctx("s"));
    const via = v.view[0].fields.find((f: any) => f.name === "via");
    expect(via.options.map((o: any) => o.value)).toEqual(["listing:L1", "file"]);
    expect(v.view.find((n: any) => n.id === "hint").text).toBe(ZH["sent.hintListing"].replace("{name}", "我的发行处"));
    const r = await actions.send(w.ctx("s"), {});
    expect(r.failed).toBeUndefined();
    expect(w.written[0].route.file).toMatch(/^\/out\/rel\/居家办公调查/);
    expect(w.written[0]).toMatchObject({ to: [], call: { who: { kind: "anyone" } } });
    expect(asked).toEqual([["listings", null], ["listings", null], ["refresh", "L1"]]);
    expect(r.output.text).toBe(ZH["sent.listed"].replace("{name}", "我的发行处").replace("{serial}", "7"));
    // Not with recipients; a folder not granted to the inbox: it asks for it first.
    const w2 = world([["cs", k("call"), "征集单", null, slip], ["s", k("sent"), "调查", null, { subject: "调查", to: [{ who: "c1" }], pages: [{ page: "p1" }, { page: "cs" }], via: "listing:L1" }]], {}, callRoles);
    w2.host.interfaces.call = w.host.interfaces.call;
    expect((await actions.send(w2.ctx("s"), {})).failed.message).toBe(ZH["via.listingOnlyCall"]);
    const w3 = world([["cs", k("call"), "征集单", null, slip], ["s", k("sent"), "调查", null, { subject: "调查", to: [], pages: [{ page: "p1" }, { page: "cs" }], via: "listing:L1" }]], {}, callRoles);
    w3.host.interfaces.call = async (i: string, action: string, input: any, o?: any) => (i === "onedesk.release/1" ? { data: { listings: [{ id: "L1", name: "我的发行处", folder: "/elsewhere/rel" }] } } : inner(i, action, input, o));
    let granted = 0;
    (w3.host.files as any).addRoot = async () => void granted++;
    expect((await actions.send(w3.ctx("s"), {})).failed.message).toBe(ZH["via.listingGrant"].replace("{folder}", "/elsewhere/rel"));
    expect(granted).toBe(1);
    expect(w3.written).toEqual([]);
  });

  it("sent: how many came back, signed and anonymous, ballots given and used; an anonymous one says only its ballot", async () => {
    const info = {
      s: {
        dir: "out",
        to: [],
        call: { who: { kind: "contacts" }, answer: { signed: true, anonymous: "ballot" }, due: "2026-12-31" },
        ballots: { issued: 3, used: 1 },
        replies: [
          { from: { name: "李明", fingerprint: "F", known: "checked" }, at: NOW, pages: [{ summary: "已填" }], response: {} },
          { from: { anonymous: true, ballot: "a3f9" }, at: NOW, pages: [{ summary: "已填" }], response: {} },
        ],
      },
    };
    const w = world([["s", k("sent"), "调查", null, { subject: "调查", sentAt: NOW }]], info);
    const v = await registry(plugin).pages.sent.render(w.ctx("s"));
    const call = v.view.find((n: any) => n.id === "call").text;
    expect(call).toContain(ZH["call.collected"].replace("{n}", "2").replace("{signed}", "1").replace("{anonymous}", "1"));
    expect(call).toContain(ZH["call.ballots"].replace("{issued}", "3").replace("{used}", "1"));
    expect(call).toContain(ZH["call.answer.both"].replace("{way}", ZH["call.answer.ballot"]));
    expect(v.view.find((n: any) => n.id === "answers").rows[1][0]).toBe(ZH["who.anonymousBallot"].replace("{ballot}", "a3f9"));
  });
});

describe("answering a call: signed or anonymous (stage 6.5 §9, D710, D711)", () => {
  const call = (anonymous: string, signed = true) => ({ l: { dir: "in", subject: "调查", at: NOW, from: { name: "张三", fingerprint: "Z", known: "checked" }, tasks: [{ page: "p1", task: "answer", label: "作答" }], call: { who: { kind: anonymous === "open" ? "anyone" : "contacts" }, answer: { signed, anonymous }, due: "2999-12-31" } } });

  it("the letter shows the call; both ways open: the person chooses; anonymous goes as anonymous", async () => {
    const w = world([["l", k("letter"), "调查", "in", {}]], call("open"), roles, [{ id: "m1", name: "科室" }]);
    const { pages, actions } = registry(plugin);
    const v = await pages.letter.render(w.ctx("l"));
    checkView(v.view);
    expect(v.view.find((n: any) => n.id === "call").text).toContain(ZH["call.who.anyone"]);
    expect(v.view.find((n: any) => n.id === "response").fields.map((f: any) => f.name)).toContain("replyAs");
    await actions.reply(w.ctx("l", { draft: { "body.replyAs": "anonymous" } }), {});
    expect(w.written[0]).toMatchObject({ anonymous: true, route: { post: "m1" } });
    expect(w.res.get("l")!.body.repliedAs).toBe("anonymous");
    // Signed: nothing more said.
    const w2 = world([["l", k("letter"), "调查", "in", {}]], call("open"), roles, [{ id: "m1", name: "科室" }]);
    await actions.reply(w2.ctx("l"), {});
    expect(w2.written[0].anonymous).toBeUndefined();
    // Only anonymous taken: anonymous without asking; only signed: no choice shown.
    const w3 = world([["l", k("letter"), "调查", "in", {}]], call("open", false), roles, [{ id: "m1", name: "科室" }]);
    await actions.reply(w3.ctx("l"), {});
    expect(w3.written[0].anonymous).toBe(true);
    const w4 = world([["l", k("letter"), "调查", "in", {}]], call("no"), roles);
    expect((await pages.letter.render(w4.ctx("l"))).view.find((n: any) => n.id === "response").fields.map((f: any) => f.name)).not.toContain("replyAs");
  });

  it("one each: the ballot's state on the letter; the answer waits for the ballot and goes by itself; a ballot refused says why", async () => {
    const w = world([["l", k("letter"), "调查", "in", {}]], call("ballot"), roles, [{ id: "m1", name: "科室" }]);
    w.ballots.l = { state: "asked", needed: true };
    const { pages, actions } = registry(plugin);
    expect((await pages.letter.render(w.ctx("l"))).view.find((n: any) => n.id === "call").text).toContain(ZH["ballot.asked"]);
    w.host.letters.write = async () => ({ waiting: "ballot" });
    const r = await actions.reply(w.ctx("l"), {});
    expect(r.output.text).toBe(ZH["ballot.waiting"]);
    expect(w.res.get("l")!.body.repliedAt).toBeUndefined();
    w.ballots.l = { state: "refused", refused: "notInRange", needed: true };
    expect((await pages.letter.render(w.ctx("l"))).view.find((n: any) => n.id === "call").text).toContain(ZH["ballot.refused"].replace("{why}", ZH["ballot.why.notInRange"]));
    w.host.letters.write = async () => {
      throw Object.assign(new Error("invalid"), { params: { reason: "ballotRefused", why: "closed" } });
    };
    expect((await actions.reply(w.ctx("l"), {})).failed.message).toBe(ZH["reply.ballotRefused"].replace("{why}", ZH["ballot.why.closed"]));
  });
});

describe("the register: pushes and strangers (stage 6.5 §7.4, §8, D698–D701)", () => {
  const push = (extra: any = {}) => ({ dir: "in", subject: "居家办公调查", at: NOW, from: { name: "张三", fingerprint: "Z", known: "unchecked" }, to: [], tasks: [{ page: "p1", task: "answer" }], call: { for: { places: ["日本/东京"] }, who: { kind: "anyone" }, answer: { signed: true, anonymous: "open" } }, ...extra });
  const changed = (w: any, id: string) => registry(plugin).events["resource.changed"](w.ctx(null), { id, kind: k("letter"), change: "created" });

  it("a push through a mailbox goes by the register's strategy: not matching, it waits below with why, unnumbered and not to do", async () => {
    const strategy = { st: { match: () => ({ result: "no", why: "地区是东京，你在大阪" }) } };
    const w = world([["in", k("inbox"), "收文簿", null, { receipt: "auto", rules: [], strategy: "st", unmatchedDays: 30 }], ["a", k("letter"), "调查", "in"]], { a: push() }, strategy);
    const { pages, events, actions } = registry(plugin);
    // Before it is screened it is not numbered (the change can come before letter.received).
    await changed(w, "a");
    expect(entriesOf(w.res.get("in"))).toEqual([]);
    await events["letter.received"](w.ctx(null), { letter: "a", parent: "in" });
    expect(w.res.get("a")!.body.unmatched).toMatchObject({ result: "no", why: "地区是东京，你在大阪" });
    await changed(w, "a");
    expect(entriesOf(w.res.get("in"))).toEqual([]);
    const v = await pages.inbox.render(w.ctx("in"));
    checkView(v.view);
    expect(v.view.find((n: any) => n.id === "letters")).toBeUndefined();
    const un = v.view.find((n: any) => n.id === "unmatched");
    expect(un.rows).toEqual([["居家办公调查", "张三", "地区是东京，你在大阪"]]);
    expect(un.rowActions.map((a: any) => a.id)).toEqual(["unmatchedTake", "unmatchedBlock"]);
    expect((await actions.list(w.ctx(null), {})).data.tasks).toEqual([]);
    // “Take it”: numbered as usual, on the list of things to do.
    await pages.inbox.onEvent(w.ctx("in", { row: "a" }), "unmatchedTake");
    await changed(w, "a");
    expect(entriesOf(w.res.get("in")).map((e: any) => e.id)).toEqual(["a"]);
    expect((await actions.list(w.ctx(null), {})).data.tasks.map((t: any) => t.id)).toEqual(["in:a"]);
  });

  it("unsure shows a question mark; no strategy takes everything; a blocked sender is no; a subscription's push is not screened again", async () => {
    const { events } = registry(plugin);
    const w = world([["in", k("inbox"), "收文簿", null, { strategy: "st" }], ["a", k("letter"), "调查", "in"]], { a: push() }, { st: { match: () => ({ result: "unsure", why: "你没有填“年龄段”" }) } });
    await events["letter.received"](w.ctx(null), { letter: "a", parent: "in" });
    expect((await registry(plugin).pages.inbox.render(w.ctx("in"))).view.find((n: any) => n.id === "unmatched").rows[0][2]).toBe("? 你没有填“年龄段”");
    const all = world([["in", k("inbox"), "收文簿", null, {}], ["a", k("letter"), "调查", "in"]], { a: push() });
    await events["letter.received"](all.ctx(null), { letter: "a", parent: "in" });
    expect(all.res.get("a")!.body).toMatchObject({ screened: "yes" });
    const blocked = world([["in", k("inbox"), "收文簿", null, {}], ["a", k("letter"), "调查", "in"]], { a: push() });
    blocked.host.letters.contacts = async () => [{ id: "c9", name: "张三", fingerprint: "Z", checked: false, canEncrypt: true, blocked: true }];
    await events["letter.received"](blocked.ctx(null), { letter: "a", parent: "in" });
    expect(blocked.res.get("a")!.body.unmatched).toMatchObject({ result: "no", why: ZH["screen.blocked"] });
    const sub = world([["in", k("inbox"), "收文簿", null, { strategy: "st" }], ["a", k("letter"), "调查", "in"]], { a: push({ via: { plugin: "x", publisher: "P" } }) }, { st: { match: () => ({ result: "no", why: "" }) } });
    await events["letter.received"](sub.ctx(null), { letter: "a", parent: "in" });
    expect(sub.res.get("a")!.body.unmatched).toBeUndefined();
    // A subscription asks the same register before it fetches (`onedesk.screen/1`).
    const r = await registry(plugin).actions.screen(w.ctx(null), { call: {}, subject: "x", from: { fingerprint: "Z" } });
    expect(r.data).toEqual({ result: "unsure", why: "你没有填“年龄段”" });
    // §17: the matching plugin uninstalled — nothing implements the strategy any more: everything is taken.
    for (const err of [{ code: "invalid", params: { reason: "noImplementation" } }, { code: "invalid", params: { reason: "wrongInterface" } }, { code: "notFound", params: {} }]) {
      w.host.interfaces.call = async () => {
        throw err;
      };
      expect((await registry(plugin).actions.screen(w.ctx(null), { call: {}, subject: "x" })).data).toEqual({ result: "yes", why: ZH["screen.gone"] });
    }
    w.host.interfaces.call = async () => {
      throw { code: "pluginTimeout", params: {} };
    };
    expect((await registry(plugin).actions.screen(w.ctx(null), { call: {}, subject: "x" })).data.result).toBe("unsure");
  });

  it("unmatched ones older than the register's days go to the recycle bin; “Block” blocks the sender and drops it", async () => {
    const w = world([["in", k("inbox"), "收文簿", null, { unmatchedDays: 10 }], ["old", k("letter"), "旧", "in", { unmatched: { result: "no", why: "", at: NOW - 11 * 86400000 } }], ["a", k("letter"), "调查", "in"], ["b", k("letter"), "又一份", "in", { unmatched: { result: "no", why: "", at: NOW } }]], { a: { dir: "in", at: NOW, subject: "普通" }, b: push() });
    await registry(plugin).events["letter.received"](w.ctx(null), { letter: "a", parent: "in" });
    expect(w.deleted).toEqual(["old"]);
    await registry(plugin).pages.inbox.onEvent(w.ctx("in", { row: "b" }), "unmatchedBlock");
    expect(w.acted).toEqual([["block", "Z", true]]);
    expect(w.deleted).toEqual(["old", "b"]);
  });

  it("strangers' letters waiting: who (with the check code), what about; take, don't take, block", async () => {
    const w = world([["in", k("inbox"), "收文簿", null, {}]]);
    w.pending.push({ id: "p1", from: { name: "陈某", fingerprint: "C", org: "某公司", code: "123-456" }, subject: "合作意向", tasks: 1, at: NOW });
    const { pages } = registry(plugin);
    const v = await pages.inbox.render(w.ctx("in"));
    checkView(v.view);
    const t = v.view.find((n: any) => n.id === "pending");
    expect(t.rows[0].slice(0, 3)).toEqual(["陈某（某公司）", "123-456", "合作意向"]);
    expect(t.rowKeys).toEqual(["p1"]);
    expect(t.rowActions.map((a: any) => a.id)).toEqual(["pendingAccept", "pendingDecline", "pendingBlock"]);
    for (const e of ["pendingAccept", "pendingDecline", "pendingBlock"]) await pages.inbox.onEvent(w.ctx("in", { row: "p1" }), e);
    expect(w.acted).toEqual([["accept", "p1"], ["decline", "p1"], ["block", "C", true]]);
  });
});
