// Keeping (留存, docs/blueprint/stages/6-two-people.md §7): a posted receipt or issue is a finished slip — the stub
// stays in this ledger, the other party gets the copy to keep. Through `onedesk.letter/1` the inbox asks what can be
// asked of a voucher (`tasks`: “keep”, once posted) and what the slip says without this plugin (`keep`: its facts and a
// Markdown text). “Send to the other party” asks the letters plugin (`onedesk.compose/1`) for a letter with it attached.

import { bookAbove, NONE, num, refOf, round, say, setupOf, str } from "./common.js";
import { ITEM, sheetsOf } from "./posting.js";
import { linesOf, mdTable, shortKind, stateOf } from "./voucher.js";

export const COMPOSE = "onedesk.compose/1";
/** `text` of `keep`: at most 64 KB. */
const TEXT_MAX = 64 * 1024;

/** Only a receipt or an issue, and only once posted (posting is what stamps it final), is kept by the other party. */
export function keepable(ctx, res) {
  const kind = shortKind(res);
  return (kind === "receipt" || kind === "issue") && stateOf(ctx, res).posted;
}

/** The first characters of `text` that fit in `max` bytes of UTF-8. */
export function capText(text, max = TEXT_MAX) {
  let bytes = 0;
  let i = 0;
  for (const ch of text) {
    const c = ch.codePointAt(0);
    const n = c < 0x80 ? 1 : c < 0x800 ? 2 : c < 0x10000 ? 3 : 4;
    if (bytes + n > max) return text.slice(0, i);
    bytes += n;
    i += ch.length;
  }
  return text;
}

async function itemOf(ctx, id) {
  if (!id) return null;
  try {
    const r = await ctx.host.resources.get(id);
    return r && r.kind === ITEM ? r : null;
  } catch {
    return null;
  }
}

/** Each line as it was posted: receipts as written; issues at the price they went out at (from the ledger pages). */
async function slipLines(ctx, res, kind, s) {
  const out = [];
  const lines = linesOf(res.body);
  const posted = new Map();
  for (const l of lines) {
    const item = await itemOf(ctx, l.item);
    if (kind === "issue" && item && !posted.has(item.id)) {
      const list = [];
      for (const sh of await sheetsOf(ctx, item)) for (const pl of sh.lines) if (pl.voucher === res.id) list.push(pl);
      posted.set(item.id, list);
    }
    const qty = num(l.qty);
    let amount;
    let price;
    if (kind === "receipt") {
      amount = str(l.amount) !== "" ? num(l.amount) : round(qty * num(l.price), s.amountDecimals);
      price = str(l.price) !== "" ? num(l.price) : qty ? round(amount / qty, 4) : 0;
    } else {
      const p = item ? (posted.get(item.id) || []).shift() : null;
      amount = p ? num(p.outAmount) : 0;
      price = p ? num(p.outPrice) : 0;
    }
    out.push({ name: item ? item.name : "—", unit: item ? str(item.body && item.body.unit) : "", qty, price, amount });
  }
  return out;
}

/** What the slip says: its facts (all text; the amount as written, never a float) and a readable Markdown text. */
export async function slipOf(ctx, res) {
  const body = res.body || {};
  const kind = shortKind(res);
  const book = await bookAbove(ctx, res.id);
  const s = book ? await setupOf(ctx, book.id) : { amountDecimals: 2, unitName: "" };
  const dec = s.amountDecimals;
  const issuer = str(s.unitName).trim() || (book ? str(book.name) : "");
  const lines = await slipLines(ctx, res, kind, s);
  const total = round(lines.reduce((a, l) => a + l.amount, 0), dec).toFixed(dec);
  const no = str(body.no);
  const facts = {};
  if (issuer) facts.issuer = issuer;
  if (no) facts.number = no;
  if (str(body.date)) facts.date = str(body.date);
  facts.amount = total;
  if (body.reverses && str(body.reversesNo)) facts.reverses = str(body.reversesNo);

  const head = [`# ${say(ctx, `kind.${kind}`)}${no ? ` ${no}` : ""}`, ""];
  const meta = [];
  if (body.reverses) meta.push(`**${say(ctx, "status.reversing", { no: str(body.reversesNo) })}**`);
  if (issuer) meta.push(say(ctx, "keep.issuer", { name: issuer }));
  if (str(body.date)) meta.push(say(ctx, "keep.line", { label: say(ctx, "field.date"), value: str(body.date) }));
  if (str(body.party)) meta.push(say(ctx, "keep.line", { label: say(ctx, kind === "receipt" ? "field.supplier" : "field.department"), value: str(body.party) }));
  if (str(body.handler)) meta.push(say(ctx, "keep.line", { label: say(ctx, "field.handler"), value: str(body.handler) }));
  if (str(body.summary)) meta.push(say(ctx, "keep.line", { label: say(ctx, "field.summary"), value: str(body.summary) }));
  const table = mdTable(
    ["item", "unit", "qty", "price", "amount"].map((c) => say(ctx, `keep.col.${c}`)),
    lines.map((l) => [l.name, l.unit, String(l.qty), String(l.price), l.amount.toFixed(dec)]),
  );
  const text = [...head, meta.join("  \n"), "", table, "", `**${say(ctx, "voucher.total", { amount: total })}**`, ""].join("\n");
  return { facts, text: capText(text) };
}

/* ------------------------------------------------------------------ onedesk.letter/1 */

export async function letterTasks(ctx) {
  const res = ctx.resource;
  return { output: NONE, data: { tasks: res && keepable(ctx, res) ? [{ task: "keep", label: say(ctx, "letter.task.keep") }] : [] } };
}

/** Keeping asks nothing to be done: it is done when it is received. */
export async function letterTodo(ctx) {
  return { output: NONE, data: { state: "done", summary: say(ctx, "letter.task.keep") } };
}

export async function letterReply() {
  return { output: NONE, data: {} };
}

export async function letterKeep(ctx) {
  const res = ctx.resource;
  if (!res || !keepable(ctx, res)) return { failed: { message: say(ctx, "send.notFinal") } };
  return { output: NONE, data: await slipOf(ctx, res) };
}

/* ------------------------------------------------------------------ “Send to the other party” */

/** A letter (by the letters plugin) with this voucher to keep, to its counterparty if one is chosen; opened. */
export async function sendAction(ctx, input) {
  const res = ctx.resource;
  const fail = (key) => ({ failed: { message: say(ctx, key) } });
  if (!res || !keepable(ctx, res)) return fail("send.notFinal");
  let list = [];
  try {
    list = await ctx.host.interfaces.list(COMPOSE);
  } catch {
    list = [];
  }
  if (!list || list.length === 0) return fail("send.noLetters");
  const to = refOf((input && input["body.partner"]) ?? (res.body && res.body.partner));
  const r = await ctx.host.interfaces.call(COMPOSE, "compose", { page: res.id, name: str(res.name), task: "keep", ...(to ? { to } : {}) }, { plugin: list[0].plugin });
  const sent = r && r.data && r.data.sent;
  if (!sent) return fail("send.failed");
  try {
    await ctx.host.ui.open(`resource:${sent}`);
  } catch {
    // the link below opens it
  }
  const label = say(ctx, "send.done");
  return { output: { type: "link", label, target: `resource:${sent}` }, summary: { message: label } };
}
