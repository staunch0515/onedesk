// The registers (收文簿, 发文簿; docs/redesign/book.md §35.5): one line per letter received or sent, with its state.

import { day, overdue, say, str, whoText } from "./common.js";
import { inboxSettings, onlyKeep, reversals } from "./keep.js";
import { registerButtons, registerForm, registerIsOpen, sourceShort, withFiled } from "./voucher.js";
import { registerNumbers } from "./numbers.js";

async function kids(ctx, parent, kind) {
  return (await ctx.host.resources.list({ kind, parent })).sort((a, b) => Number(b.createdAt || 0) - Number(a.createdAt || 0));
}

/**
 * A slip's number made short for the State column (its full number is in the other row's Number column):
 * "CK-2026-0002" → "CK-…0002"; a number of one or two parts stays as it is.
 */
export function shortNumber(n) {
  const parts = str(n).trim().split("-");
  return parts.length > 2 ? `${parts[0]}-…${parts[parts.length - 1]}` : str(n).trim();
}

/** The register's columns, in this order: a row is built the same way. */
const COLS = ["inNo", "at", "from", "subject", "state", "issuer", "number", "amount", "due"];

/**
 * 收文簿: its number (收文号, worked out by the register: numbers.js), received date, from whom, what about; for slips kept (stage 6 §7.3) the issuer, number and amount; by when;
 * state (to do, answered, overdue, kept — and reversed). Below: whether to say slips arrived, and the filing rules.
 */
export async function renderInbox(ctx) {
  const res = ctx.resource || {};
  if (!res.id) return { view: [{ type: "text", id: "new", text: say(ctx, "inbox.new"), tone: "muted" }], actions: ["save"] };
  const letters = await kids(ctx, res.id, "letter");
  const { numbers } = await registerNumbers(ctx, res);
  const found = [];
  for (const l of letters) {
    // A filing (§8.3): its slips' facts are its vouchers' own.
    const info = await withFiled(ctx, await ctx.host.letters.info(l.id));
    if (info) found.push({ l, info });
  }
  // Reversals among the slips of this register, by the letter that holds each.
  const slips = [];
  for (const { l, info } of found) for (const k of Array.isArray(info.kept) ? info.kept : []) slips.push({ id: k.page, letter: l.id, facts: k.facts || {} });
  const links = reversals(slips);
  const rows = [];
  const targets = [];
  let todo = 0;
  for (const { l, info } of found) {
    const replied = l.body && l.body.repliedAt;
    const kept = (Array.isArray(info.kept) ? info.kept : [])[0];
    const f = (kept && kept.facts) || {};
    let state;
    if (onlyKeep(info)) {
      const marks = slips.filter((x) => x.letter === l.id).map((x) => links[x.id] || {});
      const by = marks.find((m) => m.reversedBy);
      const rev = marks.find((m) => m.reverses);
      state = by ? say(ctx, "state.reversedBy", { number: shortNumber(by.reversedBy) }) : rev ? say(ctx, "state.reverses", { number: shortNumber(rev.reverses) }) : say(ctx, "state.kept");
    } else {
      state = replied ? say(ctx, "state.replied") : overdue(info.due, Date.now()) ? say(ctx, "state.overdue") : say(ctx, "state.todo");
      if (!replied) todo += 1;
    }
    const amount = f.amount ? (f.currency ? `${f.amount} ${f.currency}` : f.amount) : "";
    rows.push([numbers.get(l.id) || "", day(info.at), info.source ? sourceShort(ctx, info.source) : whoText(ctx, info.from), str(info.subject), state, str(f.issuer), str(f.number), amount, str(info.due)]);
    targets.push(`resource:${l.id}`);
  }
  // The form “Register a voucher” only when asked for, above the list (§8.4).
  const view = registerIsOpen(ctx) ? registerForm(ctx) : [];
  view.push({ type: "text", id: "hint", text: say(ctx, rows.length ? "inbox.count" : "inbox.empty", { n: rows.length, todo }), tone: "muted" });
  // The state next to what it is about (it must show on a narrow window); a column empty in every row is left out.
  const cols = COLS.map((_, i) => i).filter((i) => i < 5 || rows.some((r) => r[i]));
  if (rows.length)
    view.push({
      type: "table",
      id: "letters",
      columns: cols.map((i) => ({ key: COLS[i], label: say(ctx, `col.${COLS[i]}`) })),
      rows: rows.map((r) => cols.map((i) => r[i])),
      rowTargets: targets,
    });
  view.push(inboxSettings(ctx));
  return { view, actions: registerButtons(ctx) };
}

/** 发文簿: its number (发文号, a draft has none), sent date, what about, how many asked, how many answered. */
export async function renderOutbox(ctx) {
  const res = ctx.resource || {};
  if (!res.id) return { view: [{ type: "text", id: "new", text: say(ctx, "outbox.new"), tone: "muted" }] };
  const sent = await kids(ctx, res.id, "sent");
  const { numbers } = await registerNumbers(ctx, res);
  const rows = [];
  const targets = [];
  for (const s of sent) {
    const b = s.body || {};
    if (!b.sentAt) {
      rows.push(["", "—", str(b.subject) || s.name, "", "", say(ctx, "state.draft")]);
    } else {
      const info = await ctx.host.letters.info(s.id);
      const n = info && Array.isArray(info.to) ? info.to.length : 0;
      const got = info && Array.isArray(info.replies) ? info.replies.length : 0;
      rows.push([numbers.get(s.id) || "", day(b.sentAt), str(b.subject), n ? String(n) : say(ctx, "outbox.anyone"), String(got), overdue(b.due, Date.now()) && got < n ? say(ctx, "state.overdue") : str(b.due)]);
    }
    targets.push(`resource:${s.id}`);
  }
  const view = [];
  if (rows.length)
    view.push({
      type: "table",
      id: "sent",
      columns: ["outNo", "at", "subject", "to", "answered", "due"].map((k) => ({ key: k, label: say(ctx, `col.${k}`) })),
      rows,
      rowTargets: targets,
    });
  else view.push({ type: "text", id: "empty", text: say(ctx, "outbox.empty"), tone: "muted" });
  return { view };
}
