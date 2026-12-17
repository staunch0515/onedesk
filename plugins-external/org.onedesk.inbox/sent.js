// A letter sent (发件, docs/redesign/book.md §35.5): to whom (from the contacts, or anyone), what about, by when, which
// pages and what is asked of each (each page's role says what it can be asked); "Send…" writes the signed letter file;
// once sent it is fixed, and shows who has answered and what came back.

import { bodyNow, day, failed, folderOf, freePath, full, IFACE, listingFor, listingsOf, mailboxesOf, mailboxFor, NONE, RELEASE, safeName, say, sealedNotes, str, tasksOf, viaField, whoText } from "./common.js";
import { KEEP, keepOf } from "./keep.js";
import { numberOf } from "./numbers.js";
import { routeStatus, sendStep, slipOf, standing, statusTable } from "./routing.js";
import { callSlipOf, callText } from "./call.js";

const rows = (v) => (Array.isArray(v) ? v.filter((r) => r && typeof r === "object") : []);

export async function renderSent(ctx) {
  const res = ctx.resource || {};
  const body = bodyNow(ctx);
  if (res.id && res.body && res.body.sentAt) return renderAfter(ctx, res);
  // What can be asked: the union of what the chosen pages offer.
  const options = new Map();
  for (const r of rows(body.pages)) if (r.page) for (const t of await tasksOf(ctx, r.page)) options.set(t.task, t.label);
  const taskOptions = [...options.entries()].map(([value, label]) => ({ value, label }));
  // Stage 6 §11.3: with a routing slip among the pages, it goes to the people on the slip, in its order.
  const { slip } = await slipOf(ctx, body);
  const toField = { name: "to", label: say(ctx, "field.to"), kind: "rows", bind: "body.to", columns: [{ name: "who", label: say(ctx, "col.who"), kind: "ref", kinds: ["core:contact"] }] };
  const view = [
    {
      type: "form",
      id: "head",
      layout: "stack",
      fields: [
        { name: "subject", label: say(ctx, "field.subject"), kind: "text", bind: "body.subject" },
        { name: "comment", label: say(ctx, "field.note"), kind: "longtext", bind: "body.comment" },
        { name: "due", label: say(ctx, "field.due"), kind: "date", bind: "body.due" },
        ...(slip ? [] : [toField]),
        {
          name: "pages",
          label: say(ctx, "field.pages"),
          kind: "rows",
          bind: "body.pages",
          columns: [
            { name: "page", label: say(ctx, "col.page"), kind: "ref", kinds: ["@implements:onedesk.letter/1"] },
            { name: "task", label: say(ctx, "col.task"), kind: "enum", options: taskOptions },
          ],
        },
      ],
    },
  ];
  if (slip) view.push({ type: "text", id: "toBySlip", text: say(ctx, "routing.toBySlip", { name: str(slip.name) }), tone: "muted" });
  // Stage 6.5 §6.2: with a call slip, the letter asks for answers; to anyone it is a push (a file, or a release place).
  const called = await callSlipOf(ctx, body);
  if (called.slip) view.push({ type: "text", id: "callHint", text: say(ctx, called.count > 1 ? "call.oneOnly" : slip ? "call.notWithRouting" : "call.attached", { name: str(called.slip.name) }), tone: called.count > 1 || slip ? "danger" : "muted" });
  // Stage 6 §7.8: whether the recipient is to say it arrived (asked by default).
  // (Not with a slip: each person's answer is what comes back.)
  if (!slip) view[0].fields.push({ name: "receipt", label: say(ctx, "field.receipt"), kind: "boolean", bind: "body.receipt" });
  const boxes = await mailboxesOf(ctx);
  // Stage 6.5 §6.4: a call to anyone may go into one of this workspace's release places.
  const toAnyone = !rows(body.to).some((r) => r.who);
  const places = called.slip && !slip && toAnyone ? await listingsOf(ctx) : [];
  const via = viaField(ctx, boxes, "body.via", places);
  if (via) view[0].fields.push(via);
  const place = listingFor(body.via, places);
  const box = mailboxFor(str(body.via), boxes);
  const hint = place ? "sent.hintListing" : slip ? (box ? "routing.sendHintMailbox" : "routing.sendHint") : toAnyone ? "sent.anyone" : box ? "sent.hintMailbox" : "sent.hint";
  view.push({ type: "text", id: "hint", text: say(ctx, hint, { name: place ? str(place.name) : box ? str(box.name) : "" }), tone: "muted" });
  // Not sent yet: nothing to send on (D576). A letter to anyone may also go as a readable letter (D598).
  return { view, actions: slip || rows(body.to).some((r) => r.who) ? ["send", "save"] : ["send", "readable", "save"] };
}

async function renderAfter(ctx, res) {
  const info = await ctx.host.letters.info(res.id);
  const b = res.body || {};
  const lines = [`**${str(b.subject)}**`, say(ctx, "sent.sentAt", { at: day(b.sentAt), file: str(b.file) })];
  // D598: made into a readable letter — when, and its check number.
  if (b.readableAt) lines.splice(1, 1, say(ctx, "readable.madeAt", { at: day(b.readableAt), file: str(b.file), code: str(b.readableCode) }));
  // Its 发文号, as the register that holds it numbers it (书-29).
  const no = await numberOf(ctx, res);
  if (no) lines.splice(1, 0, say(ctx, "sent.outNo", { no }));
  if (b.due) lines.push(say(ctx, "letter.due", { due: b.due }));
  if (b.comment) lines.push(str(b.comment));
  const view = [{ type: "text", id: "head", text: lines.join("\n\n"), format: "markdown" }];
  // Stage 6 §11: a routing — each person in the slip's order, where it stands; sent on by hand when no mailbox does it.
  const { slip } = await slipOf(ctx, b);
  if (slip && info && info.chain) {
    const status = await routeStatus(ctx, slip.body || {}, info);
    const s = standing(ctx, status, slip.body || {});
    view.push({ type: "text", id: "standing", text: s.text, tone: s.tone });
    view.push({ type: "text", id: "routingTitle", text: `**${say(ctx, "routing.title")}**`, format: "markdown" });
    view.push(statusTable(ctx, status));
    return { view, readOnly: true, actions: s.waiting ? ["sendNext"] : [] };
  }
  const replies = (info && Array.isArray(info.replies) ? info.replies : []);
  const to = info && Array.isArray(info.to) ? info.to : [];
  // Stage 6.5 §6.4: a call — what it asked, how many answers came back (and ballots given, for one answer each).
  if (info && info.call) {
    const lines = callText(ctx, info.call);
    const anon = replies.filter((r) => r.from && r.from.anonymous).length;
    lines.push(say(ctx, "call.collected", { n: replies.length, signed: replies.length - anon, anonymous: anon }));
    if (info.ballots) lines.push(say(ctx, "call.ballots", { issued: Number(info.ballots.issued) || 0, used: Number(info.ballots.used) || 0 }));
    view.push({ type: "text", id: "call", text: lines.join("\n\n"), format: "markdown" });
  }
  const table = [];
  const seen = new Set();
  for (const t of to) {
    const r = replies.find((x) => x.from && x.from.fingerprint === t.fingerprint);
    if (r) seen.add(r.from.fingerprint);
    table.push([t.name || t.fingerprint, r ? stateOf(ctx, r) : say(ctx, "sent.waiting"), r ? summaryOf(ctx, r) : ""]);
  }
  for (const r of replies) if (!seen.has(r.from && r.from.fingerprint)) table.push([whoText(ctx, r.from), stateOf(ctx, r), summaryOf(ctx, r)]);
  view.push({ type: "text", id: "answersTitle", text: `**${say(ctx, "sent.answers", { n: replies.length, of: to.length || "—" })}**`, format: "markdown" });
  view.push({
    type: "table",
    id: "answers",
    columns: [
      { key: "who", label: say(ctx, "col.who") },
      { key: "state", label: say(ctx, "col.state") },
      { key: "what", label: say(ctx, "col.what") },
    ],
    rows: table,
  });
  return { view, readOnly: true, actions: [] };
}

/** Answered, or (a receipt, stage 6 §7.8) only told it arrived. */
function stateOf(ctx, r) {
  const resp = r.response || {};
  const onlyReceipt = resp.received === true && !(Array.isArray(r.pages) && r.pages.length) && !resp.agree && !resp.read && !str(resp.comment);
  return say(ctx, onlyReceipt ? "sent.received" : "sent.replied", { at: day(r.at) });
}

function summaryOf(ctx, r) {
  const parts = (Array.isArray(r.pages) ? r.pages : []).map((p) => str(p.summary)).filter(Boolean);
  const resp = r.response || {};
  if (resp.agree === "agree") parts.push(say(ctx, "response.agree"));
  if (resp.agree === "disagree") parts.push(say(ctx, "response.disagree"));
  if (resp.read) parts.push(say(ctx, "response.read"));
  if (str(resp.comment)) parts.push(say(ctx, "sent.quoted", { text: str(resp.comment) }));
  return parts.join(say(ctx, "sent.sep"));
}

/** "Send…": the letter file, written where the user granted; then the letter is fixed. */
export async function sendAction(ctx) {
  const res = ctx.resource;
  const b = res.body || {};
  if (b.sentAt) return failed(ctx, "sent.already");
  if (!str(b.subject).trim()) return failed(ctx, "sent.noSubject");
  const chosen = rows(b.pages).filter((r) => r.page);
  if (chosen.length === 0) return failed(ctx, "sent.noPages");
  // Stage 6 §11.3: with a routing slip, to its first person only (the rest follow as the answers come).
  const routed = await slipOf(ctx, b);
  if (routed.count > 1) return failed(ctx, "routing.oneOnly");
  // Stage 6.5 §6.2: at most one call slip, and not with a routing slip (one asks many, the other a few in order).
  const called = await callSlipOf(ctx, b);
  if (called.count > 1) return failed(ctx, "call.oneOnly");
  if (called.slip && routed.slip) return failed(ctx, "call.notWithRouting");
  if (routed.slip) return sendRouted(ctx, res, routed);
  if (called.slip && called.others.length === 0) return failed(ctx, "sent.noPages");
  const tasks = [];
  const kept = [];
  for (const r of called.others) {
    const offered = await tasksOf(ctx, r.page);
    const t = offered.find((x) => x.task === r.task) || offered[0];
    if (!t) return failed(ctx, "sent.cannotAsk");
    tasks.push({ page: r.page, task: t.task, label: t.label });
    // Stage 6 §7.3: a page to keep goes with what it is, readable without its plugin.
    if (t.task === KEEP) {
      const k = await keepOf(ctx, r.page);
      if (!k) return failed(ctx, "sent.cannotKeep");
      kept.push({ page: r.page, facts: k.facts, text: k.text });
    }
  }
  const to = rows(b.to).map((r) => r.who).filter(Boolean);
  const boxes = await mailboxesOf(ctx);
  // Stage 6.5 §6.4: into a release place — only a call to anyone (a list is read by anyone).
  const place = str(b.via).startsWith("listing:") ? listingFor(b.via, await listingsOf(ctx)) : null;
  if (str(b.via).startsWith("listing:")) {
    if (!place) return failed(ctx, "via.listingGone");
    if (!called.slip || to.length > 0) return failed(ctx, "via.listingOnlyCall");
  }
  // Through a mailbox when the letter is for someone and one is set up (stage 6 §6.3); else a file to hand over.
  const box = to.length > 0 ? mailboxFor(str(b.via), boxes) : null;
  // The call its slip makes (the kernel checks it and signs it in); answers come back through the mailbox chosen.
  let call;
  if (called.slip) {
    const back = mailboxFor(str(b.via), boxes);
    try {
      const r = await ctx.host.interfaces.call(IFACE, "call", { to, due: str(b.due), mailbox: back ? str(back.name) : "" }, { resource: called.slip.id });
      call = r && r.data && r.data.call;
    } catch {
      call = null;
    }
    if (!call) return failed(ctx, "call.cannotMake");
  }
  let route;
  if (place) {
    // The inbox writes into the place's folder itself (the kernel signs it): that folder must be granted to it too.
    if (!(await covers(ctx, place.folder))) {
      await ctx.host.files.addRoot().catch(() => {});
      return failed(ctx, "via.listingGrant", { folder: place.folder });
    }
    route = { file: await freePath(ctx, place.folder, safeName(b.subject), ".odletter") };
  } else if (box) route = { post: box.id };
  else {
    const folder = await folderOf(ctx);
    if (!folder) return failed(ctx, "sent.pickFolder");
    route = { file: await freePath(ctx, folder, safeName(b.subject), ".odletter") };
  }
  let w;
  try {
    w = await ctx.host.letters.write(res.id, { pages: chosen.map((r) => r.page), to, subject: str(b.subject), comment: str(b.comment), due: str(b.due), tasks, kept, receipt: !call && b.receipt !== false, rootKind: "letter", route, ...(call ? { call } : {}) });
  } catch (e) {
    if (e && e.params && e.params.reason === "noIdentity") return failed(ctx, "sent.noIdentity");
    if (e && e.params && /^call/.test(str(e.params.reason))) return failed(ctx, `call.bad.${e.params.reason}`);
    if (e && e.params && e.params.reason === "noCard") return failed(ctx, "sent.noCard", { name: e.params.name || "" });
    throw e;
  }
  const where = place ? say(ctx, "via.listing", { name: str(place.name) }) : box ? say(ctx, "via.mailbox", { name: str(box.name) }) : w.path;
  await ctx.host.resources.update(res.id, { "body.sentAt": Date.now(), "body.file": where });
  await ctx.host.resources.stamp(res.id, { label: say(ctx, "stamp.sent"), signer: "" });
  if (place) {
    // The same click has the release list made again (the release plugin's `refresh`), so readers see it.
    const made = await refresh(ctx, place);
    const text = made.error ? say(ctx, "sent.listedNotMade", { name: str(place.name), path: w.path, reason: made.error }) : say(ctx, "sent.listed", { name: str(place.name), serial: made.serial });
    return { output: { type: "text", text: [text, ...sealedNotes(ctx, w)].join("\n") }, summary: { message: say(ctx, "sent.done") } };
  }
  const text = box ? say(ctx, "sent.posted", { name: str(box.name) }) : say(ctx, "sent.wrote", { path: w.path });
  return { output: { type: "text", text: [text, ...sealedNotes(ctx, w)].join("\n") }, summary: { message: say(ctx, "sent.done") } };
}

/**
 * "Send to people without OneDesk…" (readable-letter design §3.1, D598): the letter to anyone, signed, laid out as a PDF
 * people can read and check, written where the user granted; then the letter is fixed like one sent. Each page goes
 * to be kept, with what it is; a page that has no readable form goes with its name only, and the result says so.
 */
export async function readableAction(ctx) {
  const res = ctx.resource;
  const b = res.body || {};
  if (b.sentAt) return failed(ctx, "sent.already");
  if (!str(b.subject).trim()) return failed(ctx, "sent.noSubject");
  const chosen = rows(b.pages).filter((r) => r.page);
  if (chosen.length === 0) return failed(ctx, "sent.noPages");
  if ((await slipOf(ctx, b)).slip) return failed(ctx, "readable.noSlip");
  if (rows(b.to).some((r) => r.who)) return failed(ctx, "readable.hasTo");
  const tasks = [];
  const kept = [];
  const bare = [];
  for (const r of chosen) {
    const k = await keepOf(ctx, r.page);
    if (k) {
      tasks.push({ page: r.page, task: KEEP, label: say(ctx, "readable.keep") });
      kept.push({ page: r.page, facts: k.facts, text: k.text });
    } else bare.push(r.page);
  }
  const folder = await folderOf(ctx);
  if (!folder) return failed(ctx, "sent.pickFolder");
  const path = await freePath(ctx, folder, safeName(b.subject), ".pdf");
  let w;
  try {
    w = await ctx.host.letters.write(res.id, { pages: chosen.map((r) => r.page), to: [], subject: str(b.subject), comment: str(b.comment), due: str(b.due), tasks, kept, receipt: false, rootKind: "letter", route: { readable: true, file: path } });
  } catch (e) {
    const why = e && e.params && e.params.reason;
    if (why === "noIdentity") return failed(ctx, "sent.noIdentity");
    if (why === "notHere") return failed(ctx, "readable.notHere");
    if (why === "noWindow" || why === "notInRun") return failed(ctx, "readable.noWindow");
    throw e;
  }
  // A OneDesk before readable letters writes the letter file as it is (no check number): say to update it.
  if (!w || !str(w.code)) return failed(ctx, "readable.update");
  const now = Date.now();
  await ctx.host.resources.update(res.id, { "body.sentAt": now, "body.file": w.path, "body.readableAt": now, "body.readableCode": str(w.code) });
  await ctx.host.resources.stamp(res.id, { label: say(ctx, "stamp.sent"), signer: "" });
  const lines = [say(ctx, "readable.wrote", { path: w.path, code: str(w.code) })];
  if (bare.length > 0) lines.push(say(ctx, "readable.bare", { n: bare.length }));
  return { output: { type: "text", text: lines.join("\n\n") }, summary: { message: say(ctx, "readable.done") } };
}

/** The first step of a routing: checks the slip, sends to its first person, the letter is then fixed. */
async function sendRouted(ctx, res, { slip, others }) {
  const b = res.body || {};
  const people = rows((slip.body || {}).rows);
  if (others.length === 0) return failed(ctx, "sent.noPages");
  if (people.length < 2) return failed(ctx, "routing.tooFew");
  if (people.some((r) => !r.who)) return failed(ctx, "routing.noWho");
  if (new Set(people.map((r) => r.who)).size !== people.length) return failed(ctx, "routing.twice");
  const box = mailboxFor(str(b.via), await mailboxesOf(ctx));
  const contacts = await ctx.host.letters.contacts();
  const first = { ...people[0], name: str((contacts.find((c) => c.id === people[0].who) || {}).name) };
  let route;
  if (box) route = { post: box.id };
  else {
    const folder = await folderOf(ctx);
    if (!folder) return failed(ctx, "sent.pickFolder");
    route = { file: await freePath(ctx, folder, `${safeName(b.subject)}-${safeName(first.name)}`, ".odletter") };
  }
  let r;
  try {
    r = await sendStep(ctx, res, slip, first, route, others);
  } catch (e) {
    if (e && e.params && e.params.reason === "noIdentity") return failed(ctx, "sent.noIdentity");
    if (e && e.params && e.params.reason === "noCard") return failed(ctx, "sent.noCard", { name: e.params.name || "" });
    throw e;
  }
  if (r.error) return failed(ctx, r.error);
  const where = box ? say(ctx, "via.mailbox", { name: str(box.name) }) : r.path;
  await ctx.host.resources.update(res.id, { "body.sentAt": Date.now(), "body.file": where });
  await ctx.host.resources.stamp(res.id, { label: say(ctx, "stamp.sent"), signer: "" });
  const text = box ? say(ctx, "routing.firstPosted", { name: first.name, via: str(box.name) }) : say(ctx, "routing.wroteFor", { name: first.name, path: r.path });
  return { output: { type: "text", text: [text, ...sealedNotes(ctx, r)].join("\n") }, summary: { message: say(ctx, "sent.done") } };
}

export const SENT = full("sent");
export { NONE };

/** Whether `folder` is one of the folders granted to this plugin, or inside one. */
async function covers(ctx, folder) {
  const roots = (await ctx.host.files.roots().catch(() => [])) || [];
  const f = str(folder).replace(/\/+$/, "");
  return roots.some((r) => {
    const p = str(r && r.path).replace(/\/+$/, "");
    return !!p && (f === p || f.startsWith(`${p}/`));
  });
}

/** Has the release plugin make the place's list again: `{ serial }` or `{ error }`. */
async function refresh(ctx, place) {
  try {
    const r = await ctx.host.interfaces.call(RELEASE, "refresh", {}, { resource: place.id });
    const d = (r && r.data) || {};
    return d.error ? { error: str(d.error) } : { serial: d.serial };
  } catch (e) {
    return { error: str((e && e.params && e.params.reason) || (e && e.code) || "failed") };
  }
}
