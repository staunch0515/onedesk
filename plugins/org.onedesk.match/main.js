// Matching (匹配, docs/blueprint/stages/6-5-matching.md §7, D698): how a reader picks the calls pushed to them, as a
// subscriber picks sections of a journal or a tender service filters by trade and place. Each way of picking is a kind
// of page of its own (原-6), the reader's to write and change; the register of letters received chooses one and asks
// it about each push through `onedesk.match/1` → `match({ call, subject, from, via })` → `{ result, why }`.
// Everything here is worked out on this computer: what the reader wrote (their interests, their situation) is read
// from their own pages and goes nowhere (共-47).
// Runs in the sandbox: no console, timers or fetch; everything goes through ctx.host.

const MATCH = "onedesk.match/1";
const NONE = { type: "none" };
const str = (v) => (typeof v === "string" ? v : v === null || v === undefined ? "" : String(v));
const rows = (v) => (Array.isArray(v) ? v.filter((r) => r && typeof r === "object") : []);
const list = (v) => (Array.isArray(v) ? v.map(str).map((s) => s.trim()).filter(Boolean) : []);
const lower = (s) => str(s).trim().toLowerCase();
/** Answers written in one cell: commas (any script) between. */
const words = (v) => str(v).split(/[,，、;；\n]/).map((s) => s.trim()).filter(Boolean);

/** A plugin text in the context's language, `{name}` filled from `vars`. */
export function say(ctx, key, vars) {
  const label = ctx.t(key);
  let text = typeof label === "string" ? label : (label && (label[ctx.locale] || label["en-US"])) || key;
  for (const k of Object.keys(vars || {})) text = text.split(`{${k}}`).join(String(vars[k]));
  return text;
}

/** The body as the person sees it now: what is typed and not saved over what is saved. */
function bodyNow(ctx) {
  const b = Object.assign({}, (ctx.resource && ctx.resource.body) || {});
  if (ctx.draft) for (const [k, v] of Object.entries(ctx.draft)) if (k.startsWith("body.")) b[k.slice(5)] = v;
  return b;
}

const yes = (why) => ({ result: "yes", why });
const no = (why) => ({ result: "no", why });
const unsure = (why) => ({ result: "unsure", why });

/* ------------------------------------------------------------------ the five strategies */

/** Take everything. */
export function matchAll(ctx) {
  return yes(say(ctx, "why.all"));
}

/**
 * By tags: a word not wanted in the call's tags, subject or description → no; enough wanted words (default 1) found
 * there → yes. Nothing wanted written: only the unwanted words count.
 */
export function matchTags(ctx, body, input) {
  const call = (input && input.call) || {};
  const f = call.for || {};
  const tags = list(f.tags).map(lower);
  const text = lower(`${str(input && input.subject)}\n${str(f.text)}`);
  const found = (w) => tags.includes(lower(w)) || text.includes(lower(w));
  const avoid = rows(body.avoid).map((r) => str(r.word).trim()).filter(Boolean);
  const bad = avoid.find(found);
  if (bad) return no(say(ctx, "why.tags.avoid", { word: bad }));
  const want = rows(body.want).map((r) => str(r.word).trim()).filter(Boolean);
  if (want.length === 0) return yes(say(ctx, "why.tags.noWant"));
  const hits = want.filter(found);
  const need = Math.max(1, Math.min(want.length, Number(body.atLeast) || 1));
  if (hits.length >= need) return yes(say(ctx, "why.tags.yes", { words: hits.join(say(ctx, "list.sep")) }));
  return no(say(ctx, hits.length ? "why.tags.notEnough" : "why.tags.none", { n: hits.length, need }));
}

/** `a` is `b` or one of the places above it (`日本` holds `日本/东京`). */
const holds = (a, b) => {
  const x = lower(a).replace(/\s*\/\s*/g, "/");
  const y = lower(b).replace(/\s*\/\s*/g, "/");
  return x === y || y.startsWith(`${x}/`);
};
const lastPart = (p) => str(p).split("/").map((x) => x.trim()).filter(Boolean).pop() || str(p).trim();

/**
 * By place or organisation: places written in the call — one of them is where I am or above it; organisations written
 * — I am a member of one (read from my memberships, nothing to fill in). Neither written: yes.
 */
export async function matchPlaces(ctx, body, input) {
  const f = ((input && input.call) || {}).for || {};
  const places = list(f.places);
  const orgs = list(f.orgs);
  const mine = rows(body.places).map((r) => str(r.place).trim()).filter(Boolean);
  const why = [];
  if (places.length) {
    if (mine.length === 0) return unsure(say(ctx, "why.places.noneMine"));
    const hit = places.find((p) => mine.some((m) => holds(p, m)));
    if (!hit) return no(say(ctx, "why.places.no", { theirs: places.map(lastPart).join(say(ctx, "list.sep")), mine: mine.map(lastPart).join(say(ctx, "list.sep")) }));
    why.push(say(ctx, "why.places.yes", { place: hit }));
  }
  if (orgs.length) {
    let member = [];
    try {
      const me = await ctx.host.letters.me();
      member = rows(me && me.orgs);
    } catch {
      member = [];
    }
    const hit = member.find((m) => orgs.includes(str(m.root)));
    if (!hit) return no(say(ctx, "why.orgs.no"));
    why.push(say(ctx, "why.orgs.yes", { org: str(hit.name) }));
  }
  return yes(why.length ? why.join(say(ctx, "list.sep")) : say(ctx, "why.places.open"));
}

/**
 * By my situation: for each condition of the call, my answer to that question is among the answers that fit → passes;
 * it is not → no; I have not written that question → unsure (a question written differently is unsure, not no).
 */
export function matchFacts(ctx, body, input) {
  const facts = rows((((input && input.call) || {}).for || {}).facts);
  const mine = new Map();
  for (const r of rows(body.facts)) if (str(r.key).trim()) mine.set(lower(r.key), words(r.value));
  const missing = [];
  const passed = [];
  for (const f of facts) {
    const key = str(f.key).trim();
    if (!key) continue;
    const any = list(f.any);
    const have = mine.get(lower(key));
    if (!have || have.length === 0) {
      missing.push(key);
      continue;
    }
    if (any.length && !have.some((v) => any.some((a) => lower(a) === lower(v)))) return no(say(ctx, "why.facts.no", { key, any: any.join(say(ctx, "list.sep")), mine: have.join(say(ctx, "list.sep")) }));
    passed.push(key);
  }
  if (missing.length) return unsure(say(ctx, "why.facts.missing", { keys: missing.join(say(ctx, "list.sep")) }));
  return yes(passed.length ? say(ctx, "why.facts.yes", { keys: passed.join(say(ctx, "list.sep")) }) : say(ctx, "why.facts.open"));
}

/** Where a push came from, as a row of “by source” names it: a release place, a person, a mailbox. */
function fits(row, input, contacts) {
  const via = (input && input.via) || {};
  const kind = str(row.source);
  if (kind === "listing") return !!via.listing && (!str(row.listing).trim() || lower(via.listing).includes(lower(row.listing)));
  if (kind === "post") return !!via.post;
  if (kind === "person") {
    const fp = str(((contacts || []).find((c) => c.id === str(row.who)) || {}).fingerprint);
    return !!fp && fp === str(input && input.from && input.from.fingerprint);
  }
  return false;
}

/** By source: the first row whose source fits hands the push to its strategy; else the strategy for the rest. */
export async function matchBySource(ctx, body, input) {
  const self = ctx.resource && ctx.resource.id;
  let contacts = [];
  if (rows(body.rows).some((r) => str(r.source) === "person")) contacts = (await ctx.host.letters.contacts().catch(() => [])) || [];
  const row = rows(body.rows).find((r) => fits(r, input, contacts));
  const target = row ? str(row.strategy) : str(body.rest);
  if (!target) return row ? unsure(say(ctx, "why.source.noStrategy")) : yes(say(ctx, "why.source.rest"));
  if (target === self) return unsure(say(ctx, "why.source.self"));
  try {
    const r = await ctx.host.interfaces.call(MATCH, "match", input, { resource: target });
    const d = (r && r.data) || {};
    return ["yes", "no", "unsure"].includes(d.result) ? { result: d.result, why: str(d.why) } : unsure(say(ctx, "why.source.failed"));
  } catch {
    return unsure(say(ctx, "why.source.failed"));
  }
}

const STRATEGIES = { all: matchAll, tags: matchTags, places: matchPlaces, facts: matchFacts, bySource: matchBySource };

/** `onedesk.match/1` → `match`: the strategy the resource is, asked about one push. */
export async function matchAction(ctx, input) {
  const kind = str(ctx.resource && ctx.resource.kind).split(":").pop();
  const fn = STRATEGIES[kind];
  const data = fn ? await fn(ctx, (ctx.resource && ctx.resource.body) || {}, input || {}) : unsure(say(ctx, "why.unknown"));
  return { output: NONE, data };
}

/* ------------------------------------------------------------------ the pages */

const field = (ctx, name, kind, extra) => ({ name, label: say(ctx, `field.${name}`), kind, bind: `body.${name}`, ...(extra || {}) });

function page(ctx, kind, fields) {
  const view = [{ type: "text", id: "what", text: say(ctx, `page.${kind}`), tone: "muted" }];
  if (fields.length) view.push({ type: "form", id: "strategy", layout: "stack", fields });
  view.push({ type: "text", id: "use", text: say(ctx, "page.use"), tone: "muted" });
  return { view, actions: ["save"] };
}

function renderAll(ctx) {
  return page(ctx, "all", []);
}

function renderTags(ctx) {
  const col = [{ name: "word", label: say(ctx, "col.word"), kind: "text" }];
  return page(ctx, "tags", [field(ctx, "want", "rows", { columns: col }), field(ctx, "avoid", "rows", { columns: col }), field(ctx, "atLeast", "number")]);
}

async function renderPlaces(ctx) {
  const p = page(ctx, "places", [field(ctx, "places", "rows", { columns: [{ name: "place", label: say(ctx, "col.place"), kind: "text" }] })]);
  // The organisations come from the memberships held here: shown, not filled in.
  let orgs = [];
  try {
    const me = await ctx.host.letters.me();
    orgs = rows(me && me.orgs).map((o) => str(o.name)).filter(Boolean);
  } catch {
    orgs = [];
  }
  p.view.splice(p.view.length - 1, 0, { type: "text", id: "orgs", text: orgs.length ? say(ctx, "page.orgs", { orgs: orgs.join(say(ctx, "list.sep")) }) : say(ctx, "page.noOrgs"), tone: "muted" });
  return p;
}

function renderFacts(ctx) {
  const p = page(ctx, "facts", [
    field(ctx, "facts", "rows", {
      columns: [
        { name: "key", label: say(ctx, "col.key"), kind: "text" },
        { name: "value", label: say(ctx, "col.value"), kind: "text" },
      ],
    }),
  ]);
  p.view.splice(p.view.length - 1, 0, { type: "text", id: "private", text: say(ctx, "page.private"), tone: "muted" });
  return p;
}

function renderBySource(ctx) {
  const b = bodyNow(ctx);
  const strategy = { kind: "ref", kinds: [`@implements:${MATCH}`] };
  return page(ctx, "bySource", [
    field(ctx, "rows", "rows", {
      columns: [
        { name: "source", label: say(ctx, "col.source"), kind: "enum", options: ["listing", "person", "post"].map((v) => ({ value: v, label: say(ctx, `source.${v}`) })) },
        { name: "listing", label: say(ctx, "col.listing"), kind: "text" },
        { name: "who", label: say(ctx, "col.who"), kind: "ref", kinds: ["core:contact"] },
        { name: "strategy", label: say(ctx, "col.strategy"), ...strategy },
      ],
    }),
    field(ctx, "rest", "ref", { kinds: strategy.kinds, hint: say(ctx, rows(b.rows).length ? "field.restHint" : "field.restHintEmpty") }),
  ]);
}

export default {
  activate(host) {
    host.pages.handle("all", { render: renderAll });
    host.pages.handle("tags", { render: renderTags });
    host.pages.handle("places", { render: renderPlaces });
    host.pages.handle("facts", { render: renderFacts });
    host.pages.handle("bySource", { render: renderBySource });
    host.actions.handle("match", matchAction);
  },
};
