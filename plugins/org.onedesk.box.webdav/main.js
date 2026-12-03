// Web address sync box (stage 5 §7.4, 同-32): a WebDAV folder (a NAS, a cloud drive that speaks WebDAV, one's own
// server). It implements `onedesk.store/1`. Listing is PROPFIND, one level at a time (many servers refuse
// `Depth: infinity`); contents move with `host.transfer` (they never enter the sandbox); a new file is a PUT with
// `If-None-Match: *`, so a file that is there already is never written over (412: `written: false`).
// The sign-in is a secret field: the whole `Authorization` header, put in by the host as `{{secret:name}}`.

import { renderMailbox } from "./mailbox.js";

export function tr(ctx, key, vars) {
  const label = ctx.t(key);
  let text = typeof label === "string" ? label : label[ctx.locale] || label["en-US"] || key;
  for (const k of Object.keys(vars || {})) text = text.split(`{${k}}`).join(String(vars[k]));
  return text;
}

const LOCAL = /^http:\/\/(127\.0\.0\.1|localhost|\[::1\])(:\d+)?\//i;

// The folder's address, ending in `/`.
export function baseOf(body) {
  let url = String((body && body.url) || "").trim();
  if (!url) throw new Error("noUrl");
  if (!url.endsWith("/")) url += "/";
  if (!/^https:\/\//i.test(url) && !LOCAL.test(url)) throw new Error("badUrl");
  return url;
}

export function headersOf(body) {
  const ref = body && body.secret;
  const name = ref && typeof ref.secret === "string" ? ref.secret : "";
  if (!name) return {};
  const header = (body && typeof body.authHeader === "string" && body.authHeader.trim()) || "Authorization";
  return { [header]: `{{secret:${name}}}` };
}

// Only plain relative names: nothing that climbs out of the folder.
export function safeName(name) {
  const n = String(name || "");
  if (!n || n.startsWith("/") || n.includes("\\") || n.split("/").some((p) => p === "" || p === "." || p === "..")) throw new Error("badName");
  return n;
}

const enc = (path) => path.split("/").map(encodeURIComponent).join("/");

// The path of an address (the sandbox has no URL class): `https://h:1/a/b?c` → `/a/b`.
export function pathOf(url) {
  const m = /^[a-z]+:\/\/[^/]+(\/[^?#]*)?/i.exec(String(url));
  return (m && m[1]) || "/";
}

// The entries of a PROPFIND answer: (href, is a folder).
export function parseMultistatus(xml) {
  const out = [];
  const responses = String(xml || "").split(/<(?:[A-Za-z0-9]+:)?response[\s>]/i).slice(1);
  for (const r of responses) {
    const m = /<(?:[A-Za-z0-9]+:)?href>([^<]*)<\//i.exec(r);
    if (!m) continue;
    const dir = /<(?:[A-Za-z0-9]+:)?collection\s*\/?>/i.test(r);
    out.push({ href: m[1].trim(), dir });
  }
  return out;
}

function done(data) {
  return { output: { type: "none" }, data };
}

function fail(ctx, status) {
  throw new Error(tr(ctx, "error.server", { status }));
}

async function propfind(ctx, url, headers) {
  const res = await ctx.host.network.request({ method: "PROPFIND", url, headers: { ...headers, Depth: "1", "Content-Type": "application/xml" }, body: '<?xml version="1.0"?><propfind xmlns="DAV:"><prop><resourcetype/></prop></propfind>', timeoutMs: 30000 });
  if (res.status === 404) return null;
  if (res.status !== 207) fail(ctx, res.status);
  return parseMultistatus(res.body);
}

// Every file under `rel` (relative to the box), recursively.
async function walk(ctx, base, headers, rel, out) {
  const entries = await propfind(ctx, base + enc(rel), headers);
  if (!entries) return;
  const basePath = pathOf(base);
  for (const e of entries) {
    let path = decodeURIComponent(e.href.replace(/^https?:\/\/[^/]+/i, ""));
    if (!path.startsWith(basePath)) continue;
    path = path.slice(basePath.length).replace(/\/$/, "");
    if (path === rel.replace(/\/$/, "") || path === "") continue;
    const last = path.split("/").pop();
    if (last.startsWith(".tmp-")) continue;
    if (e.dir) await walk(ctx, base, headers, `${path}/`, out);
    else out.push(path);
  }
}

export async function list(ctx, input) {
  const base = baseOf(ctx.resource.body);
  const prefix = String((input && input.prefix) || "");
  const dir = prefix.includes("/") ? prefix.slice(0, prefix.lastIndexOf("/") + 1) : "";
  const out = [];
  await walk(ctx, base, headersOf(ctx.resource.body), dir, out);
  return done({ names: out.filter((n) => n.startsWith(prefix)).sort() });
}

export async function read(ctx, input) {
  const base = baseOf(ctx.resource.body);
  const res = await ctx.host.transfer.download({ url: base + enc(safeName(input.name)), to: input.to, headers: headersOf(ctx.resource.body), overwrite: true });
  if (res.status === 404) return done({ found: false });
  if (res.status < 200 || res.status > 299) fail(ctx, res.status);
  return done({ found: true });
}

// The folders above a file, made one by one (405: there already).
async function folders(ctx, base, headers, name) {
  const parts = name.split("/").slice(0, -1);
  let path = "";
  for (const p of parts) {
    path += `${p}/`;
    const res = await ctx.host.network.request({ method: "MKCOL", url: base + enc(path), headers, timeoutMs: 30000 });
    if (![201, 405, 301].includes(res.status) && !(res.status >= 200 && res.status < 300)) fail(ctx, res.status);
  }
}

async function put(ctx, input, replace) {
  const base = baseOf(ctx.resource.body);
  const name = safeName(input.name);
  const headers = headersOf(ctx.resource.body);
  await folders(ctx, base, headers, name);
  const res = await ctx.host.transfer.upload({ url: base + enc(name), from: input.from, method: "PUT", headers: replace ? headers : { ...headers, "If-None-Match": "*" } });
  if (!replace && res.status === 412) return done({ written: false });
  if (res.status < 200 || res.status > 299) fail(ctx, res.status);
  return done({ written: true });
}

export async function remove(ctx, input) {
  const base = baseOf(ctx.resource.body);
  const res = await ctx.host.network.request({ method: "DELETE", url: base + enc(safeName(input.name)), headers: headersOf(ctx.resource.body), timeoutMs: 30000 });
  if (res.status !== 404 && (res.status < 200 || res.status > 299)) fail(ctx, res.status);
  return done({});
}

export default {
  activate(host) {
    host.actions.handle("list", (ctx, input) => list(ctx, input));
    host.actions.handle("read", (ctx, input) => read(ctx, input));
    host.actions.handle("write", (ctx, input) => put(ctx, input, false));
    host.actions.handle("replace", (ctx, input) => put(ctx, input, true));
    host.actions.handle("remove", (ctx, input) => remove(ctx, input));
    host.actions.handle("about", (ctx) => done({ kind: "webdav", everyHint: 120, note: baseOf(ctx.resource.body) }));
    // Stage 6 §6.3: the mailbox kind, kept by the same actions; its own page.
    host.pages.handle("mailbox", { render: renderMailbox });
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
                { name: "url", label: tr(ctx, "field.url"), kind: "text", bind: "body.url", placeholder: "https://nas.example.com/dav/OneDesk/", ...ro },
                { name: "secret", label: tr(ctx, "field.secret"), kind: "secret", bind: "body.secret", ...ro },
                { name: "auto", label: tr(ctx, "field.auto"), kind: "boolean", bind: "body.auto", ...ro },
                { name: "every", label: tr(ctx, "field.every"), kind: "number", bind: "body.every", ...ro },
                { name: "awayDays", label: tr(ctx, "field.awayDays"), kind: "number", bind: "body.awayDays", ...ro },
              ],
            },
            { type: "text", id: "hint", text: tr(ctx, "text.hint") },
          ],
        };
      },
    });
  },
};
