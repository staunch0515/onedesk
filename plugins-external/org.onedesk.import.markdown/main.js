// Import a Markdown folder as a book (stage 6 §13, 书-26). The page is the record of one import (原-12): which folder,
// how, and afterwards what came of it ("imported on …, made “…” (123 pages, 45 pictures)", a link to the book). Kept,
// it says where the book came from; not wanted, it can be deleted. The folder is read and tidied into an outline here
// (outline.js); the book is made by the book plugin from that outline (its `build` action), so the book's own rules
// decide what a book is. Once imported, the book is the reader's own: importing again makes another book.

import { MAX_FILES, readOutline, withImages } from "./outline.js";

const BUILD = "org.onedesk.book:build";
/** Most pages and chapters handed to the book in one part (the book's own limit). */
const PART = 400;
/** Most text handed over in one part (an action's input is at most 8 MB). */
const PART_BYTES = 4 * 1024 * 1024;
/** Most files listed in the record as left out or broken. */
const LISTED = 200;

export function tr(ctx, key, vars) {
  const label = ctx.t(key);
  let text = typeof label === "string" ? label : (label && (label[ctx.locale] || label["en-US"])) || key;
  for (const k of Object.keys(vars || {})) text = text.split(`{${k}}`).join(String(vars[k]));
  return text;
}

/** `2026-12-20 14:00`, local time. */
export function stamp(ms) {
  const d = new Date(ms);
  const p = (n) => String(n).padStart(2, "0");
  return `${d.getFullYear()}-${p(d.getMonth() + 1)}-${p(d.getDate())} ${p(d.getHours())}:${p(d.getMinutes())}`;
}

export async function renderImport(ctx) {
  const ro = ctx.run ? { readOnly: true } : {};
  const b = (ctx.resource && ctx.resource.body) || {};
  const view = [
    {
      type: "form",
      id: "main",
      layout: "stack",
      fields: [
        { name: "folder", label: tr(ctx, "field.folder"), kind: "text", bind: "body.folder", placeholder: tr(ctx, "field.folderHint"), ...ro },
        { name: "split", label: tr(ctx, "field.split"), kind: "boolean", bind: "body.split", ...ro },
      ],
    },
    { type: "text", id: "hint", text: tr(ctx, "text.hint", { max: MAX_FILES }), tone: "muted" },
  ];
  if (b.lastAt) {
    const key = b.unfinished ? "result.unfinished" : "result.done";
    view.push({ type: "text", id: "result", text: tr(ctx, key, { at: stamp(b.lastAt), name: b.bookName || "", pages: b.pages || 0, images: b.images || 0 }) });
    if (b.book && !b.unfinished) view.push({ type: "link", id: "open", label: tr(ctx, "result.open", { name: b.bookName || "" }), target: `resource:${b.book}` });
    const skipped = Array.isArray(b.skipped) ? b.skipped : [];
    const broken = Array.isArray(b.broken) ? b.broken : [];
    if (skipped.length) view.push({ type: "text", id: "skipped", text: `${tr(ctx, "result.skipped", { n: b.skippedCount || skipped.length })}\n\n${skipped.map((f) => `- ${f}`).join("\n")}`, format: "markdown", tone: "muted" });
    if (broken.length) view.push({ type: "text", id: "broken", text: `${tr(ctx, "result.broken", { n: b.brokenCount || broken.length })}\n\n${broken.map((x) => `- ${x.page}: \`${x.link}\``).join("\n")}`, format: "markdown", tone: "muted" });
  }
  return { view };
}

function failed(ctx, key, vars) {
  const message = tr(ctx, key, vars);
  return { output: { type: "text", text: message }, failed: { message } };
}

/** The folder read: the one on the page (it must be a granted folder or inside one), else the first granted. */
async function folderOf(ctx, wanted) {
  const roots = (await ctx.host.files.roots()) || [];
  const w = String(wanted || "").trim().replace(/\/+$/, "");
  if (!w) return roots.length ? roots[0].path : null;
  return roots.some((r) => w === r.path || w.startsWith(`${r.path}/`)) ? w : null;
}

/** The folder through the host: listed in batches, files read as text. */
function hostFs(ctx) {
  return {
    async list(path) {
      const out = [];
      let offset = 0;
      for (let i = 0; i < 100 && offset !== null; i++) {
        const r = await ctx.host.files.list(path, { offset, limit: 500 });
        out.push(...((r && r.entries) || []));
        offset = r && typeof r.next === "number" ? r.next : null;
      }
      return out;
    },
    async read(path) {
      return String(((await ctx.host.files.readText(path)) || {}).text || "");
    },
  };
}

const size = (n) => (n.group ? 1 + n.children.reduce((a, c) => a + size(c), 0) : 1);
const bytes = (n) => (n.group ? n.children.reduce((a, c) => a + bytes(c), 0) : (n.text || "").length * 3 + 200);

/** Hands `nodes` to the book in parts small enough; a chapter too big for one part goes first, then its pages. */
async function hand(ctx, book, nodes, under) {
  let part = [];
  let count = 0;
  let weight = 0;
  const send = async () => {
    if (!part.length) return;
    await ctx.host.actions.call(BUILD, { step: "add", book, nodes: part, ...(under ? { under } : {}) });
    part = [];
    count = 0;
    weight = 0;
  };
  for (const n of nodes) {
    if (size(n) > PART || bytes(n) > PART_BYTES) {
      await send();
      await ctx.host.actions.call(BUILD, { step: "add", book, nodes: [{ ...n, children: [] }], ...(under ? { under } : {}) });
      await hand(ctx, book, n.children, n.key);
      continue;
    }
    if (count + size(n) > PART || weight + bytes(n) > PART_BYTES) await send();
    part.push(n);
    count += size(n);
    weight += bytes(n);
  }
  await send();
}

/** "Import": read the folder, store its pictures, have the book made, say what came of it. */
export async function runImport(ctx) {
  const rec = ctx.resource;
  const b = (rec && rec.body) || {};
  const folder = await folderOf(ctx, b.folder);
  if (!folder) {
    try {
      await ctx.host.files.addRoot();
    } catch (_) {
      // The dialog could not be shown: the message says what to do.
    }
    return failed(ctx, "import.pickFolder");
  }
  const folderName = folder.split("/").pop() || folder;
  const outline = await readOutline(hostFs(ctx), folder, { folderName, split: b.split === true });
  if (outline.stopped) return failed(ctx, "import.tooMany", { max: MAX_FILES });
  if (!outline.pages) return failed(ctx, "import.noPages", { folder });

  // The pictures the pages show, stored (the plugin gets their numbers, never their content).
  const stored = new Map();
  const skipped = [...outline.skipped];
  for (const img of outline.images) {
    try {
      stored.set(img.rel, (await ctx.host.files.importBlob(img.path)).blob);
    } catch (_) {
      skipped.push(img.rel);
    }
  }
  const put = (list) => list.map((n) => (n.group ? { ...n, children: put(n.children) } : { ...n, text: withImages(n.text, stored) }));
  const nodes = put(outline.nodes);

  // Importing the same folder again makes another book: "(import 2)" after its name.
  let n = 1;
  try {
    const others = await ctx.host.resources.list({ kind: "import" });
    n += others.filter((o) => o.id !== rec.id && o.body && o.body.from === folder && o.body.book).length;
  } catch (_) {
    n = 1;
  }
  const name = n > 1 ? tr(ctx, "import.again", { name: outline.name, n }) : outline.name;

  const at = Date.now();
  let book = null;
  let made = null;
  let error = "";
  try {
    book = (await ctx.host.actions.call(BUILD, { step: "start", name })).data.book;
    await hand(ctx, book, nodes, null);
    made = (await ctx.host.actions.call(BUILD, { step: "finish", book })).data;
  } catch (e) {
    error = String((e && e.message) || e);
    if (book) {
      try {
        await ctx.host.actions.call(BUILD, { step: "abandon", book });
      } catch (_) {
        // The book took itself back already.
      }
    }
  }
  const broken = outline.broken;
  await ctx.host.resources.update(rec.id, {
    "body.lastAt": at,
    "body.from": folder,
    "body.book": made ? made.book : null,
    "body.bookName": made ? made.name : name,
    "body.pages": made ? made.pages : 0,
    "body.chapters": made ? made.chapters : 0,
    "body.images": stored.size,
    "body.unfinished": !made,
    "body.skipped": skipped.sort().slice(0, LISTED),
    "body.skippedCount": skipped.length,
    "body.broken": broken.slice(0, LISTED),
    "body.brokenCount": broken.length,
  });
  if (!made) return failed(ctx, "import.failed", { name, error });
  const lines = [tr(ctx, "result.done", { at: stamp(at), name: made.name, pages: made.pages, images: stored.size })];
  if (skipped.length) lines.push(tr(ctx, "result.skipped", { n: skipped.length }), ...skipped.slice(0, 20).map((f) => `  ${f}`));
  if (broken.length) lines.push(tr(ctx, "result.broken", { n: broken.length }), ...broken.slice(0, 20).map((x) => `  ${x.page}: ${x.link}`));
  const text = lines.join("\n");
  return { output: { type: "text", text }, summary: { message: lines[0] } };
}

export default {
  activate(host) {
    host.pages.handle("import", { render: renderImport });
    host.actions.handle("run", runImport);
  },
};
