// Stage 5 §15 (书-21): the reader's own layer. "My notes" (`marks`) is one container per book, holding bookmarks; one
// bookmark is "read up to here" (`current: true`), moved as the reader turns the pages (at most once a minute). They
// are the reader's, not the book's: the kernel lets them into a read-only copy (`readerLayer`), a new edition leaves
// them, and they go to the reader's other computers with the book. The table of contents does not read them (part
// `none`). Notes and highlights on a passage wait for a way to pick a passage in a page (§25.11).

import { full } from "./roles.js";

export const MARKS = full("marks");
export const BOOKMARK = full("bookmark");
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

/** "My notes": the bookmarks, each a link to where it points. */
export async function renderMarks(ctx) {
  const id = ctx.resource && ctx.resource.id;
  if (!id) return { view: [{ type: "text", id: "unsaved", text: say(ctx, "marks.unsaved"), tone: "muted" }] };
  const marks = await bookmarksOf(ctx, id);
  if (marks.length === 0) return { view: [{ type: "text", id: "empty", text: say(ctx, "marks.empty"), tone: "muted" }] };
  const view = [{ type: "text", id: "help", text: say(ctx, "marks.help"), tone: "muted" }];
  for (const b of marks) {
    const page = typeof b.body.page === "string" ? b.body.page : "";
    view.push({ type: "link", id: `m-${b.id}`, label: b.body.current ? `${say(ctx, "bookmark.current")} · ${b.name}` : b.name, target: page ? `resource:${page}` : `resource:${b.id}` });
  }
  return { view };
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
