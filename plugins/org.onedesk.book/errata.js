// The errata (勘误表, stage 3 §1.5, §9.2; 书-23): back matter, at most one in a book. A book printed again carries a list
// of what changed; here it is what changed since the last edition — the pages added, removed and changed, worked out
// by the kernel from the edition it kept (`host.packages.changes`) — and a few words of the author's own. The colophon
// asks for it when it publishes a new edition (`noteFor`) and hands it to the reader with the package; readers see it
// before they update their copy. Everything about the errata is here; the colophon only asks.

import { full } from "./roles.js";
import { BOOK } from "./toc.js";
import { say } from "./words.js";

export const ERRATA = full("errata");
const COLOPHON = full("colophon");
const MAX_NAMES = 50;
/** The kernel's limit for what changed (`changed`). */
const MAX_NOTE = 4000;

async function bookOf(ctx, res) {
  const parent = res && res.parentId;
  if (!parent) return null;
  try {
    const b = await ctx.host.resources.get(parent);
    return b && b.kind === BOOK ? b : null;
  } catch {
    return null;
  }
}

/** The first page of `kind` directly in the book. */
async function childOf(ctx, bookId, kind) {
  const kids = await ctx.host.resources.tree(bookId, { limit: 500 });
  const hit = kids.nodes.find((n) => n.depth === 1 && n.kind === kind);
  return hit ? ctx.host.resources.get(hit.id) : null;
}

/** The edition the book's colophon last published (0: none). */
async function currentEdition(ctx, bookId) {
  const c = await childOf(ctx, bookId, COLOPHON);
  return c && Number.isInteger(c.body && c.body.edition) ? c.body.edition : 0;
}

/** What changed since `since`, grouped: `{ added, removed, changed }` (page names; the book itself left out). */
export async function changesSince(ctx, book, since) {
  const out = { added: [], removed: [], changed: [] };
  if (!since) return out;
  let list = [];
  try {
    list = await ctx.host.packages.changes(book.id, { since });
  } catch {
    return out;
  }
  for (const c of Array.isArray(list) ? list : []) {
    if (!c || c.id === book.id || !out[c.change]) continue;
    if (out[c.change].length < MAX_NAMES) out[c.change].push(String(c.name || ""));
  }
  return out;
}

function lines(ctx, ch) {
  const out = [];
  for (const k of ["changed", "added", "removed"]) if (ch[k].length) out.push(say(ctx, `errata.${k}`, { names: ch[k].join(say(ctx, "errata.sep")) }));
  return out;
}

/**
 * For the colophon publishing edition `edition` of `book`: the errata's words for the reader (what changed since the
 * edition before, and the author's note), or "" when the book has no errata or this is its first edition. The errata
 * keeps what it said, so a copy shows it too.
 */
export async function noteFor(ctx, book, edition) {
  const errata = await childOf(ctx, book.id, ERRATA);
  if (!errata || edition <= 1) return "";
  const ch = await changesSince(ctx, book, edition - 1);
  const own = typeof errata.body.note === "string" ? errata.body.note.trim() : "";
  const text = [...lines(ctx, ch), ...(own ? [own] : [])].join("\n").slice(0, MAX_NOTE);
  await ctx.host.resources.update(errata.id, { "body.printed": { edition, ...ch, note: own } });
  return text;
}

export async function renderErrata(ctx) {
  const e = ctx.resource;
  const b = (e && e.body) || {};
  const book = await bookOf(ctx, e);
  const view = [];
  if (!book) view.push({ type: "text", id: "alone", text: say(ctx, "errata.alone"), tone: "muted" });
  const printed = b.printed && typeof b.printed === "object" && Number.isInteger(b.printed.edition) ? b.printed : null;
  if (printed) {
    const ch = { added: [], removed: [], changed: [], ...printed };
    view.push({ type: "text", id: "printed", text: [`### ${say(ctx, "errata.ofEdition", { edition: printed.edition })}`, ...lines(ctx, ch), ...(printed.note ? [printed.note] : [])].join("\n\n"), format: "markdown" });
  }
  // A read-only copy shows only what was printed.
  if (e && e.copy) return { view, readOnly: true };
  if (book) {
    const since = await currentEdition(ctx, book.id);
    if (since === 0) view.push({ type: "text", id: "first", text: say(ctx, "errata.first"), tone: "muted" });
    else {
      const ch = await changesSince(ctx, book, since);
      const l = lines(ctx, ch);
      view.push({ type: "text", id: "next", text: [`### ${say(ctx, "errata.next", { edition: since + 1 })}`, ...(l.length ? l : [say(ctx, "errata.nothing")])].join("\n\n"), format: "markdown" });
    }
  }
  view.push({ type: "form", id: "errata", layout: "stack", fields: [{ name: "note", label: ctx.t("field.errataNote"), kind: "longtext", bind: "body.note", hint: ctx.t("field.errataNote.hint") }] });
  return { view };
}

/** In a book being read: what this printing corrected. */
export async function embedErrata(ctx) {
  const b = (ctx.resource && ctx.resource.body) || {};
  const printed = b.printed && typeof b.printed === "object" && Number.isInteger(b.printed.edition) ? b.printed : null;
  if (!printed) return { view: [{ type: "text", id: "none", text: say(ctx, "errata.none"), tone: "muted" }] };
  const ch = { added: [], removed: [], changed: [], ...printed };
  return { view: [{ type: "text", id: "printed", text: [...lines(ctx, ch), ...(printed.note ? [printed.note] : [])].join("\n\n") || say(ctx, "errata.none") }] };
}
