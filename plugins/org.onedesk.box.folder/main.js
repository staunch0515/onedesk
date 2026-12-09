// Folder sync box (stage 5 §7.4, 同-32): a folder on this computer, a cloud drive's or a NAS's, that the user gave
// this plugin. It implements `onedesk.store/1`: the kernel's sync module asks it to list, read, write a new file,
// replace one of its own two files, and remove; the content never passes through here — the kernel hands over a file
// in this plugin's own data folder (`from`, `to`) and the host copies it.
//
// A new file is written under a temporary name and moved into place, so nobody ever sees half of it; a name that is
// there already is left alone. Names this plugin did not write (a cloud drive's conflict copies, `._` files, iCloud
// placeholders) are left out of listings by the kernel; here only the temporary files are.

import { renderMailbox } from "./mailbox.js";

const PAGE = 500;

export function tr(ctx, key, vars) {
  const label = ctx.t(key);
  let text = typeof label === "string" ? label : label[ctx.locale] || label["en-US"] || key;
  for (const k of Object.keys(vars || {})) text = text.split(`{${k}}`).join(String(vars[k]));
  return text;
}

// The box's folder is a folder given to this plugin on this computer (同-21: given folders are this computer's; the
// box's resource is the same on every computer, its folder is not). Of several, the one the resource names if it is
// one of them; else the one with the same folder name (a shared cloud folder is found under another home on another
// computer, D843); else the first.
export function pickFolder(resource, roots) {
  const paths = (roots || []).map((r) => (typeof r === "string" ? r : r && r.path)).filter(Boolean).map((p) => p.replace(/\/+$/, ""));
  const named = resource && resource.body && typeof resource.body.folder === "string" ? resource.body.folder.trim().replace(/\/+$/, "") : "";
  if (named && paths.includes(named)) return named;
  const last = (p) => p.split("/").pop();
  const same = named ? paths.filter((p) => last(p) === last(named)) : [];
  if (same.length === 1) return same[0];
  if (paths.length > 0) return paths[0];
  throw new Error("noFolder");
}

async function folderOf(ctx) {
  let roots = [];
  try {
    roots = (await ctx.host.files.roots()) || [];
  } catch (_) {
    roots = [];
  }
  return pickFolder(ctx.resource, roots);
}

// Only plain relative names with `/`: nothing that climbs out of the box.
export function safeName(name) {
  const n = String(name || "");
  if (!n || n.startsWith("/") || n.includes("\\") || n.split("/").some((p) => p === "" || p === "." || p === "..")) throw new Error("badName");
  return n;
}

// What the kernel reads is `data`; a run of the action by hand shows nothing more.
function done(data) {
  return { output: { type: "none" }, data };
}

function parentOf(path) {
  const i = path.lastIndexOf("/");
  return i < 0 ? "" : path.slice(0, i);
}

function rand() {
  return Math.random().toString(16).slice(2, 10) + Date.now().toString(16);
}

async function exists(ctx, path) {
  try {
    await ctx.host.files.stat(path);
    return true;
  } catch (_) {
    return false;
  }
}

// Every file under `dir` (recursively), as names relative to the box root.
async function walk(ctx, root, rel, out) {
  const dir = rel ? `${root}/${rel}` : root;
  let offset = 0;
  for (;;) {
    let page;
    try {
      page = await ctx.host.files.list(dir, { offset, limit: PAGE });
    } catch (_) {
      return;
    }
    for (const e of page.entries || []) {
      if (e.name.startsWith(".tmp-")) continue;
      const name = rel ? `${rel}/${e.name}` : e.name;
      if (e.dir) await walk(ctx, root, name, out);
      else out.push(name);
    }
    if (page.next == null) return;
    offset = page.next;
  }
}

export async function list(ctx, input) {
  const root = await folderOf(ctx);
  const prefix = String((input && input.prefix) || "");
  const out = [];
  await walk(ctx, root, parentOf(prefix), out);
  return done({ names: out.filter((n) => n.startsWith(prefix)).sort() });
}

export async function read(ctx, input) {
  const root = await folderOf(ctx);
  const name = safeName(input.name);
  if (!(await exists(ctx, `${root}/${name}`))) return done({ found: false });
  await ctx.host.files.copy(`${root}/${name}`, input.to, { conflict: "overwrite" });
  return done({ found: true });
}

async function put(ctx, input, replace) {
  const root = await folderOf(ctx);
  const name = safeName(input.name);
  const target = `${root}/${name}`;
  if (!replace && (await exists(ctx, target))) return done({ written: false });
  const dir = parentOf(target);
  if (!(await exists(ctx, dir))) await ctx.host.files.mkdir(dir, { recursive: true });
  const tmp = `${dir}/.tmp-${rand()}`;
  await ctx.host.files.copy(input.from, tmp, { conflict: "overwrite" });
  try {
    await ctx.host.files.move(tmp, target, { conflict: replace ? "overwrite" : "fail" });
  } catch (e) {
    try {
      await ctx.host.files.remove(tmp);
    } catch (_) {
      // gone already
    }
    if (!replace && (await exists(ctx, target))) return done({ written: false });
    throw e;
  }
  return done({ written: true });
}

export async function remove(ctx, input) {
  const root = await folderOf(ctx);
  const name = safeName(input.name);
  if (await exists(ctx, `${root}/${name}`)) await ctx.host.files.remove(`${root}/${name}`);
  return done({});
}

export default {
  activate(host) {
    host.actions.handle("list", (ctx, input) => list(ctx, input));
    host.actions.handle("read", (ctx, input) => read(ctx, input));
    host.actions.handle("write", (ctx, input) => put(ctx, input, false));
    host.actions.handle("replace", (ctx, input) => put(ctx, input, true));
    host.actions.handle("remove", (ctx, input) => remove(ctx, input));
    host.actions.handle("about", async (ctx) => done({ kind: "folder", everyHint: 30, note: await folderOf(ctx) }));
    // Asks the user for a folder (the host's dialog); the page then offers it.
    host.actions.handle("choose", async (ctx) => {
      await ctx.host.files.addRoot();
      return { summary: { message: tr(ctx, "summary.choose") } };
    });
    // Stage 6 §6.3: the mailbox kind, kept by the same actions; its own page.
    host.pages.handle("mailbox", { render: renderMailbox });
    host.pages.handle("box", {
      async render(ctx) {
        const ro = ctx.run ? { readOnly: true } : {};
        let roots = [];
        try {
          roots = (await ctx.host.files.roots()) || [];
        } catch (_) {
          roots = [];
        }
        const paths = roots.map((r) => (typeof r === "string" ? r : r.path)).filter(Boolean);
        const view = [];
        if (paths.length === 0) view.push({ type: "text", id: "none", text: tr(ctx, "text.noFolder") });
        view.push({
          type: "form",
          id: "main",
          layout: "stack",
          fields: [
            { name: "folder", label: ctx.t("field.folder"), kind: "enum", bind: "body.folder", options: paths.map((p) => ({ value: p, label: p })), ...ro },
            { name: "auto", label: ctx.t("field.auto"), kind: "boolean", bind: "body.auto", ...ro },
            { name: "every", label: ctx.t("field.every"), kind: "number", bind: "body.every", ...ro },
            { name: "blobs", label: ctx.t("field.blobs"), kind: "enum", bind: "body.blobs", options: [{ value: "always", label: ctx.t("blobs.always") }, { value: "used", label: ctx.t("blobs.used") }], ...ro },
            { name: "plugins", label: ctx.t("field.plugins"), kind: "boolean", bind: "body.plugins", ...ro },
            { name: "awayDays", label: ctx.t("field.awayDays"), kind: "number", bind: "body.awayDays", ...ro },
          ],
        });
        view.push({ type: "text", id: "hint", text: tr(ctx, "text.hint") });
        return { view };
      },
    });
  },
};
