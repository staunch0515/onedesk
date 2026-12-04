// Building a book from an outline (stage 6 §13, D587): what a binder does with a pile of tidied manuscripts — it makes
// the book (cover, contents), the chapters and the pages in their order, and turns the cross-references into the
// book's own. Whoever tidied the pile (an import plugin: Markdown now, others later) hands the outline over in parts
// through `host.actions.call("org.onedesk.book:build", …)`; the book is made here, by the role that plays it.
//
// Steps (input `step`):
// - `start` `{ name, description? }` → `{ book }`: the book, called "<name> (import not finished)" until `finish`.
// - `add` `{ book, nodes, under? }` → `{ pages, chapters }`: chapters `{ group: true, key?, name, children }` and pages
//   `{ key, name, text?, tags?, description? }`, under the book or under a chapter (`under`, a chapter's key) made
//   in an earlier part. In page texts `[[@key]]` and `[[@key#section]]` stand for references to the page `key`.
// - `finish` `{ book }` → `{ book, name, pages, chapters }`: the book gets its name; each `[[@key…]]` becomes the
//   reference to that page by its place (`[[Book/Chapter/Page]]`), found in this book even when another book has
//   the same name; a key no page has is left as its plain text.
// - `abandon` `{ book }`: the half-made book goes to the recycle bin.
// All or nothing: anything that goes wrong in a step sends the book to the recycle bin and the step fails, so no half
// book is left behind; a caller that stops between steps leaves a book whose name says it was not finished.

import { full } from "./roles.js";
import { say } from "./words.js";

/** Limits on what one book built from an outline may hold. */
export const BUILD_LIMITS = { pages: 5000, chapters: 2000, part: 500, depth: 12, text: 1024 * 1024, name: 200, tags: 50 };
const MARK = /\[\[@([A-Za-z0-9_.-]{1,64})(?:#([^\]\n]{1,200}))?\]\]/g;
const state = (book) => `build:${book}`;

function bad(ctx, key, vars) {
  const e = new Error(say(ctx, key, vars));
  e.code = "invalid";
  return e;
}

/** A name as a reference writes it (`/`, `#`, `|` escaped: the kernel's path, section and parameter marks). */
export function refName(name) {
  return String(name).replace(/\\/g, "\\\\").replace(/([/#|])/g, "\\$1").replace(/[\r\n]+/g, " ");
}

function cleanName(ctx, name) {
  const n = String(name || "").replace(/[\r\n\t]+/g, " ").trim();
  if (!n) throw bad(ctx, "build.noName");
  if (n.length > BUILD_LIMITS.name) throw bad(ctx, "build.tooLong", { what: n.slice(0, 40) });
  return n;
}

async function load(ctx, book) {
  const raw = await ctx.host.storage.get(state(book));
  if (!raw) throw bad(ctx, "build.unknown");
  return JSON.parse(raw);
}

async function save(ctx, book, s) {
  await ctx.host.storage.set(state(book), JSON.stringify(s));
}

/** Sends the half-made book to the recycle bin and forgets it. */
async function takeBack(ctx, book) {
  try {
    await ctx.host.resources.remove(book);
  } catch {
    // Already gone.
  }
  try {
    await ctx.host.storage.remove(state(book));
  } catch {
    // Nothing kept.
  }
}

/** The outline's nodes checked before anything is made: sizes, depth, keys used once. */
function check(ctx, nodes, s, depth, seen = new Set()) {
  if (!Array.isArray(nodes)) throw bad(ctx, "build.badOutline");
  let pages = 0;
  let chapters = 0;
  for (const n of nodes) {
    if (!n || typeof n !== "object") throw bad(ctx, "build.badOutline");
    cleanName(ctx, n.name);
    if (n.group) {
      if (depth >= BUILD_LIMITS.depth) throw bad(ctx, "build.tooDeep", { max: BUILD_LIMITS.depth });
      chapters++;
      const r = check(ctx, n.children || [], s, depth + 1, seen);
      pages += r.pages;
      chapters += r.chapters;
    } else {
      pages++;
      if (n.text !== undefined && typeof n.text !== "string") throw bad(ctx, "build.badOutline");
      if ((n.text || "").length > BUILD_LIMITS.text) throw bad(ctx, "build.tooBig", { name: String(n.name).slice(0, 40) });
    }
    if (n.key !== undefined) {
      const k = String(n.key);
      if (!/^[A-Za-z0-9_.-]{1,64}$/.test(k) || s.keys[k] || s.groups[k] || seen.has(k)) throw bad(ctx, "build.badOutline");
      seen.add(k);
    }
  }
  return { pages, chapters };
}

async function make(ctx, nodes, parent, path, s) {
  for (const n of nodes) {
    const name = cleanName(ctx, n.name);
    if (n.group) {
      const g = await ctx.host.resources.create({ kind: "core:group", parent, name });
      s.chapters++;
      if (n.key) s.groups[String(n.key)] = { id: g.id, path: [...path, name] };
      await make(ctx, n.children || [], g.id, [...path, name], s);
    } else {
      const tags = Array.isArray(n.tags) ? [...new Set(n.tags.map((t) => String(t).trim()).filter(Boolean))].slice(0, BUILD_LIMITS.tags) : [];
      const p = await ctx.host.resources.create({
        kind: "page",
        parent,
        name,
        description: typeof n.description === "string" ? n.description : "",
        tags,
        body: { text: typeof n.text === "string" ? n.text : "" },
      });
      s.pages++;
      if (n.key) s.keys[String(n.key)] = { id: p.id, path: [...path, name] };
      if (MARK.test(n.text || "")) s.marked.push(p.id);
      MARK.lastIndex = 0;
    }
  }
}

export async function buildBook(ctx, input) {
  const step = input && input.step;
  if (step === "start") {
    const name = cleanName(ctx, input.name);
    const book = await ctx.host.resources.create({
      kind: "book",
      name: say(ctx, "build.unfinished", { name }),
      description: typeof input.description === "string" ? input.description : "",
      // Its cover and contents are made here, first (not by the "new book" event, which would put them last).
      body: { building: true },
    });
    try {
      await ctx.host.resources.create({ kind: "cover", parent: book.id });
      await ctx.host.resources.create({ kind: "toc", parent: book.id });
      await save(ctx, book.id, { name, pages: 0, chapters: 0, keys: {}, groups: {}, marked: [] });
    } catch (e) {
      await takeBack(ctx, book.id);
      throw e;
    }
    return { output: { type: "none" }, data: { book: book.id } };
  }
  const book = input && typeof input.book === "string" ? input.book : "";
  if (!book) throw bad(ctx, "build.unknown");
  if (step === "abandon") {
    await takeBack(ctx, book);
    return { output: { type: "none" }, data: { book } };
  }
  const s = await load(ctx, book);
  try {
    if (step === "add") {
      const nodes = Array.isArray(input.nodes) ? input.nodes : [];
      const counted = check(ctx, nodes, s, 0);
      if (counted.pages + counted.chapters > BUILD_LIMITS.part) throw bad(ctx, "build.partTooBig", { max: BUILD_LIMITS.part });
      if (s.pages + counted.pages > BUILD_LIMITS.pages) throw bad(ctx, "build.tooManyPages", { max: BUILD_LIMITS.pages });
      if (s.chapters + counted.chapters > BUILD_LIMITS.chapters) throw bad(ctx, "build.tooManyChapters", { max: BUILD_LIMITS.chapters });
      let parent = book;
      let path = [];
      if (input.under) {
        const g = s.groups[String(input.under)];
        if (!g) throw bad(ctx, "build.badOutline");
        parent = g.id;
        path = g.path;
      }
      await make(ctx, nodes, parent, path, s);
      await save(ctx, book, s);
      return { output: { type: "none" }, data: { pages: s.pages, chapters: s.chapters } };
    }
    if (step === "finish") {
      // References are written twice: first by the book's unfinished name, which no other book has, so each finds its
      // page here (not a namesake in another book of the same name); then, the book renamed, by its name — a
      // reference keeps the page it found (the kernel goes by the target already found when the text names it still).
      const unfinished = (await ctx.host.resources.get(book)).name;
      const turn = (text, bookName) =>
        text.replace(MARK, (all, key, section) => {
          const at = s.keys[key];
          if (!at) return key;
          const p = [bookName, ...at.path].map(refName).join("/");
          return `[[${section ? `${p}#${refName(section)}` : p}]]`;
        });
      const texts = new Map();
      for (const id of s.marked) {
        const page = await ctx.host.resources.get(id);
        const text = String((page && page.body && page.body.text) || "");
        texts.set(id, text);
        const first = turn(text, unfinished);
        if (first !== text) await ctx.host.resources.update(id, { "body.text": first });
      }
      await ctx.host.resources.update(book, { name: s.name, "body.building": null });
      if (s.name !== unfinished) {
        for (const [id, text] of texts) {
          const last = turn(text, s.name);
          if (last !== text) await ctx.host.resources.update(id, { "body.text": last });
        }
      }
      await ctx.host.storage.remove(state(book));
      return { output: { type: "none" }, data: { book, name: s.name, pages: s.pages, chapters: s.chapters } };
    }
  } catch (e) {
    await takeBack(ctx, book);
    throw e;
  }
  throw bad(ctx, "build.badOutline");
}
