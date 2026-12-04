// Git sync box (stage 5 §7.4, 同-1): a git repository as "a place that keeps files". It implements `onedesk.store/1`
// with a clone in this plugin's own folder (`repo/<box id>`): listing pulls first; a new file is added, committed and
// pushed (when another computer pushed first, pulled with rebase and pushed again — never two writers of one file,
// so there is nothing to merge); contents move with the host's file copy, never through the sandbox. Signing in to the
// repository is git's own (keys, a credential helper). Desktop and host only (it runs the system's git).

import { renderMailbox } from "./mailbox.js";
import { renderMirror, writeMirror } from "./mirror.js";

const GIT = ["-c", "user.name=OneDesk", "-c", "user.email=onedesk@localhost", "-c", "commit.gpgsign=false"];
const TRIES = 3;

export function tr(ctx, key, vars) {
  const label = ctx.t(key);
  let text = typeof label === "string" ? label : label[ctx.locale] || label["en-US"] || key;
  for (const k of Object.keys(vars || {})) text = text.split(`{${k}}`).join(String(vars[k]));
  return text;
}

export function safeName(name) {
  const n = String(name || "");
  if (!n || n.startsWith("/") || n.startsWith(".git") || n.includes("\\") || n.split("/").some((p) => p === "" || p === "." || p === "..")) throw new Error("badName");
  return n;
}

export function cloneDir(resource) {
  const id = String((resource && resource.id) || "joining").replace(/[^A-Za-z0-9_-]/g, "");
  return `repo/${id}`;
}

function done(data) {
  return { output: { type: "none" }, data };
}

async function git(ctx, args, cwd) {
  const res = await ctx.host.process.run({ program: "git", args: [...GIT, ...args], cwd, timeoutMs: 120000 });
  return { ok: res.code === 0, out: String(res.stdout || ""), err: String(res.stderr || "") };
}

async function must(ctx, args, cwd) {
  const r = await git(ctx, args, cwd);
  if (!r.ok) throw new Error(tr(ctx, "error.git", { line: (r.err || r.out).split("\n")[0] }));
  return r;
}

async function exists(ctx, path) {
  try {
    await ctx.host.files.stat(path);
    return true;
  } catch (_) {
    return false;
  }
}

// The clone, made the first time; then brought up to date (an empty repository has nothing to pull).
async function ready(ctx) {
  const body = ctx.resource.body || {};
  const remote = String(body.remote || "").trim();
  if (!remote) throw new Error(tr(ctx, "error.noRemote"));
  const branch = String(body.branch || "main").trim() || "main";
  const dir = cloneDir(ctx.resource);
  if (!(await exists(ctx, `${dir}/.git`))) {
    await mkdirs(ctx, "repo");
    await must(ctx, ["clone", "--quiet", remote, dir]);
    await git(ctx, ["checkout", "--quiet", "-B", branch], dir);
  }
  return { dir, branch };
}

async function pull(ctx, dir, branch) {
  const has = await git(ctx, ["ls-remote", "--exit-code", "--heads", "origin", branch], dir);
  if (has.ok) await must(ctx, ["pull", "--quiet", "--rebase", "origin", branch], dir);
}

async function walk(ctx, root, rel, out) {
  let offset = 0;
  for (;;) {
    let page;
    try {
      page = await ctx.host.files.list(rel ? `${root}/${rel}` : root, { offset, limit: 500 });
    } catch (_) {
      return;
    }
    for (const e of page.entries || []) {
      if (!rel && e.name === ".git") continue;
      const name = rel ? `${rel}/${e.name}` : e.name;
      if (e.dir) await walk(ctx, root, name, out);
      else out.push(name);
    }
    if (page.next == null) return;
    offset = page.next;
  }
}

// Folders in this plugin's own folder, one level at a time (the host makes a folder whose parent is there).
async function mkdirs(ctx, path) {
  let at = "";
  for (const part of path.split("/")) {
    at = at ? `${at}/${part}` : part;
    if (!(await exists(ctx, at))) await ctx.host.files.mkdir(at);
  }
}

export async function list(ctx, input) {
  const { dir, branch } = await ready(ctx);
  await pull(ctx, dir, branch);
  const prefix = String((input && input.prefix) || "");
  const out = [];
  await walk(ctx, dir, "", out);
  return done({ names: out.filter((n) => n.startsWith(prefix)).sort() });
}

export async function read(ctx, input) {
  const { dir } = await ready(ctx);
  const path = `${dir}/${safeName(input.name)}`;
  if (!(await exists(ctx, path))) return done({ found: false });
  await ctx.host.files.copy(path, input.to, { conflict: "overwrite" });
  return done({ found: true });
}

// Commits and pushes; when the remote moved on, pulls (rebase) and pushes again.
async function publish(ctx, dir, branch, message) {
  await must(ctx, ["commit", "--quiet", "-m", message], dir);
  for (let i = 0; i < TRIES; i++) {
    const r = await git(ctx, ["push", "--quiet", "origin", `HEAD:${branch}`], dir);
    if (r.ok) return;
    await pull(ctx, dir, branch);
  }
  throw new Error(tr(ctx, "error.git", { line: "push" }));
}

async function put(ctx, input, replace) {
  const { dir, branch } = await ready(ctx);
  const name = safeName(input.name);
  const path = `${dir}/${name}`;
  if (!replace) {
    await pull(ctx, dir, branch);
    if (await exists(ctx, path)) return done({ written: false });
  }
  await mkdirs(ctx, path.slice(0, path.lastIndexOf("/")));
  await ctx.host.files.copy(input.from, path, { conflict: "overwrite" });
  await must(ctx, ["add", "--", name], dir);
  const changed = await git(ctx, ["diff", "--cached", "--quiet"], dir);
  if (changed.ok) return done({ written: true });
  await publish(ctx, dir, branch, `onedesk: ${name}`);
  return done({ written: true });
}

export async function remove(ctx, input) {
  const { dir, branch } = await ready(ctx);
  const name = safeName(input.name);
  if (!(await exists(ctx, `${dir}/${name}`))) return done({});
  await must(ctx, ["rm", "--quiet", "--", name], dir);
  await publish(ctx, dir, branch, `onedesk: remove ${name}`);
  return done({});
}

export default {
  activate(host) {
    host.actions.handle("list", (ctx, input) => list(ctx, input));
    host.actions.handle("read", (ctx, input) => read(ctx, input));
    host.actions.handle("write", (ctx, input) => put(ctx, input, false));
    host.actions.handle("replace", (ctx, input) => put(ctx, input, true));
    host.actions.handle("remove", (ctx, input) => remove(ctx, input));
    host.actions.handle("about", (ctx) => done({ kind: "git", everyHint: 300, note: String((ctx.resource.body || {}).remote || "") }));
    // Stage 6 §6.3: the mailbox kind, kept by the same actions; its own page.
    host.pages.handle("mailbox", { render: renderMailbox });
    // Stage 6 §12.4 (同-2): a readable mirror of a book, written out into a folder and recorded in git.
    host.pages.handle("mirror", { render: renderMirror });
    host.actions.handle("writeOut", writeMirror);
    host.pages.handle("box", {
      async render(ctx) {
        const ro = ctx.run ? { readOnly: true } : {};
        return {
          view: [
            {
              type: "form",
              id: "main",
              layout: "stack",
              fields: [
                { name: "remote", label: tr(ctx, "field.remote"), kind: "text", bind: "body.remote", placeholder: "git@example.com:me/onedesk-box.git", ...ro },
                { name: "branch", label: tr(ctx, "field.branch"), kind: "text", bind: "body.branch", ...ro },
                { name: "auto", label: tr(ctx, "field.auto"), kind: "boolean", bind: "body.auto", ...ro },
                { name: "every", label: tr(ctx, "field.every"), kind: "number", bind: "body.every", ...ro },
              ],
            },
            { type: "text", id: "hint", text: tr(ctx, "text.hint") },
          ],
        };
      },
    });
  },
};
