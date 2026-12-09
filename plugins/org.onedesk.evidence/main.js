// The register of evidence (存证簿, docs/blueprint/stages/7-0-signature-agility.md §7.8, §8, D625–D633). Like an
// archive's register of deposits: what came in and went out signed is kept unchanged by the kernel (originals); this
// book, at its time each day, puts the new ones into a volume, has this computer sign the volume's root (a `sig`
// witness) and asks the witnesses on its list to witness it too — public time-stamp services, the registry's postmark,
// colleagues — so that later it can be shown that each was there by then and has not changed since. One page per
// volume; the book's own page holds the rules (which originals, how often, how many witnesses besides this person),
// the list of witnesses with what is sent to each, whom this person takes as a witness, and the volumes.
//
// What it may do is the kernel's `host.evidence.*` (`requires.evidence`): list the originals, make a volume, have this
// device witness it (only from the person's own act or this book's own alarm), keep a witness, write one item's proof
// out. Whom it asks and when: `witnesses.js`.

import { counted, dayOf, hostOf, say, shortWhen, str, whenOf } from "./text.js";
import { ANSWER_EVERY, answerAsks, askAll, DEFAULT_MIN, minOf, nameOf, nextDue, othersTaken, pendingAsks, recordOf, WITNESS, witnessesOf } from "./witnesses.js";

export { DEFAULT_MIN, minOf };

export { counted, dayOf, say } from "./text.js";

const PLUGIN = "org.onedesk.evidence";
const VOLUME = "volume";
const DAY = 24 * 3600 * 1000;
export const DEFAULT_TIME = "09:00";
/** What a rule takes. `all` also takes this computer's account-page summaries (7-0 §7.3). */
export const WHATS = {
  all: null,
  letters: ["letter-in", "letter-out", "reply-in", "reply-out", "proposal-in", "proposal-out"],
  stamps: ["stamp"],
  books: ["package-out", "package-in"],
};
export const EVERY = ["day", "week", "month"];
/** Witnesses a volume needs besides this person's own computers, unless the rule says otherwise (D633). */
/** Most rows a volume's page lists (a volume may hold many thousands). */
const MAX_ROWS = 500;

/** A fingerprint in groups of eight, so that a narrow page wraps it between groups, never inside one. */
export const grouped = (hex) => str(hex).replace(/(.{8})(?=.)/g, "$1 ");

/** `HH:MM` → [hours, minutes], or null. */
export function parseTime(s) {
  const m = /^(\d{1,2}):(\d{2})$/.exec(str(s).trim());
  if (!m) return null;
  const h = Number(m[1]);
  const mi = Number(m[2]);
  return h < 24 && mi < 60 ? [h, mi] : null;
}

/** The body as the person sees it now: what is typed and not saved over what is saved. */
function bodyNow(ctx) {
  const b = Object.assign({}, (ctx.resource && ctx.resource.body) || {});
  if (ctx.draft) for (const [k, v] of Object.entries(ctx.draft)) if (k.startsWith("body.")) b[k.slice(5)] = v;
  return b;
}

/** How many witnesses besides this person a rule wants: a whole number from 0 to 9, else the default. */

/** The rules as kept: which originals, how often, how many witnesses besides this person. A row left half filled
 * counts as “all, every day, one witness”. */
export function rulesOf(b) {
  return (Array.isArray(b && b.rules) ? b.rules : [])
    .filter((r) => r && typeof r === "object")
    .map((r) => ({ what: Object.prototype.hasOwnProperty.call(WHATS, r.what) ? r.what : "all", every: EVERY.includes(r.every) ? r.every : "day", min: minOf(r.min) }));
}

/** The key a rule's last volume is noted under. */
const ruleKey = (r) => `${r.what}/${r.every}`;

/** Whether a rule is due at `now`, its last volume made at `last` (ms, or none). */
export function isDue(r, last, now) {
  if (!last) return true;
  if (r.every === "day") return dayOf(last) !== dayOf(now);
  if (r.every === "week") return now - last >= 7 * DAY - 3600 * 1000;
  const a = new Date(last);
  const b = new Date(now);
  return a.getFullYear() !== b.getFullYear() || a.getMonth() !== b.getMonth();
}

/** 7-5 §9.3 (D661): how many days before a lock or digest retires the register renews its volumes — 90, or more if the
 * person set more (never fewer). */
export const DEFAULT_RENEW_DAYS = 90;
export function renewDaysOf(b) {
  const n = Number(b && b.renewDays);
  return Number.isFinite(n) && n > DEFAULT_RENEW_DAYS ? Math.min(Math.floor(n), 3650) : DEFAULT_RENEW_DAYS;
}

/**
 * 7-5 §9.3: what is due to be renewed at `now` from the table in force (`items`: `{ name, kind, status, since }`): each
 * signature lock or digest retiring within `days` days and not renewed for yet (`done`: keys `name@since`), and the
 * digest to renew with — one in use and not itself retiring, `sha256` first. `{ keys, hash }`, or null.
 */
export function renewalDue(items, now, days, done) {
  const list = Array.isArray(items) ? items : [];
  const due = list.filter((e) => (e.kind === "sign" || e.kind === "hash") && e.status === "retired" && e.since > now && e.since - now <= days * DAY && !(done && done[`${e.name}@${e.since}`]));
  if (!due.length) return null;
  const hashes = list.filter((e) => e.kind === "hash" && e.status === "inUse").map((e) => e.name);
  const hash = hashes.includes("sha256") ? "sha256" : hashes[0];
  return hash ? { keys: due.map((e) => `${e.name}@${e.since}`), hash } : null;
}

/** Renews every volume of the book in one new volume when a lock or digest they rely on retires soon (7-0 §7.7). The
 * new volume is signed and witnessed like any other. `{ made, done }`: the volume made (or null) and the keys renewed. */
export async function renew(ctx, reg, now) {
  const b = reg.body || {};
  const done = Object.assign({}, b.renewed && typeof b.renewed === "object" ? b.renewed : {});
  let table = null;
  try {
    table = await ctx.host.evidence.status({ algorithms: true });
  } catch {
    table = null;
  }
  const due = renewalDue(table && table.items, now, renewDaysOf(b), done);
  if (!due) return { made: null, done };
  const ids = (await ctx.host.resources.list({ kind: VOLUME, parent: reg.id })).filter((v) => v.body && v.body.volume).map((v) => v.body.volume);
  let made = null;
  if (ids.length) {
    const vol = await ctx.host.evidence.volume({ renew: ids, hash: due.hash });
    let signed = true;
    try {
      await ctx.host.evidence.attest(vol.id);
    } catch {
      signed = false;
    }
    await ctx.host.resources.create({ kind: VOLUME, parent: reg.id, name: say(ctx, "volume.renewName", { day: dayOf(now), count: vol.count }), body: { volume: vol.id, min: DEFAULT_MIN } });
    made = { id: vol.id, count: vol.count, signed };
  }
  for (const k of due.keys) done[k] = made ? made.id : true;
  return { made, done };
}

/** The next time the book wakes after `after`: each day at its time. */
export function nextWake(b, after) {
  const [h, mi] = parseTime(b && b.time) || parseTime(DEFAULT_TIME);
  const a = new Date(after);
  for (let i = 0; i < 2; i += 1) {
    const x = new Date(a.getFullYear(), a.getMonth(), a.getDate() + i, h, mi, 0, 0).getTime();
    if (x > after) return x;
  }
  return null;
}

/**
 * Makes the volumes that are due (all of them with `force`): for each rule in order, the originals it takes that are in
 * no volume yet go into a new one, this computer signs it, and a page of it goes under the book. Nothing new, no
 * volume. Returns `{ made: [{ id, count }], last }`.
 */
export async function roll(ctx, reg, { force, now }) {
  const b = reg.body || {};
  const last = Object.assign({}, b.last && typeof b.last === "object" ? b.last : {});
  const made = [];
  for (const r of rulesOf(b)) {
    const key = ruleKey(r);
    if (!force && !isDue(r, last[key], now)) continue;
    last[key] = now;
    const list = await ctx.host.evidence.originals({ unproven: true, what: WHATS[r.what] || undefined });
    const none = !Array.isArray(list) || list.length === 0;
    // “Everything” takes this computer's account pages too: a volume of them alone when they moved on since the last.
    if (none && r.what !== "all") continue;
    let vol;
    try {
      vol = await ctx.host.evidence.volume({ digests: none ? [] : list.map((o) => o.digest), journal: r.what === "all" });
    } catch (e) {
      if (none) continue; // nothing new at all
      throw e;
    }
    let signed = true;
    try {
      await ctx.host.evidence.attest(vol.id);
    } catch {
      // No identity here yet, or the keychain said no: the volume waits; its page offers to sign it.
      signed = false;
    }
    await ctx.host.resources.create({ kind: VOLUME, parent: reg.id, name: say(ctx, "volume.name", { day: dayOf(now), count: vol.count }), body: { volume: vol.id, min: r.min } });
    made.push({ id: vol.id, count: vol.count, signed });
  }
  // 7-5 §9.3: before a lock or digest retires, every volume is renewed once.
  const r = await renew(ctx, reg, now);
  if (r.made) made.push(r.made);
  return { made, last, renewed: r.done };
}

const madeText = (ctx, made) =>
  made.length === 0 ? say(ctx, "roll.nothing") : say(ctx, "roll.made", { volumes: counted(ctx, "n.volumes", made.length), items: counted(ctx, "n.items", made.reduce((n, m) => n + m.count, 0)) });

/* ------------------------------------------------------------------ where a volume stands */

/**
 * Where a volume stands with its witnesses: `{ have, need, done, waiting: [{ name, why, next }], answered: [{ name, state }] }`.
 * Done once as many witnesses besides this person count as its rule asked.
 */
export function standing(ctx, info, record, list, people, min, now) {
  const have = othersTaken(info);
  const need = min === undefined ? DEFAULT_MIN : min;
  const waiting = [];
  for (const w of list) {
    const r = record[w.id];
    if (r && (r.state === "done" || r.state === "declined" || r.state === "gaveUp")) continue;
    waiting.push({ name: nameOf(ctx, w, people), why: r ? r.why || "queued" : "queued", next: r ? r.next : null, sentAt: r ? r.sentAt : null });
  }
  const answered = list.filter((w) => record[w.id] && (record[w.id].state === "declined" || record[w.id].state === "gaveUp")).map((w) => ({ name: nameOf(ctx, w, people), state: record[w.id].state, why: record[w.id].why }));
  return { have, need, done: have >= need, waiting, answered };
}

/** One line on what a witness waits for: “FreeTSA: no answer (no network?); tries again at 10:15”. */
export function waitText(ctx, w, now) {
  const why = say(ctx, `why.${w.why}`);
  const when = w.why === "sent" && w.sentAt ? say(ctx, "why.sentAt", { when: shortWhen(w.sentAt, now) }) : w.next ? say(ctx, "why.next", { when: shortWhen(w.next, now) }) : "";
  return `${w.name}: ${why}${when ? `; ${when}` : ""}`;
}

/** “Done” or “Waiting (1 of 2): …” for a volume's row. */
function stateText(ctx, st, now) {
  if (st.done) return st.need === 0 ? say(ctx, "state.ownOnly") : say(ctx, "state.done", { have: st.have });
  const head = say(ctx, "state.waiting", { have: st.have, need: st.need });
  if (st.waiting.length) return `${head} ${st.waiting.map((w) => waitText(ctx, w, now)).join(say(ctx, "list.sep2"))}`;
  return `${head} ${say(ctx, "state.noneLeft")}`;
}

/** What is sent to whom: one line per witness on the list (D628: shown plainly where the list is). */
export function sentText(ctx, list, people) {
  if (!list.length) return [say(ctx, "sent.nobody")];
  return list.map((w) => {
    const name = nameOf(ctx, w, people);
    if (w.kind === "tsa") return say(ctx, "sent.tsa", { name, host: hostOf(w.url) });
    if (w.kind === "registry") return say(ctx, "sent.registry", { name });
    return say(ctx, "sent.colleague", { name });
  });
}

/* ------------------------------------------------------------------ the book's page */

const kindLabel = (ctx, k) => say(ctx, `wkind.${k}`);

export async function renderRegister(ctx) {
  const b = bodyNow(ctx);
  const res = ctx.resource || {};
  const now = Date.now();
  const view = [];
  let people = [];
  try {
    people = await ctx.host.evidence.trusted();
  } catch {
    people = [];
  }
  if (res.id) {
    let wake = null;
    try {
      wake = await ctx.host.wake.get();
    } catch {
      wake = null;
    }
    const env = res.defaultEnv || (res.inheritedEnv && res.inheritedEnv.envId);
    let head;
    if (!env) head = { text: say(ctx, "register.noEnv"), tone: "danger" };
    else if (wake && typeof wake.at === "number") head = { text: say(ctx, wake.here ? "register.next" : "register.nextThere", { when: whenOf(wake.at) }), tone: "muted" };
    else head = { text: say(ctx, "register.notSet"), tone: "muted" };
    view.push({ type: "text", id: "next", ...head });
    const log = await ctx.host.storage.get("registryLog");
    if (log && log.state === "changed") view.push({ type: "text", id: "logChanged", text: say(ctx, "register.logChanged", { since: log.since ? whenOf(log.since) : "—" }), tone: "danger" });
    if (log && log.state === "badHead") view.push({ type: "text", id: "logBadHead", text: say(ctx, log.why === "retired" ? "register.logRetiredHead" : "register.logBadHead"), tone: "danger" });
  }
  const contacts = people.filter((p) => p.source === "contact");
  view.push({
    type: "form",
    id: "rules",
    layout: "stack",
    fields: [
      {
        name: "rules",
        label: ctx.t("field.rules"),
        kind: "rows",
        bind: "body.rules",
        hint: ctx.t("field.rules.hint"),
        columns: [
          { name: "what", label: ctx.t("col.what"), kind: "enum", options: Object.keys(WHATS).map((v) => ({ value: v, label: ctx.t(`what.${v}`) })) },
          { name: "every", label: ctx.t("col.every"), kind: "enum", options: EVERY.map((v) => ({ value: v, label: ctx.t(`every.${v}`) })) },
          { name: "min", label: ctx.t("col.min"), kind: "number" },
        ],
      },
      { name: "time", label: ctx.t("field.time"), kind: "text", bind: "body.time", placeholder: DEFAULT_TIME, hint: ctx.t("field.time.hint") },
      { name: "renewDays", label: ctx.t("field.renewDays"), kind: "number", bind: "body.renewDays", placeholder: String(DEFAULT_RENEW_DAYS), hint: ctx.t("field.renewDays.hint") },
      {
        name: "witnesses",
        label: ctx.t("field.witnesses"),
        kind: "rows",
        bind: "body.witnesses",
        hint: ctx.t("field.witnesses.hint"),
        columns: [
          { name: "kind", label: ctx.t("col.wkind"), kind: "enum", options: ["tsa", "registry", "colleague", "members"].map((v) => ({ value: v, label: ctx.t(`wkind.${v}`) })) },
          { name: "name", label: ctx.t("col.name"), kind: "text" },
          { name: "url", label: ctx.t("col.url"), kind: "text" },
          { name: "who", label: ctx.t("col.who"), kind: "enum", options: contacts.map((p) => ({ value: p.key, label: p.name })) },
          { name: "book", label: ctx.t("col.book"), kind: "ref" },
        ],
      },
    ],
  });
  const list = witnessesOf(b);
  view.push({ type: "text", id: "sentTitle", text: `**${say(ctx, "sent.title")}**`, format: "markdown" });
  view.push({ type: "text", id: "sent", text: [...sentText(ctx, list, people), say(ctx, "sent.privacy")].map((l) => `- ${l}`).join("\n"), format: "markdown", tone: "muted" });
  view.push({
    type: "form",
    id: "others",
    layout: "stack",
    fields: [{ name: "forOthers", label: ctx.t("field.forOthers"), kind: "boolean", bind: "body.forOthers", hint: ctx.t("field.forOthers.hint") }],
  });
  if (!res.id) return { view, actions: ["save"] };

  const pending = await pendingAsks(ctx, res);
  if (pending) view.push({ type: "text", id: "asks", text: say(ctx, b.forOthers === true ? "asks.pendingOn" : "asks.pendingOff", { n: counted(ctx, "n.requests", pending) }), tone: "muted" });

  view.push({ type: "text", id: "trustTitle", text: `**${say(ctx, "trust.title")}**`, format: "markdown" });
  view.push({ type: "text", id: "trustHint", text: say(ctx, "trust.hint"), tone: "muted" });
  view.push({
    type: "table",
    id: "trusted",
    columns: [
      { key: "who", label: say(ctx, "col.who") },
      { key: "kind", label: say(ctx, "col.wkind") },
      { key: "state", label: say(ctx, "col.state") },
    ],
    rows: people.map((p) => [p.source === "self" ? say(ctx, "witness.self", { name: p.name }) : p.name || `${p.key.slice(0, 16)}…`, say(ctx, p.kind === "sig" ? (p.source === "self" ? "trust.self" : "trust.contact") : `wkind.${p.kind === "rfc3161" ? "tsa" : "registry"}`), say(ctx, p.trusted ? "trust.counted" : "trust.notCounted")]),
    // Every row has its key (the page format wants one); “Count / don't count” on yourself only says you always count.
    rowKeys: people.map((p) => p.key),
    rowActions: [{ id: "toggle", label: ctx.t("action.toggle"), icon: "check-check" }],
  });

  const waitingOriginals = await ctx.host.evidence.originals({ unproven: true });
  view.push({ type: "text", id: "waiting", text: say(ctx, "register.waiting", { count: Array.isArray(waitingOriginals) ? waitingOriginals.length : 0 }), tone: "muted" });
  const vols = (await ctx.host.resources.list({ kind: VOLUME, parent: res.id })).filter((v) => v.body && v.body.volume);
  view.push({ type: "text", id: "volumesTitle", text: `**${say(ctx, "register.volumes")}**`, format: "markdown" });
  if (!vols.length) {
    view.push({ type: "text", id: "volumesEmpty", text: say(ctx, "register.noVolumes"), tone: "muted" });
    return { view, actions: ["save", "now"] };
  }
  const rows = [];
  let waitingVols = 0;
  for (const v of vols) {
    let info = null;
    try {
      info = await ctx.host.evidence.status({ volume: v.body.volume });
    } catch {
      info = null;
    }
    if (!info) continue;
    const st = standing(ctx, info, await recordOf(ctx, info.id), list, people, minOf(v.body.min), now);
    if (!st.done) waitingVols += 1;
    const signed = (info.witnesses || []).filter((w) => w.valid);
    rows.push({ sort: info.made, target: `resource:${v.id}`, cells: [whenOf(info.made), String(info.count), signed.length ? signed.map((w) => w.name || kindLabel(ctx, w.kind)).join(say(ctx, "list.sep")) : say(ctx, "volume.unsigned"), stateText(ctx, st, now)] });
  }
  rows.sort((x, y) => y.sort - x.sort);
  if (waitingVols) view.push({ type: "text", id: "volumesWaiting", text: say(ctx, "register.volumesWaiting", { n: counted(ctx, "n.volumes", waitingVols) }), tone: "muted" });
  view.push({
    type: "table",
    id: "volumes",
    columns: [
      { key: "made", label: say(ctx, "col.made") },
      { key: "count", label: say(ctx, "col.count") },
      { key: "witnesses", label: say(ctx, "col.witnesses") },
      { key: "state", label: say(ctx, "col.state") },
    ],
    rows: rows.map((r) => r.cells),
    rowTargets: rows.map((r) => r.target),
  });
  return { view, actions: ["save", "now"] };
}

/** The registry's log, checked against what this computer saw (when a registry is on the list): kept for the page. */
async function checkRegistry(ctx, reg, now) {
  if (!witnessesOf(reg.body || {}).some((w) => w.kind === "registry")) return null;
  let list = [];
  try {
    list = await ctx.host.interfaces.list(WITNESS);
  } catch {
    list = [];
  }
  if (!list || !list.length) return null;
  let d = null;
  try {
    const r = await ctx.host.interfaces.call(WITNESS, "check", {}, { plugin: list[0].plugin });
    d = r && r.data;
  } catch {
    d = null;
  }
  if (!d || d.error) return null;
  const before = await ctx.host.storage.get("registryLog");
  // D770: a head the registry's key did not sign says nothing about its log; a log found changed stays so.
  if (d.state === "badHead" && before && before.state === "changed") return before;
  const log = { state: d.state, at: now, since: d.since || null, size: d.size, ...(d.state === "badHead" ? { why: d.why === "retired" ? "retired" : "bad" } : {}) };
  await ctx.host.storage.set("registryLog", log);
  if (d.state === "changed" && !(before && before.state === "changed")) {
    await ctx.host.ui.notify(say(ctx, "register.logChanged", { since: d.since ? whenOf(d.since) : "—" }), "danger", { system: true, target: `resource:${reg.id}` }).catch(() => {});
  }
  if (d.state === "badHead" && !(before && before.state === "badHead" && before.why === log.why)) {
    await ctx.host.ui.notify(say(ctx, log.why === "retired" ? "register.logRetiredHead" : "register.logBadHead"), "danger", { system: true, target: `resource:${reg.id}` }).catch(() => {});
  }
  return log;
}

/** The next alarm: the day's time, or sooner when a witness is due to be asked again, or (witnessing for others on)
 * to answer the requests that came. */
export function wakeAt(b, now, retry) {
  const daily = nextWake(b, now);
  let soon = retry === null || retry === undefined ? null : Math.max(retry, now + 60 * 1000);
  if (b && b.forOthers === true) soon = soon === null ? now + ANSWER_EVERY : Math.min(soon, now + ANSWER_EVERY);
  if (soon === null) return daily;
  return daily === null ? soon : Math.min(daily, soon);
}

/** After volumes are made (or not): requests answered, witnesses asked, the registry's log checked, the next alarm set. */
async function follow(ctx, reg, now, { force, check }) {
  let answered = 0;
  try {
    answered = await answerAsks(ctx, reg, { now });
  } catch {
    answered = 0;
  }
  const asked = await askAll(ctx, reg, { now, force });
  if (check) await checkRegistry(ctx, reg, now);
  try {
    await ctx.host.wake.set(wakeAt(reg.body || {}, now, asked.next));
  } catch {
    // No environment: the page says so.
  }
  return { ...asked, answered };
}

const askedText = (ctx, a) => (a.asked ? ` ${say(ctx, "ask.result", { done: a.done, asked: a.asked })}` : "") + (a.answered ? ` ${say(ctx, "asks.answered", { n: counted(ctx, "n.requests", a.answered) })}` : "");

/** “Make a volume now”: every rule, due or not; then the witnesses are asked. “Count / don't count” on the list. */
export async function registerEvent(ctx, event) {
  const reg = ctx.resource;
  if (event === "toggle") {
    const key = str(ctx.row);
    const p = (await ctx.host.evidence.trusted()).find((x) => x.key === key);
    if (!p || p.source === "self") return { message: say(ctx, "trust.selfAlways") };
    await ctx.host.evidence[p.trusted ? "distrust" : "trust"]({ key: p.key, kind: p.kind, name: p.name });
    return { message: say(ctx, p.trusted ? "trust.nowNot" : "trust.now", { name: p.name || key.slice(0, 16) }) };
  }
  if (event !== "now") throw new Error(`unknown event ${event}`);
  const now = Date.now();
  const { made, last, renewed } = await roll(ctx, reg, { force: true, now });
  await ctx.host.resources.update(reg.id, { "body.last": last, "body.renewed": renewed });
  const a = await follow(ctx, reg, now, { force: false, check: true });
  return { message: madeText(ctx, made) + askedText(ctx, a) };
}

/**
 * `wake`: after a save (`{ saved, now }`) only sets the next alarm. At the alarm (`{ at, now, missed }`, late or not:
 * a volume made late only proves from the day it is made, which is what it says) the volumes due are made, the
 * witnesses due asked, colleagues' requests answered, the registry's log checked; then the next alarm.
 */
export async function wakeAction(ctx, input) {
  const reg = ctx.resource;
  const now = Number(input && input.now) || Date.now();
  if (input && input.saved) {
    const retry = await nextDue(ctx, reg);
    try {
      await ctx.host.wake.set(wakeAt(reg.body || {}, now, retry));
    } catch {
      // No environment: the page says so.
    }
    return { output: { type: "none" } };
  }
  const { made, last, renewed } = await roll(ctx, reg, { force: false, now });
  await ctx.host.resources.update(reg.id, { "body.last": last, "body.renewed": renewed });
  const a = await follow(ctx, reg, now, { force: false, check: true });
  const text = madeText(ctx, made) + askedText(ctx, a);
  if (made.length) await ctx.host.ui.notify(text, "info", { system: true, target: `resource:${reg.id}` });
  return { output: { type: "text", text } };
}

/* ------------------------------------------------------------------ a volume's page */

const LEAF_WHATS = ["letter-in", "letter-out", "reply-in", "reply-out", "proposal-in", "proposal-out", "stamp", "package-out", "package-in", "journal", "proof", "revocation", "card", "submit", "back", "invite"];

async function registerOf(ctx, res) {
  if (!res.parentId) return null;
  return ctx.host.resources.get(res.parentId).catch(() => null);
}

export async function renderVolume(ctx) {
  const res = ctx.resource || {};
  const id = res.body && res.body.volume;
  if (!id) return { view: [{ type: "text", id: "none", text: say(ctx, "volume.none"), tone: "muted" }], actions: [] };
  let info;
  try {
    info = await ctx.host.evidence.status({ volume: id });
  } catch {
    return { view: [{ type: "text", id: "gone", text: say(ctx, "volume.gone"), tone: "danger" }], actions: [] };
  }
  const now = Date.now();
  const reg = await registerOf(ctx, res);
  let people = [];
  try {
    people = await ctx.host.evidence.trusted();
  } catch {
    people = [];
  }
  const list = witnessesOf((reg && reg.body) || {});
  const st = standing(ctx, info, await recordOf(ctx, id), list, people, minOf(res.body.min), now);
  const view = [];
  // 7-0 §8.3, §8.5: this person's own computer does not prove a time to anyone else; the time the volume proves is
  // the earliest that a witness besides them gives — the day it was filled in, not the day it was made.
  const taken = (info.witnesses || []).filter((w) => w.taken && typeof w.at === "number");
  const others = taken.filter((w) => !w.self);
  const own = taken.filter((w) => w.self);
  const items = counted(ctx, "n.items", info.count);
  const head = others.length
    ? say(ctx, "volume.proven", { items, when: whenOf(Math.min(...others.map((w) => w.at))) })
    : own.length
      ? say(ctx, "volume.ownOnly", { items, when: whenOf(Math.min(...own.map((w) => w.at))) })
      : say(ctx, "volume.waiting", { items });
  view.push({ type: "text", id: "head", text: head, tone: others.length ? "default" : "muted" });
  view.push({ type: "text", id: "state", text: stateText(ctx, st, now), tone: st.done ? "default" : "muted" });
  for (const a of st.answered) view.push({ type: "text", id: `answered-${a.name}`, text: `${a.name}: ${say(ctx, a.state === "gaveUp" ? "why.gaveUp" : `why.${a.why || "declined"}`)}`, tone: "muted" });
  view.push({ type: "text", id: "root", text: say(ctx, "volume.root", { root: `${info.hash} ${grouped(info.root)}` }), tone: "muted" });
  view.push({ type: "text", id: "witnessesTitle", text: `**${say(ctx, "volume.witnesses")}**`, format: "markdown" });
  if (!(info.witnesses || []).length) view.push({ type: "text", id: "witnessesEmpty", text: say(ctx, "volume.unsigned"), tone: "muted" });
  else
    view.push({
      type: "table",
      id: "witnesses",
      columns: [
        { key: "who", label: say(ctx, "col.who") },
        { key: "kind", label: say(ctx, "col.wkind") },
        { key: "when", label: say(ctx, "col.when") },
        { key: "state", label: say(ctx, "col.state") },
      ],
      rows: info.witnesses.map((w) => [
        w.self ? say(ctx, "witness.self", { name: w.name }) : w.name || kindLabel(ctx, w.kind),
        say(ctx, w.kind === "rfc3161" ? "wkind.tsa" : w.kind === "postmark" ? "wkind.registry" : "wkind.sig"),
        typeof w.at === "number" ? whenOf(w.at) : "—",
        say(ctx, w.taken ? "witness.taken" : w.valid ? "witness.notTaken" : w.kind === "sig" || w.kind === "rfc3161" || w.kind === "postmark" ? "witness.bad" : "witness.unknown") + (w.valid && w.revokedLater ? say(ctx, "witness.revokedLater") : ""),
      ]),
      // D772: count a witness not known here (or stop counting one) right from the volume, as on the register's list.
      // The row's key is its place and its key: witnesses are only ever added to a volume, so the place stays.
      rowKeys: info.witnesses.map((w, i) => `${i}:${w.key || ""}`),
      rowActions: [{ id: "toggle", label: ctx.t("action.toggle"), icon: "check-check" }],
    });
  view.push({ type: "text", id: "leavesTitle", text: `**${say(ctx, "volume.leaves")}**`, format: "markdown" });
  const leaves = (info.leaves || []).slice(0, MAX_ROWS);
  view.push({
    type: "table",
    id: "leaves",
    columns: [
      { key: "what", label: say(ctx, "col.kind") },
      { key: "digest", label: say(ctx, "col.digest") },
    ],
    rows: leaves.map((l) => [LEAF_WHATS.includes(l.what) ? say(ctx, `leaf.${l.what}`) : l.what, `${l.digest.slice(0, 16)}…`]),
    rowTargets: leaves.map((l) => (l.ref && !l.ref.includes(" ") && l.what !== "journal" && l.what !== "proof" ? `resource:${l.ref}` : null)),
    rowKeys: leaves.map((l) => l.digest),
    rowActions: [{ id: "export", label: ctx.t("action.export"), icon: "file-down" }],
  });
  if ((info.leaves || []).length > MAX_ROWS) view.push({ type: "text", id: "more", text: say(ctx, "volume.more", { count: info.leaves.length - MAX_ROWS }), tone: "muted" });
  const mine = (info.witnesses || []).some((w) => w.self && w.valid);
  const actions = [];
  if (!mine) actions.push("attest");
  if (st.waiting.length) actions.push("ask");
  return { view, actions };
}

const BAD_NAME = /[\\/:*?"<>|\n]/g;

/** D772: “Count / don't count” on a volume's witness. Only where the user clicked (the kernel refuses it from an alarm,
 * an event or an AI). A registry or a time-stamp service that checks out joins the register's list; a person counts
 * only once their card is checked in the contacts (7-0 §8.4: whom you checked, not whom you clicked). */
async function toggleWitness(ctx, id) {
  const row = str(ctx.row);
  const cut = row.indexOf(":");
  const info = await ctx.host.evidence.status({ volume: id });
  const w = (info.witnesses || [])[Number(row.slice(0, cut))];
  if (!w || cut < 0 || (w.key || "") !== row.slice(cut + 1)) return { message: say(ctx, "volume.gone") };
  if (w.self) return { message: say(ctx, "trust.selfAlways") };
  const name = w.name || say(ctx, w.kind === "rfc3161" ? "wkind.tsa" : w.kind === "postmark" ? "wkind.registry" : "wkind.sig");
  if (!w.valid || !w.key) return { message: say(ctx, "trust.cannot", { name }) };
  const p = (await ctx.host.evidence.trusted()).find((x) => x.key === w.key);
  if (w.kind === "sig" && !p) return { message: say(ctx, "trust.checkFirst", { name }) };
  const on = p ? p.trusted : w.taken;
  await ctx.host.evidence[on ? "distrust" : "trust"]({ key: w.key, kind: w.kind, name: (p && p.name) || w.name || "" });
  return { message: say(ctx, on ? "trust.nowNot" : p ? "trust.now" : "trust.added", { name: (p && p.name) || name }) };
}

/** A volume's page: “Sign” (this computer, when it has not yet), “Ask the witnesses now”, “Export” one original with
 * its proof. */
export async function volumeEvent(ctx, event) {
  const res = ctx.resource;
  const id = res && res.body && res.body.volume;
  if (event === "attest") {
    await ctx.host.evidence.attest(id);
    return { message: say(ctx, "volume.signed") };
  }
  if (event === "ask") {
    const reg = await registerOf(ctx, res);
    if (!reg) return { message: say(ctx, "volume.noRegister") };
    const now = Date.now();
    const a = await askAll(ctx, reg, { now, force: true });
    try {
      await ctx.host.wake.set(wakeAt(reg.body || {}, now, a.next));
    } catch {
      // the register's page says so
    }
    return { message: say(ctx, "ask.result", { done: a.done, asked: a.asked }) };
  }
  if (event === "toggle") return toggleWitness(ctx, id);
  if (event !== "export") throw new Error(`unknown event ${event}`);
  const digest = str(ctx.row);
  const roots = await ctx.host.files.roots();
  if (!roots || roots.length === 0) {
    try {
      await ctx.host.files.addRoot();
    } catch {
      // the message says what to do
    }
    return { message: say(ctx, "export.pickFolder") };
  }
  const info = await ctx.host.evidence.status({ volume: id });
  const leaf = (info.leaves || []).find((l) => l.digest === digest);
  const kind = leaf && LEAF_WHATS.includes(leaf.what) ? say(ctx, `leaf.${leaf.what}`) : "original";
  const stem = `${roots[0].path}/${`${kind} ${digest.slice(0, 8)}`.replace(BAD_NAME, "-").trim()}`;
  const out = await ctx.host.evidence.export(digest, stem);
  const files = [...(out.proofs || []), ...(out.tokens || [])];
  return { message: say(ctx, "export.done", { path: files.join(", ") || out.original }) };
}

/* ------------------------------------------------------------------ a request from a colleague */

/** A request's page (sent or received): what it is about and where it stands. */
export async function renderAsk(ctx) {
  const res = ctx.resource || {};
  const b = res.body || {};
  const li = res.id ? await ctx.host.letters.info(res.id).catch(() => null) : null;
  const view = [{ type: "text", id: "what", text: say(ctx, "ask.what", { root: `${str(b.hash) || "sha256"} ${grouped(b.root)}` }), tone: "muted" }];
  if (li && li.dir === "in") {
    const done = await ctx.host.storage.get(`answered:${res.id}`);
    view.push({ type: "text", id: "state", text: say(ctx, done ? (done.signed ? "ask.signed" : "ask.declined") : "ask.notYet"), tone: "muted" });
  } else if (li) {
    const rep = (li.replies || []).find((r) => r && r.response);
    view.push({ type: "text", id: "state", text: say(ctx, rep ? (rep.response.witness ? "ask.gotSigned" : "ask.gotDeclined") : "ask.waiting"), tone: "muted" });
  }
  return { view, actions: [] };
}

export default {
  activate(host) {
    host.pages.handle("register", { render: renderRegister, onEvent: registerEvent });
    host.pages.handle("volume", { render: renderVolume, onEvent: volumeEvent });
    host.pages.handle("ask", { render: renderAsk });
    host.actions.handle("wake", wakeAction);
  },
};

export { PLUGIN };
