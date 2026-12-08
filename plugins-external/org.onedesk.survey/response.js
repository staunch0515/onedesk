// A response (答卷, stage 6.5 §10.2, §10.3). The one who answers fills their own, question by question, and hands it
// in (then it is locked, like a test handed in); a filed one on the sender's side is read-only: who, when, which
// original, whether it is late — and one switch, “leave out of the tally”.

import { answersMarkdown, answersOf, bodyNow, COMMENT_COLUMNS, day, emptyAnswer, rows, say, str, whoText } from "./common.js";
import { settingsOf, stateText, visible, responsesIn } from "./results.js";

/** The field for question `i` (bound to `body.a.<i>`). */
function fieldOf(ctx, q, i) {
  const base = { name: `a.${i}`, label: `${i + 1}. ${q.q}${q.required ? ` ${say(ctx, "form.required")}` : ""}`, bind: `body.a.${i}` };
  if (q.type === "single") return { ...base, kind: "enum", options: q.options.map((o, j) => ({ value: String(j), label: o })) };
  if (q.type === "multi") return { ...base, kind: "multi", options: q.options.map((o, j) => ({ value: String(j), label: o })) };
  if (q.type === "score") return { ...base, kind: "enum", options: Array.from({ length: q.scale }, (_, j) => ({ value: String(j + 1), label: String(j + 1) })) };
  if (q.type === "long") return { ...base, kind: "longtext" };
  if (q.type === "comments") return { ...base, kind: "rows", columns: COMMENT_COLUMNS.map((k) => ({ name: k, label: say(ctx, `col.${k}`), kind: "text" })) };
  return { ...base, kind: "text" };
}

const questionsIn = (body) => rows(body && body.questions);

export async function renderResponse(ctx) {
  const res = ctx.resource || {};
  const body = bodyNow(ctx);
  if (body.receivedAt) return renderFiled(ctx, res, body);
  const qs = questionsIn(body);
  if (body.status === "submitted") {
    const text = answersMarkdown(answersOf(qs, body));
    return { view: [{ type: "text", id: "handed", text: say(ctx, "response.handedAt", { at: day(body.submittedAt) }), tone: "muted" }, { type: "text", id: "answers", text, format: "markdown" }], readOnly: true, actions: ["again"] };
  }
  const view = [{ type: "form", id: "answers", layout: "stack", fields: qs.map((q, i) => fieldOf(ctx, q, i)) }];
  view.push({ type: "text", id: "hint", text: say(ctx, "response.hint"), tone: "muted" });
  return { view, actions: ["handIn", "save"] };
}

async function renderFiled(ctx, res, body) {
  const book = res.parentId ? await ctx.host.resources.get(res.parentId).catch(() => null) : null;
  const s = settingsOf(book);
  // Too few anonymous ones: not one by one (§10.4), only in the tally.
  if (book && body.from && body.from.anonymous) {
    const shown = visible(await responsesIn(ctx, book.id), s);
    if (shown.hidden) return { view: [{ type: "text", id: "hidden", text: say(ctx, "results.anonHidden", { n: shown.hidden, min: s.anonMin }), tone: "muted" }], readOnly: true, actions: [] };
  }
  const lines = [say(ctx, "response.from", { who: whoText(ctx, body.from), at: day(body.receivedAt), n: body.number })];
  lines.push(say(ctx, "response.state", { state: stateText(ctx, res, s) }));
  if (body.original) lines.push(say(ctx, "response.original", { digest: str(body.original).slice(0, 16) }));
  return {
    view: [
      { type: "text", id: "head", text: lines.join("\n\n"), tone: "muted" },
      { type: "form", id: "keep", layout: "stack", fields: [{ name: "excluded", label: say(ctx, "field.excluded"), kind: "boolean", bind: "body.excluded" }] },
      { type: "text", id: "answers", text: answersMarkdown(body.answers), format: "markdown" },
    ],
    actions: ["save"],
  };
}

export async function responseEvent(ctx, event) {
  const res = ctx.resource;
  if (event === "handIn") return handIn(ctx, res);
  if (event === "again") return again(ctx, res);
  throw new Error(`unknown event ${event}`);
}

/** Hands it in: every required question answered; then it is locked. */
async function handIn(ctx, res) {
  if (!res || !res.body || res.body.receivedAt) return { message: say(ctx, "message.nothing") };
  if (res.body.status === "submitted") return { message: say(ctx, "response.already") };
  const body = bodyNow(ctx);
  const qs = questionsIn(body);
  const answers = answersOf(qs, body);
  const missing = qs.map((q, i) => (q.required && emptyAnswer(answers[i]) ? i + 1 : 0)).filter(Boolean);
  if (missing.length) return { message: say(ctx, "response.missing", { list: missing.join("、") }) };
  const changes = { "body.status": "submitted", "body.submittedAt": Date.now(), "body.answers": answers };
  for (const [k, v] of Object.entries(body)) if (k.startsWith("a.")) changes[`body.${k}`] = v;
  await ctx.host.resources.update(res.id, changes);
  const draft = {};
  if (ctx.draft) for (const [k, v] of Object.entries(ctx.draft)) if (k.startsWith("body.a.")) draft[k] = v;
  return { changes: draft, message: say(ctx, "response.handedIn") };
}

/** “Change and hand in again”: a new response from this one's answers (the letter's reply takes the newest). */
async function again(ctx, res) {
  if (!res || !res.body || res.body.status !== "submitted") return { message: say(ctx, "message.nothing") };
  const b = res.body;
  const copy = { source: b.source, sourceName: b.sourceName, status: "doing", questions: b.questions, startedAt: Date.now() };
  for (const [k, v] of Object.entries(b)) if (k.startsWith("a.")) copy[k] = v;
  const r = await ctx.host.resources.create({ kind: "response", parent: res.parentId || undefined, name: str(res.name), body: copy });
  await ctx.host.ui.open(`resource:${r.id}`);
  return {};
}
