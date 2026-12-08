// Calls a subscription brings (征集, stage 6.5 §7.5, D714): a release list may name letters to anyone that ask for
// answers (`letter` items, with their call copied in by the publisher's kernel). Before fetching one, the register's
// strategy screens it (`onedesk.screen/1` → `screen`, the inbox's): what matches is fetched, checked against its size
// and SHA-256 (L6) and handed to the kernel to take (`host.letters.receive`, which checks the signer is the publisher
// this subscription confirmed, L7); what does not is not fetched, and the page lists it with why, to take anyway.
//
// The state of the calls of a subscription (its body's `calls`): `{ <letter id>: { state, subject, due, file, why, at } }`
//   state: "taken" | "unmatched" (no or unsure) | "closed" (past its date when first seen) | "failed" (tried again next time)

import { DOWNLOADS, MAX_NAME, MAX_TEXT, clean, isWeb, itemAddress, tr } from "./shared.js";

export const SCREEN = "onedesk.screen/1";
/** Most calls a subscription remembers (a list holds at most 1000 items). */
export const MAX_CALLS = 1000;

/** The `letter` items of a list (stage 6.5 §6.4). */
export function letterItems(list) {
  return (list && Array.isArray(list.items) ? list.items : []).filter((i) => i && i.type === "letter" && typeof i.file === "string" && typeof i.id === "string" && i.id);
}

export function callsOf(state) {
  const c = state && state.calls;
  return c && typeof c === "object" && !Array.isArray(c) ? c : {};
}

const today = () => new Date().toISOString().slice(0, 10);
const pastDue = (due) => typeof due === "string" && /^\d{4}-\d{2}-\d{2}/.test(due) && due.slice(0, 10) < today();
const reasonOf = (e) => String((e && e.params && e.params.reason) || (e && e.code) || "failed");

/** What the register says of a call (`{ result, why }`); without an inbox to say it, unsure. */
async function screenOne(ctx, s, item) {
  try {
    const r = await ctx.host.interfaces.call(SCREEN, "screen", {
      call: item.call && typeof item.call === "object" ? item.call : {},
      subject: clean(item.subject, MAX_NAME),
      from: { name: clean(s.name, MAX_NAME), fingerprint: s.root },
      via: { listing: s.address },
    });
    const d = (r && r.data) || {};
    return { result: ["yes", "no", "unsure"].includes(d.result) ? d.result : "unsure", why: clean(d.why, MAX_TEXT) };
  } catch (e) {
    return { result: "unsure", why: tr(ctx, reasonOf(e) === "noImplementation" ? "calls.noInbox" : "calls.screenFailed") };
  }
}

/** The local file of a call: the folder's own file, or a download (checked, L6). Throws `mismatch`/`unreachable`. */
async function fetchOne(ctx, s, item) {
  const want = String(item.sha256 || "").toLowerCase();
  if (!isWeb(s.address)) {
    const p = itemAddress(s.address, item.file);
    const st = await ctx.host.files.stat(p, { sha256: true }).catch(() => null);
    if (!st) throw { params: { reason: "unreachable" } };
    if (st.sha256 !== want || st.size !== item.bytes) throw { params: { reason: "mismatch" } };
    return st.path || p;
  }
  await ctx.host.files.mkdir(DOWNLOADS, { recursive: true }).catch(() => undefined);
  const to = `${DOWNLOADS}/${want}.odletter`;
  const res = await ctx.host.transfer.download({ url: itemAddress(s.address, item.file), to, overwrite: true }).catch(() => null);
  if (!res) throw { params: { reason: "unreachable" } };
  if (res.sha256 !== want || res.bytes !== item.bytes) {
    await ctx.host.files.remove(to).catch(() => undefined);
    throw { params: { reason: "mismatch" } };
  }
  return res.path;
}

/** Fetches a call and has the kernel take it. Returns the entry's new fields. */
export async function takeOne(ctx, s, item) {
  try {
    const path = await fetchOne(ctx, s, item);
    await ctx.host.letters.receive({ path, publisher: s.root });
    return { state: "taken", error: "" };
  } catch (e) {
    const reason = reasonOf(e);
    // Taken before (by hand, or by another subscription to the same place): it is there.
    if (reason === "alreadyReceived") return { state: "taken", error: "" };
    return { state: "failed", error: reason };
  }
}

/**
 * The calls of a checked list (only after the publisher is confirmed and the list is good): each one not seen yet is
 * screened, and fetched and taken when it matches; a failed one is tried again. Returns the new `calls`.
 */
export async function takeCalls(ctx, s) {
  const before = callsOf(s);
  const gone = new Set(((s.list && s.list.withdrawn) || []).map((w) => w && w.file));
  const out = {};
  for (const item of letterItems(s.list)) {
    const seen = before[item.id];
    const base = { subject: clean(item.subject, MAX_NAME), due: clean(item.due || "", 40), file: clean(item.file, MAX_NAME) };
    if (seen && seen.state !== "failed") {
      out[item.id] = { ...seen, ...base };
      continue;
    }
    // Withdrawn before it was taken: not fetched (the page lists the withdrawn files with their reason).
    if (gone.has(item.file)) continue;
    const at = Date.now();
    if (pastDue(item.due) && !seen) {
      out[item.id] = { ...base, state: "closed", why: "", at };
      continue;
    }
    const sc = seen && seen.result === "yes" ? seen : await screenOne(ctx, s, item);
    if (sc.result !== "yes") {
      out[item.id] = { ...base, state: "unmatched", result: sc.result, why: sc.why, at };
      continue;
    }
    out[item.id] = { ...base, result: "yes", why: sc.why || "", at, ...(await takeOne(ctx, s, item)) };
  }
  // Calls no longer in the list are forgotten (what was taken stays in the register).
  return Object.fromEntries(Object.entries(out).slice(-MAX_CALLS));
}

/** "Take it anyway" for the call `id` the page shows as not matched (or past its date, or failed). */
export async function takeAnyway(ctx, s, id) {
  const item = letterItems(s.list).find((i) => i.id === id);
  if (!item) return { calls: callsOf(s), message: tr(ctx, "message.nothing") };
  const r = await takeOne(ctx, s, item);
  const calls = { ...callsOf(s), [id]: { ...(callsOf(s)[id] || {}), subject: clean(item.subject, MAX_NAME), due: clean(item.due || "", 40), file: clean(item.file, MAX_NAME), at: Date.now(), ...r } };
  return { calls, message: r.state === "taken" ? tr(ctx, "calls.taken") : tr(ctx, "calls.failed", { reason: r.error }) };
}

/** How many calls, taken, not matched: "Calls: 12, taken 3, not matched 9". */
export function callCounts(state) {
  const all = Object.values(callsOf(state));
  const n = (st) => all.filter((c) => c && c.state === st).length;
  return { all: all.length, taken: n("taken"), unmatched: n("unmatched"), closed: n("closed"), failed: n("failed") };
}

/** The subscription page's part for calls (its own column, apart from books and plugins). */
export function callsView(ctx, state) {
  const c = callCounts(state);
  if (c.all === 0) return [];
  const parts = [tr(ctx, "calls.summary", { all: c.all, taken: c.taken, unmatched: c.unmatched })];
  if (c.closed) parts.push(tr(ctx, "calls.closedCount", { n: c.closed }));
  if (c.failed) parts.push(tr(ctx, "calls.failedCount", { n: c.failed }));
  const view = [{ type: "text", id: "calls", text: `### ${tr(ctx, "calls.title")}\n\n${parts.join(" · ")}`, format: "markdown" }];
  const rest = Object.entries(callsOf(state)).filter(([, x]) => x && x.state !== "taken");
  if (rest.length) {
    view.push({
      type: "table",
      id: "callsLeft",
      columns: [
        { key: "subject", label: tr(ctx, "col.subject") },
        { key: "due", label: tr(ctx, "col.due") },
        { key: "why", label: tr(ctx, "col.why") },
      ],
      rows: rest.map(([, x]) => [
        clean(x.subject, MAX_NAME) || clean(x.file, MAX_NAME),
        x.due ? (pastDue(x.due) ? tr(ctx, "calls.closed", { due: x.due }) : x.due) : "—",
        x.state === "failed" ? tr(ctx, "calls.failed", { reason: clean(x.error, MAX_NAME) }) : x.state === "closed" ? tr(ctx, "calls.closedWhy") : clean(x.why, MAX_TEXT) || tr(ctx, `calls.result.${x.result === "no" ? "no" : "unsure"}`),
      ]),
      rowKeys: rest.map(([id]) => id),
      rowActions: [{ id: "takeCall", label: ctx.t("action.takeCall"), icon: "inbox" }],
    });
  }
  return view;
}
