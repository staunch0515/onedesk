// The registry's postmark (邮戳, docs/blueprint/stages/7-0-signature-agility.md §8.3, D630). Like a post office's
// date stamp: the registry this computer uses is shown a volume's fingerprint (nothing else), signs “shown to me at
// this time” with its own key, and writes the slip into its public log, which only grows. This plugin asks for the
// slip (`witness`) and, later, checks that the log still holds what it saw (`check`): it keeps the log's head as it was
// and the place of each slip it got; a registry that changed an entry (to back-date it) no longer matches them.
//
// It implements `onedesk.witness/1` for the evidence register: `witness({ hash, root })` → `{ data: { witness } }`,
// `check()` → `{ data: { state, … } }`; failures come back as `{ data: { error: { code } } }` (`notSet`, `offline`,
// `refused`, `tooNew`), never thrown, so the register can say why a volume waits. The head's signature is checked with
// the host's `util.verify` (D770): a head the registry's key did not sign, or signed with a lock retired here, is not kept
// (`state: "badHead"`, `why: "bad" | "retired"`).

const PLUGIN = "org.onedesk.postmark";
/** Most slips remembered per registry (the newest). */
const MAX_SLIPS = 2000;
/** Entries fetched per request when checking the log; most checked in full. */
const PAGE = 1000;
const MAX_FULL = 20000;

const str = (v) => (typeof v === "string" ? v : v === null || v === undefined ? "" : String(v));

export function say(ctx, key, vars) {
  const label = ctx.t(key);
  let text = typeof label === "string" ? label : (label && (label[ctx.locale] || label["en-US"])) || key;
  for (const k of Object.keys(vars || {})) text = text.split(`{${k}}`).join(String(vars[k]));
  return text;
}

/* ------------------------------------------------------------------ SHA-256 and the log's tree (RFC 6962) */

const K = new Uint32Array([
  0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
  0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
  0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
  0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
  0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
]);

/** SHA-256 of bytes. */
export function sha256(bytes) {
  const n = bytes.length;
  const len = (((n + 9 + 63) >> 6) << 6) >>> 0;
  const m = new Uint8Array(len);
  m.set(bytes);
  m[n] = 0x80;
  const bits = n * 8;
  const dv = new DataView(m.buffer);
  dv.setUint32(len - 8, Math.floor(bits / 0x100000000));
  dv.setUint32(len - 4, bits >>> 0);
  const h = new Uint32Array([0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19]);
  const w = new Uint32Array(64);
  const r = (x, s) => (x >>> s) | (x << (32 - s));
  for (let o = 0; o < len; o += 64) {
    for (let i = 0; i < 16; i += 1) w[i] = dv.getUint32(o + i * 4);
    for (let i = 16; i < 64; i += 1) {
      const s0 = r(w[i - 15], 7) ^ r(w[i - 15], 18) ^ (w[i - 15] >>> 3);
      const s1 = r(w[i - 2], 17) ^ r(w[i - 2], 19) ^ (w[i - 2] >>> 10);
      w[i] = (w[i - 16] + s0 + w[i - 7] + s1) >>> 0;
    }
    let [a, b, c, d, e, f, g, hh] = h;
    for (let i = 0; i < 64; i += 1) {
      const t1 = (hh + (r(e, 6) ^ r(e, 11) ^ r(e, 25)) + ((e & f) ^ (~e & g)) + K[i] + w[i]) >>> 0;
      const t2 = ((r(a, 2) ^ r(a, 13) ^ r(a, 22)) + ((a & b) ^ (a & c) ^ (b & c))) >>> 0;
      hh = g;
      g = f;
      f = e;
      e = (d + t1) >>> 0;
      d = c;
      c = b;
      b = a;
      a = (t1 + t2) >>> 0;
    }
    h[0] += a;
    h[1] += b;
    h[2] += c;
    h[3] += d;
    h[4] += e;
    h[5] += f;
    h[6] += g;
    h[7] += hh;
  }
  const out = new Uint8Array(32);
  const ov = new DataView(out.buffer);
  for (let i = 0; i < 8; i += 1) ov.setUint32(i * 4, h[i]);
  return out;
}

/** UTF-8 bytes of a text (the sandbox has no TextEncoder). */
export function utf8(s) {
  const out = [];
  for (const ch of str(s)) {
    let c = ch.codePointAt(0);
    if (c < 0x80) out.push(c);
    else if (c < 0x800) out.push(0xc0 | (c >> 6), 0x80 | (c & 63));
    else if (c < 0x10000) out.push(0xe0 | (c >> 12), 0x80 | ((c >> 6) & 63), 0x80 | (c & 63));
    else out.push(0xf0 | (c >> 18), 0x80 | ((c >> 12) & 63), 0x80 | ((c >> 6) & 63), 0x80 | (c & 63));
  }
  return new Uint8Array(out);
}
export const toHex = (b) => Array.from(b, (x) => x.toString(16).padStart(2, "0")).join("");
const fromHex = (h) => new Uint8Array((str(h).match(/../g) || []).map((x) => parseInt(x, 16)));
const cat = (...parts) => {
  const out = new Uint8Array(parts.reduce((n, p) => n + p.length, 0));
  let o = 0;
  for (const p of parts) {
    out.set(p, o);
    o += p.length;
  }
  return out;
};

/** The text a postmark's signature covers (spec §27.2). */
export const slipText = (s) => `onedesk-postmark/1\nregistry ${s.registry}\nroot ${s.hash} ${s.root}\nat ${s.at}\nindex ${s.index}`;

/** The text a log head's signature covers (spec §27.2). */
export const headText = (h) => `onedesk-log/1\nregistry ${h.registry}\nsize ${h.size}\nroot ${h.root}\nat ${h.at}`;

/** A postmark's entry in the log: the SHA-256 of its text, hex. */
export const entryOf = (s) => toHex(sha256(utf8(slipText(s))));

/** The root of a log of entries (hex each): RFC 6962; the empty log is the SHA-256 of nothing. */
export function logRoot(entries) {
  if (!entries.length) return toHex(sha256(new Uint8Array(0)));
  const leaves = entries.map((e) => sha256(cat(new Uint8Array([0]), fromHex(e))));
  const root = (xs) => {
    if (xs.length === 1) return xs[0];
    let k = 1;
    while (k * 2 < xs.length) k *= 2;
    return sha256(cat(new Uint8Array([1]), root(xs.slice(0, k)), root(xs.slice(k))));
  };
  return toHex(root(leaves));
}

/* ------------------------------------------------------------------ talking to the registry */

const fail = (code, extra) => ({ output: { type: "none" }, data: { error: { code, ...(extra || {}) } } });

async function registryUrl(ctx) {
  try {
    const r = await ctx.host.network.registry();
    return str(r && r.url).replace(/\/+$/, "");
  } catch {
    return "";
  }
}

/** A JSON request to the registry: `{ ok, body }`, or `{ error }` (`offline`: no answer; `refused`: an answer that is not one). */
async function ask(ctx, url, opts) {
  let res;
  try {
    res = await ctx.host.network.request({ url, timeoutMs: 15000, ...(opts || {}) });
  } catch (e) {
    return { error: "offline", why: str(e && (e.params && e.params.reason)) || str(e && e.code) };
  }
  if (!res || res.status !== 200) return { error: "refused", status: res ? res.status : 0 };
  try {
    return { ok: true, body: JSON.parse(res.body) };
  } catch {
    return { error: "refused", status: res.status };
  }
}

const hostOf = (url) => str(url).replace(/^[a-z]+:\/\//i, "").split("/")[0];

/** What is kept of one registry: the head last seen, the slips it gave (their places), and whether its log changed. */
async function logOf(ctx, key) {
  const v = await ctx.host.storage.get(`log:${key}`);
  return v && typeof v === "object" ? v : { head: null, slips: [], changed: null };
}

/** `witness({ hash, root })`: a postmark from the registry this computer uses. */
export async function witnessAction(ctx, input) {
  const i = input || {};
  const hash = str(i.hash) || "sha256";
  const root = str(i.root);
  if (!/^[0-9a-f]{64}$/.test(root)) return fail("badRoot");
  const url = await registryUrl(ctx);
  if (!url) return fail("notSet");
  const r = await ask(ctx, `${url}/v1/postmark`, { method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify({ hash, root }) });
  if (r.error) return fail(r.error, { status: r.status, why: r.why });
  const slip = r.body;
  if (!slip || slip.hash !== hash || slip.root !== root || typeof slip.index !== "number") return fail("refused");
  const log = await logOf(ctx, slip.registry);
  log.slips = [...(log.slips || []), { index: slip.index, entry: entryOf(slip), at: slip.at }].slice(-MAX_SLIPS);
  await ctx.host.storage.set(`log:${slip.registry}`, log);
  const witness = { kind: "postmark", slip, name: say(ctx, "registry.name", { host: hostOf(url) }) };
  return { output: { type: "none" }, data: { witness } };
}

/** All entries `[0, n)` of the log (hex each), or `null` when the registry does not answer them all. */
async function entries(ctx, url, n) {
  const out = [];
  while (out.length < n) {
    const r = await ask(ctx, `${url}/v1/log/entries?from=${out.length}&count=${Math.min(PAGE, n - out.length)}`);
    if (r.error) return r;
    const page = Array.isArray(r.body && r.body.entries) ? r.body.entries : [];
    if (!page.length) break;
    for (const s of page) out.push(entryOf(s));
  }
  return { list: out };
}

/**
 * `check()`: the registry's log against what this computer saw. Changed when the log is shorter than the head kept, when
 * its first entries no longer give that head's root, or when a slip this computer got is no longer at its place.
 * `{ data: { state: "ok" | "changed", size, at, since? } }`; once changed, it stays so (the person decides what then).
 */
export async function checkAction(ctx) {
  const url = await registryUrl(ctx);
  if (!url) return fail("notSet");
  const h = await ask(ctx, `${url}/v1/log/head`);
  if (h.error) return fail(h.error, { status: h.status });
  const head = h.body;
  if (!head || typeof head.size !== "number" || !str(head.registry)) return fail("refused");
  if (head.format !== 1) return fail("tooNew");
  // D770: signed by the registry's key, or not kept (someone between, or a registry that lost its key, gave it).
  const signed = await ctx.host.util.verify(head.registry, headText(head), str(head.signature));
  if (signed === "tooNew") return fail("tooNew");
  // A lock the table in force has retired (§28.4) counts no more than a wrong signature: not kept either, said apart.
  if (signed !== "valid") return { output: { type: "none" }, data: { state: "badHead", why: signed === "retired" ? "retired" : "bad", size: head.size, at: head.at, registry: head.registry } };
  const log = await logOf(ctx, head.registry);
  const done = async (state, extra) => {
    if (state === "changed" && !log.changed) log.changed = { at: Date.now(), since: log.head ? log.head.at : null };
    if (state === "ok" && (!log.head || head.size >= log.head.size)) log.head = { size: head.size, root: head.root, at: head.at, signature: head.signature };
    await ctx.host.storage.set(`log:${head.registry}`, log);
    return { output: { type: "none" }, data: { state: log.changed ? "changed" : state, size: head.size, at: head.at, registry: head.registry, since: log.changed ? log.changed.since : undefined, ...(extra || {}) } };
  };
  if (log.changed) return done("changed");
  const kept = log.head;
  const want = Math.max(kept ? kept.size : 0, ...(log.slips || []).map((s) => s.index + 1));
  if (kept && head.size < kept.size) return done("changed");
  if (want > MAX_FULL) {
    // A long log: only the slips this computer got, each at its place.
    for (const s of log.slips || []) {
      const r = await ask(ctx, `${url}/v1/log/entries?from=${s.index}&count=1`);
      if (r.error) return fail(r.error, { status: r.status });
      const got = r.body && r.body.entries && r.body.entries[0];
      if (!got || entryOf(got) !== s.entry) return done("changed");
    }
    return done("ok");
  }
  const e = await entries(ctx, url, want);
  if (e.error) return fail(e.error, { status: e.status });
  const list = e.list;
  if (list.length < want) return done("changed");
  if (kept && logRoot(list.slice(0, kept.size)) !== kept.root) return done("changed");
  for (const s of log.slips || []) if (list[s.index] !== s.entry) return done("changed");
  return done("ok");
}

export default {
  activate(host) {
    host.actions.handle("witness", witnessAction);
    host.actions.handle("check", checkAction);
  },
};

export { PLUGIN };
