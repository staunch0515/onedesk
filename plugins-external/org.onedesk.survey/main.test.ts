import { readFileSync, readdirSync } from "node:fs";
import { describe, expect, it } from "vitest";
// @ts-ignore plain JS modules, no types
import plugin from "./main.js";
// @ts-ignore
import { answersMarkdown, answersOf, questionsOf } from "./common.js";
// @ts-ignore
import { tallyOf, digestOf } from "./results.js";
import { checkView, onlyKeys, RENDER_KEYS, registry } from "../../plugins/_testing/view-check";

const manifest = JSON.parse(readFileSync(new URL("./manifest.json", import.meta.url), "utf8"));
const locale = (f: string) => JSON.parse(readFileSync(new URL(`./locales/${f}.json`, import.meta.url), "utf8")) as Record<string, string>;
const EN = locale("en-US");
const ZH = locale("zh-CN");
const t = (key: string) => ({ "en-US": EN[key] ?? key, "zh-CN": ZH[key] ?? key });
const S = "org.onedesk.survey";
const k = (s: string) => `${S}:${s}`;
const say = (key: string, vars: Record<string, unknown> = {}) => Object.entries(vars).reduce((s, [a, b]) => s.split(`{${a}}`).join(String(b)), EN[key] ?? key);

type Res = { id: string; kind: string; name: string; parentId: string | null; body: Record<string, any>; createdAt: number; copy?: unknown };

/** A workspace: resources, what the kernel knows of sent letters, and pages opened. */
function world(spec: Array<[string, string, string, string | null, Record<string, any>?, Record<string, any>?]>, letters: Record<string, any> = {}) {
  const res = new Map<string, Res>();
  let clock = 0;
  let next = 0;
  for (const [id, kind, name, parent, body, extra] of spec) res.set(id, { id, kind, name, parentId: parent, body: body ?? {}, createdAt: ++clock, ...(extra ?? {}) });
  const opened: string[] = [];
  const kindOf = (x: string) => (x.includes(":") ? x : k(x));
  const host = {
    resources: {
      async get(id: string) {
        return res.get(id) ?? null;
      },
      async list(o: { kind: string; parent?: string }) {
        return [...res.values()].filter((r) => r.kind === kindOf(o.kind) && (o.parent === undefined || r.parentId === o.parent));
      },
      async create(o: { kind: string; parent?: string; name: string; body: Record<string, any> }) {
        const id = `n${++next}`;
        res.set(id, { id, kind: kindOf(o.kind), name: o.name, parentId: o.parent ?? null, body: JSON.parse(JSON.stringify(o.body ?? {})), createdAt: ++clock });
        return { id };
      },
      async update(id: string, changes: Record<string, any>) {
        const r = res.get(id)!;
        for (const [key, v] of Object.entries(changes)) {
          if (key.startsWith("body.")) r.body[key.slice(5)] = v;
          else (r as any)[key] = v;
        }
      },
    },
    letters: {
      async info(id: string) {
        return letters[id] ?? null;
      },
    },
    ui: {
      async open(target: string) {
        opened.push(target);
      },
    },
  };
  const ctx = (id: string | null, extra: Record<string, any> = {}) => ({ t, locale: "en-US", host, params: {}, resource: id ? res.get(id) : null, ...extra });
  return { res, ctx, opened, host };
}

const QUESTIONS = [
  { q: "Days at home each week?", type: "single", options: "0, 1-2, 3-4, 5", required: true },
  { q: "What helps?", type: "multi", options: "Quiet\nScreen\nChair", required: false },
  { q: "How satisfied?", type: "score", options: "5", required: true },
  { q: "Anything else?", type: "long", options: "", required: false },
];
const { pages, actions, events } = registry(plugin);

describe("the manifest", () => {
  it("five kinds; a form plays a role in letters, the results book in books; three languages with every key used", () => {
    expect(manifest.contributes.kinds.map((x: any) => x.id)).toEqual(["form", "response", "results", "tally", "digest"]);
    expect(manifest.implements["onedesk.letter/1"]).toEqual({ actions: ["tasks", "todo", "reply", "keep"], kind: "form" });
    expect(manifest.implements["onedesk.book/1"].kind).toBe("results");
    expect(manifest.contributes.events).toEqual(["letter.reply"]);
    expect(Object.keys(pages).sort()).toEqual(["digest", "form", "response", "results", "tally"]);
    const en = Object.keys(EN).sort();
    expect(Object.keys(ZH).sort()).toEqual(en);
    expect(Object.keys(locale("ja-JP")).sort()).toEqual(en);
    const dir = new URL(".", import.meta.url);
    for (const f of readdirSync(dir).filter((f) => f.endsWith(".js"))) {
      const src = readFileSync(new URL(f, dir), "utf8");
      for (const m of src.matchAll(/(?:say\(ctx, |ctx\.t\()"([a-zA-Z.]+)"/g)) expect(en, `${f}: ${m[1]}`).toContain(m[1]);
    }
    for (const s of JSON.stringify(manifest).matchAll(/"(?:label|newName|name|description)": "([a-z]+\.[A-Za-z.]+)"/g)) expect(en).toContain(s[1]);
  });
});

describe("the form and filling it in (§10.1, §10.2)", () => {
  it("its page: introduction, questions, where answers are bound; an empty one can become the comment form", async () => {
    const w = world([["f", k("form"), "Working from home", null, { intro: "", questions: [] }]]);
    const v = await pages.form.render(w.ctx("f"));
    expect(checkView(v.view)).toEqual([]);
    expect(onlyKeys(v, RENDER_KEYS)).toEqual([]);
    expect(v.view[0].fields.map((f: any) => f.name)).toEqual(["intro", "questions", "results"]);
    expect(v.actions).toEqual(["feedbackShape", "fill", "save"]);
    const e = await pages.form.onEvent(w.ctx("f"), "feedbackShape");
    expect(questionsOf({ questions: e.changes["body.questions"] })).toEqual([{ q: EN["feedback.q"], type: "comments", required: true }]);
    const full = world([["f", k("form"), "Working from home", null, { questions: QUESTIONS }]]);
    const p = await pages.form.render(full.ctx("f"));
    expect(p.actions).toEqual(["fill", "save"]);
    expect(p.view.find((n: any) => n.id === "preview").text).toContain("- 1-2");
  });

  it("a copy that came in a letter is read-only; “Fill in” makes one response below the letter and opens it", async () => {
    const w = world([["L", "org.onedesk.inbox:letter", "Survey", null, {}], ["f", k("form"), "Working from home", "L", { questions: QUESTIONS }, { copy: { root: "x" } }]]);
    const v = await pages.form.render(w.ctx("f"));
    expect(v.readOnly).toBe(true);
    expect(v.actions).toEqual(["fill"]);
    await pages.form.onEvent(w.ctx("f"), "fill");
    const made = [...w.res.values()].find((r) => r.kind === k("response"))!;
    expect(made.parentId).toBe("L");
    expect(made.body).toMatchObject({ source: "f", status: "doing" });
    expect(made.body.questions.map((q: any) => q.type)).toEqual(["single", "multi", "score", "long"]);
    expect(w.opened).toEqual([`resource:${made.id}`]);
    // Again: the same one, not another.
    await pages.form.onEvent(w.ctx("f"), "fill");
    expect([...w.res.values()].filter((r) => r.kind === k("response"))).toHaveLength(1);
  });

  it("a response: a field per question; required ones before it is handed in; then locked, and what the letter sends back", async () => {
    const w = world([["f", k("form"), "WFH", null, { questions: QUESTIONS }, { copy: {} }], ["r", k("response"), "WFH: response 1", null, { source: "f", status: "doing", questions: questionsOf({ questions: QUESTIONS }) }]]);
    const v = await pages.response.render(w.ctx("r"));
    expect(checkView(v.view)).toEqual([]);
    expect(v.view[0].fields.map((f: any) => f.kind)).toEqual(["enum", "multi", "enum", "longtext"]);
    expect(v.view[0].fields[2].options.map((o: any) => o.value)).toEqual(["1", "2", "3", "4", "5"]);
    expect((await pages.response.onEvent(w.ctx("r", { draft: { "body.a.0": "1" } }), "handIn")).message).toBe(say("response.missing", { list: "3" }));
    // Nothing handed in yet: to do.
    expect((await actions.todo(w.ctx("f"), {})).data.state).toBe("todo");
    await pages.response.onEvent(w.ctx("r", { draft: { "body.a.0": "1", "body.a.1": "0,2", "body.a.2": "4" } }), "handIn");
    const r = w.res.get("r")!;
    expect(r.body.status).toBe("submitted");
    expect(r.body.answers).toEqual([
      { q: "Days at home each week?", type: "single", options: ["0", "1-2", "3-4", "5"], value: "1-2" },
      { q: "What helps?", type: "multi", options: ["Quiet", "Screen", "Chair"], value: ["Quiet", "Chair"] },
      { q: "How satisfied?", type: "score", scale: 5, value: 4 },
      { q: "Anything else?", type: "long", value: "" },
    ]);
    const locked = await pages.response.render(w.ctx("r"));
    expect(locked.readOnly).toBe(true);
    expect(locked.actions).toEqual(["again"]);
    expect((await actions.tasks(w.ctx("f"), {})).data.tasks).toEqual([{ task: "fill", label: EN["letter.task.fill"] }]);
    expect((await actions.todo(w.ctx("f"), {})).data.state).toBe("done");
    const reply = (await actions.reply(w.ctx("f"), { task: "fill" })).data;
    expect(reply.data.answers).toEqual(r.body.answers);
  });
});

describe("the results book (§10.3, §10.4)", () => {
  const form = () => world([["f", k("form"), "WFH", null, { questions: QUESTIONS }]], { S1: { dir: "out", call: { due: "2026-12-31" }, ballots: { issued: 5, used: 2 } } });
  const answers = (single: string, multi: string, score: string) => answersOf(questionsOf({ questions: QUESTIONS }), { "a.0": single, "a.1": multi, "a.2": score });
  const reply = (w: any, from: any, a: any, original = "d1") => events["letter.reply"](w.ctx(null), { letter: "S1", page: "f", task: "fill", data: { answers: a }, summary: "", from, original });
  const books = (w: any) => [...w.res.values()].filter((r: Res) => r.kind === k("results"));
  const filed = (w: any) => [...w.res.values()].filter((r: Res) => r.kind === k("response")).sort((a: Res, b: Res) => a.body.number - b.body.number);

  it("the first answer makes “WFH: results” with its tally; each one filed with who, which original, a number for good", async () => {
    const w = form();
    await reply(w, { name: "Li", fingerprint: "FL", known: "checked" }, answers("1", "0", "4"));
    await reply(w, { anonymous: true, ballot: "a3f9" }, answers("2", "0,1", "5"), "d2");
    const [book] = books(w);
    expect(book.name).toBe(say("results.name", { name: "WFH" }));
    expect(w.res.get("f")!.body.results).toBe(book.id);
    expect([...w.res.values()].filter((r: Res) => r.parentId === book.id).map((r: Res) => r.kind.split(":")[1]).sort()).toEqual(["response", "response", "tally"]);
    const [a, b] = filed(w);
    expect(a.body).toMatchObject({ number: 1, from: { name: "Li", fingerprint: "FL" }, original: "d1", late: false, changed: false });
    expect(b.body).toMatchObject({ number: 2, from: { anonymous: true, ballot: "a3f9" }, original: "d2" });
    // The same person signing again replaces theirs; its number stays.
    await reply(w, { name: "Li", fingerprint: "FL", known: "checked" }, answers("2", "2", "2"), "d3");
    expect(filed(w)).toHaveLength(2);
    expect(filed(w)[0].body).toMatchObject({ number: 1, original: "d3" });
    // Readable without this plugin (原-33): the question, then the answer.
    expect(answersMarkdown(filed(w)[0].body.answers)).toContain("**Days at home each week?**\n\n3-4");
  });

  it("the tally's numbers are the responses counted again; late ones are out unless the book counts them", async () => {
    const w = form();
    const given = [["1", "0", "4"], ["1", "0,1", "5"], ["3", "2", "3"], ["0", "", "4"]];
    let i = 0;
    for (const g of given) await reply(w, { name: `P${i}`, fingerprint: `F${i++}` }, answers(g[0]!, g[1]!, g[2]!));
    const [book] = books(w);
    // One came after the due day.
    filed(w)[3].body.late = true;
    let tally = await tallyOf(w.ctx(null), book);
    expect(tally.head).toMatchObject({ all: 4, valid: 3, late: 1, signed: 4, anonymous: 0 });
    // Counted again by hand from the three counted.
    expect(tally.blocks[0].options.map((o: any) => o.count)).toEqual([0, 2, 0, 1]);
    expect(tally.blocks[1].options.map((o: any) => o.count)).toEqual([2, 1, 1]);
    expect(tally.blocks[2].mean).toBeCloseTo(4);
    expect(tally.blocks[2].spread.map((x: any) => x.count)).toEqual([0, 0, 1, 1, 1]);
    book.body.lateCounts = true;
    tally = await tallyOf(w.ctx(null), book);
    expect(tally.head.valid).toBe(4);
    expect(tally.blocks[0].options.map((o: any) => o.count)).toEqual([1, 2, 0, 1]);
    // The page: the head line with ballots given (a call taking one answer each).
    const page = await pages.tally.render(w.ctx([...w.res.values()].find((r: Res) => r.kind === k("tally"))!.id));
    expect(checkView(page.view)).toEqual([]);
    expect(page.view[0].text).toContain(say("tally.ballots", { n: 5 }));
  });

  it("an answer after the due day is marked late; fewer anonymous ones than the minimum are not shown one by one", async () => {
    const w = world([["f", k("form"), "WFH", null, { questions: QUESTIONS }]], { S1: { dir: "out", call: { due: "2001-01-01" } } });
    await reply(w, { anonymous: true }, answers("1", "0", "4"));
    await reply(w, { anonymous: true, ballot: "b1" }, answers("2", "1", "3"));
    const [book] = books(w);
    expect(filed(w).every((r: Res) => r.body.late)).toBe(true);
    const v = await pages.results.render(w.ctx(book.id));
    expect(checkView(v.view)).toEqual([]);
    expect(v.view.find((n: any) => n.id === "hidden").text).toBe(say("results.anonHidden", { n: 2, min: 3 }));
    expect(v.view.find((n: any) => n.id === "responses")).toBeUndefined();
    const one = await pages.response.render(w.ctx(filed(w)[0].id));
    expect(one.view.map((n: any) => n.id)).toEqual(["hidden"]);
    book.body.anonMin = 0;
    const all = await pages.results.render(w.ctx(book.id));
    expect(all.view.find((n: any) => n.id === "responses").rows.map((r: any) => r[1])).toEqual([EN["who.anonymous"], say("who.anonymousBallot", { ballot: "b1" })]);
    expect((await pages.response.render(w.ctx(filed(w)[0].id))).view.map((n: any) => n.id)).toEqual(["head", "keep", "answers"]);
  });

  it("answers to a form changed after it went out are marked so, and still filed", async () => {
    const w = form();
    await reply(w, { name: "Li", fingerprint: "FL" }, [{ q: "Old question", type: "short", value: "x" }]);
    expect(filed(w)[0].body.changed).toBe(true);
  });
});

describe("the comment form and its digest (§10.4, §10.9 second)", () => {
  it("two people, two comments each: four rows by where; the sender writes a handling and a note", async () => {
    const w = world([["f", k("form"), "Draft rules", null, { questions: [{ q: "Comments", type: "comments", required: true }] }]], { S1: { dir: "out", call: {} } });
    const qs = questionsOf(w.res.get("f")!.body);
    const rowsA = [{ where: "Art. 3", text: "a", comment: "too strict", reason: "r1" }, { where: "Art. 1", text: "b", comment: "unclear", reason: "r2" }];
    const rowsB = [{ where: "Art. 10", text: "c", comment: "add", reason: "r3" }, { where: "Art. 3", text: "a", comment: "agree", reason: "" }];
    await events["letter.reply"](w.ctx(null), { letter: "S1", page: "f", task: "fill", data: { answers: answersOf(qs, { "a.0": rowsA }) }, from: { name: "A", fingerprint: "FA" }, original: "o1" });
    await events["letter.reply"](w.ctx(null), { letter: "S1", page: "f", task: "fill", data: { answers: answersOf(qs, { "a.0": rowsB }) }, from: { anonymous: true }, original: "o2" });
    const digest = [...w.res.values()].find((r: Res) => r.kind === k("digest"))!;
    const book = w.res.get(digest.parentId!)!;
    const items = await digestOf(w.ctx(null), book);
    expect(items.map((x: any) => `${x.where}/${x.comment}`)).toEqual(["Art. 1/unclear", "Art. 3/too strict", "Art. 3/agree", "Art. 10/add"]);
    const v = await pages.digest.render(w.ctx(digest.id));
    expect(checkView(v.view)).toEqual([]);
    const table = v.view.find((n: any) => n.id === "digest");
    expect(table.rows).toHaveLength(4);
    expect(table.rows[2][4]).toBe(EN["who.anonymous"]);
    await pages.digest.onEvent(w.ctx(digest.id, { row: table.rowKeys[0], params: { note: "Reworded" } }), "adopted");
    const after = (await pages.digest.render(w.ctx(digest.id))).view.find((n: any) => n.id === "digest");
    expect(after.rows[0].slice(5)).toEqual([EN["decision.adopted"], "Reworded"]);
    expect(after.rows[1][5]).toBe(EN["decision.pending"]);
  });
});
