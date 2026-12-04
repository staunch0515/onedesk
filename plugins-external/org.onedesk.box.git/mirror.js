// A readable mirror (stage 6 §12.4, 同-2): a book written out into a folder as files people and programs can read
// without OneDesk — the book's Markdown with its pictures (the book's own export, handed over), each resource's raw
// data as `data/<id>.json` in the public spec's way (§9.3), the program book's source files — and kept in git, so a
// changed field is a changed line. Only written out, never read back (it is not what syncing goes by). The files it
// wrote last time are listed in `.onedesk-mirror.json`; only those are cleared before writing again.

import { tr } from "./main.js";

const BOOK = "org.onedesk.book";
const IFACE = "onedesk.book/1";
const LIST = ".onedesk-mirror.json";
const MODES = ["files", "commit", "push"];

export async function renderMirror(ctx) {
  const ro = ctx.run ? { readOnly: true } : {};
  const b = (ctx.resource && ctx.resource.body) || {};
  const view = [
    {
      type: "form",
      id: "main",
      layout: "stack",
      fields: [
        { name: "book", label: tr(ctx, "field.mirrorBook"), kind: "ref", bind: "body.book", kinds: ["@implements:onedesk.book/1"], ...ro },
        { name: "folder", label: tr(ctx, "field.mirrorFolder"), kind: "text", bind: "body.folder", placeholder: tr(ctx, "field.mirrorFolderHint"), ...ro },
        {
          name: "mode",
          label: tr(ctx, "field.mirrorMode"),
          kind: "enum",
          bind: "body.mode",
          options: MODES.map((m) => ({ value: m, label: tr(ctx, `mirror.mode.${m}`) })),
          ...ro,
        },
        { name: "withData", label: tr(ctx, "field.mirrorData"), kind: "boolean", bind: "body.withData", ...ro },
        { name: "author", label: tr(ctx, "field.mirrorAuthor"), kind: "text", bind: "body.author", placeholder: tr(ctx, "field.mirrorAuthorHint"), ...ro },
      ],
    },
    { type: "text", id: "hint", text: tr(ctx, "text.mirrorHint") },
  ];
  if (b.lastAt) view.push({ type: "text", id: "last", text: tr(ctx, "mirror.last", { at: stamp(b.lastAt), files: b.lastFiles || 0 }), tone: "muted" });
  return { view };
}

/** `2026-12-20 14:00`, local time. */
export function stamp(ms) {
  const d = new Date(ms);
  const p = (n) => String(n).padStart(2, "0");
  return `${d.getFullYear()}-${p(d.getMonth() + 1)}-${p(d.getDate())} ${p(d.getHours())}:${p(d.getMinutes())}`;
}

/** JSON with its keys in order at every level, indented: the same data is always the same text (spec §1.3). */
export function canonical(v) {
  const sort = (x) => {
    if (Array.isArray(x)) return x.map(sort);
    if (x && typeof x === "object") return Object.fromEntries(Object.keys(x).sort().map((k) => [k, sort(x[k])]));
    return x;
  };
  return JSON.stringify(sort(v), null, 2) + "\n";
}

/** A name safe as one file name. */
export function fileName(name) {
  const n = String(name || "").replace(/[\\/:*?"<>|\u0000-\u001f]/g, "-").replace(/^\.+/, "").trim().slice(0, 120);
  return n || "book";
}

function failed(ctx, key, vars) {
  const message = tr(ctx, key, vars);
  return { output: { type: "text", text: message }, failed: { message } };
}

async function exists(ctx, path) {
  try {
    await ctx.host.files.stat(path);
    return true;
  } catch (_) {
    return false;
  }
}

async function git(ctx, args, cwd, author) {
  const who = author ? ["-c", `user.name=${author}`, "-c", "user.email=onedesk@localhost"] : [];
  const res = await ctx.host.process.run({ program: "git", args: [...who, "-c", "commit.gpgsign=false", ...args], cwd, timeoutMs: 120000 });
  return { ok: res.code === 0, out: String(res.stdout || ""), err: String(res.stderr || "") };
}

async function must(ctx, args, cwd, author) {
  const r = await git(ctx, args, cwd, author);
  if (!r.ok) throw new Error(tr(ctx, "error.git", { line: (r.err || r.out).split("\n")[0] }));
  return r;
}

/** The folder written to: the one on the page (it must be a granted folder or inside one), else the first granted. */
async function folderOf(ctx, wanted) {
  const roots = (await ctx.host.files.roots()) || [];
  const w = String(wanted || "").trim().replace(/\/+$/, "");
  if (!w) return roots.length ? roots[0].path : null;
  return roots.some((r) => w === r.path || w.startsWith(`${r.path}/`)) ? w : null;
}

/** A folder made once (one that is already there is fine). */
async function ensureDir(ctx, path) {
  if (await exists(ctx, path)) return;
  try {
    await ctx.host.files.mkdir(path, { recursive: true });
  } catch (e) {
    if (!(await exists(ctx, path))) throw e;
  }
}

async function writeFile(ctx, folder, rel, text, written) {
  const at = rel.lastIndexOf("/");
  if (at > 0) await ensureDir(ctx, `${folder}/${rel.slice(0, at)}`);
  await ctx.host.files.writeText(`${folder}/${rel}`, text, { conflict: "overwrite" });
  written.push(rel);
}

/** "Write out": clear what was written last time, write the book again, record it in git. */
export async function writeMirror(ctx) {
  const b = (ctx.resource && ctx.resource.body) || {};
  const root = b.book && typeof b.book === "object" ? b.book.ref : b.book;
  if (!root) return failed(ctx, "mirror.noBook");
  const folder = await folderOf(ctx, b.folder);
  if (!folder) {
    try {
      await ctx.host.files.addRoot();
    } catch (_) {
      // The dialog could not be shown: the message says what to do.
    }
    return failed(ctx, "mirror.pickFolder");
  }
  const mode = MODES.includes(b.mode) ? b.mode : "commit";
  const withData = b.withData !== false;
  const author = String(b.author || "").trim();

  // A git repository, unless only files are written (asked first: it makes a folder `.git` there).
  if (mode !== "files" && !(await exists(ctx, `${folder}/.git`))) {
    let yes = null;
    try {
      yes = await ctx.host.ui.ask({ title: tr(ctx, "mirror.initTitle"), message: tr(ctx, "mirror.initMessage", { folder }), fields: [] });
    } catch (_) {
      yes = null;
    }
    if (!yes) return failed(ctx, "mirror.notRepo", { folder });
    await must(ctx, ["init", "--quiet"], folder);
  }

  // 1. What was written last time, and only that, is cleared.
  let before = [];
  try {
    const was = JSON.parse(((await ctx.host.files.readText(`${folder}/${LIST}`)) || {}).text || "{}");
    before = Array.isArray(was.files) ? was.files.filter((f) => typeof f === "string" && !f.startsWith("/") && !f.split("/").includes("..")) : [];
  } catch (_) {
    before = [];
  }
  for (const f of before) {
    try {
      await ctx.host.files.remove(`${folder}/${f}`);
    } catch (_) {
      // Already gone.
    }
  }

  const written = [];
  const left = [];
  let name = "";
  let edition = 0;

  // 2. The book's Markdown and pictures, by the book's own export, in parts.
  const tree = await ctx.host.resources.tree(root, { limit: 2000 });
  const toc = tree.nodes.find((n) => n.depth === 1 && n.kind === `${BOOK}:toc`);
  if (toc) {
    const parts = [];
    const pictures = new Map();
    let offset = 0;
    for (let i = 0; i < 1000 && offset !== null; i++) {
      const r = await ctx.host.actions.call(`${BOOK}:export`, { toData: true, offset }, { resource: toc.id });
      const d = (r && r.data) || {};
      let text = String(d.text || "");
      for (const img of Array.isArray(d.images) ? d.images : []) {
        if (!pictures.has(img.blob)) {
          const dir = img.path.slice(0, img.path.lastIndexOf("/"));
          await ensureDir(ctx, `${folder}/${dir}`);
          const path = (await ctx.host.files.writeBlob(img.blob, `${folder}/${img.path}`)).path;
          pictures.set(img.blob, path.slice(folder.length + 1));
          written.push(pictures.get(img.blob));
        }
        text = text.split(`(<${img.path}>)`).join(`(<${pictures.get(img.blob)}>)`);
      }
      parts.push(text);
      if (d.name) name = d.name;
      if (d.edition) edition = d.edition;
      offset = typeof d.next === "number" ? d.next : null;
    }
    await writeFile(ctx, folder, `${fileName(name)}.md`, parts.join("\n\n").replace(/\n{3,}/g, "\n\n"), written);
  } else left.push({ reason: "noContents" });

  // 3. Each resource's raw data, one file each, written the same way every time.
  if (withData) {
    let offset = 0;
    for (let i = 0; i < 1000 && offset !== null; i++) {
      const page = await ctx.host.resources.snapshot(root, { offset, limit: 500 });
      for (const row of page.rows || []) {
        if (row.id === root && !name) name = row.name;
        await writeFile(ctx, folder, `data/${row.id}.json`, canonical(row), written);
      }
      left.push(...(page.left || []));
      offset = typeof page.next === "number" ? page.next : null;
    }
  }

  // 4. A program book's source files, as its plugin makes them up (whoever answers `sources` for the pages here).
  let implementers = [];
  try {
    implementers = await ctx.host.interfaces.list(IFACE);
  } catch (_) {
    implementers = [];
  }
  const anchors = new Set(implementers.filter((x) => x.kind).map((x) => `${x.plugin}:${x.kind}`));
  let sets = 0;
  for (const n of tree.nodes) {
    if (!anchors.has(n.kind)) continue;
    let files = null;
    try {
      const r = await ctx.host.interfaces.call(IFACE, "sources", {}, { resource: n.id });
      files = r && r.data && r.data.files;
    } catch (_) {
      files = null;
    }
    if (!files || typeof files !== "object" || Object.keys(files).length === 0) continue;
    sets++;
    const dir = sets === 1 ? "source" : `source-${sets}`;
    for (const [path, text] of Object.entries(files)) {
      if (typeof text !== "string" || path.startsWith("/") || path.split("/").includes("..")) continue;
      await writeFile(ctx, folder, `${dir}/${path}`, text, written);
    }
  }

  // What was written, for clearing next time; what was left out, said (no time: the same book writes the same list).
  const at = Date.now();
  await ctx.host.files.writeText(`${folder}/${LIST}`, canonical({ files: [...written].sort(), left }), { conflict: "overwrite" });

  // 5. Recorded in git (and pushed, when the page says).
  let recorded = false;
  if (mode !== "files") {
    await must(ctx, ["add", "-A"], folder);
    const same = await git(ctx, ["diff", "--cached", "--quiet"], folder);
    if (!same.ok) {
      const message = tr(ctx, edition ? "mirror.messageEdition" : "mirror.message", { name, edition, at: stamp(at) });
      const fallback = (await git(ctx, ["config", "user.name"], folder)).out.trim() ? "" : "OneDesk";
      await must(ctx, ["commit", "--quiet", "-m", message], folder, author || fallback);
      recorded = true;
    }
    if (mode === "push") await must(ctx, ["push", "--quiet"], folder);
  }
  await ctx.host.resources.update(ctx.resource.id, { "body.lastAt": at, "body.lastFiles": written.length });

  const lines = [tr(ctx, "mirror.done", { files: written.length, folder })];
  if (mode !== "files") lines.push(tr(ctx, recorded ? "mirror.recorded" : "mirror.unchanged"));
  const fields = left.filter((l) => l.field);
  const copies = left.filter((l) => l.reason === "copy");
  if (fields.length) lines.push(tr(ctx, "mirror.leftFields", { n: fields.length }));
  if (copies.length) lines.push(tr(ctx, "mirror.leftCopies", { n: copies.length }));
  if (left.some((l) => l.reason === "noContents")) lines.push(tr(ctx, "mirror.noContents"));
  const text = lines.join("\n");
  return { output: { type: "text", text }, summary: { message: lines[0] } };
}
