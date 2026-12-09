// Whom the register asks to witness a volume (7-0 §8, D628–D633), and keeping track of it. Like sending a document to
// a notary and a post office and noting in the register when each answered: each witness on the register's list is
// asked once per volume; when there is no answer (no network) it is asked again a quarter of an hour later, when the
// other side said no, the next day; each waiting volume says what it waits for. The list (`body.witnesses`) is the
// person's: a row's address is what the plugin may reach (`grants: "network"`), so nothing goes anywhere they did not
// write down.
//
// - `tsa`: a public time-stamp service (RFC 3161). It is sent the SHA-256 of the volume's statement, nothing else.
// - `registry`: the registry this computer uses, through a plugin implementing `onedesk.witness/1` (the postmark). It
//   is sent the volume's fingerprint.
// - `colleague`: a person (a checked contact), by a letter through the mailbox. They are sent the fingerprint; their
//   register signs it back only if they switched witnessing for others on.

import { tokenOfResponse, tsaRequest, nonce } from "./tsa.js";
import { say, str } from "./text.js";

export const WITNESS = "onedesk.witness/1";
/** `members` (stage 7 §12, D850): everybody a shared book's members table names, each asked as a colleague. */
export const KINDS = ["tsa", "registry", "colleague", "members"];
const MIN = 60 * 1000;
export const RETRY_OFFLINE = 15 * MIN;
export const RETRY_SENT = 15 * MIN;
/** While witnessing for others is on, requests that came are answered within this long. */
export const ANSWER_EVERY = 15 * MIN;
export const RETRY_REFUSED = 24 * 60 * MIN;
/** After this long a witness that never answered is no longer asked (the volume says so). */
export const GIVE_UP = 30 * 24 * 60 * MIN;
const ASK = "ask";

/** How many witnesses besides this person a volume wants when its rule says nothing usable. */
export const DEFAULT_MIN = 1;

/** A rule's (or a volume's) “witnesses besides you”: 0 to 9, else the default. */
export function minOf(v) {
  const n = typeof v === "number" ? v : str(v).trim() === "" ? NaN : Number(v);
  return Number.isInteger(n) && n >= 0 && n <= 9 ? n : DEFAULT_MIN;
}

/** The witnesses on the register's list, each with an `id` (its key in a volume's record); rows not filled in are left out. */
export function witnessesOf(b) {
  const out = [];
  const seen = new Set();
  for (const r of Array.isArray(b && b.witnesses) ? b.witnesses : []) {
    if (!r || typeof r !== "object" || !KINDS.includes(r.kind)) continue;
    const url = str(r.url).trim();
    const who = str(r.who).trim();
    let id = null;
    if (r.kind === "tsa" && /^https?:\/\/[^\s/]+/i.test(url)) id = `tsa:${url}`;
    if (r.kind === "registry") id = "registry";
    if (r.kind === "colleague" && who) id = `colleague:${who}`;
    const book = str(r.book).trim();
    if (r.kind === "members" && book) id = `members:${book}`;
    if (!id || seen.has(id)) continue;
    seen.add(id);
    out.push({ id, kind: r.kind, name: str(r.name).trim(), url, who, ...(r.kind === "members" ? { book } : {}) });
  }
  return out;
}

const fpKey = (s) => str(s).replace(/\s+/g, "").toUpperCase();

/**
 * The list with each `members` row turned into colleagues (stage 7 §12, D850): the people the book's newest members
 * version names (and its custodian), this person left out, each once. A book not shared (or not readable) gives none.
 */
export async function expandMembers(ctx, list) {
  const out = [];
  const seen = new Set(list.filter((w) => w.kind === "colleague").map((w) => fpKey(w.who)));
  const me = fpKey(ctx.actor && ctx.actor.person);
  for (const w of list) {
    if (w.kind !== "members") {
      out.push(w);
      continue;
    }
    let m = null;
    try {
      m = await ctx.host.units.members.get(w.book);
    } catch {
      m = null;
    }
    if (!m) continue;
    const people = [m.custodian, ...(Array.isArray(m.rows) ? m.rows.map((r) => r && r.who) : [])].filter((x) => x && typeof x.person === "string").map((x) => x.person);
    for (const p of people) {
      const k = fpKey(p);
      if (!k || k === me || seen.has(k)) continue;
      seen.add(k);
      out.push({ id: `colleague:${p}`, kind: "colleague", name: "", url: "", who: p, from: w.id });
    }
  }
  return out;
}

/** What one volume's witnesses did: `{ [id]: { state, why?, next?, at, tries, letter? } }`. */
export async function recordOf(ctx, volume) {
  const v = await ctx.host.storage.get(`w:${volume}`);
  return v && typeof v === "object" ? v : {};
}

/** Witnesses that count, besides this person's own computers. */
export const othersTaken = (info) => ((info && info.witnesses) || []).filter((w) => w.taken && !w.self).length;

/** A witness's name as the page shows it. */
export function nameOf(ctx, w, people) {
  if (w.name) return w.name;
  if (w.kind === "registry") return say(ctx, "witness.registry");
  if (w.kind === "members") return say(ctx, "witness.members", { book: `${w.book.slice(0, 8)}…` });
  if (w.kind === "colleague") {
    const p = (people || []).find((x) => x.key === w.who);
    return p ? p.name : `${w.who.slice(0, 12)}…`;
  }
  return w.url.replace(/^[a-z]+:\/\//i, "").split("/")[0];
}

const waiting = (why, next, extra) => ({ state: "waiting", why, next, ...(extra || {}) });

/** Whether an error says the other side could not be reached (rather than that it was not allowed). */
const unreachable = (e) => !(e && e.code === "denied");

async function askTsa(ctx, w, info, now) {
  const req = tsaRequest(info.statementSha256, nonce());
  if (!req) return waiting("refused", now + RETRY_REFUSED);
  let res;
  try {
    res = await ctx.host.network.request({ url: w.url, method: "POST", headers: { "Content-Type": "application/timestamp-query", Accept: "application/timestamp-reply" }, bodyHex: req, binary: true, timeoutMs: 20000 });
  } catch (e) {
    return unreachable(e) ? waiting("offline", now + RETRY_OFFLINE) : waiting("blocked", now + RETRY_REFUSED);
  }
  if (!res || res.status !== 200) return waiting("refused", now + RETRY_REFUSED, { status: res ? res.status : 0 });
  const t = tokenOfResponse(res.bodyHex);
  if (t.error) return waiting("refused", now + RETRY_REFUSED);
  try {
    await ctx.host.evidence.witness(info.id, { kind: "rfc3161", token: t.token, service: w.url, name: w.name || undefined });
  } catch {
    return waiting("badAnswer", now + RETRY_REFUSED);
  }
  return { state: "done" };
}

async function askRegistry(ctx, w, info, now) {
  let list = [];
  try {
    list = await ctx.host.interfaces.list(WITNESS);
  } catch {
    list = [];
  }
  if (!list || !list.length) return waiting("noPlugin", now + RETRY_REFUSED);
  let r;
  try {
    r = await ctx.host.interfaces.call(WITNESS, "witness", { hash: info.hash, root: info.root }, { plugin: list[0].plugin });
  } catch {
    return waiting("offline", now + RETRY_OFFLINE);
  }
  const d = (r && r.data) || {};
  if (d.error) {
    const code = str(d.error.code);
    if (code === "offline") return waiting("offline", now + RETRY_OFFLINE);
    return waiting(code === "notSet" ? "notSet" : "refused", now + RETRY_REFUSED);
  }
  try {
    await ctx.host.evidence.witness(info.id, d.witness);
  } catch {
    return waiting("badAnswer", now + RETRY_REFUSED);
  }
  return { state: "done" };
}

async function askColleague(ctx, w, info, reg, vol, rec, now, people) {
  // Sent already: has the answer come back?
  if (rec.letter) {
    let li = null;
    try {
      li = await ctx.host.letters.info(rec.letter);
    } catch {
      li = null;
    }
    for (const rep of (li && li.replies) || []) {
      const resp = rep && (rep.response || (rep.payload && rep.payload.response));
      if (resp && resp.witness) {
        try {
          await ctx.host.evidence.witness(info.id, resp.witness);
          return { state: "done", letter: rec.letter };
        } catch {
          return { state: "declined", why: "badAnswer", letter: rec.letter };
        }
      }
      if (resp && resp.declined) return { state: "declined", why: "declined", letter: rec.letter };
    }
    return waiting("sent", now + RETRY_SENT, { letter: rec.letter, sentAt: rec.sentAt });
  }
  const boxes = await ctx.host.letters.mailboxes().catch(() => []);
  if (!boxes || !boxes.length) return waiting("noMailbox", now + RETRY_SENT);
  const ask = await ctx.host.resources.create({
    kind: ASK,
    parent: reg.id,
    name: say(ctx, "ask.name", { volume: vol.name, who: nameOf(ctx, w, people) }),
    body: { hash: info.hash, root: info.root, volume: info.id },
  });
  try {
    await ctx.host.letters.write(ask.id, { pages: [ask.id], to: [w.who], subject: say(ctx, "ask.subject"), comment: say(ctx, "ask.comment"), route: { post: boxes[0].id } });
  } catch {
    await ctx.host.resources.delete(ask.id).catch(() => {});
    return waiting("cannotSend", now + RETRY_REFUSED);
  }
  return waiting("sent", now + RETRY_SENT, { letter: ask.id, sentAt: now });
}

/**
 * Asks the register's witnesses for each of its volumes what is due (all of them with `force`, but never one that
 * answered or said no): `{ asked, done, next }` — how many were asked, how many answered now, and when something is
 * due again (or null).
 */
export async function askAll(ctx, reg, { now, force }) {
  const list = await expandMembers(ctx, witnessesOf(reg.body || {}));
  const vols = (await ctx.host.resources.list({ kind: "volume", parent: reg.id })).filter((v) => v.body && v.body.volume);
  let people = [];
  try {
    people = await ctx.host.evidence.trusted();
  } catch {
    people = [];
  }
  let asked = 0;
  let done = 0;
  let next = null;
  for (const vol of vols) {
    let info;
    try {
      info = await ctx.host.evidence.status({ volume: vol.body.volume });
    } catch {
      continue;
    }
    // A volume with as many witnesses as its rule wants is not asked about again (nor by witnesses added to the list
    // later: they are for the volumes to come).
    if (othersTaken(info) >= minOf(vol.body.min)) continue;
    const record = await recordOf(ctx, info.id);
    let changed = false;
    for (const w of list) {
      const rec = record[w.id] || { tries: 0, first: now };
      if (rec.state === "done" || rec.state === "declined" || rec.state === "gaveUp") continue;
      if (now - (rec.first || now) > GIVE_UP) {
        record[w.id] = { ...rec, state: "gaveUp" };
        changed = true;
        continue;
      }
      const due = force || !rec.next || rec.next <= now;
      if (!due) {
        next = next === null ? rec.next : Math.min(next, rec.next);
        continue;
      }
      let r;
      if (w.kind === "tsa") r = await askTsa(ctx, w, info, now);
      else if (w.kind === "registry") r = await askRegistry(ctx, w, info, now);
      else r = await askColleague(ctx, w, info, reg, vol, rec, now, people);
      asked += 1;
      if (r.state === "done") done += 1;
      record[w.id] = { ...rec, ...r, tries: (rec.tries || 0) + 1, at: now, first: rec.first || now };
      if (r.state === "waiting" && r.next) next = next === null ? r.next : Math.min(next, r.next);
      changed = true;
    }
    if (changed) await ctx.host.storage.set(`w:${info.id}`, record);
  }
  return { asked, done, next };
}

/** When a witness of one of the register's volumes is next due to be asked again (null: none waits). */
export async function nextDue(ctx, reg) {
  const ids = new Set((await expandMembers(ctx, witnessesOf(reg.body || {}))).map((w) => w.id));
  const vols = (await ctx.host.resources.list({ kind: "volume", parent: reg.id })).filter((v) => v.body && v.body.volume);
  let next = null;
  for (const v of vols) {
    let info = null;
    try {
      info = await ctx.host.evidence.status({ volume: v.body.volume });
    } catch {
      info = null;
    }
    if (!info || othersTaken(info) >= minOf(v.body.min)) continue;
    const record = await recordOf(ctx, v.body.volume);
    for (const [id, r] of Object.entries(record)) {
      if (ids.has(id) && r && r.state === "waiting" && r.next) next = next === null ? r.next : Math.min(next, r.next);
    }
  }
  return next;
}

/**
 * Requests from colleagues that came to this register: each answered once — signed (this computer's signature over
 * the fingerprint they sent, nothing else) when the person switched witnessing for others on, else “no”. How many.
 */
export async function answerAsks(ctx, reg, { now }) {
  const asks = await ctx.host.resources.list({ kind: ASK, parent: reg.id });
  const on = (reg.body || {}).forOthers === true;
  let answered = 0;
  let boxes = null;
  for (const a of asks) {
    const li = await ctx.host.letters.info(a.id).catch(() => null);
    if (!li || li.dir !== "in") continue;
    if (await ctx.host.storage.get(`answered:${a.id}`)) continue;
    if (boxes === null) boxes = await ctx.host.letters.mailboxes().catch(() => []);
    if (!boxes || !boxes.length) break;
    const b = a.body || {};
    let response = { declined: true };
    if (on) {
      try {
        response = { witness: await ctx.host.evidence.attestFor({ hash: str(b.hash) || "sha256", root: str(b.root) }) };
      } catch {
        response = { declined: true };
      }
    }
    await ctx.host.letters.write(a.id, { reply: { pages: [], response }, route: { post: boxes[0].id } });
    await ctx.host.storage.set(`answered:${a.id}`, { at: now, signed: !!response.witness });
    answered += 1;
  }
  return answered;
}

/** Requests from colleagues not answered yet (for the page). */
export async function pendingAsks(ctx, reg) {
  const asks = await ctx.host.resources.list({ kind: ASK, parent: reg.id });
  let n = 0;
  for (const a of asks) {
    const li = await ctx.host.letters.info(a.id).catch(() => null);
    if (li && li.dir === "in" && !(await ctx.host.storage.get(`answered:${a.id}`))) n += 1;
  }
  return n;
}
