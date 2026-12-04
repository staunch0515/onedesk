// The contents (目录, docs/redesign/book.md §4, §13.4): everything about reading the book as a whole is here — which
// items it has and in what order, how they are numbered, reading through (one after another or page by page), where
// the reader stopped, sub-books, a chapter shown elsewhere, and printing the book to a file.

import { allNodes, childrenMap, full, GROUP, IFACE, PART_RANK, PLUGIN, roleFinder, split, teacherOnly } from "./roles.js";
import { addMark, marksByPage, moveReadUpTo, readUpTo, selectionOf } from "./marks.js";
import { outlineOf, TEXT_KINDS } from "./text-page.js";
import { chineseNumber, letter, say, usesChineseNumerals } from "./words.js";
import { citeLabels, REFERENCES } from "./references.js";

export const TOC = full("toc");
export const BOOK = full("book");
/** Sub-books inside sub-books are read this deep; deeper ones show only their title. */
export const MAX_NEST = 8;

/* ------------------------------------------------------------------ settings */

/**
 * The numbering settings of a contents page: `words` (第一章 / Chapter 1, by the level names), `numbers` (1.2.3) or
 * `none`; the level names; what a sub-book is called. What is not set comes from `inherited` (the outer book's), else
 * from the language.
 */
export function settingsOf(ctx, body, inherited) {
  const b = body || {};
  const base = inherited || {};
  const numbering = ["words", "numbers", "none"].includes(b.numbering) ? b.numbering : base.numbering || "words";
  const levelsText = typeof b.levels === "string" && b.levels.trim() ? b.levels : base.levelsText || say(ctx, "default.levels");
  const volume = typeof b.volume === "string" && b.volume.trim() ? b.volume.trim() : base.volume || say(ctx, "default.volume");
  const levels = levelsText
    .split(/[,，、]/)
    .map((s) => s.trim())
    .filter(Boolean);
  return { numbering, levelsText, levels, volume };
}

/** The number of an item at `path` (numbers from the book down; an appendix path starts with its letter). */
export function numberText(ctx, s, path) {
  if (s.numbering === "none") return "";
  if (typeof path[0] === "string" || s.numbering === "numbers") return path.join(".");
  const name = s.levels[path.length - 1];
  if (!name) return path.join(".");
  const n = path[path.length - 1];
  return usesChineseNumerals(ctx) ? `第${chineseNumber(n)}${name}` : `${name} ${n}`;
}

/** 第一册 / Volume 1 (none: no number). */
export function volumeText(ctx, s, n) {
  if (s.numbering === "none") return "";
  if (s.numbering === "words" && usesChineseNumerals(ctx)) return `第${chineseNumber(n)}${s.volume}`;
  return `${s.volume} ${n}`;
}

/** 附录 A / Appendix A. */
export function appendixText(ctx, s, l) {
  return s.numbering === "none" ? "" : `${say(ctx, "number.appendix")} ${l}`;
}

/* ------------------------------------------------------------------ outlines */

// What each page holds (its captions), by revision: asked again only when the page changed.
const outlines = new Map();
const MAX_OUTLINES = 5000;

async function outlineFor(ctx, node, role) {
  const hit = outlines.get(node.id);
  if (hit && hit.rev === node.rev) return hit.outline;
  let outline = { headings: [], figures: [] };
  const [plugin, short] = split(node.kind);
  try {
    if (plugin === PLUGIN && TEXT_KINDS.includes(short)) {
      const r = await ctx.host.resources.get(node.id);
      outline = outlineOf(r && r.body ? r.body.text : "");
    } else if (role.declared) {
      const r = await ctx.host.interfaces.call(IFACE, "outline", { resource: node.id }, { resource: node.id });
      if (r && r.data && Array.isArray(r.data.figures)) outline = { headings: r.data.headings || [], figures: r.data.figures, cites: r.data.cites || [], terms: r.data.terms || [] };
    }
  } catch {
    // Not readable: no captions.
  }
  if (outlines.size >= MAX_OUTLINES) [...outlines.keys()].slice(0, MAX_OUTLINES / 2).forEach((k) => outlines.delete(k));
  outlines.set(node.id, { rev: node.rev, outline });
  return outline;
}

/* ------------------------------------------------------------------ entries */

/**
 * The items of the book `bookId` in reading order, numbered (§13.4.3–§13.4.5): `{ items, meta }` — `items` as the
 * `sequence` node takes them (`key`, `title`, `level`, `resource`, `args`, `book`), `meta` beside them (`name`,
 * `number`) to find a chapter by name or number.
 */
export async function entriesOf(ctx, bookId, settings, opts = {}) {
  const nodes = opts.nodes || (await allNodes(ctx, bookId));
  const env = {
    ctx,
    kids: childrenMap(nodes),
    nodes: new Map(nodes.map((n) => [n.id, n])),
    role: opts.role || roleFinder(ctx),
    counts: new Map(),
    items: [],
    meta: [],
    figures: [],
    terms: [],
    cites: [],
    scope: [],
    numbers: [],
  };
  await walkBook(env, bookId, settings, opts.level || 1, 0);
  const labels = await crossLabels(env);
  await citations(env);
  return { items: env.items, meta: env.meta, figures: env.figures, terms: env.terms, cites: env.cites, labels };
}

/* ------------------------------------------------------------------ cross references and citations (§15.5, §15.3) */

// What each page refers to, by revision.
const refsCache = new Map();

async function refsOf(ctx, node) {
  const hit = refsCache.get(node.id);
  if (hit && hit.rev === node.rev) return hit.refs;
  let refs = [];
  try {
    refs = await ctx.host.resources.refs(node.id);
  } catch {
    refs = [];
  }
  if (refsCache.size >= MAX_OUTLINES) [...refsCache.keys()].slice(0, MAX_OUTLINES / 2).forEach((k) => refsCache.delete(k));
  refsCache.set(node.id, { rev: node.rev, refs });
  return refs;
}

/** What each resource in the book is called by number: its full number, or a figure's "Figure 2-1". */
async function labelMap(env) {
  const labels = new Map();
  env.items.forEach((x, i) => {
    const full = env.meta[i].full;
    if (full) labels.set(x.key, full);
  });
  const word = { figure: say(env.ctx, "caption.figure"), table: say(env.ctx, "caption.table") };
  const label = (f) => (f.type === "equation" ? say(env.ctx, "caption.equationNumbered", { n: f.number }) : `${word[f.type] || word.figure} ${f.number}`);
  for (const f of env.figures) {
    if (!f.of) continue;
    const node = env.nodes.get(f.item);
    if (!node) continue;
    const ref = (await refsOf(env.ctx, node)).find((r) => r.embed && r.target && (r.text === f.of || r.text.split("#")[0].trim() === f.of));
    if (ref) labels.set(ref.target.id, label(f));
  }
  return labels;
}

const MAX_ARGS = 3500;

/** Puts each page's reference labels into its item; answers the map (resource id → label). */
async function crossLabels(env) {
  const labels = await labelMap(env);
  if (labels.size === 0) return labels;
  for (const x of env.items) {
    if (!x.resource || !x.args) continue;
    const node = env.nodes.get(x.key);
    if (!node) continue;
    const mine = {};
    for (const r of await refsOf(env.ctx, node)) {
      // A call (`[[=…]]`) shows what it computes, never a number.
      if (r.embed || r.call || /^=\s*\S/.test(r.text) || !r.target || !labels.has(r.target.id)) continue;
      // As written, and as readers see it after the target was renamed (D321: its current name).
      mine[r.text] = labels.get(r.target.id);
      const now = env.nodes.get(r.target.id);
      if (now && now.name) mine[now.name] = labels.get(r.target.id);
    }
    if (Object.keys(mine).length > 0 && JSON.stringify(mine).length < MAX_ARGS / 2) x.args.book.labels = mine;
  }
  return labels;
}

async function citations(env) {
  const byScope = new Map();
  for (const c of env.cites) {
    if (!byScope.has(c.scope)) byScope.set(c.scope, []);
    byScope.get(c.scope).push(c);
  }
  for (const [scope, list] of byScope) {
    let labels = null;
    if (scope) {
      const node = env.nodes.get(scope);
      try {
        if (node && node.kind === REFERENCES) {
          const page = await env.ctx.host.resources.get(scope);
          labels = (await citeLabels(env.ctx, page, list)).labels;
        } else if (node) {
          const r = await env.ctx.host.interfaces.call(IFACE, "cite", { resource: scope, cites: list.map(({ keys, notes }) => ({ keys, notes })) }, { resource: scope });
          labels = r && r.data && Array.isArray(r.data.labels) ? r.data.labels : null;
        }
      } catch {
        labels = null;
      }
    }
    list.forEach((c, i) => {
      const item = env.items.find((x) => x.key === c.item);
      if (!item || !item.args) return;
      const label = labels && typeof labels[i] === "string" ? labels[i] : `[${c.keys.join("; ")}]`;
      const book = item.args.book;
      book.cites = book.cites || [];
      book.cites.push(label);
      if (JSON.stringify(item.args).length > MAX_ARGS) book.cites.pop();
    });
  }
}

async function rolesOf(env, nodes) {
  const out = [];
  for (const n of nodes) out.push({ n, r: await env.role(n.kind) });
  return out;
}

async function walkBook(env, bookId, s, level, nest) {
  const all = await rolesOf(env, env.kids.get(bookId) || []);
  const refsPage = all.find((x) => x.r.role === "references");
  // Citations in this book (and in sub-books without references of their own) go to its references.
  env.scope.push(refsPage ? refsPage.n.id : env.scope[env.scope.length - 1] || null);
  try {
    await walkParts(env, all, s, level, nest);
  } finally {
    env.scope.pop();
  }
}

async function walkParts(env, all, s, level, nest) {
  const rows = all.filter((x) => x.r.part !== "none" && x.r.part !== "reader");
  rows.sort((a, b) => PART_RANK[a.r.part] - PART_RANK[b.r.part]);
  let chapter = 0;
  let volume = 0;
  let appendix = 0;
  for (const { n, r } of rows) {
    if (r.role === "book") {
      volume += 1;
      await subBook(env, n, s, level, nest, volume);
    } else if (r.numbering === "letter") {
      appendix += 1;
      const l = letter(appendix);
      await walkNode(env, n, r, s, [l], level, nest, l);
    } else if (r.numbering === "none") {
      add(env, n, r, "", level, r.part, s);
      await addFigures(env, n, r, r.part, s);
    } else {
      chapter += 1;
      await walkNode(env, n, r, s, [chapter], level, nest, String(chapter));
    }
  }
}

async function walkNode(env, n, r, s, path, level, nest, chapterKey) {
  const number = typeof path[0] === "string" && path.length === 1 ? appendixText(env.ctx, s, path[0]) : numberText(env.ctx, s, path);
  add(env, n, r, number, level, chapterKey, s);
  await addFigures(env, n, r, chapterKey, s);
  if (!r.container) return;
  let i = 0;
  let volume = 0;
  for (const { n: k, r: kr } of await rolesOf(env, env.kids.get(n.id) || [])) {
    if (kr.part === "none" || kr.part === "reader") continue;
    if (kr.role === "book") {
      volume += 1;
      await subBook(env, k, s, level + 1, nest, volume);
      continue;
    }
    i += 1;
    await walkNode(env, k, { ...kr, numbering: "level" }, s, [...path, i], level + 1, nest, chapterKey);
  }
}

function add(env, n, r, number, level, chapterKey, s) {
  const item = { key: n.id, title: number ? `${number} ${n.name}` : n.name, level: Math.min(Math.max(level, 1), 9) };
  if (n.kind !== GROUP) {
    item.resource = n.id;
    const key = countKey(s, chapterKey);
    const c = env.counts.get(key) || { figure: 0, table: 0, equation: 0 };
    item.args = { book: { prefix: prefixOf(s, chapterKey), figure: c.figure, table: c.table, equation: c.equation || 0 } };
  }
  env.items.push(item);
  env.numbers[level] = number;
  env.numbers.length = level + 1;
  const full = number ? env.numbers.slice(1).filter(Boolean).join(" ") : "";
  env.meta.push({ name: n.name, number, full });
}

/** Captions are numbered by chapter ("Figure 2-1"); without numbers, through the whole book; front and back by themselves. */
function countKey(s, chapterKey) {
  return s.numbering === "none" ? "all" : chapterKey;
}

/** Pages that are not numbered are counted by their part ("front", "body", "back"), which is not a prefix. */
const UNNUMBERED = new Set(["front", "body", "back"]);

function prefixOf(s, chapterKey) {
  return s.numbering === "none" || UNNUMBERED.has(chapterKey) ? "" : chapterKey;
}

async function addFigures(env, n, r, chapterKey, s) {
  if (n.kind === GROUP) return;
  const key = countKey(s, chapterKey);
  const c = env.counts.get(key) || { figure: 0, table: 0, equation: 0 };
  const o = await outlineFor(env.ctx, n, r);
  const prefix = prefixOf(s, chapterKey);
  for (const f of o.figures) {
    const type = f.type === "table" || f.type === "equation" ? f.type : "figure";
    c[type] = (c[type] || 0) + 1;
    const fig = { type, number: prefix ? `${prefix}-${c[type]}` : String(c[type]), caption: f.caption, item: n.id };
    if (f.of) fig.of = f.of;
    env.figures.push(fig);
  }
  env.counts.set(key, c);
  for (const t of o.terms || []) env.terms.push({ term: t.term, sub: t.sub || null, item: n.id });
  for (const ci of o.cites || []) env.cites.push({ keys: ci.keys, notes: ci.notes || ci.keys.map(() => null), item: n.id, scope: env.scope[env.scope.length - 1] || null });
}

async function subBook(env, n, s, level, nest, index) {
  const v = volumeText(env.ctx, s, index);
  env.items.push({ key: n.id, title: v ? `${v} ${n.name}` : n.name, level: Math.min(Math.max(level, 1), 9), book: true });
  env.numbers[level] = v;
  env.numbers.length = level + 1;
  env.meta.push({ name: n.name, number: v, full: v });
  if (nest + 1 >= MAX_NEST) return;
  const kids = await rolesOf(env, env.kids.get(n.id) || []);
  const contents = kids.find((x) => x.r.role === "toc");
  const saved = env.counts;
  env.counts = new Map();
  try {
    if (contents && contents.n.kind !== TOC) {
      // Another plugin's contents: it numbers its book itself.
      try {
        const r = await env.ctx.host.interfaces.call(IFACE, "entries", { resource: contents.n.id, depth: level, settings: s }, { resource: contents.n.id });
        const items = (r && r.data && Array.isArray(r.data.items) ? r.data.items : []).filter((x) => x && typeof x.key === "string");
        for (const x of items) {
          env.items.push(x);
          env.meta.push({ name: x.title, number: "", full: "" });
        }
        return;
      } catch {
        // Fall back to numbering it here.
      }
    }
    let sub = s;
    if (contents && contents.n.kind === TOC) {
      const t = await env.ctx.host.resources.get(contents.n.id);
      sub = settingsOf(env.ctx, t && t.body, s);
    }
    await walkBook(env, n.id, sub, level + 1, nest + 1);
  } finally {
    env.counts = saved;
  }
}

/** One chapter (by name, number or title) and everything below it; null when there is none. */
export function chapterOf(entries, section) {
  const want = String(section || "").trim().toLowerCase();
  const i = entries.items.findIndex(
    (x, j) => x.title.toLowerCase() === want || entries.meta[j].name.toLowerCase() === want || (entries.meta[j].number && entries.meta[j].number.toLowerCase() === want),
  );
  if (i < 0) return null;
  const out = [entries.items[i]];
  for (let j = i + 1; j < entries.items.length && entries.items[j].level > entries.items[i].level; j++) out.push(entries.items[j]);
  return out;
}

/* ------------------------------------------------------------------ the page */

/** The book a contents page belongs to (its parent), or null. */
export async function bookOf(ctx, res) {
  const parent = res && res.parentId;
  if (!parent) return null;
  try {
    const b = await ctx.host.resources.get(parent);
    return b && b.kind === BOOK ? b : null;
  } catch {
    return null;
  }
}

/** The settings as the person sees them now (the unsaved draft first). */
function draftSettings(ctx) {
  const b = Object.assign({}, (ctx.resource && ctx.resource.body) || {});
  for (const k of ["numbering", "levels", "volume"]) if (ctx.draft && typeof ctx.draft[`body.${k}`] === "string") b[k] = ctx.draft[`body.${k}`];
  return b;
}

export async function renderToc(ctx) {
  const settingsForm = {
    type: "form",
    id: "settings",
    layout: "strip",
    fields: [
      {
        name: "numbering",
        label: ctx.t("field.numbering"),
        kind: "enum",
        bind: "body.numbering",
        options: ["words", "numbers", "none"].map((v) => ({ value: v, label: ctx.t(`numbering.${v}`) })),
      },
      { name: "levels", label: ctx.t("field.levels"), kind: "text", bind: "body.levels", placeholder: say(ctx, "default.levels") },
      { name: "volume", label: ctx.t("field.volume"), kind: "text", bind: "body.volume", placeholder: say(ctx, "default.volume") },
      // D487 §21: whose edition the export is (the student's leaves out the teacher's pages).
      { name: "exportFor", label: ctx.t("field.exportFor"), kind: "enum", param: true, options: ["teacher", "student"].map((v) => ({ value: v, label: ctx.t(`exportFor.${v}`) })) },
    ],
  };
  const book = await bookOf(ctx, ctx.resource);
  if (!book) return { view: [settingsForm, { type: "text", id: "alone", text: say(ctx, "toc.alone"), tone: "muted" }] };
  const { items } = await entriesOf(ctx, book.id, settingsOf(ctx, draftSettings(ctx), null));
  if (items.length === 0) return { view: [settingsForm, { type: "text", id: "empty", text: say(ctx, "toc.empty"), tone: "muted" }] };
  // Stage 5 §15: "read up to here" (the reader's bookmark, on every computer of theirs); this computer's last place
  // when there is none yet.
  const pos = (await readUpTo(ctx, book.id)) || (await ctx.host.storage.get(`pos:${ctx.resource.id}`));
  // Stage 5 §26 (D553): the reader picks words to highlight or annotate (`view.sel`); their marks are drawn on the words.
  const marks = await marksByPage(ctx, book.id);
  for (const it of items) if (marks.has(it.key)) it.marks = marks.get(it.key);
  // Stage 6 §12.2 (D582): printed, each chapter (an item at the top level) starts a new sheet.
  for (const it of items) if (it.level === 1) it.pageBreak = true;
  const node = { type: "sequence", id: "book", items, toc: true, mode: ctx.params && ctx.params["view.mode"] === "pages" ? "pages" : "scroll", positionEvent: "position", selectParam: "view.sel" };
  if (typeof pos === "string" && items.some((x) => x.key === pos)) node.start = pos;
  // "Look in the book" from a highlight or a note opens the contents at that page (once).
  const asked = await ctx.host.storage.get(`goto:${ctx.resource.id}`);
  if (typeof asked === "string" && asked) {
    await ctx.host.storage.remove(`goto:${ctx.resource.id}`);
    if (items.some((x) => x.key === asked)) node.start = asked;
  }
  return { view: [settingsForm, node] };
}

export async function tocEvent(ctx, event) {
  if (event === "position") {
    if (typeof ctx.row === "string" && ctx.row) {
      await ctx.host.storage.set(`pos:${ctx.resource.id}`, ctx.row);
      const book = await bookOf(ctx, ctx.resource);
      if (book) await moveReadUpTo(ctx, book.id, ctx.row, Date.now());
    }
    return undefined;
  }
  // Stage 5 §26: the reader's two pens, on the words selected in the book.
  if (event === "highlight" || event === "annotate") {
    const sel = selectionOf(ctx);
    if (!sel) return { message: ctx.t("pen.select") };
    const book = await bookOf(ctx, ctx.resource);
    if (!book) return { message: ctx.t("pen.select") };
    const id = await addMark(ctx, book.id, event === "highlight" ? "highlight" : "note", sel);
    if (event === "annotate" && id) await ctx.host.ui.open(`resource:${id}`);
    return { params: { "view.sel": "" }, message: ctx.t(event === "highlight" ? "pen.highlighted" : "pen.annotated") };
  }
  if (event === "toggle") {
    const next = ctx.params && ctx.params["view.mode"] === "pages" ? "scroll" : "pages";
    return { params: { "view.mode": next }, message: ctx.t(next === "pages" ? "message.pages" : "message.scroll") };
  }
  throw new Error(`unknown event ${event}`);
}

/** `![[contents]]`: the numbered list of what the book holds. */
export async function embedToc(ctx) {
  const book = await bookOf(ctx, ctx.resource);
  if (!book) return { view: [{ type: "text", id: "alone", text: say(ctx, "toc.alone"), tone: "muted" }] };
  const { items } = await entriesOf(ctx, book.id, settingsOf(ctx, ctx.resource.body, null));
  const lines = items.map((x) => `${"  ".repeat(Math.max(0, x.level - 1))}- ${x.book ? `**${x.title}**` : x.title}`);
  return { view: [{ type: "text", id: "toc", text: lines.join("\n") || say(ctx, "toc.empty"), format: "markdown" }] };
}

/* ------------------------------------------------------------------ export */

const BAD_NAME = /[/\\:*?"<>|]/g;

export function safeName(name) {
  const s = String(name || "").replace(BAD_NAME, "-").trim();
  return s || "book";
}

async function exists(ctx, path) {
  try {
    await ctx.host.files.stat(path);
    return true;
  } catch {
    return false;
  }
}

/** `<folder>/<name><ext>`, or with " 2", " 3"… when that is taken. */
export async function freePath(ctx, folder, name, ext) {
  for (let i = 1; i <= 1000; i++) {
    const p = `${folder}/${name}${i === 1 ? "" : ` ${i}`}${ext}`;
    if (!(await exists(ctx, p))) return p;
  }
  throw new Error("no free name");
}

function labelText(ctx, l) {
  return typeof l === "string" ? l : (l && (l[ctx.locale] || l["en-US"])) || "";
}

function tableMarkdown(node) {
  const cell = (v) => (v === null || v === undefined ? "" : String(typeof v === "object" ? JSON.stringify(v) : v)).replace(/\|/g, "\\|").replace(/\n/g, " ");
  const head = `| ${node.columns.map((c) => cell(c.label)).join(" | ")} |`;
  const rule = `| ${node.columns.map(() => "---").join(" | ")} |`;
  const rows = node.rows.map((r) => `| ${r.map(cell).join(" | ")} |`);
  return [head, rule, ...rows].join("\n");
}

const BLOB_REF = /\(blob:([0-9a-f]{64})\)/g;
// Stage 6 §12.3 (D582): an embed `![[name]]` (with `#section`, `| params`), and how many embeds deep the export goes.
const EMBED = /!\[\[([^[\]\n]{1,400})\]\]/g;
const MAX_EMBED_DEPTH = 5;
// D487 §17: an inline call `[[=name | …]]` is printed as its result.
const CALL = /\[\[(=[^[\]\n]{1,200})\]\]/g;

/** The text with each inline call replaced by what it computes (as the page that holds it calls it). */
async function withCalls(ctx, resource, text) {
  const marks = [...String(text).matchAll(CALL)];
  if (marks.length === 0) return text;
  let refs = [];
  try {
    refs = await ctx.host.resources.refs(resource);
  } catch {
    refs = [];
  }
  let out = String(text);
  for (const m of marks) {
    const inner = m[1];
    const bar = inner.indexOf("|");
    const name = (bar < 0 ? inner : inner.slice(0, bar)).replace(/^=\s*/, "").trim();
    const params = bar < 0 ? undefined : inner.slice(bar + 1).trim();
    const ref = refs.find((r) => r.target && (r.text === inner || r.target.name === name));
    let value = name;
    if (ref) {
      try {
        const e = await ctx.host.resources.embed(ref.target.id, { params, inline: true });
        if (e && typeof e.text === "string") value = e.text;
      } catch {
        // as its name
      }
    }
    out = out.split(m[0]).join(value);
  }
  return out;
}

/** Prints the book (in contents order, numbered) to `<granted folder>/<book>.md`, its images beside it (§13.4.7). */
/** Most pages one part of a handed-over export holds (another plugin asks for the rest, D583). */
const EXPORT_PART = 100;

export async function exportBook(ctx, input) {
  const book = await bookOf(ctx, ctx.resource);
  if (!book) return { output: { type: "text", text: say(ctx, "toc.alone") }, failed: { message: say(ctx, "toc.alone") } };
  // Stage 6 §12.4 (D583): handed over in parts instead of written (a mirror writes it where it keeps the book).
  const handOver = !!(input && input.toData);
  let folder = "";
  if (!handOver) {
    const roots = await ctx.host.files.roots();
    if (!roots || roots.length === 0) {
      try {
        await ctx.host.files.addRoot();
      } catch {
        // The dialog could not be shown: the message says what to do.
      }
      return { output: { type: "text", text: say(ctx, "export.pickFolder") }, failed: { message: say(ctx, "export.pickFolder") } };
    }
    folder = roots[0].path;
  }
  let { items } = await entriesOf(ctx, book.id, settingsOf(ctx, ctx.resource.body, null));
  if (input && input.exportFor === "student") {
    const out = new Set(await teacherOnly(ctx, book.id));
    // Those pages and what is read under them.
    let under = 0;
    items = items.filter((x) => {
      if (under && x.level > under) return false;
      under = x.resource && out.has(x.resource) ? x.level : 0;
      return !under;
    });
  }
  const md = handOver ? "" : await freePath(ctx, folder, safeName(book.name), ".md");
  const stem = handOver ? "" : md.slice(folder.length + 1, -".md".length);
  const imageDir = handOver ? say(ctx, "export.images") : `${folder}/${stem}-${say(ctx, "export.images")}`;
  const written = new Map();
  const handed = [];
  let made = false;
  const image = async (blob) => {
    if (written.has(blob)) return written.get(blob);
    // Handed over: where the receiver puts it (it adds the file type's ending, then puts that in the text), named by
    // its content so that the parts agree and a picture keeps its name from one write-out to the next.
    if (handOver) {
      const rel = `${imageDir}/${blob.slice(0, 16)}`;
      handed.push({ blob, path: rel });
      written.set(blob, rel);
      return rel;
    }
    if (!made) {
      await ctx.host.files.mkdir(imageDir, { recursive: true });
      made = true;
    }
    const r = await ctx.host.files.writeBlob(blob, `${imageDir}/${written.size + 1}`);
    const rel = r.path.slice(folder.length + 1);
    written.set(blob, rel);
    return rel;
  };
  const withImages = async (text) => {
    let out = String(text);
    for (const m of [...out.matchAll(BLOB_REF)]) out = out.split(m[0]).join(`(<${await image(m[1])}>)`);
    return out;
  };

  const head = [`# ${book.name}`, ""];
  const kids = await ctx.host.resources.tree(book.id, { limit: 2000 });
  const coverNode = kids.nodes.find((n) => n.depth === 1 && n.kind === full("cover"));
  if (coverNode) {
    const c = await ctx.host.resources.get(coverNode.id);
    const b = (c && c.body) || {};
    for (const k of ["subtitle", "authors", "blurb"]) if (typeof b[k] === "string" && b[k].trim()) head.push(b[k].trim(), "");
  }
  head.push(`## ${say(ctx, "export.contents")}`, "");
  for (const x of items) head.push(`${"  ".repeat(Math.max(0, x.level - 1))}- ${x.title}`);
  head.push("");
  // Stage 6 §12.3 (D582): what a page embeds (`![[…]]`) is printed in its place, embeds inside it too (at most
  // MAX_EMBED_DEPTH deep); a page that comes round to embedding itself says so instead of going on.
  const pageMarkdown = async (id, e, chain) => {
    const parts = [];
    for (const n of (e && e.view) || []) {
      if (n.type === "text") parts.push(await withImages(await withEmbeds(await withCalls(ctx, id, n.text), await refsOf(id, e), id, chain)));
      else if (n.type === "table") parts.push(tableMarkdown(n));
      else if (n.type === "image") parts.push(`![${n.alt || ""}](<${await image(n.blob)}>)`);
      else if (n.type === "link") parts.push(labelText(ctx, n.label));
    }
    if ((!e || !e.view) && e && e.description) parts.push(e.description);
    return parts.join("\n\n");
  };
  const refsOf = async (id, e) => {
    if (e && Array.isArray(e.refs)) return e.refs;
    try {
      return await ctx.host.resources.refs(id);
    } catch {
      return [];
    }
  };
  const withEmbeds = async (text, refs, within, chain) => {
    if (!EMBED.test(text)) return text;
    EMBED.lastIndex = 0;
    let out = String(text);
    for (const m of [...out.matchAll(EMBED)]) {
      const inner = m[1];
      const ref = refs.find((r) => r.embed && r.text === inner) || refs.find((r) => r.text === inner);
      const bar = inner.indexOf("|");
      const name = (ref && ref.target && ref.target.name) || (bar < 0 ? inner : inner.slice(0, bar)).split("#")[0].trim();
      let value = name;
      if (ref && ref.target) {
        if (chain.includes(ref.target.id)) value = say(ctx, "export.cycle", { name });
        else if (chain.length <= MAX_EMBED_DEPTH) {
          try {
            const params = bar < 0 ? undefined : inner.slice(bar + 1).trim();
            const e = await ctx.host.resources.embed(ref.target.id, { section: ref.section || undefined, params, within });
            value = await pageMarkdown(ref.target.id, e, [...chain, ref.target.id]);
          } catch {
            // As its name.
          }
        }
      }
      out = out.split(m[0]).join(value);
    }
    return out;
  };
  const pageText = async (x) => {
    const lines = [`${"#".repeat(Math.min(x.level + 1, 6))} ${x.title}`, ""];
    if (!x.resource) return lines;
    let e;
    try {
      e = await ctx.host.resources.embed(x.resource, { args: x.args });
    } catch {
      return lines;
    }
    const text = await pageMarkdown(x.resource, e, [x.resource]);
    if (text) lines.push(text, "");
    return lines;
  };
  const tidy = (lines) => lines.join("\n").replace(/\n{3,}/g, "\n\n");
  if (handOver) {
    // One part: the head with the first one; `next` says where the next part starts (none: that was all).
    const offset = Math.max(0, Number(input.offset) || 0);
    const limit = Math.min(EXPORT_PART, Math.max(1, Number(input.limit) || EXPORT_PART));
    const lines = offset === 0 ? [...head] : [];
    for (const x of items.slice(offset, offset + limit)) lines.push(...(await pageText(x)));
    const next = offset + limit < items.length ? offset + limit : null;
    // The last edition published (the colophon's record; 0 before the first).
    let edition = 0;
    const colophon = kids.nodes.find((n) => n.depth === 1 && n.kind === full("colophon"));
    if (colophon) {
      const h = ((((await ctx.host.resources.get(colophon.id)) || {}).body || {}).history) || [];
      for (const x of Array.isArray(h) ? h : []) if (x && Number.isInteger(x.edition)) edition = Math.max(edition, x.edition);
    }
    return { output: { type: "none" }, data: { name: book.name, edition, text: tidy(lines), images: handed, next } };
  }
  const out = [...head];
  for (const x of items) out.push(...(await pageText(x)));
  await ctx.host.files.writeText(md, tidy(out));
  const text = say(ctx, "export.done", { path: md, images: written.size });
  return { output: { type: "text", text }, summary: { message: text } };
}

/** The contents of the book a page is in (its parent book), numbered by that book's contents page; null outside a book. */
export async function contentsOf(ctx, res) {
  const book = await bookOf(ctx, res);
  if (!book) return null;
  return contentsOfBook(ctx, book.id);
}

/** The contents of a book, numbered by its contents page's settings (or the defaults). */
export async function contentsOfBook(ctx, bookId, seed) {
  const book = { id: bookId };
  const kids = await ctx.host.resources.tree(book.id, { limit: 2000 });
  const tocNode = kids.nodes.find((n) => n.depth === 1 && n.kind === TOC);
  let body = null;
  if (tocNode) {
    const t = await ctx.host.resources.get(tocNode.id);
    body = t && t.body;
  }
  return entriesOf(ctx, book.id, settingsOf(ctx, body, null), seed ? { role: roleFinder(ctx, seed) } : {});
}

/** Where an item is, for lists: its full number, else its name. */
export function whereOf(contents, key) {
  const i = contents.items.findIndex((x) => x.key === key);
  if (i < 0) return "";
  return contents.meta[i].full || contents.meta[i].name;
}

/** The contents page of a book (a highlight's "look in the book" opens it). */
export async function tocPageOf(ctx, bookId) {
  const kids = await ctx.host.resources.tree(bookId, { limit: 2000 });
  return kids.nodes.find((n) => n.depth === 1 && n.kind === TOC) || null;
}

/** The book's pages in reading order, with their titles (the order "My notes" lists in). */
export async function readingOrder(ctx, bookId) {
  const { items } = await contentsOfBook(ctx, bookId);
  return items.map((x) => ({ key: x.key, title: x.title }));
}
