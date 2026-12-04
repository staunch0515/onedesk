// From a Markdown folder to a book's outline (stage 6 §13, 书-26): what a person tidying a pile of manuscripts into
// a book does — each folder a chapter, each manuscript a section, put in order by their numbers, the pictures going
// with their text, cross-references turned into the book's own. Pure: it reads through `fs` and decides; making the
// book is done after, by whoever plays the book (the book plugin). Nothing here is kept afterwards: once imported, the
// book is the reader's own and has nothing more to do with the folder.

/** Most files one import reads (§13.2): beyond that it stops and says so. */
export const MAX_FILES = 5000;
/** Deepest chapter nesting followed. */
const MAX_DEPTH = 12;
const IMAGE = /\.(png|jpe?g|gif|webp)$/i;
const MD = /\.(md|markdown)$/i;
const FIRST = /^(readme|index)\.(md|markdown)$/i;

/** Hidden files, macOS's `._` files, `.git`: skipped, not reported. */
export function hidden(name) {
  return String(name).startsWith(".");
}

/** The number a file name starts with (`02-intro.md` → 2), or null. */
function leading(name) {
  const m = /^(\d{1,9})(?!\d)/.exec(String(name));
  return m ? Number(m[1]) : null;
}

/** Numbered names first by their numbers (`2-` before `10-`), then the others by name; `README`/`index` first of all. */
export function compareNames(a, b) {
  const fa = FIRST.test(a) ? 0 : 1;
  const fb = FIRST.test(b) ? 0 : 1;
  if (fa !== fb) return fa - fb;
  const na = leading(a);
  const nb = leading(b);
  if (na !== null && nb !== null && na !== nb) return na - nb;
  if ((na === null) !== (nb === null)) return na === null ? 1 : -1;
  const la = a.toLowerCase();
  const lb = b.toLowerCase();
  return la < lb ? -1 : la > lb ? 1 : a < b ? -1 : a > b ? 1 : 0;
}

/** `title: x`, `tags: [a, b]` or a `- a` list, `description: …`; the rest kept as written lines. */
export function frontMatter(text) {
  const s = String(text).replace(/^﻿/, "");
  const m = /^---[ \t]*\r?\n([\s\S]*?)\r?\n---[ \t]*(\r?\n|$)/.exec(s);
  if (!m) return { meta: null, body: s };
  const meta = { title: "", tags: [], description: "", rest: [] };
  const lines = m[1].split(/\r?\n/);
  const unquote = (v) => {
    const t = v.trim();
    return /^(["']).*\1$/.test(t) ? t.slice(1, -1) : t;
  };
  for (let i = 0; i < lines.length; i++) {
    const line = lines[i];
    const kv = /^([A-Za-z_][\w-]*)\s*:\s*(.*)$/.exec(line);
    if (!kv) continue;
    const key = kv[1].toLowerCase();
    const value = kv[2];
    if (key === "tags" || key === "tag") {
      let list = [];
      if (/^\[.*\]$/.test(value.trim())) list = value.trim().slice(1, -1).split(",");
      else if (value.trim()) list = value.split(/[,\s]+/);
      else while (i + 1 < lines.length && /^\s*-\s+/.test(lines[i + 1])) list.push(lines[++i].replace(/^\s*-\s+/, ""));
      meta.tags.push(...list.map(unquote).map((x) => x.replace(/^#/, "")).filter(Boolean));
    } else if (key === "title") meta.title = unquote(value);
    else if (key === "description" || key === "summary") meta.description = unquote(value);
    else {
      let whole = line;
      while (i + 1 < lines.length && /^\s+\S/.test(lines[i + 1])) whole += `\n${lines[++i]}`;
      meta.rest.push(whole);
    }
  }
  return { meta, body: s.slice(m[0].length) };
}

/** The first line `# Title` (after blank lines): its title and the text without it. */
export function leadingTitle(text) {
  const m = /^(?:[ \t]*\r?\n)*#[ \t]+(.+?)[ \t#]*(?:\r?\n|$)/.exec(text);
  if (!m) return { title: "", body: text };
  return { title: m[1].trim(), body: text.slice(m[0].length).replace(/^(?:[ \t]*\r?\n)+/, "") };
}

/** A name as a reference writes it (`/`, `#`, `|` escaped: the kernel's path and section marks). */
export function refName(name) {
  return String(name).replace(/\\/g, "\\\\").replace(/([/#|])/g, "\\$1").replace(/\]\]/g, "] ]").replace(/[\r\n]+/g, " ");
}

/** A name the tree takes: one line, not empty, not too long. */
function cleanName(name, fallback) {
  const n = String(name || "").replace(/[\r\n\t]+/g, " ").trim().slice(0, 200);
  return n || fallback;
}

function fileTitle(name) {
  return name.replace(MD, "");
}

/** Joins and tidies a relative path (`a/../b` → `b`); null when it goes above the folder. */
export function joinPath(dir, rel) {
  const parts = dir ? dir.split("/") : [];
  for (const p of rel.split("/")) {
    if (p === "" || p === ".") continue;
    if (p === "..") {
      if (parts.length === 0) return null;
      parts.pop();
    } else parts.push(p);
  }
  return parts.join("/");
}

function decode(s) {
  try {
    return decodeURIComponent(s);
  } catch {
    return s;
  }
}

/**
 * Reads the folder `root` through `fs` (`list(path)` → `[{ name, path, dir }]`, `read(path)` → text) and makes the
 * outline: `{ name, description, nodes, images, skipped, broken, files, stopped }`.
 * - `nodes`: `{ group: true, name, children }` (a chapter) or `{ key, name, text, tags, description }` (a page; `key`
 *   is `p1`, `p2`…; a chapter's `g1`…). Links to pages are `[[@p1]]` (`#section` after it), as the book's `build` takes.
 * - `images`: `{ path, rel }` each picture a page shows, with `rel` its path in the folder; the texts hold
 *   `(<od-image:rel>)` where the stored file's number goes once it is stored (`withImages`).
 * - `skipped`: files not imported (not Markdown, not a picture a page shows); `broken`: links that led nowhere.
 * - `stopped`: more than `max` files — nothing else is filled in.
 * `opts.split`: each file split at its headings (one file in all: its chapters are the book's); `opts.cancelled()`
 * stops between files.
 */
export async function readOutline(fs, root, opts = {}) {
  const max = opts.max || MAX_FILES;
  const tree = { name: "", dir: "", files: [], dirs: [] };
  let count = 0;
  const walk = async (node, path, depth) => {
    const entries = (await fs.list(path)).filter((e) => !hidden(e.name));
    entries.sort((a, b) => compareNames(a.name, b.name));
    for (const e of entries) {
      if (opts.cancelled && opts.cancelled()) return;
      const rel = node.dir ? `${node.dir}/${e.name}` : e.name;
      if (e.dir) {
        if (depth >= MAX_DEPTH) continue;
        const sub = { name: e.name, dir: rel, files: [], dirs: [] };
        node.dirs.push(sub);
        node.files.push({ sub });
        await walk(sub, e.path, depth + 1);
      } else {
        count++;
        if (count > max) return;
        node.files.push({ name: e.name, rel, path: e.path });
      }
    }
  };
  await walk(tree, root, 0);
  if (count > max) return { stopped: true, files: count };

  // Every page, made from its file; names decided before any link is turned. Each page and chapter gets a key
  // (`p1`, `g1`…): links become `[[@p1]]`, which the book turns into a reference by place once it is made.
  const pages = new Map();
  const pictures = new Map();
  const all = [];
  let rootFirst = null;
  let pn = 0;
  let gn = 0;
  const pageOf = (rel, dir, name, titled, text, meta, first) => {
    const page = {
      key: `p${++pn}`,
      rel,
      name,
      titled,
      text,
      tags: meta ? [...new Set(meta.tags)].slice(0, 50) : [],
      description: [meta ? meta.description : "", ...(meta ? meta.rest : [])].filter(Boolean).join("\n"),
      first,
      dir,
    };
    pages.set(rel, page);
    return page;
  };
  const groupOf = (name, children, dir) => ({ group: true, key: `g${++gn}`, name, children, dir });
  const numbered = (out) => {
    // Two of the same name side by side: the later ones get a number, so each can be referred to.
    const seen = new Map();
    for (const n of out) {
      const k = n.name.toLowerCase();
      const c = (seen.get(k) || 0) + 1;
      seen.set(k, c);
      if (c > 1) n.name = `${n.name} (${c})`;
    }
    return out;
  };
  // One file split at its headings (the "split at headings" option): a chapter of its sections.
  const sectionsOf = (f, dir, list, at) =>
    numbered(
      list.map((sec, i) => {
        const rel = `${at}.${i + 1}`;
        const name = cleanName(sec.name, `${i + 1}`);
        if (!sec.children.length) return pageOf(rel, dir, name, true, sec.text, null, false);
        const kids = sec.text.trim() ? [pageOf(`${rel}.0`, dir, name, true, sec.text, null, true)] : [];
        return groupOf(name, numbered([...kids, ...sectionsOf(f, dir, sec.children, rel)]), dir);
      }),
    );
  const make = async (node, place) => {
    const out = [];
    for (const f of node.files) {
      if (opts.cancelled && opts.cancelled()) break;
      if (f.sub) {
        const children = await make(f.sub, null);
        // A folder with no pages (only pictures, say) is no chapter.
        if (children.length === 0) continue;
        const first = children.find((c) => !c.group && c.first);
        const name = cleanName(first && first.titled ? first.name : f.sub.name, f.sub.name);
        out.push(groupOf(name, children, f.sub.dir));
        continue;
      }
      if (IMAGE.test(f.name)) {
        pictures.set(f.rel, f.path);
        continue;
      }
      if (!MD.test(f.name)) {
        all.push({ skip: f.rel });
        continue;
      }
      let raw;
      try {
        raw = await fs.read(f.path);
      } catch {
        all.push({ skip: f.rel });
        continue;
      }
      if (opts.split) {
        const sp = splitHeadings(raw);
        const name = cleanName(sp.title || fileTitle(f.name), fileTitle(f.name));
        const intro = sp.intro ? [pageOf(`${f.rel}#0`, node.dir, name, true, sp.intro, null, true)] : [];
        const g = groupOf(name, numbered([...intro, ...sectionsOf(f, node.dir, sp.sections, `${f.rel}#`)]), node.dir);
        g.titled = !!sp.title;
        out.push(g);
        continue;
      }
      const { meta, body } = frontMatter(raw);
      const lead = leadingTitle(body);
      const title = (meta && meta.title) || lead.title;
      const text = meta && meta.title && meta.title !== lead.title ? body : lead.body;
      const page = pageOf(f.rel, node.dir, cleanName(title || fileTitle(f.name), fileTitle(f.name)), !!title, text, meta, FIRST.test(f.name));
      out.push(page);
      if (place && page.first && !rootFirst) rootFirst = page;
    }
    return numbered(out);
  };
  let nodes = await make(tree, "root");
  // Split, one file in all (a book's own export): its chapters are the book's.
  let splitTitle = "";
  if (opts.split && nodes.length === 1 && nodes[0].group && nodes[0].titled !== undefined && pages.size > 0) {
    splitTitle = nodes[0].titled ? nodes[0].name : "";
    nodes = nodes[0].children;
  }
  const name = cleanName(opts.name || splitTitle || (rootFirst && rootFirst.titled ? rootFirst.name : "") || opts.folderName, "Book");

  // Names (and file names) a link may use.
  const byName = new Map();
  const place = (list) => {
    for (const n of list) {
      if (n.group) place(n.children);
      else {
        const k = n.name.toLowerCase();
        if (!byName.has(k)) byName.set(k, n.rel);
        if (!n.rel.includes("#")) {
          const f = n.rel.split("/").pop().replace(MD, "").toLowerCase();
          if (!byName.has(f)) byName.set(f, n.rel);
        }
      }
    }
  };
  place(nodes);
  const refOf = (rel, section) => {
    const key = pages.get(rel).key;
    const sec = String(section || "").replace(/[\]\n]/g, " ").trim().slice(0, 200);
    return sec ? `@${key}#${sec}` : `@${key}`;
  };

  const broken = [];
  const used = new Set();
  const images = [];
  for (const page of pages.values()) page.text = turnLinks(page, { pages, pictures, byName, refOf, broken, used, images });
  for (const [rel] of pictures) if (!used.has(rel)) all.push({ skip: rel });

  const strip = (list) =>
    list.map((n) =>
      n.group
        ? { group: true, key: n.key, name: n.name, children: strip(n.children) }
        : { key: n.key, name: n.name, text: n.text, tags: n.tags, description: n.description },
    );
  return {
    name,
    nodes: strip(nodes),
    images,
    skipped: all.filter((x) => x.skip).map((x) => x.skip).sort(),
    broken,
    files: count,
    pages: pages.size,
    stopped: false,
  };
}

const NUMBER =
  /^(?:(?:Chapter|Section|Part|Volume|Appendix)\s+[0-9A-Z]+|第[〇零一二三四五六七八九十百千0-9]+[章节節巻卷册冊部篇]|(?:附录|付録)\s*[A-Z]|[0-9A-Z](?:\.[0-9]+)+|[0-9]{1,3})\s+/;
const WIKI = /(!?)\[\[([^\]\n]{1,400})\]\]/g;
const MDLINK = /(!?)\[((?:[^\]\n\\]|\\.)*)\]\(\s*(<[^>\n]*>|[^)\s]+)(?:\s+"[^"\n]*")?\s*\)/g;

/** A page's text with its links turned: to pages → references, to pictures → stored-file marks, nowhere → plain text. */
function turnLinks(page, w) {
  const findByName = (name) => {
    const n = String(name).trim();
    if (!n) return null;
    const asPath = joinPath(page.dir, n.endsWith(".md") ? n : `${n}.md`);
    if (asPath && w.pages.has(asPath)) return asPath;
    if (w.pages.has(n)) return n;
    const base = n.split("/").pop().replace(MD, "").toLowerCase();
    return w.byName.get(n.toLowerCase()) || w.byName.get(base) || null;
  };
  const picture = (rel, alt) => {
    w.used.add(rel);
    if (!w.images.some((x) => x.rel === rel)) w.images.push({ rel, path: w.pictures.get(rel) });
    return `![${alt}](<od-image:${rel}>)`;
  };
  const brokenLink = (text) => {
    w.broken.push({ page: page.rel.split("#")[0], link: text });
  };
  // Code is left as written.
  const pieces = String(page.text).split(/(```[\s\S]*?```|`[^`\n]*`)/g);
  return pieces
    .map((piece, i) => {
      if (i % 2 === 1) return piece;
      let s = piece.replace(WIKI, (all, bang, inner) => {
        const bar = inner.indexOf("|");
        const target = (bar < 0 ? inner : inner.slice(0, bar)).trim();
        const alias = bar < 0 ? "" : inner.slice(bar + 1).trim();
        const hash = target.indexOf("#");
        const file = hash < 0 ? target : target.slice(0, hash);
        const section = hash < 0 ? "" : target.slice(hash + 1).trim();
        if (IMAGE.test(file)) {
          const rel = joinPath(page.dir, file);
          const hit = rel && w.pictures.has(rel) ? rel : [...w.pictures.keys()].find((k) => k.split("/").pop() === file.split("/").pop());
          if (hit) return picture(hit, alias);
          brokenLink(all);
          return alias || file;
        }
        const key = findByName(file);
        if (!key) {
          brokenLink(all);
          return alias || target;
        }
        const ref = `${bang}[[${w.refOf(key, section)}]]`;
        return alias && !bang ? `${alias}（${ref}）` : ref;
      });
      s = s.replace(MDLINK, (all, bang, text, href) => {
        const h = href.startsWith("<") ? href.slice(1, -1) : href;
        if (/^[a-z][a-z0-9+.-]*:/i.test(h) || h.startsWith("#") || h.startsWith("/")) return all;
        const hash = h.indexOf("#");
        const file = decode(hash < 0 ? h : h.slice(0, hash));
        const section = hash < 0 ? "" : decode(h.slice(hash + 1));
        const rel = joinPath(page.dir, file);
        if (bang) {
          if (rel && w.pictures.has(rel)) return picture(rel, text);
          brokenLink(all);
          return text;
        }
        if (rel && MD.test(file) && w.pages.has(rel)) {
          const key = rel;
          const ref = `[[${w.refOf(key, section ? headingOf(section) : "")}]]`;
          const name = w.pages.get(key).name;
          return text && text !== name ? `${text}（${ref}）` : ref;
        }
        brokenLink(all);
        return text;
      });
      return s;
    })
    .join("");
}

/** `#some-heading` as a link writes it → the heading as a section is named (dashes back to spaces). */
function headingOf(anchor) {
  return anchor.replace(/-/g, " ").trim();
}

/** The texts with each picture's mark replaced by its stored file (`stored`: folder path → file number). */
export function withImages(text, stored) {
  return String(text).replace(/!\[([^\]\n]*)\]\(<od-image:([^>\n]*)>\)/g, (all, alt, rel) => {
    const blob = stored.get(rel);
    return blob ? `![${alt}](blob:${blob})` : alt || rel.split("/").pop();
  });
}

/**
 * One exported file (the book's own export, §12.3) split back at its headings (the "split at headings" option): the
 * first `# Title` is the book; the contents list after it is left out (the book makes its own); a heading with
 * headings under it is a chapter (its own text, if any, its first page); one without is a page.
 */
export function splitHeadings(text) {
  const { meta, body } = frontMatter(text);
  const lines = body.split(/\r?\n/);
  let title = (meta && meta.title) || "";
  const sections = [];
  let cur = null;
  let fence = false;
  const intro = [];
  for (const line of lines) {
    if (/^\s*```/.test(line)) fence = !fence;
    const h = fence ? null : /^(#{1,6})[ \t]+(.+?)[ \t#]*$/.exec(line);
    if (h && h[1].length === 1 && !title && !cur && sections.length === 0) {
      title = h[2].trim();
      continue;
    }
    if (h && h[1].length >= 2) {
      cur = { level: h[1].length - 1, name: h[2].trim(), lines: [] };
      sections.push(cur);
      continue;
    }
    if (cur) cur.lines.push(line);
    else intro.push(line);
  }
  // The contents the export puts first: a level-1 section of nothing but a list.
  if (sections.length && sections[0].level === 1 && sections[0].lines.every((l) => !l.trim() || /^\s*[-*]\s+/.test(l)) && sections[0].lines.some((l) => l.trim())) sections.shift();
  // The numbers a book's contents put before its titles ("Chapter 1 ", "第一章 ", "1.2 ", "Appendix A "): taken off
  // when most headings have one (a book's own export), so the pages get their names back.
  const numbered = sections.filter((x) => NUMBER.test(x.name)).length;
  if (sections.length >= 2 && numbered * 2 >= sections.length) for (const x of sections) x.name = x.name.replace(NUMBER, "") || x.name;
  const root = { children: [], level: 0 };
  const stack = [root];
  for (const s of sections) {
    while (stack.length > 1 && stack[stack.length - 1].level >= s.level) stack.pop();
    const node = { name: s.name, level: s.level, text: s.lines.join("\n").replace(/^\s*\n/, "").replace(/\s+$/, ""), children: [] };
    stack[stack.length - 1].children.push(node);
    stack.push(node);
  }
  return { title, intro: intro.join("\n").trim(), sections: root.children };
}
