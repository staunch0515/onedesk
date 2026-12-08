// The register's three places for what was not asked for (stage 6.5 §7.4, §8.1–§8.3, D698–D701):
// - screening a push (a call to anyone): the strategy the register chose (`onedesk.match/1`, another plugin's pages)
//   says yes, no or unsure; a blocked sender is no. One strategy, two places that use it: a subscription before it
//   fetches (`onedesk.screen/1` → `screen`), and the register when a push comes through a mailbox (原-6);
// - pushes that did not match: kept below the register without a number, with why; "Take it", "Block this person";
//   deleted after the register's days (default 30);
// - strangers' letters waiting (the kernel keeps them outside the workspace): "Take it", "Don't take it", "Block".

import { day, say, str } from "./common.js";

export const MATCH = "onedesk.match/1";
export const DAYS = 30;
const DAY_MS = 24 * 3600 * 1000;

/** Whether a letter received is a push to screen: a call to anyone that came through a mailbox (not a subscription). */
export const isPush = (info) => !!(info && info.call && typeof info.call === "object" && !(Array.isArray(info.to) && info.to.length) && !info.via && !info.source);

/** The register to screen with: the one named, else the first. */
async function registerFor(ctx, id) {
  if (id) {
    const r = await ctx.host.resources.get(id).catch(() => null);
    if (r && String(r.kind).endsWith(":inbox")) return r;
  }
  const all = (await ctx.host.resources.list({ kind: "inbox" })) || [];
  return all[0] || null;
}

/**
 * Screens a push (§7.4): `{ call, subject, from: { name, fingerprint, known }, via, register? }` → `{ result, why }`.
 * A blocked sender is no (§8.3); no strategy chosen, or one whose plugin is gone, is "take everything"; a strategy
 * that fails is unsure (it is then there to look at, not lost).
 */
export async function screen(ctx, input) {
  const i = input || {};
  const fp = str(i.from && i.from.fingerprint);
  if (fp) {
    const c = ((await ctx.host.letters.contacts().catch(() => [])) || []).find((x) => x.fingerprint === fp);
    if (c && c.blocked) return { result: "no", why: say(ctx, "screen.blocked") };
  }
  const reg = await registerFor(ctx, str(i.register));
  const strategy = str(reg && reg.body && reg.body.strategy);
  if (!strategy) return { result: "yes", why: say(ctx, "screen.all") };
  try {
    const r = await ctx.host.interfaces.call(MATCH, "match", { call: i.call || {}, subject: str(i.subject), from: i.from || {}, via: i.via || {} }, { resource: strategy });
    const d = (r && r.data) || {};
    const result = ["yes", "no", "unsure"].includes(d.result) ? d.result : "unsure";
    return { result, why: str(d.why) };
  } catch (e) {
    // §17: the strategy's plugin uninstalled (or its page deleted) — as with none chosen, everything is taken.
    if (gone(e)) return { result: "yes", why: say(ctx, "screen.gone") };
    return { result: "unsure", why: say(ctx, "screen.failed") };
  }
}

/** Whether nothing answers for the strategy any more: its page or the plugin that implements it is gone. */
function gone(e) {
  if (!e) return false;
  if (e.code === "notFound") return true;
  return e.code === "invalid" && !!e.params && (e.params.reason === "noImplementation" || e.params.reason === "wrongInterface");
}

/** `onedesk.screen/1` → `screen` (for a subscription, before it fetches). */
export async function screenAction(ctx, input) {
  return { output: { type: "none" }, data: await screen(ctx, input) };
}

/**
 * `letter.received` for a push through a mailbox: screened; one that does not match is marked so (no number, not to
 * do) with why. Returns the changes to make on the letter.
 */
export async function screenReceived(ctx, info, register) {
  if (!isPush(info)) return {};
  const s = await screen(ctx, { call: info.call, subject: info.subject, from: info.from, via: { post: true }, register: register && register.id });
  if (s.result === "yes") return { "body.screened": "yes" };
  return { "body.screened": s.result, "body.unmatched": { result: s.result, why: s.why, at: Date.now() } };
}

/** A letter kept below the register that did not match and was not taken. */
export const isUnmatched = (l) => !!(l && l.body && l.body.unmatched && !l.body.takenAt);

/** Whether a letter waits to be screened (a push that came, before `letter.received` marked it). */
export async function waitsForScreen(ctx, letter) {
  if (!letter || (letter.body && letter.body.screened)) return false;
  const info = await ctx.host.letters.info(letter.id).catch(() => null);
  return isPush(info);
}

/** Unmatched pushes older than the register's days go to the recycle bin (§8.1; they can be found again there). */
export async function tidyUnmatched(ctx, register) {
  const days = Number((register.body || {}).unmatchedDays) || DAYS;
  const before = Date.now() - days * DAY_MS;
  for (const l of (await ctx.host.resources.list({ kind: "letter", parent: register.id })) || []) {
    if (isUnmatched(l) && Number(l.body.unmatched.at || 0) < before) await ctx.host.resources.delete(l.id).catch(() => {});
  }
}

/** The register's two lists: strangers' letters waiting, pushes that did not match. */
export async function screenViews(ctx, register, letters) {
  const view = [];
  let pending = [];
  try {
    pending = (await ctx.host.letters.pending()) || [];
  } catch {
    // A host without it (the web version before 6.5): nothing waits.
  }
  if (pending.length) {
    view.push({ type: "text", id: "pendingTitle", text: `**${say(ctx, "pending.title", { n: pending.length })}**`, format: "markdown" });
    view.push({ type: "text", id: "pendingHint", text: say(ctx, "pending.hint"), tone: "muted" });
    view.push({
      type: "table",
      id: "pending",
      columns: ["from", "code", "subject", "at"].map((k) => ({ key: k, label: say(ctx, `col.${k}`) })),
      rows: pending.map((p) => [whoOf(p.from), str(p.from && p.from.code), str(p.subject), day(p.at)]),
      rowKeys: pending.map((p) => str(p.id)),
      rowActions: [
        { id: "pendingAccept", label: say(ctx, "pending.accept"), icon: "check" },
        { id: "pendingDecline", label: say(ctx, "pending.decline"), icon: "x" },
        { id: "pendingBlock", label: say(ctx, "pending.block"), icon: "ban" },
      ],
    });
  }
  const unmatched = letters.filter(isUnmatched);
  if (unmatched.length) {
    const infos = [];
    for (const l of unmatched) infos.push({ l, info: await ctx.host.letters.info(l.id).catch(() => null) });
    view.push({ type: "text", id: "unmatchedTitle", text: `**${say(ctx, "unmatched.title", { n: unmatched.length })}**`, format: "markdown" });
    view.push({ type: "text", id: "unmatchedHint", text: say(ctx, "unmatched.hint", { days: Number((register.body || {}).unmatchedDays) || DAYS }), tone: "muted" });
    view.push({
      type: "table",
      id: "unmatched",
      columns: ["subject", "from", "why"].map((k) => ({ key: k, label: say(ctx, `col.${k}`) })),
      rows: infos.map(({ l, info }) => [str(info && info.subject) || l.name, whoOf(info && info.from), `${l.body.unmatched.result === "unsure" ? "? " : ""}${str(l.body.unmatched.why)}`]),
      rowKeys: infos.map(({ l }) => l.id),
      rowTargets: infos.map(({ l }) => `resource:${l.id}`),
      rowActions: [
        { id: "unmatchedTake", label: say(ctx, "unmatched.take"), icon: "check" },
        { id: "unmatchedBlock", label: say(ctx, "pending.block"), icon: "ban" },
      ],
    });
  }
  return view;
}

const whoOf = (f) => {
  if (!f) return "";
  const name = str(f.name);
  return f.org ? `${name}（${str(f.org)}）` : name || str(f.fingerprint);
};

/** The register's row buttons for the two lists. */
export const SCREEN_EVENTS = ["pendingAccept", "pendingDecline", "pendingBlock", "unmatchedTake", "unmatchedBlock"];

export async function screenEvent(ctx, event) {
  const row = str(ctx.row);
  switch (event) {
    case "pendingAccept":
      await ctx.host.letters.accept(row);
      return { message: say(ctx, "pending.accepted") };
    case "pendingDecline":
      await ctx.host.letters.decline(row);
      return { message: say(ctx, "pending.declined") };
    case "pendingBlock": {
      const p = ((await ctx.host.letters.pending()) || []).find((x) => str(x.id) === row);
      if (p && p.from && p.from.fingerprint) await ctx.host.letters.block(p.from.fingerprint, true);
      return { message: say(ctx, "pending.blocked") };
    }
    case "unmatchedTake":
      await ctx.host.resources.update(row, { "body.takenAt": Date.now(), "body.screened": "taken" });
      return { message: say(ctx, "unmatched.taken") };
    case "unmatchedBlock": {
      const info = await ctx.host.letters.info(row).catch(() => null);
      const fp = info && info.from && info.from.fingerprint;
      if (fp) await ctx.host.letters.block(fp, true);
      await ctx.host.resources.delete(row).catch(() => {});
      return { message: say(ctx, "pending.blocked") };
    }
    default:
      return undefined;
  }
}

/** The register's settings for pushes: which strategy, how long unmatched ones stay. */
export function screenSettings(ctx) {
  return [
    { name: "strategy", label: say(ctx, "field.strategy"), kind: "ref", kinds: [`@implements:${MATCH}`], bind: "body.strategy", hint: say(ctx, "field.strategyHint") },
    { name: "unmatchedDays", label: say(ctx, "field.unmatchedDays"), kind: "number", bind: "body.unmatchedDays" },
  ];
}
