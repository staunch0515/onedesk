// A routing slip (传阅单, stage 6 §11, 共-17, D581): a page attached to a letter sent, saying from top to bottom who is
// to do what. The letter goes to the first person only; when their reply comes back here it goes on to the next by
// itself (through a mailbox; the kernel lets the handler of `letter.replied` send only that), with the replies before
// it as their people signed them. Someone disagreeing stops it (or not: the slip says). Nobody passes it to anybody
// else directly: every step comes back to the sender, as a secretary's does.

import { bodyNow, day, failed, folderOf, freePath, full, mailboxesOf, mailboxFor, NONE, safeName, say, sealedNotes, str, tasksOf } from "./common.js";
import { KEEP, keepOf } from "./keep.js";

export const ROUTING = full("routing");
const SENT = full("sent");
const rows = (v) => (Array.isArray(v) ? v.filter((r) => r && typeof r === "object") : []);

/** The slip among a letter's pages (at most one), and the other pages. */
export async function slipOf(ctx, body) {
  const chosen = rows(body.pages).filter((r) => r.page);
  let slip = null;
  let count = 0;
  const others = [];
  for (const r of chosen) {
    const p = await ctx.host.resources.get(r.page).catch(() => null);
    if (p && p.kind === ROUTING) {
      count += 1;
      slip = slip || p;
    } else others.push(r);
  }
  return { slip, count, others };
}

/** Each row of the slip with what has become of it, from the letter as sent (`letters.info`). */
export async function routeStatus(ctx, slipBody, info) {
  const contacts = await ctx.host.letters.contacts().catch(() => []);
  const contact = (id) => contacts.find((c) => c.id === id) || {};
  const sent = (info && info.chain && Array.isArray(info.chain.sent) && info.chain.sent) || [];
  const replies = (info && Array.isArray(info.replies) && info.replies) || [];
  return rows(slipBody.rows).map((r) => {
    const c = contact(r.who);
    const fp = str(c.fingerprint);
    const rep = fp ? replies.find((x) => x.from && x.from.fingerprint === fp && !onlyReceipt(x)) : null;
    const state = rep ? outcome(rep) : fp && sent.includes(fp) ? "with" : "notYet";
    return { who: str(r.who), name: str(c.name), task: str(r.task), due: str(r.due), state, at: rep ? rep.at : null, comment: rep ? commentOf(rep) : "" };
  });
}

/** A reply that only says it arrived (stage 6 §7.8) is no answer. */
const onlyReceipt = (r) => {
  const resp = r.response || {};
  return resp.received === true && !rows(r.pages).length && !resp.agree && !resp.read && !str(resp.comment);
};

/** Agreed, disagreed, read, or done (what the page's role gave back says which). */
export function outcome(rep) {
  const resp = rep.response || {};
  const data = rows(rep.pages).map((p) => p.data || {});
  if (resp.agree === "disagree" || data.some((d) => d.agree === "disagree")) return "disagree";
  if (resp.agree === "agree" || data.some((d) => d.agree === "agree")) return "agree";
  if (resp.read || data.some((d) => d.read)) return "read";
  return "done";
}

function commentOf(rep) {
  const resp = rep.response || {};
  if (str(resp.comment)) return str(resp.comment);
  const d = rows(rep.pages).map((p) => p.data || {}).find((x) => str(x.comment));
  return d ? str(d.comment) : "";
}

/** Where the routing stands: stopped by someone disagreeing, the next row to send to, or all done. */
export function nextStep(slipBody, status) {
  const goOn = str(slipBody.onNo) === "go";
  const stop = goOn ? null : status.find((s) => s.state === "disagree") || null;
  const answered = (s) => !["notYet", "with"].includes(s.state);
  const next = stop ? null : status.find((s) => s.state === "notYet") || null;
  // The next one can go once everyone before it has answered.
  const ready = next ? status.slice(0, status.indexOf(next)).every(answered) : false;
  const done = status.length > 0 && status.every(answered);
  return { stop, next: ready ? next : null, done };
}

/**
 * The letter for one person of the routing: the same pages (the slip with them), what that row asks of each page it
 * can be asked of (else what the letter's row asks), through `route`.
 */
export async function sendStep(ctx, sent, slip, row, route, others) {
  const b = sent.body || {};
  const tasks = [];
  const kept = [];
  for (const r of others) {
    const offered = await tasksOf(ctx, r.page);
    const t = offered.find((x) => x.task === row.task) || offered.find((x) => x.task === r.task) || offered[0];
    if (!t) return { error: "sent.cannotAsk" };
    tasks.push({ page: r.page, task: t.task, label: t.label });
    if (t.task === KEEP) {
      const k = await keepOf(ctx, r.page);
      if (!k) return { error: "sent.cannotKeep" };
      kept.push({ page: r.page, facts: k.facts, text: k.text });
    }
  }
  const order = rows(slip.body.rows).map((r) => r.who);
  const pages = [...others.map((r) => r.page), slip.id];
  const w = await ctx.host.letters.write(sent.id, {
    pages,
    to: [row.who],
    subject: str(b.subject),
    comment: str(b.comment),
    due: str(row.due) || str(b.due),
    tasks,
    kept,
    // A receipt would come back as a reply of its own; each step's answer is what counts here.
    receipt: false,
    rootKind: "letter",
    chain: { order },
    route,
  });
  return { path: w.path, weak: w.weak, skipped: w.skipped };
}

/** The slip's rows as they stand, written onto it, so the copy going to the next person shows them too. */
async function noteStatus(ctx, slip, status) {
  const now = status.map((s) => ({ who: s.who, name: s.name, task: s.task, state: s.state, at: s.at, comment: s.comment }));
  if (JSON.stringify(now) !== JSON.stringify(rows(slip.body.status))) await ctx.host.resources.update(slip.id, { "body.status": now });
  slip.body = { ...slip.body, status: now };
}

/** `letter.replied`: the answer goes onto the slip; the letter goes on to the next person through the mailbox. */
export async function onReplied(ctx, e) {
  const sent = e && e.letter ? await ctx.host.resources.get(e.letter).catch(() => null) : null;
  if (!sent || sent.kind !== SENT) return;
  const { slip, others } = await slipOf(ctx, sent.body || {});
  if (!slip) return;
  const info = await ctx.host.letters.info(sent.id);
  if (!info || !info.chain) return;
  const status = await routeStatus(ctx, slip.body || {}, info);
  await noteStatus(ctx, slip, status);
  const { next } = nextStep(slip.body, status);
  if (!next) return;
  // Without a mailbox the sender sends it on by hand (“Send to the next…”, a file).
  const box = mailboxFor(str((sent.body || {}).via), await mailboxesOf(ctx));
  if (!box) return;
  try {
    await sendStep(ctx, sent, slip, next, { post: box.id }, others);
  } catch {
    // Not now: the letter's page offers it.
  }
}

/** “Send to the next…”: by hand, through the mailbox or as a file. */
export async function sendNextAction(ctx) {
  const sent = ctx.resource;
  const { slip, others } = await slipOf(ctx, sent.body || {});
  if (!slip) return failed(ctx, "routing.none");
  const info = await ctx.host.letters.info(sent.id);
  const status = await routeStatus(ctx, slip.body || {}, info);
  await noteStatus(ctx, slip, status);
  const { next } = nextStep(slip.body, status);
  if (!next) return failed(ctx, "routing.nobodyNext");
  const box = mailboxFor(str((sent.body || {}).via), await mailboxesOf(ctx));
  let route;
  if (box) route = { post: box.id };
  else {
    const folder = await folderOf(ctx);
    if (!folder) return failed(ctx, "sent.pickFolder");
    route = { file: await freePath(ctx, folder, `${safeName((sent.body || {}).subject)}-${safeName(next.name)}`, ".odletter") };
  }
  const r = await sendStep(ctx, sent, slip, next, route, others);
  if (r.error) return failed(ctx, r.error);
  const text = box ? say(ctx, "routing.passedOn", { name: next.name, via: str(box.name) }) : say(ctx, "routing.wroteFor", { name: next.name, path: r.path });
  return { output: { type: "text", text: [text, ...sealedNotes(ctx, r)].join("\n") }, summary: { message: say(ctx, "routing.sentNext", { name: next.name }) } };
}

const stateText = (ctx, s) => {
  const at = s.at ? day(s.at) : "";
  return say(ctx, `routing.state.${s.state}`, { at });
};

/** The table of a routing: each row, its state, when, what they said. */
export function statusTable(ctx, status, id = "status") {
  return {
    type: "table",
    id,
    columns: [
      { key: "n", label: "#" },
      { key: "who", label: say(ctx, "col.who") },
      { key: "task", label: say(ctx, "col.task") },
      { key: "state", label: say(ctx, "col.state") },
      { key: "comment", label: say(ctx, "col.comment") },
    ],
    rows: status.map((s, i) => [String(i + 1), s.name || s.who, taskText(ctx, s.task), stateText(ctx, s), s.comment]),
  };
}

/** The tasks pages offer that the slip names in its own words; any other as its role calls it. */
const KNOWN_TASKS = ["sign", "read", "keep"];
const taskText = (ctx, t) => (KNOWN_TASKS.includes(t) ? say(ctx, `routing.task.${t}`) : str(t));

/** One line on where it stands, for the slip and the letter sent. */
export function standing(ctx, status, slipBody) {
  const { stop, next, done } = nextStep(slipBody, status);
  if (stop) return { text: say(ctx, "routing.stopped", { name: stop.name, comment: stop.comment || say(ctx, "routing.noComment") }), tone: "danger" };
  if (done) return { text: say(ctx, "routing.allDone"), tone: "muted" };
  if (next) return { text: say(ctx, "routing.waitingYou", { name: next.name }), tone: "muted", waiting: true };
  const with_ = status.find((s) => s.state === "with");
  if (with_) return { text: say(ctx, "routing.withThem", { name: with_.name }), tone: "muted" };
  return { text: say(ctx, "routing.notSent"), tone: "muted" };
}

/** The letters sent this slip is attached to. */
async function lettersWith(ctx, slipId) {
  const all = await ctx.host.resources.list({ kind: "sent" }).catch(() => []);
  return all.filter((s) => rows((s.body || {}).pages).some((r) => r.page === slipId));
}

/** The slip's page: who in which order does what; how it stands (here from the letter; on a copy as written on it). */
export async function renderRouting(ctx) {
  const res = ctx.resource || {};
  const b = bodyNow(ctx);
  const copy = res.origin === "subscribed" || res.readOnly === true;
  const letters = res.id && !copy ? await lettersWith(ctx, res.id) : [];
  const letter = letters[0] || null;
  const info = letter && letter.body && letter.body.sentAt ? await ctx.host.letters.info(letter.id) : null;
  const view = [];
  if (copy || (info && info.chain)) {
    const status = info && info.chain ? await routeStatus(ctx, b, info) : rows(b.status);
    const head = copy ? { text: say(ctx, "routing.copy"), tone: "muted" } : standing(ctx, status, b);
    view.push({ type: "text", id: "standing", text: head.text, tone: head.tone });
    view.push(statusTable(ctx, status.length ? status : rows(b.rows).map((r) => ({ who: r.who, name: "", task: r.task, state: "notYet", comment: "" }))));
    return { view, readOnly: true };
  }
  // What can be asked: what the other pages of the letter it is attached to offer.
  const options = new Map();
  if (letter) {
    for (const r of rows((letter.body || {}).pages)) if (r.page && r.page !== res.id) for (const t of await tasksOf(ctx, r.page)) options.set(t.task, t.label);
  }
  view.push({
    type: "form",
    id: "slip",
    layout: "stack",
    fields: [
      {
        name: "rows",
        label: say(ctx, "field.routing"),
        kind: "rows",
        bind: "body.rows",
        hint: say(ctx, "field.routing.hint"),
        columns: [
          { name: "who", label: say(ctx, "col.who"), kind: "ref", kinds: ["core:contact"] },
          { name: "task", label: say(ctx, "col.task"), kind: "enum", options: [...options.entries()].map(([value, label]) => ({ value, label })) },
          { name: "due", label: say(ctx, "col.due"), kind: "date" },
        ],
      },
      { name: "onNo", label: say(ctx, "field.onNo"), kind: "enum", bind: "body.onNo", options: ["stop", "go"].map((v) => ({ value: v, label: say(ctx, `onNo.${v}`) })) },
    ],
  });
  view.push({ type: "text", id: "hint", text: say(ctx, letter ? "routing.hint" : "routing.attach"), tone: "muted" });
  return { view };
}

/** What a slip asks of anyone: nothing — it goes with the letter to be read (`onedesk.letter/1`). */
export const slipTasks = () => ({ output: NONE, data: { tasks: [] } });
