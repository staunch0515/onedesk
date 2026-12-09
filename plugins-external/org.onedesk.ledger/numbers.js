// Voucher numbers (docs/blueprint/stages/5-voucher-numbers.md, D650–D654): the register (单据簿) numbers the vouchers,
// as numbers are printed on a paper voucher book; a voucher only takes one. The register keeps, in its own body, one
// key per thing so two copies never write the same key:
//   pad-<copy>   one pad (本) per copy that numbers: { mark, holder, holderName, opened, was? }
//   no-<voucher> the stub (存根) of every number given: { no, pad, kind, month, seq, at, summary }
//   dup-<voucher> a signed voucher whose number another has too: { no, nth, at }
//   strategy     "each" (每处一本, default) | "one" (只在一处开, at `oneAt`)
// A ledger's stubs are all its registers' together. A voucher without a stub (made before 0.3.0) counts as numbered
// from the old pad (no mark). A book with a master copy (stage 7) numbers only where the master copy is (D653).

import { bookAbove, contentsOf, full, say, str, today, VOUCHERS } from "./common.js";

export const PREFIX = { receipt: "RK", issue: "CK", count: "PD" };
const kindOf = (r) => str(r && r.kind).slice(str(r && r.kind).lastIndexOf(":") + 1);
const stamped = (r) => Array.isArray(r && r.stamps) && r.stamps.length > 0;

/** This copy: `{ id, name }` (D650). An older OneDesk without it: one copy, called "here". */
export async function thisCopy(ctx) {
  try {
    const d = await ctx.host.device();
    if (d && d.id) return { id: str(d.id), name: str(d.name) };
  } catch {
    // older kernel
  }
  return { id: "here", name: "" };
}

/** Marks in order: "" (the first pad), then B…Z, AA, AB… ("A" is never used: it reads like the first pad). */
export function markAt(i) {
  if (i === 0) return "";
  if (i < 26) return String.fromCharCode(65 + i);
  let k = i + 1;
  let s = "";
  while (k > 0) {
    k -= 1;
    s = String.fromCharCode(65 + (k % 26)) + s;
    k = Math.floor(k / 26);
  }
  return s;
}
function nextMark(used) {
  for (let i = 0; i < 10000; i++) {
    const m = markAt(i);
    if (!used.has(m)) return m;
  }
  return "Z" + used.size;
}

/** The serial part of `no` after `prefix`, when it is all digits. */
function serial(no, prefix) {
  if (!no.startsWith(prefix)) return 0;
  const rest = no.slice(prefix.length);
  return /^\d+$/.test(rest) ? Number(rest) : 0;
}

/** Everything about the numbers of a book, read the same on every copy. */
export async function ledgerNumbers(ctx, bookId) {
  const c = await contentsOf(ctx, bookId);
  const regs = [];
  for (const n of c.vouchers) {
    const r = await ctx.host.resources.get(n.id);
    if (r) regs.push(r);
  }
  const vouchers = [];
  for (const k of VOUCHERS) for (const n of c[k]) vouchers.push(n);
  const pos = new Map();
  // the book's order (the same on every copy after syncing)
  {
    let i = 0;
    const r = await ctx.host.resources.tree(bookId, { limit: 20000 });
    for (const n of r.nodes) pos.set(n.id, i++);
  }
  const live = new Map();
  for (const n of vouchers) {
    const r = await ctx.host.resources.get(n.id);
    if (r) live.set(r.id, r);
  }
  const stubs = new Map();
  const pads = [];
  const dups = new Map();
  for (const r of regs) {
    for (const [k, v] of Object.entries(r.body || {})) {
      if (!v || typeof v !== "object") continue;
      if (k.startsWith("no-") && !stubs.has(k.slice(3))) stubs.set(k.slice(3), { ...v, reg: r.id });
      else if (k.startsWith("pad-")) pads.push({ id: k.slice(4), ...v, reg: r.id });
      else if (k.startsWith("dup-")) dups.set(k.slice(4), v);
    }
  }
  const first = regs[0] ? regs[0].body || {} : {};
  let strategy = first.strategy === "one" ? "one" : "each";
  let oneAt = str(first.oneAt);
  let oneAtName = str(first.oneAtName);
  let master = null;
  try {
    const s = await ctx.host.units.status(bookId);
    if (s && s.master) master = { here: !!s.masterHere };
  } catch {
    // not shared, or no stage 7 here
  }
  if (master) strategy = "one";
  // What each voucher's number is now: the live voucher's, else its stub's.
  const entries = [];
  const seen = new Set();
  for (const [vid, st] of stubs) {
    const r = live.get(vid);
    entries.push({ vid, no: str(r ? r.body && r.body.no : st.no) || str(st.no), stub: st, res: r || null, at: Number(st.at) || 0, pos: pos.has(vid) ? pos.get(vid) : Infinity });
    seen.add(vid);
  }
  for (const [vid, r] of live) {
    if (seen.has(vid)) continue;
    const no = str(r.body && r.body.no);
    entries.push({ vid, no, stub: null, res: r, legacy: !!no, at: 0, pos: pos.has(vid) ? pos.get(vid) : Infinity });
  }
  // §4.3: pads of one mark — the first opened keeps it.
  const effective = new Map();
  const used = new Set(pads.map((p) => str(p.mark)));
  const byMark = new Map();
  for (const p of [...pads].sort((a, b) => (Number(a.opened) || 0) - (Number(b.opened) || 0) || (a.id < b.id ? -1 : 1))) {
    const m = str(p.mark);
    if (!byMark.has(m)) {
      byMark.set(m, p.id);
      effective.set(p.id, m);
    } else {
      const n = nextMark(used);
      used.add(n);
      effective.set(p.id, n);
    }
  }
  // §4.6: one number, several vouchers — the earlier keeps it: one numbered before 0.3.0 (no stub; earlier in the
  // book first), then by when the number was given (then the voucher's id). The same on every copy.
  const groups = new Map();
  for (const e of entries) if (e.no) (groups.get(e.no) || groups.set(e.no, []).get(e.no)).push(e);
  const nth = new Map();
  for (const g of groups.values()) {
    if (g.length < 2) continue;
    g.sort((a, b) => (a.stub ? 1 : 0) - (b.stub ? 1 : 0) || (a.stub ? 0 : a.pos - b.pos) || a.at - b.at || (a.vid < b.vid ? -1 : 1));
    g.forEach((e, i) => i > 0 && nth.set(e.vid, i + 1));
  }
  return { regs, pads, effective, stubs, dups, entries, nth, strategy, oneAt, oneAtName, master, live };
}

/** Whether this copy gives numbers in the book: `{ ok }` or `{ ok: false, where }`. */
export function mayNumber(info, me) {
  if (info.master) return info.master.here ? { ok: true } : { ok: false, where: "master" };
  if (info.strategy === "one" && info.oneAt && info.oneAt !== me.id) return { ok: false, where: info.oneAtName || "?" };
  return { ok: true };
}

/** The register a voucher's stub goes in: the one it is under, else the first in the book. */
async function registerOf(ctx, info, vid) {
  let cur = vid;
  for (let i = 0; i < 16 && cur; i++) {
    const r = await ctx.host.resources.search({ ids: [cur] });
    const n = (Array.isArray(r) ? r : r.items || [])[0];
    if (!n) break;
    if (i > 0 && n.kind === full("vouchers")) return n.id;
    cur = n.parent;
  }
  return info.regs[0] ? info.regs[0].id : null;
}

/** This copy's pad in the book, taken if it has none (§4.2). */
async function myPad(ctx, info, me) {
  const mine = info.pads.find((p) => p.id === me.id);
  if (mine) {
    const m = info.effective.get(mine.id) ?? str(mine.mark);
    if (m !== str(mine.mark)) {
      // §4.3: another pad opened first with this mark; write the new one down, with the old.
      await ctx.host.resources.update(mine.reg, { [`body.pad-${mine.id}`]: { ...strip(mine), mark: m, was: str(mine.mark) } });
    }
    return m;
  }
  const reg = info.regs[0];
  const mark = info.pads.length === 0 ? "" : nextMark(new Set([...info.pads.map((p) => str(p.mark)), ...info.effective.values()]));
  const pad = { mark, holder: me.id, holderName: me.name, opened: Date.now() };
  await ctx.host.resources.update(reg.id, { [`body.pad-${me.id}`]: pad });
  info.pads.push({ id: me.id, ...pad, reg: reg.id });
  info.effective.set(me.id, mark);
  return mark;
}
const strip = (p) => {
  const o = { ...p };
  delete o.id;
  delete o.reg;
  return o;
};

/** Gives voucher `v` its number: the next of its kind and month in this copy's pad. */
async function give(ctx, info, me, v) {
  const kind = kindOf(v);
  const date = str(v.body && v.body.date) || today();
  const mark = info.master || info.strategy === "one" ? "" : await myPad(ctx, info, me);
  const prefix = `${PREFIX[kind]}-${date.slice(0, 4)}${date.slice(5, 7)}-${mark}`;
  let n = 0;
  for (const e of info.entries) {
    n = Math.max(n, serial(e.no, prefix));
    if (e.stub) n = Math.max(n, serial(str(e.stub.no), prefix));
  }
  const no = `${prefix}${String(n + 1).padStart(3, "0")}`;
  const reg = await registerOf(ctx, info, v.id);
  await ctx.host.resources.update(v.id, { "body.no": no, ...(str(v.body && v.body.date) ? {} : { "body.date": date }) });
  await ctx.host.resources.update(reg, {
    [`body.no-${v.id}`]: { no, pad: info.master || info.strategy === "one" ? "one" : me.id, kind, month: date.slice(0, 7), seq: n + 1, at: Date.now(), summary: str(v.body && v.body.summary) },
  });
  const e = info.entries.find((x) => x.vid === v.id);
  const stub = { no, at: Date.now() };
  if (e) Object.assign(e, { no, stub });
  else info.entries.push({ vid: v.id, no, stub, res: v, at: stub.at, pos: Infinity });
  return no;
}

/**
 * `resource.changed`: a voucher made or changed in a book gets its number from the book's registers — if it has
 * none, or (a draft) if another, earlier voucher has its number (§4.6). A signed one keeps its number; the register
 * notes it as a duplicate.
 */
export async function numberVoucher(ctx, event) {
  if (!event || (event.change !== "created" && event.change !== "updated") || !VOUCHERS.some((k) => event.kind === full(k))) return;
  let v = await ctx.host.resources.get(event.id);
  if (!v) return;
  // 0.4.0 (D738): who made it (填制人), for "no auditing your own voucher".
  const by = event.by && typeof event.by === "object" && str(event.by.person) ? { person: str(event.by.person), name: str(event.by.name) } : null;
  if (by && !(v.body && v.body.maker) && !stamped(v)) {
    await ctx.host.resources.update(v.id, { "body.maker": by });
    v = await ctx.host.resources.get(v.id);
  }
  const book = await bookAbove(ctx, v.id);
  if (!book) return;
  const info = await ledgerNumbers(ctx, book.id);
  if (info.regs.length === 0) return;
  const me = await thisCopy(ctx);
  const no = str(v.body && v.body.no);
  if (no) {
    const nth = info.nth.get(v.id);
    if (!nth) return;
    if (stamped(v)) {
      if (!info.dups.has(v.id)) {
        const reg = await registerOf(ctx, info, v.id);
        await ctx.host.resources.update(reg, { [`body.dup-${v.id}`]: { no, nth, at: Date.now() } });
      }
      return;
    }
    if (!mayNumber(info, me).ok) return;
    // a draft with a duplicate number: a new one, from this copy's pad
    const e = info.entries.find((x) => x.vid === v.id);
    if (e) e.no = "";
    await give(ctx, info, me, v);
    return;
  }
  if (!mayNumber(info, me).ok) return;
  if (info.strategy === "one" || info.master) {
    await numberWaiting(ctx, info, me);
    return;
  }
  await give(ctx, info, me, v);
}

/** Numbers the vouchers waiting for one, in the book's order (only where numbers are given). Returns how many. */
async function numberWaiting(ctx, info, me) {
  if (!mayNumber(info, me).ok) return 0;
  const waiting = info.entries.filter((e) => e.res && !e.no && !e.stub).sort((a, b) => a.pos - b.pos || (a.vid < b.vid ? -1 : 1));
  for (const e of waiting) await give(ctx, info, me, e.res);
  return waiting.length;
}

/** `workspace.opened`: the copy that numbers gives numbers to what waits (made on other copies, synced here). */
export async function numberOnOpen(ctx) {
  let regs = [];
  try {
    regs = await ctx.host.resources.list({ kind: "vouchers" });
  } catch {
    return;
  }
  const me = await thisCopy(ctx);
  const books = new Set();
  for (const r of regs) {
    const b = await bookAbove(ctx, r.id);
    if (b && !books.has(b.id)) {
      books.add(b.id);
      await numberWaiting(ctx, await ledgerNumbers(ctx, b.id), me);
    }
  }
}

/** What the voucher page says of its number: waiting (and where it is given), or a duplicate. */
export async function numberNote(ctx, res) {
  if (!res || !res.id) return null;
  const book = await bookAbove(ctx, res.id);
  if (!book) return null;
  const info = await ledgerNumbers(ctx, book.id);
  const no = str(res.body && res.body.no);
  if (!no) {
    if (info.regs.length === 0) return say(ctx, "number.noRegister");
    const may = mayNumber(info, await thisCopy(ctx));
    return may.ok ? say(ctx, "number.waiting") : may.where === "master" ? say(ctx, "number.atMaster") : say(ctx, "number.at", { where: may.where });
  }
  const nth = info.nth.get(res.id);
  if (!nth) return null;
  return stamped(res) ? say(ctx, "number.dupSigned", { nth }) : say(ctx, "number.dupDraft", { nth });
}

/** The register's page: the pads, how numbers are given, and every number by number, gaps explained (§4.8). */
export async function registerView(ctx, res) {
  const book = await bookAbove(ctx, res.id);
  if (!book) return null;
  const info = await ledgerNumbers(ctx, book.id);
  const me = await thisCopy(ctx);
  const view = [];
  const here = say(ctx, "number.thisComputer");
  // How numbers are given.
  const may = mayNumber(info, me);
  const how = info.master
    ? say(ctx, "number.how.master")
    : info.strategy === "one"
      ? say(ctx, "number.how.one", { where: info.oneAt === me.id ? here : info.oneAtName || "?" })
      : say(ctx, "number.how.each");
  view.push({ type: "text", id: "how", text: how, tone: "muted" });
  // The pads, when there is more than one.
  if (info.pads.length > 1) {
    const rows = info.pads
      .slice()
      .sort((a, b) => (Number(a.opened) || 0) - (Number(b.opened) || 0))
      .map((p) => {
        const mark = info.effective.get(p.id) ?? str(p.mark);
        const last = info.entries.filter((e) => e.stub && e.stub.pad === p.id).map((e) => str(e.stub.no)).sort().pop() || "";
        return [mark || say(ctx, "number.noMark"), p.id === me.id ? here : str(p.holderName) || "?", p.opened ? new Date(Number(p.opened)).toISOString().slice(0, 10) : "", last, str(p.was) ? say(ctx, "number.was", { mark: str(p.was) || say(ctx, "number.noMark") }) : ""];
      });
    view.push({ type: "table", id: "pads", columns: ["mark", "holder", "opened", "last", "note"].map((k) => ({ key: k, label: say(ctx, `number.pad.${k}`) })), rows });
  }
  // Every number, by number.
  const list = info.entries.filter((e) => e.no || e.stub).slice().sort((a, b) => (a.no || "~").localeCompare(b.no || "~") || a.pos - b.pos);
  const rows = [];
  const targets = [];
  for (const e of list) {
    const r = e.res;
    const kind = r ? kindOf(r) : str(e.stub && e.stub.kind);
    let state;
    if (!r) state = say(ctx, "number.gone");
    else if (r.deleted) state = say(ctx, "number.trash");
    else if (!e.no) state = say(ctx, "number.waiting");
    else {
      const st = r.stamps && r.stamps.length;
      state = st ? say(ctx, "status.audited") : say(ctx, "status.draft");
      if (r.body && r.body.posted) state = say(ctx, "status.posted");
    }
    if (e.stub && r && str(r.body && r.body.no) && str(r.body.no) !== str(e.stub.no)) state += `　${say(ctx, "number.replaced", { no: str(r.body.no) })}`;
    const nth = info.nth.get(e.vid);
    const no = (e.no || (e.stub && str(e.stub.no)) || say(ctx, "number.none")) + (nth ? `（${say(ctx, "number.dup", { nth })}）` : "");
    rows.push([str(r ? r.body && r.body.date : e.stub && e.stub.month), no, say(ctx, `kind.${kind}`), str(r ? r.body && r.body.summary : e.stub && e.stub.summary), state]);
    targets.push(r ? `resource:${r.id}` : null);
  }
  if (rows.length) view.push({ type: "table", id: "vouchers", columns: ["date", "no", "kind", "summary", "state"].map((k) => ({ key: k, label: say(ctx, `register.${k}`) })), rows, rowTargets: targets });
  else view.push({ type: "text", id: "empty", text: say(ctx, "register.empty"), tone: "muted" });
  const waiting = info.entries.filter((e) => e.res && !e.no && !e.stub).length;
  const actions = [];
  if (!info.master && info.strategy === "each" && !info.pads.some((p) => p.id === me.id)) actions.push({ id: "takePad" });
  if (!info.master && info.strategy === "each") actions.push({ id: "oneHere" });
  if (!info.master && info.strategy === "one") actions.push({ id: "each" });
  if (waiting && may.ok && (info.strategy === "one" || info.master)) {
    actions.push({ id: "numberNow" });
    view.push({ type: "text", id: "waiting", text: say(ctx, "number.waitingHere", { n: waiting }), tone: "muted" });
  }
  return { view, actions: actions.map((a) => a.id) };
}

/** The register's buttons. */
export async function registerEvent(ctx, event) {
  const res = ctx.resource;
  const book = res && res.id ? await bookAbove(ctx, res.id) : null;
  if (!book) return { message: say(ctx, "voucher.alone") };
  const info = await ledgerNumbers(ctx, book.id);
  const me = await thisCopy(ctx);
  const first = info.regs[0];
  if (event === "takePad") {
    await myPad(ctx, info, me);
    return { message: say(ctx, "number.padTaken", { mark: info.effective.get(me.id) || say(ctx, "number.noMark") }) };
  }
  if (event === "oneHere") {
    await ctx.host.resources.update(first.id, { "body.strategy": "one", "body.oneAt": me.id, "body.oneAtName": me.name });
    return { message: say(ctx, "number.oneDone") };
  }
  if (event === "each") {
    await ctx.host.resources.update(first.id, { "body.strategy": "each" });
    return { message: say(ctx, "number.eachDone") };
  }
  if (event === "numberNow") {
    const n = await numberWaiting(ctx, info, me);
    return { message: say(ctx, "number.numbered", { n }) };
  }
  throw new Error(`unknown event ${event}`);
}
