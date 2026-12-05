// The register of evidence (存证簿, docs/blueprint/stages/7-0-signature-agility.md §7.8, D625). Like an archive's
// register of deposits: what came in and went out signed is kept unchanged by the kernel (originals); this book, at its
// time each day, puts the new ones into a volume and has this computer sign the volume's root (a `sig` witness), so
// that later it can be shown that each was there by then and has not changed since. One page per volume; the book's own
// page holds the rules (an editable list: which originals, how often) and lists the volumes.
//
// What it may do is the kernel's `host.evidence.*` (`requires.evidence`): list the originals, make a volume, have this
// device witness it (only from the person's own act or this book's own alarm), write one item's proof out.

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
/** Most rows a volume's page lists (a volume may hold many thousands). */
const MAX_ROWS = 500;

const str = (v) => (typeof v === "string" ? v : v === null || v === undefined ? "" : String(v));
const pad = (n) => String(n).padStart(2, "0");

/** A text of the plugin's in the page's language, with `{name}` filled. */
export function say(ctx, key, vars) {
  const label = ctx.t(key);
  let text = typeof label === "string" ? label : (label && (label[ctx.locale] || label["en-US"])) || key;
  for (const k of Object.keys(vars || {})) text = text.split(`{${k}}`).join(String(vars[k]));
  return text;
}

/** “1 item”, “3 items”: the text of `key.one` or `key.other` by `count` (one = exactly 1, as in English; languages
 * without plural forms give the same text for both). */
export function counted(ctx, key, count) {
  return say(ctx, `${key}.${count === 1 ? "one" : "other"}`, { count });
}

/** A fingerprint in groups of eight, so that a narrow page wraps it between groups, never inside one. */
export const grouped = (hex) => str(hex).replace(/(.{8})(?=.)/g, "$1 ");

/** The local day of a time, `YYYY-MM-DD`. */
export function dayOf(ms) {
  const d = new Date(ms);
  return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}`;
}

const whenOf = (ms) => {
  const d = new Date(ms);
  return `${dayOf(ms)} ${pad(d.getHours())}:${pad(d.getMinutes())}`;
};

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

/** The rules as kept: which originals, how often. A row left half filled counts as “all, every day”. */
export function rulesOf(b) {
  return (Array.isArray(b && b.rules) ? b.rules : [])
    .filter((r) => r && typeof r === "object")
    .map((r) => ({ what: Object.prototype.hasOwnProperty.call(WHATS, r.what) ? r.what : "all", every: EVERY.includes(r.every) ? r.every : "day" }));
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
    if (!Array.isArray(list) || list.length === 0) continue;
    const vol = await ctx.host.evidence.volume({ digests: list.map((o) => o.digest), journal: r.what === "all" });
    let signed = true;
    try {
      await ctx.host.evidence.attest(vol.id);
    } catch {
      // No identity here yet, or the keychain said no: the volume waits; its page offers to sign it.
      signed = false;
    }
    await ctx.host.resources.create({ kind: VOLUME, parent: reg.id, name: say(ctx, "volume.name", { day: dayOf(now), count: vol.count }), body: { volume: vol.id } });
    made.push({ id: vol.id, count: vol.count, signed });
  }
  return { made, last };
}

const madeText = (ctx, made) =>
  made.length === 0 ? say(ctx, "roll.nothing") : say(ctx, "roll.made", { volumes: counted(ctx, "n.volumes", made.length), items: counted(ctx, "n.items", made.reduce((n, m) => n + m.count, 0)) });

/* ------------------------------------------------------------------ the book's page: rules and volumes */

export async function renderRegister(ctx) {
  const b = bodyNow(ctx);
  const res = ctx.resource || {};
  const view = [];
  let wake = null;
  if (res.id) {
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
  }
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
        ],
      },
      { name: "time", label: ctx.t("field.time"), kind: "text", bind: "body.time", placeholder: DEFAULT_TIME, hint: ctx.t("field.time.hint") },
    ],
  });
  if (!res.id) return { view, actions: ["save"] };

  const waiting = await ctx.host.evidence.originals({ unproven: true });
  view.push({ type: "text", id: "waiting", text: say(ctx, "register.waiting", { count: Array.isArray(waiting) ? waiting.length : 0 }), tone: "muted" });
  const vols = (await ctx.host.resources.list({ kind: VOLUME, parent: res.id })).filter((v) => v.body && v.body.volume);
  view.push({ type: "text", id: "volumesTitle", text: `**${say(ctx, "register.volumes")}**`, format: "markdown" });
  if (!vols.length) {
    view.push({ type: "text", id: "volumesEmpty", text: say(ctx, "register.noVolumes"), tone: "muted" });
    return { view, actions: ["save", "now"] };
  }
  const rows = [];
  for (const v of vols) {
    let info = null;
    try {
      info = await ctx.host.evidence.status({ volume: v.body.volume });
    } catch {
      info = null;
    }
    if (!info) continue;
    const signed = (info.witnesses || []).filter((w) => w.valid);
    rows.push({ sort: info.made, target: `resource:${v.id}`, cells: [whenOf(info.made), String(info.count), signed.length ? signed.map((w) => w.name).join(say(ctx, "list.sep")) : say(ctx, "volume.unsigned"), `${info.root.slice(0, 16)}…`] });
  }
  rows.sort((x, y) => y.sort - x.sort);
  view.push({
    type: "table",
    id: "volumes",
    columns: [
      { key: "made", label: say(ctx, "col.made") },
      { key: "count", label: say(ctx, "col.count") },
      { key: "witnesses", label: say(ctx, "col.witnesses") },
      { key: "root", label: say(ctx, "col.root") },
    ],
    rows: rows.map((r) => r.cells),
    rowTargets: rows.map((r) => r.target),
  });
  return { view, actions: ["save", "now"] };
}

/** “Make a volume now”: every rule, due or not. */
export async function registerEvent(ctx, event) {
  if (event !== "now") throw new Error(`unknown event ${event}`);
  const reg = ctx.resource;
  const { made, last } = await roll(ctx, reg, { force: true, now: Date.now() });
  await ctx.host.resources.update(reg.id, { "body.last": last });
  return { message: madeText(ctx, made) };
}

/**
 * `wake`: after a save (`{ saved, now }`) only sets the next alarm. At the alarm (`{ at, now, missed }`, late or not:
 * a volume made late only proves from the day it is made, which is what it says) the volumes due are made; then the
 * next alarm.
 */
export async function wakeAction(ctx, input) {
  const reg = ctx.resource;
  const now = Number(input && input.now) || Date.now();
  const setNext = async () => {
    try {
      await ctx.host.wake.set(nextWake(reg.body || {}, now));
    } catch {
      // No environment: the page says so.
    }
  };
  if (input && input.saved) {
    await setNext();
    return { output: { type: "none" } };
  }
  const { made, last } = await roll(ctx, reg, { force: false, now });
  await ctx.host.resources.update(reg.id, { "body.last": last });
  await setNext();
  const text = madeText(ctx, made);
  if (made.length) await ctx.host.ui.notify(text, "info", { system: true, target: `resource:${reg.id}` });
  return { output: { type: "text", text } };
}

/* ------------------------------------------------------------------ a volume's page */

const LEAF_WHATS = ["letter-in", "letter-out", "reply-in", "reply-out", "proposal-in", "proposal-out", "stamp", "package-out", "package-in", "journal", "proof"];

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
  const view = [];
  const taken = (info.witnesses || []).filter((w) => w.taken && typeof w.at === "number");
  const head = taken.length
    ? say(ctx, "volume.proven", { items: counted(ctx, "n.items", info.count), when: whenOf(Math.min(...taken.map((w) => w.at))) })
    : say(ctx, "volume.waiting", { items: counted(ctx, "n.items", info.count) });
  view.push({ type: "text", id: "head", text: head, tone: taken.length ? "default" : "muted" });
  view.push({ type: "text", id: "root", text: say(ctx, "volume.root", { root: `${info.hash} ${grouped(info.root)}` }), tone: "muted" });
  view.push({ type: "text", id: "witnessesTitle", text: `**${say(ctx, "volume.witnesses")}**`, format: "markdown" });
  if (!(info.witnesses || []).length) view.push({ type: "text", id: "witnessesEmpty", text: say(ctx, "volume.unsigned"), tone: "muted" });
  else
    view.push({
      type: "table",
      id: "witnesses",
      columns: [
        { key: "who", label: say(ctx, "col.who") },
        { key: "when", label: say(ctx, "col.when") },
        { key: "state", label: say(ctx, "col.state") },
      ],
      rows: info.witnesses.map((w) => [
        w.self ? say(ctx, "witness.self", { name: w.name }) : w.name || w.kind,
        typeof w.at === "number" ? whenOf(w.at) : "—",
        say(ctx, w.taken ? "witness.taken" : w.valid ? "witness.notTaken" : w.kind === "sig" ? "witness.bad" : "witness.unknown"),
      ]),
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
  return { view, actions: mine ? [] : ["attest"] };
}

const BAD_NAME = /[\\/:*?"<>|\n]/g;

/** A volume's page: “Sign” (this computer, when it has not yet), “Export” one original with its proof. */
export async function volumeEvent(ctx, event) {
  const res = ctx.resource;
  const id = res && res.body && res.body.volume;
  if (event === "attest") {
    await ctx.host.evidence.attest(id);
    return { message: say(ctx, "volume.signed") };
  }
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
  return { message: say(ctx, "export.done", { path: out.proofs[0] || out.original }) };
}

export default {
  activate(host) {
    host.pages.handle("register", { render: renderRegister, onEvent: registerEvent });
    host.pages.handle("volume", { render: renderVolume, onEvent: volumeEvent });
    host.actions.handle("wake", wakeAction);
  },
};

export { PLUGIN };
