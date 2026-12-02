// Stage 5 §15 (书-21): the reader's own layer. "My notes" (`marks`) is one container per book, holding bookmarks,
// highlights and notes (§26); one bookmark is "read up to here" (`current: true`), moved as the reader turns the pages
// (at most once a minute). They are the reader's, not the book's: the kernel lets them into a read-only copy
// (`readerLayer`), a new edition leaves them, and they go to the reader's other computers with the book. The table of
// contents does not read them as pages (part `reader`). A highlight or a note points at words the way the W3C Web
// Annotation model does: the page (an item key of the contents), the words, a few words around them, and where they
// were; one whose page or words are gone is listed under "Not found where they were" (a slip in the book).

import { full } from "./roles.js";

export const MARKS = full("marks");
export const BOOKMARK = full("bookmark");
export const HIGHLIGHT = full("highlight");
export const NOTE = full("note");
export const COLORS = ["yellow", "green", "blue", "pink"];
/** How much of the words a mark's name keeps. */
const NAME_WORDS = 20;
/** "Read up to here" moves at most this often (fewer entries in the journal and the history). */
export const MOVE_EVERY_MS = 60_000;

function say(ctx, key, vars) {
  const label = ctx.t(key);
  let text = typeof label === "string" ? label : label[ctx.locale] || label["en-US"] || key;
  for (const k of Object.keys(vars || {})) text = text.split(`{${k}}`).join(String(vars[k]));
  return text;
}

/** The book's "My notes", made the first time when `make`. */
export async function marksOf(ctx, bookId, make) {
  const kids = await ctx.host.resources.tree(bookId, { limit: 2000 });
  const found = (kids.nodes || kids).find((n) => n.kind === MARKS && n.parent === bookId);
  if (found || !make) return found || null;
  const id = await ctx.host.resources.create({ kind: "marks", parent: bookId, name: say(ctx, "kind.marks.new") });
  return { id: typeof id === "string" ? id : id && id.id, kind: MARKS };
}

/** The bookmarks in "My notes": [{ id, name, body }]. */
export async function bookmarksOf(ctx, marksId) {
  const kids = await ctx.host.resources.tree(marksId, { limit: 2000 });
  const out = [];
  for (const n of kids.nodes || kids) {
    if (n.kind !== BOOKMARK) continue;
    const r = await ctx.host.resources.get(n.id);
    if (r) out.push({ id: r.id, name: r.name, body: r.body || {} });
  }
  return out;
}

/** Where the reader stopped in this book (a page key), from its "read up to here". */
export async function readUpTo(ctx, bookId) {
  const marks = await marksOf(ctx, bookId, false);
  if (!marks) return null;
  const here = (await bookmarksOf(ctx, marks.id)).find((b) => b.body.current === true);
  return here && typeof here.body.page === "string" ? here.body.page : null;
}

/** Moves "read up to here" to `page` (at most once a minute, `storage` keeps when it last did). */
export async function moveReadUpTo(ctx, bookId, page, now) {
  const last = Number(await ctx.host.storage.get(`readAt:${bookId}`)) || 0;
  if (now - last < MOVE_EVERY_MS) return false;
  const marks = await marksOf(ctx, bookId, true);
  if (!marks || !marks.id) return false;
  const here = (await bookmarksOf(ctx, marks.id)).find((b) => b.body.current === true);
  if (here) {
    if (here.body.page === page) return false;
    await ctx.host.resources.update(here.id, { "body.page": page });
  } else {
    await ctx.host.resources.create({ kind: "bookmark", parent: marks.id, name: say(ctx, "bookmark.current"), body: { page, current: true } });
  }
  await ctx.host.storage.set(`readAt:${bookId}`, String(now));
  return true;
}

/** A bookmark's own page: where it points, and a note. */
export async function renderBookmark(ctx) {
  const ro = ctx.run ? { readOnly: true } : {};
  return {
    view: [
      { type: "form", id: "main", layout: "stack", fields: [{ name: "note", label: say(ctx, "field.note"), kind: "longtext", bind: "body.note", ...ro }] },
    ],
  };
}

/* ------------------------------------------------------------------ highlights and notes (§26) */

/** The reader's selection held in the contents page's `view.sel` (D553), or null. */
export function selectionOf(ctx) {
  const raw = ctx.params && ctx.params["view.sel"];
  if (typeof raw !== "string" || !raw) return null;
  try {
    const v = JSON.parse(raw);
    if (!v || typeof v.key !== "string" || !v.key || typeof v.exact !== "string" || !v.exact.trim()) return null;
    const num = (x) => (Number.isInteger(x) && x >= 0 ? x : undefined);
    return { key: v.key, exact: v.exact, prefix: String(v.prefix || ""), suffix: String(v.suffix || ""), start: num(v.start), end: num(v.end) };
  } catch {
    return null;
  }
}

/** A highlight or a note on the words `sel`, in the book's "My notes" (made the first time). Returns its id. */
export async function addMark(ctx, bookId, kind, sel) {
  const marks = await marksOf(ctx, bookId, true);
  const words = sel.exact.replace(/\s+/g, " ").trim();
  const name = words.length > NAME_WORDS ? `${words.slice(0, NAME_WORDS)}…` : words;
  const body = { page: sel.key, exact: sel.exact, prefix: sel.prefix, suffix: sel.suffix, start: sel.start ?? 0, end: sel.end ?? 0 };
  if (kind === "highlight") body.color = "yellow";
  else body.text = "";
  const made = await ctx.host.resources.create({ kind, parent: marks.id, name, body });
  return typeof made === "string" ? made : made && made.id;
}

/** Everything in "My notes": [{ id, kind (short), name, body }]. */
export async function notesOf(ctx, marksId) {
  const kids = await ctx.host.resources.tree(marksId, { limit: 5000 });
  const out = [];
  for (const n of kids.nodes || kids) {
    if (n.kind !== BOOKMARK && n.kind !== HIGHLIGHT && n.kind !== NOTE) continue;
    const r = await ctx.host.resources.get(n.id);
    if (r && !r.deletedAt) out.push({ id: r.id, kind: n.kind.split(":").pop(), name: r.name, body: r.body || {} });
  }
  return out;
}

/** A mark as the reading view draws it (`sequence` item `marks`, D553). */
function drawn(m) {
  const b = m.body;
  const d = { id: m.id, exact: b.exact, type: m.kind === "note" ? "comment" : "highlight" };
  if (b.prefix) d.prefix = String(b.prefix).slice(-64);
  if (b.suffix) d.suffix = String(b.suffix).slice(0, 64);
  if (Number.isInteger(b.start) && Number.isInteger(b.end) && b.start < b.end) Object.assign(d, { start: b.start, end: b.end });
  if (m.kind === "highlight" && COLORS.includes(b.color)) d.color = b.color;
  return d;
}

/** The book's highlights and notes by page key, ready for the reading view (at most 2000 a page). */
export async function marksByPage(ctx, bookId) {
  const marks = await marksOf(ctx, bookId, false);
  const out = new Map();
  if (!marks) return out;
  for (const m of await notesOf(ctx, marks.id)) {
    if (m.kind === "bookmark" || typeof m.body.page !== "string" || typeof m.body.exact !== "string" || !m.body.exact) continue;
    const list = out.get(m.body.page) || [];
    if (list.length < 2000) list.push(drawn(m));
    out.set(m.body.page, list);
  }
  return out;
}

/** The words of a page as a reader sees them, near enough: every text in its body, Markdown marks taken out. */
export function wordsOf(body) {
  const texts = [];
  const walk = (v) => {
    if (typeof v === "string") texts.push(v);
    else if (Array.isArray(v)) v.forEach(walk);
    else if (v && typeof v === "object") Object.values(v).forEach(walk);
  };
  walk(body || {});
  return texts
    .join("\n")
    .replace(/!?\[\[([^\]|]*)(\|([^\]]*))?\]\]/g, (_, a, __, b) => b || a)
    .replace(/\[([^\]]*)\]\([^)]*\)/g, "$1")
    .replace(/[*_`~]/g, "")
    .replace(/^#+\s*/gm, "");
}

/** Whether a highlight or a note still finds its page in the book (`pages`: the item keys) and its words on it. */
export async function stillThere(ctx, m, pages) {
  if (!pages.has(m.body.page)) return false;
  const page = await ctx.host.resources.get(m.body.page);
  if (!page) return false;
  const squash = (t) => String(t).replace(/[*_`~]/g, "").replace(/\s+/g, " ").trim();
  return squash(wordsOf(page.body)).includes(squash(m.body.exact)) || squash(page.name || "").includes(squash(m.body.exact));
}

function short(text, n) {
  const t = String(text || "").replace(/\s+/g, " ").trim();
  return t.length > n ? `${t.slice(0, n)}…` : t;
}

/**
 * "My notes" (§26.5): the bookmarks, highlights and notes in the order of the book (by page, then where on the page),
 * each opening itself; then the ones whose page or words are gone. `order(ctx, bookId)` gives the book's item keys in
 * reading order (the contents' business).
 */
export async function renderMarksList(ctx, order) {
  const id = ctx.resource && ctx.resource.id;
  if (!id) return { view: [{ type: "text", id: "unsaved", text: say(ctx, "marks.unsaved"), tone: "muted" }] };
  const all = await notesOf(ctx, id);
  if (all.length === 0) return { view: [{ type: "text", id: "empty", text: say(ctx, "marks.empty"), tone: "muted" }] };
  const bookId = ctx.resource.parentId || null;
  const keys = bookId ? await order(ctx, bookId) : [];
  const rank = new Map(keys.map((k, i) => [k.key, { i, title: k.title }]));
  const pages = new Set(keys.map((k) => k.key));
  const here = [];
  const lost = [];
  for (const m of all) {
    if (m.kind !== "bookmark" && !(await stillThere(ctx, m, pages))) lost.push(m);
    else here.push(m);
  }
  const pos = (m) => (rank.get(m.body.page) || { i: Number.MAX_SAFE_INTEGER }).i;
  here.sort((a, b) => pos(a) - pos(b) || (Number(a.body.start) || 0) - (Number(b.body.start) || 0));
  const columns = [
    { key: "kind", label: say(ctx, "marks.col.kind") },
    { key: "words", label: say(ctx, "marks.col.words") },
    { key: "note", label: say(ctx, "marks.col.note") },
    { key: "page", label: say(ctx, "marks.col.page") },
  ];
  const row = (m) => [
    m.kind === "bookmark" && m.body.current ? say(ctx, "bookmark.current") : say(ctx, `kind.${m.kind}`),
    m.kind === "bookmark" ? m.name : short(m.body.exact, 60),
    short(m.kind === "note" ? m.body.text : m.kind === "bookmark" ? m.body.note : "", 60),
    (rank.get(m.body.page) || {}).title || "",
  ];
  const table = (tid, list) => ({ type: "table", id: tid, columns, rows: list.map(row), rowTargets: list.map((m) => `resource:${m.id}`) });
  const view = [{ type: "text", id: "help", text: say(ctx, "marks.help"), tone: "muted" }, table("marks", here)];
  if (lost.length) {
    view.push({ type: "text", id: "lostHelp", text: say(ctx, "marks.lost"), tone: "muted" });
    view.push(table("lost", lost));
  }
  return { view };
}

/** A highlight's or a note's own page (§26.5): the words it is on, its colour or what the reader wrote. */
export async function renderMark(ctx, kind) {
  const ro = ctx.run ? { readOnly: true } : {};
  const r = ctx.resource || {};
  const b = r.body || {};
  const view = [{ type: "text", id: "words", text: `> ${String(b.exact || "").replace(/\n/g, "\n> ")}`, format: "markdown" }];
  if (kind === "highlight") {
    view.push({
      type: "form",
      id: "main",
      layout: "strip",
      fields: [{ name: "color", label: say(ctx, "field.color"), kind: "enum", bind: "body.color", options: COLORS.map((c) => ({ value: c, label: say(ctx, `color.${c}`) })), ...ro }],
    });
  } else {
    view.push({ type: "form", id: "main", layout: "stack", fields: [{ name: "text", label: say(ctx, "field.annotation"), kind: "longtext", bind: "body.text", fill: true, ...ro }] });
  }
  return { view };
}

/** "Look in the book" (the page's button): the contents opens at the page the words are on. */
export async function markEvent(ctx, event, tocPageOf) {
  if (event !== "inBook") throw new Error(`unknown event ${event}`);
  const r = ctx.resource || {};
  const page = r.body && r.body.page;
  const book = r.id ? await bookOfMark(ctx, r) : null;
  const toc = book ? await tocPageOf(ctx, book.id) : null;
  if (!toc || typeof page !== "string" || !page) return { message: ctx.t("mark.noBook") };
  await ctx.host.storage.set(`goto:${toc.id}`, page);
  await ctx.host.ui.open(`resource:${toc.id}`);
  return undefined;
}

/** The book a highlight or a note is in (its "My notes" is under the book). */
async function bookOfMark(ctx, r) {
  const marksId = r.parentId;
  if (!marksId) return null;
  const marks = await ctx.host.resources.get(marksId);
  const bookId = marks && marks.parentId;
  return bookId ? await ctx.host.resources.get(bookId) : null;
}
