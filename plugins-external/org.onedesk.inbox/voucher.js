// Outside vouchers (外来单据, stage 6 §8.2–§8.4): a bill, an invoice, a statement that came from outside — fetched by a
// plugin from another system (`letters.file`), or registered by the user from a file on this computer. Nobody signed it:
// where it came from is written as it is, and the page always says "not signed". It is a read-only copy below a filing
// (a letter received with no signature); its facts are its own body, so it can be kept and passed on like any slip.

import { bodyNow, day, failed, NONE, PLUGIN, say, str } from "./common.js";

/** The facts of a voucher (§7.3): all text. */
export const FACTS = ["issuer", "number", "date", "amount", "currency", "reverses"];

const rows = (v) => (Array.isArray(v) ? v.filter((r) => r && typeof r === "object") : []);

/** What an attachment field holds: a list, one file, or none. */
export const filesOf = (v) => rows(Array.isArray(v) ? v : v ? [v] : []).filter((a) => typeof a.blob === "string");

/** A voucher's facts from its body: the non-empty ones, as text. */
export function voucherFacts(body) {
  const b = body || {};
  const out = {};
  for (const k of FACTS) if (str(b[k]).trim()) out[k] = str(b[k]).trim();
  return out;
}

/** A time as `YYYY-MM-DD HH:MM`. */
export function moment(ms) {
  const d = new Date(Number(ms) || 0);
  const p = (n) => String(n).padStart(2, "0");
  return `${day(ms)} ${p(d.getHours())}:${p(d.getMinutes())}`;
}

/** Registered here by the user (not fetched by a plugin from another system). */
export const byHand = (source) => !!source && source.by === PLUGIN && !str(source.system);

/** Where a filing came from, in words: "Fetched from X, not signed, …" or "Registered by me from file …". */
export function sourceText(ctx, source, original) {
  if (!source) return "";
  const at = source.fetchedAt ? moment(source.fetchedAt) : "";
  if (byHand(source)) {
    const file = str((filesOf(original)[0] || {}).name);
    return say(ctx, file ? "voucher.byHandFile" : "voucher.byHand", { file, at });
  }
  return say(ctx, "voucher.fetched", { system: str(source.system), at });
}

/** "From" in a register's row for a filing. */
export const sourceShort = (ctx, source) => (byHand(source) ? say(ctx, "voucher.fromMe") : say(ctx, "voucher.from", { system: str(source.system) }));

/**
 * The readable text of a voucher (Markdown): what it says, for passing it on (§7.3, 原-33). `withFacts: false` leaves
 * the facts out (a letter's page shows them on their own line).
 */
export function voucherText(ctx, body, withFacts = true) {
  const b = body || {};
  const f = voucherFacts(b);
  const out = [];
  const facts = ["issuer", "number", "date"].filter((k) => f[k]).map((k) => `${say(ctx, `col.${k}`)}: ${f[k]}`);
  if (f.amount) facts.push(`${say(ctx, "col.amount")}: ${f.currency ? `${f.amount} ${f.currency}` : f.amount}`);
  if (f.reverses) facts.push(say(ctx, "keep.reverses", { number: f.reverses }));
  if (facts.length && withFacts) out.push(facts.join("  \n"));
  const lines = rows(b.lines);
  if (lines.length) {
    const cell = (v) => str(v).replace(/\|/g, "\\|").replace(/\n/g, " ");
    const head = ["item", "qty", "price", "amount"].map((k) => say(ctx, `line.${k}`));
    out.push([`| ${head.join(" | ")} |`, `|${head.map(() => " --- ").join("|")}|`, ...lines.map((l) => `| ${[l.item, l.qty, l.price, l.amount].map(cell).join(" | ")} |`)].join("\n"));
  }
  // Each line of the note its own line (a lone line break joins lines in Markdown).
  if (str(b.note).trim()) out.push(str(b.note).trim().replace(/\r?\n/g, "  \n"));
  return out.join("\n\n");
}

/** The letter a voucher came with (it stays the copy's origin when it is filed into a book). */
async function filingOf(ctx, res) {
  const id = res.originRef || res.parentId;
  if (!id) return null;
  try {
    const info = await ctx.host.letters.info(id);
    return info && info.filed ? info : null;
  } catch {
    return null;
  }
}

/** A voucher's page: where it came from (not signed), its facts, its lines, the note, the originals to save. */
export async function renderVoucher(ctx) {
  const res = ctx.resource || {};
  const b = res.id ? res.body || {} : bodyNow(ctx);
  const info = res.id ? await filingOf(ctx, res) : null;
  const source = (info && info.source) || null;
  const head = [`**${str(res.name) || say(ctx, "kind.voucher")}**`, `**${say(ctx, "voucher.unsigned")}**`];
  if (source) head.push(sourceText(ctx, source, b.original));
  const view = [{ type: "text", id: "head", text: head.join("\n\n"), format: "markdown" }];
  const text = voucherText(ctx, b);
  if (text) view.push({ type: "text", id: "facts", text, format: "markdown" });
  view.push({
    type: "form",
    id: "originals",
    layout: "stack",
    fields: [{ name: "original", label: say(ctx, "field.original"), kind: "attachment", accept: "file", bind: "body.original", readOnly: true }],
  });
  return { view };
}

/* ------------------------------------------------------------------ onedesk.letter/1 (a voucher is kept) */

export async function voucherTasks(ctx) {
  return { output: NONE, data: { tasks: [{ task: "keep", label: say(ctx, "voucher.keep") }] } };
}

/** Keeping asks nothing: done when it is received. */
export async function voucherTodo(ctx) {
  return { output: NONE, data: { state: "done", summary: say(ctx, "voucher.keep") } };
}

/** What it is: its own facts and text (§8.2). */
export async function voucherKeep(ctx) {
  const res = ctx.resource;
  if (!res) return { output: NONE, failed: { message: say(ctx, "voucher.none") } };
  return { output: NONE, data: { facts: voucherFacts(res.body), text: voucherText(ctx, res.body) } };
}

/**
 * A filing's slips from its vouchers' bodies (the kernel knows nothing of their facts): `info.kept` filled in, and
 * `info.originals` (the first voucher's files, for "registered from file …").
 */
export async function withFiled(ctx, info) {
  if (!info || !info.filed || rows(info.kept).length > 0) return info;
  const kept = [];
  let originals = [];
  for (const p of rows(info.pages)) {
    const r = await ctx.host.resources.get(p.id).catch(() => null);
    if (!r || r.kind !== `${PLUGIN}:voucher`) continue;
    kept.push({ page: p.id, facts: voucherFacts(r.body), text: voucherText(ctx, r.body, false) });
    if (originals.length === 0) originals = filesOf(r.body && r.body.original);
  }
  return { ...info, kept, originals };
}

/* ------------------------------------------------------------------ registering one by hand (§8.4) */

/** Where the register's form keeps what is typed and not yet registered: `regIssuer`, `regNumber`, … */
const regKey = (name) => `reg${name[0].toUpperCase()}${name.slice(1)}`;
const REG = [...FACTS.filter((k) => k !== "reverses"), "note"];

/**
 * Whether the form is open in this tab: opened (`view.reg`, when) after the last registering (`body.regAt`), so it
 * closes once a voucher is registered, wherever the user comes back from.
 */
export function registerIsOpen(ctx) {
  const at = Number((ctx.params || {})["view.reg"]) || 0;
  return at > (Number(((ctx.resource || {}).body || {}).regAt) || 0);
}

/** The register's toolbar: “Register a voucher…” while the form is closed; “Register” and “Cancel” while it is open. */
export const registerButtons = (ctx) => (registerIsOpen(ctx) ? ["register", "registerCancel", "save"] : ["registerOpen", "save"]);

/** Opening and cancelling the form (page events): cancelling empties it. */
export function registerEvent(ctx, event) {
  if (event === "registerOpen") return { params: { "view.reg": String(Date.now()) } };
  if (event === "registerCancel") {
    const changes = { "body.regOriginal": [] };
    for (const k of REG) changes[`body.${regKey(k)}`] = "";
    return { changes, params: { "view.reg": "" } };
  }
  return undefined;
}

/** The register's form “Register a voucher”: the file(s) and a few facts. */
export function registerForm(ctx) {
  const text = (name, kind = "text") => ({ name, label: say(ctx, `col.${name}`), kind, bind: `body.${regKey(name)}` });
  return [
    { type: "text", id: "regTitle", text: `**${say(ctx, "register.title")}**\n\n${say(ctx, "register.hint")}`, format: "markdown" },
    {
      type: "form",
      id: "register",
      layout: "stack",
      fields: [
        { name: "original", label: say(ctx, "field.original"), kind: "attachment", accept: "file", bind: "body.regOriginal" },
        text("issuer"),
        text("number"),
        text("date", "date"),
        text("amount"),
        text("currency"),
        { name: "note", label: say(ctx, "field.note"), kind: "longtext", bind: "body.regNote" },
      ],
    },
  ];
}

/** “Register”: what the form holds goes into this register as a filing of the user's own; the form is emptied and closes. */
export async function registerAction(ctx) {
  const res = ctx.resource;
  const b = (res && res.body) || {};
  const files = filesOf(b.regOriginal);
  if (files.length === 0) return failed(ctx, "register.noFile");
  const reg = {};
  for (const k of REG) reg[k] = b[regKey(k)];
  const facts = voucherFacts(reg);
  const name = [facts.issuer, facts.number].filter(Boolean).join(" ") || str(files[0].name) || say(ctx, "kind.voucher");
  const body = { ...facts, lines: [], note: str(reg.note).trim() };
  const r = await ctx.host.letters.file({
    subject: name,
    source: { system: "" },
    register: res.id,
    pages: [{ name, body, files: files.map((f) => (f.name ? { blob: f.blob, name: f.name } : { blob: f.blob })) }],
  });
  const empty = { "body.regOriginal": [], "body.regAt": Date.now() };
  for (const k of REG) empty[`body.${regKey(k)}`] = "";
  await ctx.host.resources.update(res.id, empty);
  try {
    await ctx.host.ui.open(`resource:${r.letter}`);
  } catch {
    // The register lists it.
  }
  return { output: { type: "text", text: say(ctx, "register.done", { name }) }, summary: { message: say(ctx, "register.done", { name }) } };
}
