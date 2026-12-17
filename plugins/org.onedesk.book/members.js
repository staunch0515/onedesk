// The members page (经管人员页, stage 7 §6.2, D720): front matter, at most one in a book. Like the 经管人员一览表 at the
// front of an account book, it says who keeps the book, who works in it and with what duty, and what each duty may do
// to each kind of page. The page is the people's view; the kernel's members table (`host.units.members`) is what
// counts. "Apply" turns the page into a members version — only by the custodian, on the keeping device; "invite" sends
// each new person a letter carrying this page and the invitation. A received copy (in the invitation letter) offers
// "join". The book knows nothing of it: the page plays its role on its own (原-6).

import { full, split } from "./roles.js";
import { say } from "./words.js";

export const MEMBERS = full("members");
const BOOK = full("book");
/** The changes a duty may be given for any kind (attachment A §2.1); a kind's own `acts` come after. */
/** `submit` (D852): hand changes and acts in to the host of a master copy (attachment B §4). */
export const CHANGES = ["create", "edit", "move", "delete", "stamp", "propose", "submit"];
const ANY = "*";
const MAX_PEOPLE = 500;

/** The duties a new members page starts with (§6.2): keeper (everything, as the custodian), editor, reader. */
export function defaultDuties(ctx) {
  const editor = say(ctx, "members.duty.editor");
  const reader = say(ctx, "members.duty.reader");
  return [
    { duty: editor, kind: ANY, create: true, edit: true, move: true, delete: false, stamp: false, propose: true, acts: "" },
    { duty: reader, kind: ANY, create: false, edit: false, move: false, delete: false, stamp: false, propose: true, acts: "" },
  ];
}

async function bookOf(ctx, res) {
  const parent = res && res.parentId;
  if (!parent) return null;
  try {
    const b = await ctx.host.resources.get(parent);
    return b && b.kind === BOOK ? b : null;
  } catch {
    return null;
  }
}

function rowsOf(v) {
  return Array.isArray(v) ? v.filter((r) => r && typeof r === "object") : [];
}

/** Today as `YYYY-MM-DD` (the kernel's clock is not needed: dates are what the page says). */
function today() {
  return new Date().toISOString().slice(0, 10);
}

/** Whether a person's row is in force today (from, to: `YYYY-MM-DD` or empty). */
function inForce(p, day) {
  return (!p.from || String(p.from) <= day) && (!p.to || String(p.to) >= day);
}

/**
 * The root fingerprint of a contact (a person's row names a contact): contacts are the kernel's, read through
 * `host.letters.contacts` (only checked ones count, §6.3). `cache` holds the list for one page.
 */
async function fingerprintOf(ctx, contact, cache) {
  if (typeof contact !== "string" || !contact) return null;
  if (contact.split(" ").length === 8) return contact;
  if (!cache.list) {
    try {
      cache.list = (await ctx.host.letters.contacts()) || [];
    } catch {
      cache.list = [];
    }
  }
  const c = cache.list.find((x) => x && x.id === contact);
  return c && c.checked && typeof c.fingerprint === "string" ? c.fingerprint : null;
}

/**
 * The members table rows this page says (stage 7 §6.3): person → kind → changes. A duty's rows grant per kind (or
 * `*`); `acts` is a comma-separated list of the kind's own acts. People out of force today and people without a
 * fingerprint are left out (`missing` names them).
 */
export async function specOf(ctx, body) {
  const duties = rowsOf(body.duties);
  const grants = new Map();
  for (const d of duties) {
    const name = String(d.duty || "").trim();
    if (!name) continue;
    const kind = String(d.kind || ANY).trim() || ANY;
    const changes = CHANGES.filter((c) => d[c] === true);
    for (const a of String(d.acts || "").split(",").map((x) => x.trim()).filter(Boolean)) changes.push(`act:${a}`);
    if (!grants.has(name)) grants.set(name, {});
    const g = grants.get(name);
    g[kind] = [...new Set([...(g[kind] || []), ...changes])];
  }
  const day = today();
  const cache = {};
  const rows = [];
  const missing = [];
  for (const p of rowsOf(body.people).slice(0, MAX_PEOPLE)) {
    if (!inForce(p, day)) continue;
    const fp = await fingerprintOf(ctx, p.person, cache);
    if (!fp) {
      missing.push(String(p.person || ""));
      continue;
    }
    const kinds = grants.get(String(p.duty || "").trim()) || {};
    const row = rows.find((r) => r.who.person === fp);
    if (row) for (const [k, cs] of Object.entries(kinds)) row.kinds[k] = [...new Set([...(row.kinds[k] || []), ...cs])];
    else rows.push({ who: { person: fp }, kinds: JSON.parse(JSON.stringify(kinds)) });
  }
  // Stage 7 §13 (D849): an organisation's members by title — whoever holds a membership of it with that title.
  for (const o of rowsOf(body.orgs).slice(0, MAX_PEOPLE)) {
    if (!inForce(o, day)) continue;
    const fp = await fingerprintOf(ctx, o.org, cache);
    if (!fp) {
      missing.push(String(o.org || ""));
      continue;
    }
    const title = String(o.title || "").trim();
    const kinds = grants.get(String(o.duty || "").trim()) || {};
    const row = rows.find((r) => r.who.org === fp && (r.who.title || "") === title);
    if (row) for (const [k, cs] of Object.entries(kinds)) row.kinds[k] = [...new Set([...(row.kinds[k] || []), ...cs])];
    else rows.push({ who: title ? { org: fp, title } : { org: fp }, kinds: JSON.parse(JSON.stringify(kinds)) });
  }
  const spec = { rows, remark: typeof body.note === "string" ? body.note.slice(0, 500) : "" };
  // The organisation keeps the book (D741): "apply" then needs a membership of it that keeps books.
  const custodian = await fingerprintOf(ctx, body.custodianOrg, cache);
  if (custodian) spec.custodian = { org: custodian };
  if (typeof body.host === "string" && body.host.trim()) spec.writer = body.host.trim();
  return { spec, missing };
}

/** The kinds a duty can be given: the book's own kinds in it and `*`. */
async function kindOptions(ctx, bookId) {
  const seen = new Set();
  try {
    const t = await ctx.host.resources.tree(bookId, { limit: 2000 });
    for (const n of t.nodes) if (n.kind && n.kind !== MEMBERS) seen.add(n.kind);
  } catch {
    // none
  }
  return [{ value: ANY, label: say(ctx, "members.kind.any") }, ...[...seen].sort().map((k) => ({ value: k, label: split(k)[1] }))];
}

function planText(ctx, plan) {
  const out = [];
  if (plan.added && plan.added.length) out.push(say(ctx, "members.plan.added", { n: plan.added.length }));
  if (plan.removed && plan.removed.length) out.push(say(ctx, "members.plan.removed", { n: plan.removed.length }));
  if (plan.narrowed && plan.narrowed.length) out.push(say(ctx, "members.plan.narrowed", { n: plan.narrowed.length }));
  // §7.3: the three sentences of a removal.
  if (plan.rotate) out.push(say(ctx, "members.plan.rotate1"), say(ctx, "members.plan.rotate2"), say(ctx, "members.plan.rotate3"));
  return out;
}

/** A received copy in an invitation letter: what it invites to, and "join". */
async function renderInvite(ctx, e) {
  let info = null;
  try {
    info = await ctx.host.letters.info(e.id);
  } catch {
    info = null;
  }
  const inv = info && info.invite;
  if (!inv) return null;
  const view = [{ type: "text", id: "invite", text: say(ctx, "members.invite.text", { title: inv.title || "", duty: inv.duty || "", box: (inv.box && inv.box.label) || "" }) }];
  if (inv.joined) {
    view.push({ type: "text", id: "joined", text: say(ctx, "members.invite.joined"), tone: "muted" });
    return { view, readOnly: true, actions: [] };
  }
  let places = [];
  try {
    places = await ctx.host.units.places();
  } catch {
    places = [];
  }
  if (!places.length) view.push({ type: "text", id: "noPlace", text: say(ctx, "members.invite.noPlace"), tone: "muted" });
  else
    view.push({
      type: "form",
      id: "join",
      layout: "stack",
      fields: [{ name: "place", label: ctx.t("members.field.place"), kind: "enum", param: true, options: places.map((p) => ({ value: p.id, label: p.name })), hint: ctx.t("members.field.place.hint") }],
    });
  return { view, readOnly: true, actions: places.length ? ["join"] : [] };
}

export async function renderMembers(ctx) {
  const e = ctx.resource;
  const b = (e && e.body) || {};
  const book = await bookOf(ctx, e);
  const view = [];
  // Not in a book: a received copy in an invitation letter, filed wherever letters go.
  if (!book && e) {
    const inv = await renderInvite(ctx, e);
    if (inv) return inv;
  }
  if (!book) {
    view.push({ type: "text", id: "alone", text: say(ctx, "members.alone"), tone: "muted" });
    return { view, actions: ["save"] };
  }
  let current = null;
  let status = null;
  try {
    current = await ctx.host.units.members.get(book.id);
    status = await ctx.host.units.status(book.id);
  } catch {
    current = null;
  }
  // Where things stand: which version counts, whether this is the keeping device.
  if (current) {
    view.push({ type: "text", id: "version", text: say(ctx, "members.version", { v: current.v }) });
    if (!current.keeperHere) view.push({ type: "text", id: "elsewhere", text: say(ctx, "members.elsewhere"), tone: "muted" });
  } else view.push({ type: "text", id: "single", text: say(ctx, "members.single"), tone: "muted" });
  if (status && status.label) view.push({ type: "text", id: "box", text: say(ctx, "members.box", { box: status.label }), tone: "muted" });
  // What "apply" would change (only where it can be done).
  if (!current || current.keeperHere) {
    const { spec, missing } = await specOf(ctx, b);
    if (missing.length) view.push({ type: "text", id: "missing", text: say(ctx, "members.missing", { n: missing.length }), tone: "muted" });
    try {
      const plan = await ctx.host.units.members.plan(book.id, spec);
      const lines = planText(ctx, plan);
      if (lines.length) view.push({ type: "text", id: "plan", text: lines.join("\n\n"), format: "markdown" });
    } catch {
      // not the custodian here: apply says so
    }
  }
  const kinds = await kindOptions(ctx, book.id);
  const duties = [...new Set(rowsOf(b.duties).map((d) => String(d.duty || "").trim()).filter(Boolean))];
  let places = [];
  try {
    places = await ctx.host.units.places();
  } catch {
    places = [];
  }
  view.push({
    type: "form",
    id: "members",
    layout: "stack",
    fields: [
      {
        name: "people",
        label: ctx.t("members.field.people"),
        kind: "rows",
        bind: "body.people",
        columns: [
          { name: "person", label: ctx.t("members.col.person"), kind: "ref", kinds: ["core:contact"] },
          { name: "duty", label: ctx.t("members.col.duty"), kind: "enum", options: duties.map((d) => ({ value: d, label: d })) },
          { name: "from", label: ctx.t("members.col.from"), kind: "date" },
          { name: "to", label: ctx.t("members.col.to"), kind: "date" },
        ],
      },
      {
        name: "orgs",
        label: ctx.t("members.field.orgs"),
        kind: "rows",
        bind: "body.orgs",
        hint: ctx.t("members.field.orgs.hint"),
        columns: [
          { name: "org", label: ctx.t("members.col.org"), kind: "ref", kinds: ["core:contact"] },
          { name: "title", label: ctx.t("members.col.title"), kind: "text" },
          { name: "duty", label: ctx.t("members.col.duty"), kind: "enum", options: duties.map((d) => ({ value: d, label: d })) },
          { name: "from", label: ctx.t("members.col.from"), kind: "date" },
          { name: "to", label: ctx.t("members.col.to"), kind: "date" },
        ],
      },
      { name: "custodianOrg", label: ctx.t("members.field.custodianOrg"), kind: "ref", kinds: ["core:contact"], bind: "body.custodianOrg", hint: ctx.t("members.field.custodianOrg.hint") },
      {
        name: "duties",
        label: ctx.t("members.field.duties"),
        kind: "rows",
        bind: "body.duties",
        hint: ctx.t("members.field.duties.hint"),
        columns: [
          { name: "duty", label: ctx.t("members.col.duty"), kind: "text" },
          { name: "kind", label: ctx.t("members.col.kind"), kind: "enum", options: kinds },
          ...CHANGES.map((c) => ({ name: c, label: ctx.t(`members.change.${c}`), kind: "boolean" })),
          { name: "acts", label: ctx.t("members.col.acts"), kind: "text" },
        ],
      },
      { name: "place", label: ctx.t("members.field.place"), kind: "enum", bind: "body.place", options: places.map((p) => ({ value: p.id, label: p.name })), hint: ctx.t("members.field.box.hint") },
      { name: "host", label: ctx.t("members.field.host"), kind: "text", bind: "body.host", hint: ctx.t("members.field.host.hint") },
      { name: "remind", label: ctx.t("members.field.remind"), kind: "number", bind: "body.remind" },
      { name: "note", label: ctx.t("members.field.note"), kind: "text", bind: "body.note" },
    ],
  });
  // The buttons as things stand (§0.5): apply and invite on the keeping device; leave for a member elsewhere.
  const keeper = !current || current.keeperHere;
  const actions = keeper ? ["save", "apply", ...(current ? ["invite"] : [])] : ["save", ...(status && !status.leftAt ? ["leave"] : [])];
  return { view, actions };
}

/** The page's events: `apply` (生效), `invite` (寄邀请), `join` (in a received copy), `leave` (退出共用). */
export async function membersEvent(ctx, event) {
  const e = ctx.resource;
  if (event === "join") {
    const place = ctx.params && ctx.params.place;
    if (!place) return { message: say(ctx, "members.join.noPlace") };
    await ctx.host.units.join(e.id, { place });
    return { message: say(ctx, "members.join.done") };
  }
  const book = await bookOf(ctx, e);
  if (!book) return { message: say(ctx, "members.alone") };
  const b = e.body || {};
  if (event === "apply") {
    const current = await ctx.host.units.members.get(book.id).catch(() => null);
    if (current && !current.keeperHere) return { message: say(ctx, "members.elsewhere") };
    const { spec } = await specOf(ctx, b);
    const out = await ctx.host.units.members.set(book.id, spec);
    // The first time: the book's box is the place chosen on the page (D766).
    const status = await ctx.host.units.status(book.id).catch(() => null);
    if (b.place && !(status && status.box)) await ctx.host.units.attach(book.id, b.place);
    // A note on the page. In a master copy whose host is another device this copy writes nothing (D843): the list
    // counts all the same.
    await ctx.host.resources.update(e.id, { "body.applied": { v: out.v, at: Date.now() } }).catch(() => null);
    return { message: say(ctx, "members.applied", { v: out.v }) };
  }
  if (event === "invite") {
    const current = await ctx.host.units.members.get(book.id).catch(() => null);
    if (!current) return { message: say(ctx, "members.invite.first") };
    const boxes = await ctx.host.letters.mailboxes().catch(() => []);
    if (!boxes.length) return { message: say(ctx, "members.invite.noMailbox") };
    const invited = Array.isArray(b.invited) ? [...b.invited] : [];
    const day = today();
    let sent = 0;
    const weak = [];
    const skipped = [];
    for (const p of rowsOf(b.people)) {
      if (!inForce(p, day) || !p.person || invited.includes(p.person)) continue;
      const w = await ctx.host.letters.write(e.id, {
        pages: [e.id],
        to: [p.person],
        subject: say(ctx, "members.invite.subject", { title: book.name }),
        comment: say(ctx, "members.invite.comment", { title: book.name, duty: p.duty || "" }),
        route: { post: boxes[0].id },
        invite: { unit: book.id, duty: String(p.duty || ""), ...(b.place ? { place: b.place } : {}) },
      });
      invited.push(p.person);
      sent += 1;
      // 8-0 §8.3 (D867): which computers got the old lock, which were left out; each named once.
      for (const [from, to] of [[w && w.weak, weak], [w && w.skipped, skipped]]) {
        for (const d of Array.isArray(from) ? from : []) if (d && !to.some((x) => x.device === d.device)) to.push(d);
      }
    }
    await ctx.host.resources.update(e.id, { "body.invited": invited }).catch(() => null);
    const list = (ds) => ds.map((d) => say(ctx, "sealed.device", { device: String(d.deviceName || ""), person: String(d.personName || "") })).join(say(ctx, "list.sep"));
    const notes = [weak.length ? say(ctx, "sealed.weak", { devices: list(weak) }) : "", skipped.length ? say(ctx, "sealed.skipped", { devices: list(skipped) }) : ""].filter(Boolean);
    return { message: [say(ctx, "members.invite.sent", { n: sent }), ...notes].join(" ") };
  }
  if (event === "leave") {
    await ctx.host.units.leave(book.id);
    return { message: say(ctx, "members.left") };
  }
  throw new Error(`unknown event ${event}`);
}
