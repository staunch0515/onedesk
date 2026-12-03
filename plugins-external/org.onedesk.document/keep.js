// Keeping (留存, docs/blueprint/stages/6-two-people.md §7): a document signed to the last level (a receipt, a
// certificate, a contract's final text) is a finished paper — it stays here, the other party gets a copy to keep. A
// voided one is sent too, as the written notice that it is void (§7.7): its facts say it reverses the document's own
// number. Through `onedesk.letter/1` the inbox asks for “keep” (`tasks`) and what the paper says without this plugin
// (`keep`); “Send to the other party” asks the letters plugin (`onedesk.compose/1`) for a letter with it attached.

import { allWords, enteredOf, NONE, say, str } from "./common.js";
import { prepared, readingOf, stateOf } from "./doc.js";
import { letterTasks, letterTodo } from "./signoff.js";

export const COMPOSE = "onedesk.compose/1";
/** What a voided document's number becomes in its notice (`facts.number`); `facts.reverses` is the number itself. */
export const VOID_SUFFIX = "-VOID";
/** `text` of `keep`: at most 64 KB. */
const TEXT_MAX = 64 * 1024;

const isDocument = (res) => String((res && res.kind) || "").split(":").pop() === "document";

/** A document is final when every level has signed, or when it is voided (the notice of it). */
export function keepable(ctx, res) {
  if (!isDocument(res)) return false;
  const st = stateOf(ctx, res);
  return st.done || st.voided;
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

function dayOf(ms) {
  const d = new Date(ms);
  const p = (n) => String(n).padStart(2, "0");
  return `${d.getFullYear()}-${p(d.getMonth() + 1)}-${p(d.getDate())}`;
}

/** What the paper says: its facts (all text; read from its fill-in items by name) and a readable Markdown text. */
export async function slipOf(ctx, res) {
  const body = res.body || {};
  const st = stateOf(ctx, res);
  const p = await prepared(ctx, body.text, enteredOf(body));
  // A fill-in item named, in any language, as the fact (编号 / Number / 番号, …) gives it, as it was written.
  const item = (key) => {
    const names = allWords(ctx, key).map((w) => w.toLowerCase());
    const it = p.items.find((x) => !x.error && names.includes(String(x.name).toLowerCase()));
    return it ? str(p.values[it.name]).trim() : "";
  };
  const number = item("keep.item.number") || str(res.name).trim();
  const last = st.stamps[st.stamps.length - 1];
  const date = item("keep.item.date") || (last && Number.isFinite(last.at) ? dayOf(last.at) : "");
  const facts = {};
  const issuer = item("keep.item.issuer");
  if (issuer) facts.issuer = issuer;
  if (number) facts.number = st.voided ? `${number}${VOID_SUFFIX}` : number;
  if (date) facts.date = date;
  const amount = item("keep.item.amount");
  if (amount) facts.amount = amount;
  const currency = item("keep.item.currency");
  if (currency) facts.currency = currency;
  if (st.voided && number) facts.reverses = number;

  const name = str(res.name).trim();
  const title = number && !name.includes(number) ? `${name} ${number}` : name;
  const lines = [`# ${title}`, ""];
  if (st.voided) lines.push(`**${say(ctx, "status.void")}**`, "");
  lines.push(await readingOf(ctx, res, body), "");
  const signed = st.signed.map((s) => say(ctx, "status.signedBy", { label: s.label, signer: s.signer }));
  if (signed.length) lines.push("---", "", signed.join("　"), "");
  return { facts, text: capText(lines.join("\n")) };
}

/** `tasks`: review and reading (signoff.js), and keeping once final. */
export async function tasksWithKeep(ctx, input) {
  const out = await letterTasks(ctx, input);
  if (ctx.resource && keepable(ctx, ctx.resource)) out.data.tasks.push({ task: "keep", label: say(ctx, "letter.task.keep") });
  return out;
}

/** `todo`: keeping asks nothing to be done — it is done when it is received. */
export async function todoWithKeep(ctx, input) {
  if (input && input.task === "keep") return { output: NONE, data: { state: "done", summary: say(ctx, "letter.task.keep") } };
  return letterTodo(ctx, input);
}

export async function letterKeep(ctx) {
  const res = ctx.resource;
  if (!res || !keepable(ctx, res)) return { failed: { message: say(ctx, "send.notFinal") } };
  return { output: NONE, data: await slipOf(ctx, res) };
}

/** “Send to the other party”: a letter (by the letters plugin) with this document to keep; opened. */
export async function sendAction(ctx) {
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
  const r = await ctx.host.interfaces.call(COMPOSE, "compose", { page: res.id, name: str(res.name), task: "keep" }, { plugin: list[0].plugin });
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
