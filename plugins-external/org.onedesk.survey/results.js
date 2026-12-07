// The sender's side (stage 6.5 §10.3, §10.4): each answer that comes back is filed as a read-only response in the
// form's results book (made by itself for the first one); the tally and the comment digest are pages of that book,
// worked out again each time they are opened (nothing stored but the digest's handling, which the sender writes).

import { COMMENT_COLUMNS, day, questionsOf, readAnswers, rows, say, str, whoText } from "./common.js";

/** Below this many anonymous responses, they are not shown one by one (§10.4; the book's switch, default 3). */
export const ANON_MIN = 3;
export const DECISIONS = ["adopted", "partly", "rejected", "pending"];

const num = (v, d) => (Number.isFinite(Number(v)) && str(v) !== "" ? Number(v) : d);

/** The book's switches, made safe. */
export function settingsOf(book) {
  const b = (book && book.body) || {};
  return { lateCounts: b.lateCounts === true, anonMin: Math.max(0, Math.floor(num(b.anonMin, ANON_MIN))) };
}

/** The responses filed in a book, by their number. */
export async function responsesIn(ctx, bookId) {
  const all = (await ctx.host.resources.list({ kind: "response", parent: bookId })) || [];
  return all.filter((r) => r && r.body && r.body.receivedAt).sort((a, b) => num(a.body.number, 0) - num(b.body.number, 0));
}

/** Whether a response counts: not set aside by hand; not late unless the book says late ones count. */
export const counts = (r, s) => !!r && !(r.body && r.body.excluded) && (!(r.body && r.body.late) || s.lateCounts);

/** The form a book is for (its first form), and the questions to tally by. */
async function questionsFor(ctx, book, list) {
  const formId = str(book && book.body && book.body.form);
  const form = formId ? await ctx.host.resources.get(formId).catch(() => null) : null;
  const qs = form ? questionsOf(form.body) : [];
  if (qs.length) return qs.map((q) => ({ q: q.q, type: q.type, options: q.options, scale: q.scale }));
  // The form is gone (or this is someone else's computer): the questions as the first response has them.
  const first = list[0];
  return first ? readAnswers(first.body.answers).map((a) => ({ q: a.q, type: a.type, options: a.options, scale: a.scale })) : [];
}

/**
 * The tally (§10.4): one block per question — each option's count and share, a score's mean and spread, the texts —
 * and a head line of how many came back, counted, late, signed and anonymous, and ballots given.
 */
export async function tallyOf(ctx, book) {
  const s = settingsOf(book);
  const list = await responsesIn(ctx, book.id);
  const valid = list.filter((r) => counts(r, s));
  const qs = await questionsFor(ctx, book, list);
  const head = {
    all: list.length,
    valid: valid.length,
    late: list.filter((r) => r.body.late).length,
    excluded: list.filter((r) => r.body.excluded).length,
    signed: list.filter((r) => !(r.body.from && r.body.from.anonymous)).length,
    anonymous: list.filter((r) => r.body.from && r.body.from.anonymous).length,
  };
  const blocks = qs.map((q) => {
    const answers = valid.map((r) => readAnswers(r.body.answers).find((a) => a.q === q.q && a.type === q.type)).filter(Boolean);
    const b = { q: q.q, type: q.type, n: 0 };
    if (q.type === "single" || q.type === "multi") {
      const options = Array.isArray(q.options) ? q.options : [];
      const c = Object.fromEntries(options.map((o) => [o, 0]));
      for (const a of answers) for (const v of Array.isArray(a.value) ? a.value : [a.value]) if (str(v) && str(v) in c) c[str(v)] += 1;
      b.n = answers.filter((a) => (Array.isArray(a.value) ? a.value.length : str(a.value))).length;
      b.options = options.map((o) => ({ option: o, count: c[o], share: b.n ? c[o] / b.n : 0 }));
    } else if (q.type === "score") {
      const scale = num(q.scale, 5);
      const vals = answers.map((a) => num(a.value, NaN)).filter((v) => v >= 1 && v <= scale);
      b.n = vals.length;
      b.mean = vals.length ? vals.reduce((x, y) => x + y, 0) / vals.length : 0;
      b.spread = Array.from({ length: scale }, (_, i) => ({ score: i + 1, count: vals.filter((v) => v === i + 1).length }));
    } else if (q.type === "comments") {
      b.rows = answers.flatMap((a) => rows(a.rows));
      b.n = answers.filter((a) => rows(a.rows).length).length;
    } else {
      b.texts = answers.map((a) => str(a.value)).filter((t) => t.trim());
      b.n = b.texts.length;
    }
    return b;
  });
  return { head, blocks, list, s };
}

const pct = (x) => `${Math.round(x * 1000) / 10}%`;

export async function renderTally(ctx) {
  const tally = ctx.resource;
  const book = tally && tally.parentId ? await ctx.host.resources.get(tally.parentId).catch(() => null) : null;
  if (!book || !String(book.kind).endsWith(":results")) return { view: [{ type: "text", id: "alone", text: say(ctx, "tally.alone"), tone: "muted" }] };
  const t = await tallyOf(ctx, book);
  const parts = [say(ctx, "tally.head", t.head)];
  if (t.head.late) parts.push(say(ctx, t.s.lateCounts ? "tally.lateIn" : "tally.lateOut", { n: t.head.late }));
  if (t.head.excluded) parts.push(say(ctx, "tally.excluded", { n: t.head.excluded }));
  const issued = await ballotsOf(ctx, book);
  if (issued !== null) parts.push(say(ctx, "tally.ballots", { n: issued }));
  const view = [{ type: "text", id: "head", text: parts.join("　"), format: "markdown" }];
  t.blocks.forEach((b, i) => {
    view.push({ type: "text", id: `q${i}`, text: `### ${i + 1}. ${b.q}\n\n${say(ctx, "tally.answered", { n: b.n })}`, format: "markdown" });
    if (b.options) view.push({ type: "table", id: `t${i}`, columns: [{ key: "option", label: say(ctx, "col.option") }, { key: "count", label: say(ctx, "col.count"), numeric: true }, { key: "share", label: say(ctx, "col.share"), numeric: true }], rows: b.options.map((o) => [o.option, o.count, pct(o.share)]) });
    else if (b.spread) {
      // No mean of nothing: with no score given, the table of zeros says it.
      if (b.n > 0) view.push({ type: "text", id: `m${i}`, text: say(ctx, "tally.mean", { mean: Math.round(b.mean * 100) / 100 }) });
      view.push({ type: "table", id: `t${i}`, columns: [{ key: "score", label: say(ctx, "col.score"), numeric: true }, { key: "count", label: say(ctx, "col.count"), numeric: true }], rows: b.spread.map((x) => [x.score, x.count]) });
    } else if (b.rows) view.push({ type: "text", id: `c${i}`, text: say(ctx, "tally.comments", { n: b.rows.length }), tone: "muted" });
    else if (b.texts.length) view.push({ type: "text", id: `x${i}`, text: b.texts.map((x) => `- ${x.replace(/\n+/g, " ")}`).join("\n"), format: "markdown" });
  });
  return { view };
}

/** How many ballots the call gave (only a call taking one answer each, §10.4), or null. */
async function ballotsOf(ctx, book) {
  const sent = str(book.body && book.body.sent);
  if (!sent) return null;
  const info = await ctx.host.letters.info(sent).catch(() => null);
  return info && info.ballots && typeof info.ballots.issued === "number" ? info.ballots.issued : null;
}

/**
 * The comment digest (§10.4): each row of every comment-table answer counted, sorted by where it is about; handling
 * and its note are the sender's to write (`handling: { <key>: { decision, note } }`).
 */
export async function digestOf(ctx, book) {
  const s = settingsOf(book);
  const list = (await responsesIn(ctx, book.id)).filter((r) => counts(r, s));
  const out = [];
  for (const r of list)
    for (const a of readAnswers(r.body.answers))
      if (a.type === "comments") rows(a.rows).forEach((row, i) => out.push({ key: `${r.id}.${i}`, number: num(r.body.number, 0), who: r.body.from, ...Object.fromEntries(COMMENT_COLUMNS.map((k) => [k, str(row[k])])) }));
  const coll = typeof Intl !== "undefined" && Intl.Collator ? new Intl.Collator(ctx.locale || "en", { numeric: true }) : null;
  out.sort((x, y) => (coll ? coll.compare(x.where, y.where) : x.where < y.where ? -1 : x.where > y.where ? 1 : 0) || x.number - y.number);
  return out;
}

export async function renderDigest(ctx) {
  const d = ctx.resource;
  const book = d && d.parentId ? await ctx.host.resources.get(d.parentId).catch(() => null) : null;
  if (!book || !String(book.kind).endsWith(":results")) return { view: [{ type: "text", id: "alone", text: say(ctx, "tally.alone"), tone: "muted" }] };
  const items = await digestOf(ctx, book);
  const handling = (d.body && d.body.handling) || {};
  const view = [
    { type: "form", id: "note", layout: "stack", fields: [{ name: "note", label: say(ctx, "field.handlingNote"), kind: "text", param: true, hint: say(ctx, "field.handlingNote.hint") }] },
    { type: "text", id: "head", text: say(ctx, "digest.head", { n: items.length }), tone: "muted" },
  ];
  if (items.length)
    view.push({
      type: "table",
      id: "digest",
      columns: ["where", "text", "comment", "reason", "who", "decision", "note"].map((k) => ({ key: k, label: say(ctx, `col.${k}`) })),
      rows: items.map((x) => {
        const h = handling[x.key] || {};
        return [x.where, x.text, x.comment, x.reason, whoText(ctx, x.who), DECISIONS.includes(h.decision) ? say(ctx, `decision.${h.decision}`) : say(ctx, "decision.pending"), str(h.note)];
      }),
      rowKeys: items.map((x) => x.key),
      rowActions: DECISIONS.map((k) => ({ id: k, label: ctx.t(`decision.${k}`) })),
    });
  return { view };
}

/** A row's handling: the decision picked, and the note typed above (only these two can be written, §10.4). */
export async function digestEvent(ctx, event) {
  if (!DECISIONS.includes(event)) throw new Error(`unknown event ${event}`);
  const d = ctx.resource;
  const key = str(ctx.row);
  if (!key) return { message: say(ctx, "message.nothing") };
  const handling = { ...((d.body && d.body.handling) || {}) };
  const note = str(ctx.params && ctx.params.note).trim();
  handling[key] = { decision: event, note: note || str(handling[key] && handling[key].note) };
  await ctx.host.resources.update(d.id, { "body.handling": handling });
  return { params: { note: "" } };
}

/** The results book's page: its switches, and the responses in it (anonymous ones not one by one below the minimum). */
export async function renderResults(ctx) {
  const book = ctx.resource || {};
  const view = [
    {
      type: "form",
      id: "settings",
      layout: "stack",
      fields: [
        { name: "lateCounts", label: say(ctx, "field.lateCounts"), kind: "boolean", bind: "body.lateCounts" },
        { name: "anonMin", label: say(ctx, "field.anonMin"), kind: "number", bind: "body.anonMin", hint: say(ctx, "field.anonMin.hint") },
      ],
    },
  ];
  if (!book.id) return { view };
  const s = settingsOf(book);
  const list = await responsesIn(ctx, book.id);
  const shown = visible(list, s);
  view.push({ type: "text", id: "count", text: say(ctx, "results.count", { n: list.length }), tone: "muted" });
  if (shown.hidden) view.push({ type: "text", id: "hidden", text: say(ctx, "results.anonHidden", { n: shown.hidden, min: s.anonMin }), tone: "muted" });
  if (shown.list.length)
    view.push({
      type: "table",
      id: "responses",
      columns: [{ key: "n", label: say(ctx, "col.number"), numeric: true }, { key: "who", label: say(ctx, "col.who") }, { key: "at", label: say(ctx, "col.at") }, { key: "state", label: say(ctx, "col.state") }],
      rows: shown.list.map((r) => [num(r.body.number, 0), whoText(ctx, r.body.from), day(r.body.receivedAt), stateText(ctx, r, s)]),
      rowKeys: shown.list.map((r) => r.id),
      rowTargets: shown.list.map((r) => `resource:${r.id}`),
    });
  return { view };
}

/** Which responses are shown one by one: all, unless there are fewer anonymous ones than the minimum. */
export function visible(list, s) {
  const anon = list.filter((r) => r.body.from && r.body.from.anonymous);
  if (anon.length === 0 || anon.length >= s.anonMin) return { list, hidden: 0 };
  return { list: list.filter((r) => !(r.body.from && r.body.from.anonymous)), hidden: anon.length };
}

export function stateText(ctx, r, s) {
  const out = [];
  if (r.body.excluded) out.push(say(ctx, "state.excluded"));
  if (r.body.late) out.push(say(ctx, s.lateCounts ? "state.lateIn" : "state.late"));
  if (r.body.changed) out.push(say(ctx, "state.changed"));
  return out.join("、") || say(ctx, "state.valid");
}

/* ------------------------------------------------------------------ filing what comes back */

const short = (kind) => String(kind || "").split(":").pop();

/** The book a form's answers go into: the one it names, else one made now (“《name》results”, a tally inside). */
export async function bookFor(ctx, form, sent) {
  const named = str(form.body && form.body.results);
  if (named) {
    const b = await ctx.host.resources.get(named).catch(() => null);
    if (b && short(b.kind) === "results" && !b.deleted) return b;
  }
  const book = await ctx.host.resources.create({ kind: "results", name: say(ctx, "results.name", { name: str(form.name) }), body: { form: form.id, sent: str(sent), lateCounts: false, anonMin: ANON_MIN } });
  await ctx.host.resources.create({ kind: "tally", parent: book.id, name: say(ctx, "kind.tally"), body: {} });
  if (questionsOf(form.body).some((q) => q.type === "comments")) await ctx.host.resources.create({ kind: "digest", parent: book.id, name: say(ctx, "kind.digest"), body: { handling: {} } });
  await ctx.host.resources.update(form.id, { "body.results": book.id });
  return book;
}

/** Whether the answers were given to questions other than the form's now (it changed after it went out). */
function changedSince(form, answers) {
  const now = questionsOf(form.body).map((q) => `${q.type}|${q.q}`).join("\n");
  const then = answers.map((a) => `${a.type}|${a.q}`).join("\n");
  return now !== then;
}

/**
 * `letter.reply` for a form (§10.3): filed as a response in the results book — the questions as they were and the
 * answers, who (a name, or anonymous with its ballot), the original's digest, and whether it was late. The same person
 * signing again replaces their earlier one (it stays in its history), keeping its number.
 */
export async function onLetterReply(ctx, e) {
  if (!e || !e.page || e.task !== "fill" || !e.data || typeof e.data !== "object") return;
  const form = await ctx.host.resources.get(e.page).catch(() => null);
  if (!form || short(form.kind) !== "form") return;
  const answers = readAnswers(e.data.answers);
  const info = e.letter ? await ctx.host.letters.info(e.letter).catch(() => null) : null;
  const due = str((info && info.call && info.call.due) || (info && info.due));
  const now = Date.now();
  const book = await bookFor(ctx, form, e.letter);
  const from = e.from && e.from.anonymous ? { anonymous: true, ...(e.from.ballot ? { ballot: str(e.from.ballot) } : {}) } : { name: str(e.from && e.from.name), fingerprint: str(e.from && e.from.fingerprint) };
  const body = {
    form: form.id,
    letter: str((info && info.letter) || e.letter),
    sent: str(e.letter),
    from,
    original: str(e.original),
    receivedAt: now,
    late: !!due && day(now) > due,
    changed: changedSince(form, answers),
    answers,
  };
  const list = await responsesIn(ctx, book.id);
  const same = !from.anonymous && from.fingerprint ? list.find((r) => r.body.from && !r.body.from.anonymous && r.body.from.fingerprint === from.fingerprint && r.body.sent === body.sent) : null;
  if (same) {
    const changes = {};
    for (const [k, v] of Object.entries(body)) changes[`body.${k}`] = v;
    await ctx.host.resources.update(same.id, changes);
    return;
  }
  const number = list.reduce((m, r) => Math.max(m, num(r.body.number, 0)), 0) + 1;
  await ctx.host.resources.create({ kind: "response", parent: book.id, name: say(ctx, "response.filedName", { n: number }), body: { ...body, number } });
}

