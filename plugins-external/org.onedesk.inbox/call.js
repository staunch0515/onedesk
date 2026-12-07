// A call slip (征集单, stage 6.5 §6.2, D695): a page attached to a letter sent, saying whom the letter is for, who may
// answer, how (signed, anonymous), by when and where answers go — the words on the outside of a notice asking for
// opinions or a questionnaire's cover letter. Like the routing slip it is a page, not a mode of the letter (原-7).
// When the letter is sent its role gives the call (`onedesk.letter/1` → `call`); the kernel checks it, signs it into
// the letter and, for one answer each, makes the call's ballot key (the plugin never sees a key).

import { bodyNow, full, say, str } from "./common.js";

export const CALL = full("call");
const rows = (v) => (Array.isArray(v) ? v.filter((r) => r && typeof r === "object") : []);
const words = (v) => [...new Set(str(v).split(/[,，、;；\n]/).map((s) => s.trim()).filter(Boolean))];

/** Who may answer, as the slip says it: "" (by the letter: its recipients, else anyone), anyone, contacts, org, to. */
export const WHO = ["", "anyone", "contacts", "org", "to"];

/** The kind of `who` a call gets, from the slip and whether the letter names recipients. */
export function whoKind(body, hasTo) {
  const w = str(body.who);
  if (w === "to" || (w === "" && hasTo)) return "list";
  return w || "anyone";
}

/** How an anonymous answer goes: anyone → as many as one likes (`open`); a range → one each (`ballot`) (§0.1). */
export const anonymousWay = (kind) => (kind === "anyone" ? "open" : "ballot");

/** The call slips among a letter's chosen pages, and the other pages. */
export async function callSlipOf(ctx, body) {
  const chosen = rows(body.pages).filter((r) => r.page);
  const slips = [];
  const others = [];
  for (const r of chosen) {
    const p = await ctx.host.resources.get(r.page).catch(() => null);
    if (p && p.kind === CALL) slips.push(p);
    else others.push(r);
  }
  return { slip: slips[0] || null, count: slips.length, others };
}

/**
 * The call as the letter carries it (§6.3): `to` the letter's recipients (contact ids), `contacts` the address book
 * (contact ids → fingerprints for `orgs` and `who.org`), `due` the letter's, `mailbox` the name of the one it goes
 * through (for people to read in `returnTo`).
 */
export function callOf(body, { to = [], contacts = [], due = "", mailbox = "" } = {}) {
  const fp = (id) => str((contacts.find((c) => c.id === id) || {}).fingerprint);
  const kind = whoKind(body, to.length > 0);
  const who = { kind };
  if (kind === "org") who.org = fp(str(body.whoOrg));
  if (kind === "list") who.list = [...to];
  const forPart = {};
  if (str(body.text).trim()) forPart.text = str(body.text).trim();
  const tags = rows(body.tags).map((r) => str(r.tag).trim()).filter(Boolean);
  if (tags.length) forPart.tags = tags;
  const places = rows(body.places).map((r) => str(r.place).trim().replace(/\s*\/\s*/g, "/")).filter(Boolean);
  if (places.length) forPart.places = places;
  const orgs = rows(body.orgs).map((r) => fp(str(r.org))).filter(Boolean);
  if (orgs.length) forPart.orgs = orgs;
  const facts = rows(body.facts).map((r) => ({ key: str(r.key).trim(), any: words(r.any) })).filter((f) => f.key);
  if (facts.length) forPart.facts = facts;
  const signed = body.signed !== false;
  const anonymous = body.anonymous === false ? "no" : anonymousWay(kind);
  const returnTo = [];
  if (mailbox) returnTo.push({ post: mailbox });
  if (str(body.returnNote).trim()) returnTo.push({ file: str(body.returnNote).trim() });
  const call = { for: forPart, who, answer: { signed, anonymous } };
  const d = str(body.due).trim() || str(due).trim();
  if (d) call.due = d;
  if (returnTo.length) call.returnTo = returnTo;
  return call;
}

/** What the call says, in words, for the slip's page and the letter received. */
export function callText(ctx, call) {
  if (!call || typeof call !== "object") return [];
  const f = call.for || {};
  const lines = [];
  const aim = [str(f.text), ...(Array.isArray(f.tags) ? f.tags : []), ...(Array.isArray(f.places) ? f.places : [])].filter(Boolean);
  lines.push(say(ctx, "call.for", { what: aim.length ? aim.join(say(ctx, "list.sep")) : say(ctx, "call.everyone") }));
  for (const x of Array.isArray(f.facts) ? f.facts : []) lines.push(say(ctx, "call.fact", { key: str(x.key), any: (Array.isArray(x.any) ? x.any : []).join(say(ctx, "list.sep")) }));
  const kind = str(call.who && call.who.kind) || "anyone";
  lines.push(say(ctx, `call.who.${kind}`));
  lines.push(answerText(ctx, call.answer || {}));
  if (str(call.due)) lines.push(say(ctx, "call.due", { due: str(call.due) }));
  for (const r of Array.isArray(call.returnTo) ? call.returnTo : []) {
    if (r && str(r.post)) lines.push(say(ctx, "call.returnPost", { name: str(r.post) }));
    if (r && str(r.file)) lines.push(say(ctx, "call.returnFile", { text: str(r.file) }));
  }
  return lines;
}

/** "Signed or anonymous, one each (a ballot is asked for)" and the like (§6.2: written out on the page). */
export function answerText(ctx, answer) {
  const signed = answer.signed !== false;
  const anon = str(answer.anonymous) || "no";
  if (anon === "no") return say(ctx, "call.answer.signedOnly");
  const way = say(ctx, `call.answer.${anon}`);
  return signed ? say(ctx, "call.answer.both", { way }) : say(ctx, "call.answer.anonymousOnly", { way });
}

/** The slip's page: whom it is for, who may answer and how, by when, where answers go; the call it makes, in words. */
export async function renderCall(ctx) {
  const body = bodyNow(ctx);
  const kind = whoKind(body, false);
  const fields = [
    { name: "text", label: say(ctx, "field.callText"), kind: "longtext", bind: "body.text" },
    { name: "tags", label: say(ctx, "field.callTags"), kind: "rows", bind: "body.tags", columns: [{ name: "tag", label: say(ctx, "col.tag"), kind: "text" }] },
    { name: "places", label: say(ctx, "field.callPlaces"), kind: "rows", bind: "body.places", columns: [{ name: "place", label: say(ctx, "col.place"), kind: "text" }] },
    { name: "orgs", label: say(ctx, "field.callOrgs"), kind: "rows", bind: "body.orgs", columns: [{ name: "org", label: say(ctx, "col.org"), kind: "ref", kinds: ["core:contact"] }] },
    {
      name: "facts",
      label: say(ctx, "field.callFacts"),
      kind: "rows",
      bind: "body.facts",
      columns: [
        { name: "key", label: say(ctx, "col.factKey"), kind: "text" },
        { name: "any", label: say(ctx, "col.factAny"), kind: "text" },
      ],
    },
    { name: "who", label: say(ctx, "field.callWho"), kind: "enum", bind: "body.who", options: WHO.map((v) => ({ value: v, label: say(ctx, `call.whoOption.${v || "auto"}`) })) },
  ];
  if (kind === "org") fields.push({ name: "whoOrg", label: say(ctx, "field.callWhoOrg"), kind: "ref", kinds: ["core:contact"], bind: "body.whoOrg" });
  fields.push(
    { name: "signed", label: say(ctx, "field.callSigned"), kind: "boolean", bind: "body.signed" },
    { name: "anonymous", label: say(ctx, "field.callAnonymous"), kind: "boolean", bind: "body.anonymous" },
    { name: "due", label: say(ctx, "field.callDue"), kind: "date", bind: "body.due" },
    { name: "returnNote", label: say(ctx, "field.callReturnNote"), kind: "text", bind: "body.returnNote" },
  );
  const view = [{ type: "form", id: "call", layout: "stack", fields }];
  // How an anonymous answer goes follows from who may answer (§0.1): said, not asked.
  if (body.anonymous !== false) view.push({ type: "text", id: "way", text: say(ctx, kind === "anyone" ? "call.hint.open" : "call.hint.ballot"), tone: "muted" });
  if (body.signed === false && body.anonymous === false) view.push({ type: "text", id: "noWay", text: say(ctx, "call.hint.noWay"), tone: "danger" });
  view.push({ type: "text", id: "hint", text: say(ctx, "call.hint.attach"), tone: "muted" });
  return { view, actions: ["save"] };
}

/** `onedesk.letter/1` → `call` for this slip: `{ call }` (input `{ to, due, mailbox }`). */
export async function callAction(ctx, input) {
  const i = input || {};
  const contacts = await ctx.host.letters.contacts().catch(() => []);
  const call = callOf((ctx.resource && ctx.resource.body) || {}, { to: Array.isArray(i.to) ? i.to : [], contacts, due: str(i.due), mailbox: str(i.mailbox) });
  return { output: { type: "none" }, data: { call } };
}
