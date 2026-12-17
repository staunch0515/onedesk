// A letter received (来件, docs/redesign/book.md §35.5): who sent it (signed, checked or not), what about, by when; the
// pages attached (read only) and what is asked of each, with whether it is done (each page's role says); a general
// response (read, agree or not, a comment); "Reply…" writes the signed reply file with what each page's role gives back.

import { bodyNow, day, failed, folderOf, freePath, mailboxesOf, mailboxFor, overdue, replyOf, safeName, say, sealedNotes, str, todoOf, viaField, whoText } from "./common.js";
import { KEEP, keptByPage, keptView, onlyKeep, PLACES, reversals } from "./keep.js";
import { sourceText, withFiled } from "./voucher.js";
import { numberOf } from "./numbers.js";
import { callText } from "./call.js";

/** A page's name as the letter knows it (a page filed elsewhere is no longer below the letter). */
const pageName = (info, id) => {
  const p = (Array.isArray(info && info.pages) ? info.pages : []).find((x) => x && x.id === id);
  return p && typeof p.name === "string" ? p.name : "";
};

export async function renderLetter(ctx) {
  const res = ctx.resource || {};
  const info = res.id ? await withFiled(ctx, await ctx.host.letters.info(res.id)) : null;
  if (!info || info.dir !== "in") return { view: [{ type: "text", id: "none", text: say(ctx, "letter.notReceived"), tone: "muted" }] };
  const body = bodyNow(ctx);
  // A filing (§8.3): nobody signed it; where it came from, as it is.
  const from = info.source ? `**${say(ctx, "voucher.unsigned")}** · ${sourceText(ctx, info.source, info.originals)}` : say(ctx, "letter.from", { who: whoText(ctx, info.from) });
  // Its 收文号, as the register that holds it numbers it (书-29).
  const no = await numberOf(ctx, res);
  const head = [`**${str(info.subject)}**`, from, say(ctx, "letter.receivedAt", { at: day(info.at) })];
  if (no) head.splice(1, 0, say(ctx, "letter.inNo", { no }));
  if (info.due) head.push(say(ctx, overdue(info.due, Date.now()) && !body.repliedAt ? "letter.overdue" : "letter.due", { due: info.due }));
  if (info.comment) head.push(str(info.comment));
  if (body.repliedAt) head.push(say(ctx, "letter.repliedAt", { at: day(body.repliedAt) }));
  // Stage 6 §7: filed where, receipt said or asked.
  if (body.filedTo) head.push(say(ctx, body.filedBy === "rule" ? "keep.filedByRule" : "keep.filedTo", { where: str(body.filedTo) }));
  if (body.receiptAt) head.push(say(ctx, "receipt.saidAt", { at: day(body.receiptAt) }));
  else if (info.receipt) head.push(say(ctx, "receipt.asked"));
  // One paragraph each.
  const view = [{ type: "text", id: "head", text: head.join("\n\n"), format: "markdown" }];
  // Stage 6.5: a call — whom it is for, who may answer and how; a push that did not match says why.
  if (info.call) view.push(...(await callView(ctx, res, info, body)));
  // Stage 6 §11.3: a step of a routing — which, and what those before said, each checked against their signature.
  view.push(...chainView(ctx, info));
  // What is asked of each page, and whether it is done.
  const tasks = Array.isArray(info.tasks) ? info.tasks : [];
  // The pages' names (any plugin's: the subtree of the letter lists them).
  const names = new Map();
  try {
    for (const n of (await ctx.host.resources.tree(res.id, { limit: 2000 })).nodes) names.set(n.id, n.name);
  } catch {
    // Not readable: ids stand in.
  }
  const table = [];
  const targets = [];
  for (const t of tasks) {
    const name = names.get(t.page) || pageName(info, t.page) || t.page;
    if (t.task === KEEP) {
      table.push([name, str(t.label) || say(ctx, "voucher.keep"), say(ctx, "todo.kept")]);
      targets.push(`resource:${t.page}`);
      continue;
    }
    const s = await todoOf(ctx, t.page, t.task);
    table.push([name, str(t.label || t.task), s.state === "done" ? say(ctx, "todo.done", { what: str(s.summary) }) : say(ctx, "todo.todo")]);
    targets.push(`resource:${t.page}`);
  }
  view.push({ type: "text", id: "tasksTitle", text: `**${say(ctx, "letter.tasks")}**`, format: "markdown" });
  view.push({ type: "table", id: "tasks", columns: [{ key: "page", label: say(ctx, "col.page") }, { key: "task", label: say(ctx, "col.task") }, { key: "state", label: say(ctx, "col.state") }], rows: table, rowTargets: targets });
  // The slips to keep: what each is, the issuer's stamp, reversals among what this register holds.
  view.push(...keptView(ctx, info, await linksFor(ctx, res, info)));
  view.push({ type: "form", id: "file", layout: "stack", fields: [{ name: "fileTo", label: say(ctx, "field.fileTo"), kind: "ref", kinds: PLACES, bind: "body.fileTo" }] });
  // "Say it arrived" only while the sender asked for it and it has not been said (D593).
  const actions = ["reply", "file", ...(info.receipt && !body.receiptAt ? ["receipt"] : []), "save"];
  if (onlyKeep(info)) return { view, actions };
  view.push({
    type: "form",
    id: "response",
    layout: "stack",
    fields: [
      { name: "read", label: say(ctx, "response.read"), kind: "boolean", bind: "body.response.read" },
      { name: "agree", label: say(ctx, "field.agree"), kind: "enum", bind: "body.response.agree", options: [{ value: "", label: say(ctx, "response.none") }, { value: "agree", label: say(ctx, "response.agree") }, { value: "disagree", label: say(ctx, "response.disagree") }] },
      { name: "comment", label: say(ctx, "field.comment"), kind: "longtext", bind: "body.response.comment" },
    ],
  });
  const via = viaField(ctx, await mailboxesOf(ctx), "body.via");
  if (via) view[view.length - 1].fields.push(via);
  // Stage 6.5 §9.2: both ways open — signed or anonymous, the person's choice.
  const ways = waysOf(info);
  if (ways.signed && ways.anonymous) {
    view[view.length - 1].fields.push({
      name: "replyAs",
      label: say(ctx, "field.replyAs"),
      kind: "enum",
      bind: "body.replyAs",
      options: [
        { value: "signed", label: say(ctx, "replyAs.signed") },
        { value: "anonymous", label: say(ctx, "replyAs.anonymous") },
      ],
    });
  }
  return { view, actions };
}

/** How a letter may be answered: a call says (`answer`); any other letter, signed. */
export function waysOf(info) {
  const a = (info && info.call && info.call.answer) || null;
  if (!a) return { signed: true, anonymous: false, way: "no" };
  const way = str(a.anonymous) || "no";
  return { signed: a.signed !== false, anonymous: way !== "no", way };
}

/** A call received: what it asks, a push that did not match (why), the ballot for one answer each. */
async function callView(ctx, res, info, body) {
  const lines = callText(ctx, info.call);
  if (body.unmatched) lines.unshift(say(ctx, body.unmatched.result === "unsure" ? "unmatched.unsure" : "unmatched.no", { why: str(body.unmatched.why) }));
  if (str(info.call.due) && str(info.call.due) < day(Date.now())) lines.push(say(ctx, "call.closed"));
  const ways = waysOf(info);
  if (ways.way === "ballot") {
    let b = null;
    try {
      b = await ctx.host.letters.ballot(res.id);
    } catch {
      // A host before 6.5: nothing to show.
    }
    if (b && b.state) lines.push(say(ctx, `ballot.${b.state}`, { why: say(ctx, `ballot.why.${str(b.refused) || "other"}`) }));
  }
  return [{ type: "text", id: "call", text: lines.join("\n\n"), format: "markdown" }];
}

/** "Reply…": what each page's role gives back, and the response, signed and written where the user granted. */
export async function replyAction(ctx) {
  const res = ctx.resource;
  const info = await ctx.host.letters.info(res.id);
  if (!info || info.dir !== "in") return failed(ctx, "letter.notReceived");
  const b = bodyNow(ctx);
  const pages = [];
  const missing = [];
  for (const t of Array.isArray(info.tasks) ? info.tasks : []) {
    if (t.task === KEEP) continue;
    const r = await replyOf(ctx, t.page, t.task);
    if (r) pages.push({ page: t.page, task: t.task, data: r.data, summary: str(r.summary) });
    else missing.push(str(t.label || t.task));
  }
  const response = { read: b["response.read"] === true || (b.response && b.response.read === true), agree: str(b["response.agree"] ?? (b.response && b.response.agree)), comment: str(b["response.comment"] ?? (b.response && b.response.comment)) };
  // Back through a mailbox when one is set up (stage 6 §6.3); else a file to hand back.
  const box = mailboxFor(str(b.via), await mailboxesOf(ctx));
  let route;
  if (box) route = { post: box.id };
  else {
    const folder = await folderOf(ctx);
    if (!folder) return failed(ctx, "sent.pickFolder");
    route = { file: await freePath(ctx, folder, `${safeName(info.subject)}-${say(ctx, "letter.replyName")}`, ".odletter") };
  }
  // Stage 6.5 §9.2: anonymous when the call takes only that, or when the person chose it.
  const ways = waysOf(info);
  const as = str(b.replyAs) || (ways.signed ? "signed" : "anonymous");
  const anonymous = ways.anonymous && (as === "anonymous" || !ways.signed);
  if (!ways.signed && !ways.anonymous) return failed(ctx, "call.noWay");
  let w;
  try {
    w = await ctx.host.letters.write(res.id, { reply: { pages, response }, route, ...(anonymous ? { anonymous: true } : {}) });
  } catch (e) {
    const why = e && e.params && e.params.reason;
    if (why === "noCard") return failed(ctx, "sent.noCard", { name: e.params.name || "" });
    if (["ballotRefused", "ballotUsed", "ballotNeedsMailbox", "anonymousNotAllowed", "signedNotAllowed"].includes(why)) return failed(ctx, `reply.${why}`, { why: say(ctx, `ballot.why.${str(e.params.why) || "other"}`) });
    throw e;
  }
  // One answer each: the ballot is asked for first; the answer waits here and goes by itself once it comes (D711).
  if (w && w.waiting === "ballot") {
    await ctx.host.resources.update(res.id, { "body.waitingAt": Date.now() });
    return { output: { type: "text", text: say(ctx, "ballot.waiting") }, summary: { message: say(ctx, "ballot.waiting") } };
  }
  await ctx.host.resources.update(res.id, { "body.repliedAt": Date.now(), ...(anonymous ? { "body.repliedAs": "anonymous" } : {}) });
  const lines = [box ? say(ctx, anonymous ? "letter.postedAnonymous" : "letter.posted", { name: str(box.name) }) : say(ctx, "letter.wrote", { path: w.path })];
  if (missing.length) lines.push(say(ctx, "letter.notDone", { what: missing.join(say(ctx, "list.sep")) }));
  lines.push(...sealedNotes(ctx, w));
  return { output: { type: "text", text: lines.join("\n") }, summary: { message: say(ctx, "letter.replied") } };
}

/** Reversals between this letter's slips and the others kept in the same register (§7.7). */
async function linksFor(ctx, res, info) {
  const slips = [];
  const mine = keptByPage(info);
  for (const [page, k] of Object.entries(mine)) slips.push({ id: page, facts: k.facts || {} });
  if (slips.length === 0) return {};
  const parent = res.parentId;
  if (parent) {
    for (const l of await ctx.host.resources.list({ kind: "letter", parent })) {
      if (l.id === res.id) continue;
      const other = await withFiled(ctx, await ctx.host.letters.info(l.id));
      for (const [page, k] of Object.entries(keptByPage(other))) slips.push({ id: page, facts: k.facts || {} });
    }
  }
  return reversals(slips);
}

/** A routing's step (stage 6 §11.3): “step 2 of 3”; who answered before, what, and whether their signature holds. */
function chainView(ctx, info) {
  const ch = info && info.chain;
  if (!ch || !ch.step) return [];
  const before = Array.isArray(ch.before) ? ch.before : [];
  const out = [{ type: "text", id: "chainHead", text: `**${say(ctx, "chain.step", { step: ch.step, of: ch.ofTotal })}**`, format: "markdown" }];
  if (before.length === 0) {
    out.push({ type: "text", id: "chainFirst", text: say(ctx, "chain.first"), tone: "muted" });
    return out;
  }
  const answer = (b) => {
    const r = b.response || {};
    const parts = [];
    if (r.agree === "agree") parts.push(say(ctx, "response.agree"));
    if (r.agree === "disagree") parts.push(say(ctx, "response.disagree"));
    if (r.read) parts.push(say(ctx, "response.read"));
    for (const p of Array.isArray(b.pages) ? b.pages : []) if (str(p.summary)) parts.push(str(p.summary));
    return parts.join(say(ctx, "sent.sep"));
  };
  out.push({
    type: "table",
    id: "chain",
    columns: [
      { key: "who", label: say(ctx, "col.who") },
      { key: "answer", label: say(ctx, "col.answer") },
      { key: "comment", label: say(ctx, "col.comment") },
      { key: "sig", label: say(ctx, "col.signature") },
    ],
    rows: before.map((b) => [str(b.name), answer(b), str((b.response || {}).comment), say(ctx, b.verified ? "chain.valid" : "chain.invalid", { at: b.at ? day(b.at) : "" })]),
  });
  const bad = before.filter((b) => !b.verified).map((b) => str(b.name));
  if (bad.length) out.push({ type: "text", id: "chainBad", text: say(ctx, "chain.badWarning", { names: bad.join(say(ctx, "sent.sep")) }), tone: "danger" });
  return out;
}

