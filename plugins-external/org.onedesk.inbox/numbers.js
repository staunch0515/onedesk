// The registers as books' registers (书-29, stage 6 §7.5, D588, D589): 收文簿 and 发文簿 play the role "register" in a
// book (interface `onedesk.book/1`), letters received and sent are its pages. A register numbers its letters as a
// clerk does in the real register: the moment a letter comes in or goes out it is entered with the next number of the
// year — 收文号 / 发文号 `2026-0012` — and that number never changes (user 2026-12-04: a register's number is a voucher;
// 书-6's "numbers follow the order" is for a book's chapters only).
//
// The entries are the register's own record, not the letter's: one body key per letter, `no-<letter id>` →
// `{ no, at, subject }`, so two computers entering letters at the same time never write the same field (sync goes
// field by field). A letter deleted keeps its row ("deleted"); purged, the row stays with its number, date and subject
// ("purged": true) and the number is not given again. Numbers go on from the year's highest; gaps are not filled.
//
// Two computers offline can both give the same number (sent letters; or registering by hand). Then the entry that was
// made first (its time, then the letter's id) keeps it; each later one is `<number>-2`, `-3` …, shown at once by the
// same rule on every computer, and written down (with `was`) the next time this register enters a letter.

import { str } from "./common.js";
import { isUnmatched, waitsForScreen } from "./screen.js";

/** What this plugin's kinds are in a book. Vouchers and routing slips are left out: filed into a book they read as body. */
export const ROLES = {
  kinds: [
    { kind: "inbox", role: "register", part: "back", single: false, container: false, numbering: "none" },
    { kind: "outbox", role: "register", part: "back", single: false, container: false, numbering: "none" },
    { kind: "letter", role: "letter", part: "none", single: false, container: false, numbering: "none" },
    { kind: "sent", role: "letter", part: "none", single: false, container: false, numbering: "none" },
  ],
};

/** The register's own kind of letter: received ones in 收文簿, sent ones in 发文簿. */
const HOLDS = { inbox: "letter", outbox: "sent" };
const REGISTER_OF = { letter: "inbox", sent: "outbox" };
const PREFIX = "no-";

const short = (kind) => String(kind || "").split(":").pop();
const keyOf = (id) => `${PREFIX}${id}`;

/** The register's entries: `[{ id, no, at, subject, purged?, was? }]` (the letter's id from the key). */
export function entriesOf(register) {
  const b = (register && register.body) || {};
  const out = [];
  for (const [k, v] of Object.entries(b)) {
    if (!k.startsWith(PREFIX) || !v || typeof v !== "object" || typeof v.no !== "string") continue;
    out.push({ ...v, id: k.slice(PREFIX.length) });
  }
  return out;
}

const byTime = (a, b) => Number(a.at || 0) - Number(b.at || 0) || (a.id < b.id ? -1 : a.id > b.id ? 1 : 0);

/**
 * Each entry's number as shown: its own, except where two computers gave the same one — the first made keeps it, the
 * others are `-2`, `-3` … in the order they were made. Map letter id → number.
 */
export function settle(entries) {
  const groups = new Map();
  for (const e of [...entries].sort(byTime)) {
    if (!groups.has(e.no)) groups.set(e.no, []);
    groups.get(e.no).push(e);
  }
  const taken = new Set(entries.map((e) => e.no));
  const out = new Map();
  for (const [no, list] of groups) {
    out.set(list[0].id, no);
    let k = 1;
    for (const e of list.slice(1)) {
      let n;
      do n = `${no}-${++k}`;
      while (taken.has(n));
      taken.add(n);
      out.set(e.id, n);
    }
  }
  return out;
}

/** The next number of `year` after the highest given (gaps, from letters purged or anything else, are not filled). */
export function nextNumber(entries, year) {
  let max = 0;
  for (const e of entries) {
    const [y, n] = e.no.split("-");
    if (y === String(year)) max = Math.max(max, parseInt(n, 10) || 0);
  }
  return `${year}-${String(max + 1).padStart(4, "0")}`;
}

/** When a letter counts: received when it came into the register; sent when it went out (a draft has none). */
function when(r) {
  return short(r.kind) === "sent" ? Number((r.body && r.body.sentAt) || 0) : Number(r.createdAt || 0) || Date.now();
}

/**
 * Enters in `register` every letter it holds that is not entered yet (a letter that came or went now; letters from
 * before 0.7.0 the first time), in time order, each with the next number of its year; and writes down numbers
 * settled after two computers gave the same one. Writes nothing when there is nothing to enter.
 */
export async function enter(ctx, register) {
  const kind = HOLDS[short(register && register.kind)];
  if (!kind) return;
  const fresh = await ctx.host.resources.get(register.id);
  if (!fresh) return;
  const entries = entriesOf(fresh);
  const have = new Set(entries.map((e) => e.id));
  const listed = ((await ctx.host.resources.list({ kind, parent: register.id })) || []).filter((r) => !have.has(r.id) && when(r) > 0);
  // Stage 6.5 §8.1: a push is numbered once screened and taken; one that did not match is not entered.
  const letters = [];
  for (const r of listed) if (!isUnmatched(r) && !(await waitsForScreen(ctx, r))) letters.push(r);
  const changes = {};
  const settled = settle(entries);
  for (const e of entries) {
    const shown = settled.get(e.id);
    if (shown !== e.no) {
      const { id, ...rest } = e;
      const was = { ...rest, no: shown, was: e.no };
      changes[`body.${keyOf(id)}`] = was;
      e.no = shown;
    }
  }
  for (const r of letters.sort((a, b) => byTime({ at: when(a), id: a.id }, { at: when(b), id: b.id }))) {
    const at = when(r);
    const no = nextNumber(entries, new Date(at).getFullYear());
    const e = { no, at, subject: str((r.body && r.body.subject) || r.name) };
    entries.push({ ...e, id: r.id });
    changes[`body.${keyOf(r.id)}`] = e;
  }
  if (Object.keys(changes).length) await ctx.host.resources.update(register.id, changes);
}

/** Registers of `kind` that have an entry for `id` (to mark it purged: the letter itself can no longer be read). */
async function registersWith(ctx, kind, id) {
  return ((await ctx.host.resources.list({ kind })) || []).filter((r) => r.body && r.body[keyOf(id)]);
}

/**
 * `resource.changed`: a letter came into a register or was sent → entered; a letter purged → its row says so (number,
 * date and subject stay). Deleting and restoring change nothing: the row is kept, and the letter, back, has its number.
 */
export async function onLetterChanged(ctx, e) {
  const kind = short(e && e.kind);
  if (!REGISTER_OF[kind]) return;
  if (e.change === "purged") {
    for (const reg of await registersWith(ctx, REGISTER_OF[kind], e.id)) {
      const entry = reg.body[keyOf(e.id)];
      if (!entry.purged) await ctx.host.resources.update(reg.id, { [`body.${keyOf(e.id)}`]: { no: entry.no, at: entry.at, subject: entry.subject, ...(entry.was ? { was: entry.was } : {}), purged: true } });
    }
    return;
  }
  if (e.change !== "created" && e.change !== "updated" && e.change !== "restored") return;
  const letter = await ctx.host.resources.get(e.id);
  if (!letter || !letter.parentId) return;
  const register = await ctx.host.resources.get(letter.parentId);
  if (register && short(register.kind) === REGISTER_OF[kind]) await enter(ctx, register);
}

/**
 * The register's rows as shown: its entries (numbers settled) with the letter when it is still there, newest first;
 * letters it holds that are not entered yet (just arrived, before the event; or from before 0.7.0) come first with
 * no number. `{ rows: [{ id, no, entry?, letter?, gone? }] }` — `gone`: "deleted", "purged" or "moved".
 */
export async function registerRows(ctx, register) {
  const kind = HOLDS[short(register && register.kind)];
  if (!kind) return [];
  const entries = entriesOf(register);
  const shown = settle(entries);
  const letters = (await ctx.host.resources.list({ kind, parent: register.id })) || [];
  const here = new Map(letters.map((r) => [r.id, r]));
  const rows = [];
  const waiting = letters.filter((r) => !shown.has(r.id)).sort((a, b) => Number(b.createdAt || 0) - Number(a.createdAt || 0));
  for (const r of waiting) rows.push({ id: r.id, no: "", letter: r });
  const entered = [...entries].sort((a, b) => -byTime(a, b));
  for (const e of entered) {
    let letter = here.get(e.id) || null;
    let gone;
    if (!letter) {
      if (e.purged) gone = "purged";
      else {
        letter = await ctx.host.resources.get(e.id).catch(() => null);
        gone = letter ? "moved" : "deleted";
      }
    }
    rows.push({ id: e.id, no: shown.get(e.id), entry: e, letter, gone });
  }
  return rows;
}

/** A letter's number, from the register that holds it, or else any register that entered it ("" when none has). */
export async function numberOf(ctx, letter) {
  if (!letter) return "";
  const kind = REGISTER_OF[short(letter.kind)];
  if (!kind) return "";
  try {
    const parent = letter.parentId ? await ctx.host.resources.get(letter.parentId) : null;
    const regs = parent && short(parent.kind) === kind ? [parent] : [];
    for (const r of await registersWith(ctx, kind, letter.id)) if (!regs.some((x) => x.id === r.id)) regs.push(r);
    for (const reg of regs) {
      const no = settle(entriesOf(reg)).get(letter.id);
      if (no) return no;
    }
  } catch {
    // No number shown.
  }
  return "";
}

