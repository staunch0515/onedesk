// Plugin packages in folders the user authorized (what the local plugin market did, 插-30: a folder is a release place
// without a list): unpacked folders and package files `<id>-<version>.odplugin` at the top of a folder (D461). Only
// display fields of manifests are read; permissions are listed by the framework's own confirmation dialog.

import { clean, statusOf, tr } from "./shared.js";

export const MAX_PACKAGES = 200;
export const MAX_PROBES = 400;
export const MAX_NAME = 80;
export const MAX_DESCRIPTION = 300;
const PAGE_SIZE = 200;
const MAX_LIST_PAGES = 20;

// A package file's name: `<id>-<version>.odplugin` (D456). The id may contain "-"; the version starts with a digit.
export const PACKAGE_FILE = /^([a-z0-9][a-z0-9._-]*?)-(\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?)\.odplugin$/i;

function isNotFound(err) {
  return !!err && err.code === "notFound";
}

// Visible entries of a folder, sorted by name: { dirs, files }.
async function listEntries(ctx, path) {
  const dirs = [];
  const files = [];
  let offset = 0;
  for (let i = 0; i < MAX_LIST_PAGES; i++) {
    const page = await ctx.host.files.list(path, { offset, limit: PAGE_SIZE });
    for (const e of page.entries) if (!e.hidden && !e.name.startsWith(".")) (e.dir ? dirs : files).push(e);
    if (page.next === undefined || page.next === null) break;
    offset = page.next;
  }
  const byName = (a, b) => (a.name < b.name ? -1 : a.name > b.name ? 1 : 0);
  return { dirs: dirs.sort(byName), files: files.sort(byName) };
}

async function listDirs(ctx, path) {
  return (await listEntries(ctx, path)).dirs;
}

// A package file found by name; what is inside is shown by the framework's confirmation dialog before anything is installed.
function filePackage(file) {
  const m = PACKAGE_FILE.exec(file.name);
  if (!m) return null;
  return { folder: file.path, label: clean(file.name, MAX_NAME), id: m[1], version: m[2], file: true };
}

// Reads `<dir>/manifest.json`. Returns { found: false } only when the file does not exist; other problems
// make the package "unavailable" with a reason.
// `expected` ({ id, version }) is given for packages found as `<id>/<version>`: the manifest must say the same.
async function readPackage(ctx, dir, expected) {
  const label = clean(dir.name, MAX_NAME);
  let file;
  try {
    file = await ctx.host.files.readText(`${dir.path}/manifest.json`);
  } catch (err) {
    if (isNotFound(err)) return { found: false };
    return { found: true, pkg: { folder: dir.path, label, unavailable: "reason.unreadable" } };
  }
  let m;
  try {
    m = JSON.parse(file.text);
  } catch (e) {
    return { found: true, pkg: { folder: dir.path, label, unavailable: "reason.invalidJson" } };
  }
  if (!m || typeof m !== "object" || typeof m.id !== "string" || typeof m.version !== "string" || !m.id || !m.version) {
    return { found: true, pkg: { folder: dir.path, label, unavailable: "reason.missingFields" } };
  }
  // Required fields besides id and version (the kernel's manifest has no defaults for them): a package without them cannot be installed.
  if (typeof m.apiVersion !== "string" || !m.apiVersion || typeof m.name !== "string" || !m.name || typeof m.icon !== "string" || !m.icon || typeof m.main !== "string" || !m.main) {
    return { found: true, pkg: { folder: dir.path, label, unavailable: "reason.incomplete" } };
  }
  if (expected && (m.id !== expected.id || m.version !== expected.version)) {
    return { found: true, pkg: { folder: dir.path, label, unavailable: "reason.mismatch" } };
  }
  return { found: true, pkg: { folder: dir.path, label, id: m.id, version: m.version, manifest: m } };
}

// Scans `<root>/*/manifest.json` and `<root>/*/*/manifest.json`. At most MAX_PACKAGES packages and MAX_PROBES
// directories looked at (all roots together); `truncated` says a limit was hit.
export async function scan(ctx, roots) {
  const packages = [];
  let probes = 0;
  let truncated = false;
  let capped = false;
  const probe = () => {
    if (probes >= MAX_PROBES) {
      truncated = true;
      return false;
    }
    probes++;
    return true;
  };
  const add = (pkg) => {
    if (packages.length >= MAX_PACKAGES) {
      capped = true;
      return false;
    }
    packages.push(pkg);
    return true;
  };
  outer: for (const root of roots) {
    let dirs;
    let files;
    try {
      ({ dirs, files } = await listEntries(ctx, root.path));
    } catch (err) {
      continue;
    }
    for (const f of files) {
      const pkg = filePackage(f);
      if (!pkg) continue;
      if (!probe()) break outer;
      if (!add(pkg)) break outer;
    }
    for (const d of dirs) {
      if (!probe()) break outer;
      const direct = await readPackage(ctx, d);
      if (direct.found) {
        if (!add(direct.pkg)) break outer;
        continue;
      }
      let inner;
      try {
        inner = await listDirs(ctx, d.path);
      } catch (err) {
        continue;
      }
      for (const v of inner) {
        if (!probe()) break outer;
        const res = await readPackage(ctx, v, { id: d.name, version: v.name });
        if (res.found && !add({ ...res.pkg, label: clean(`${d.name}/${v.name}`, MAX_NAME) })) break outer;
      }
    }
  }
  return { packages, truncated, capped };
}

// Display strings of a manifest: `name` / `description` are locale keys; the package's own locale files give the text.
// A key without a translation is never shown: the name falls back to the package id, the description stays empty.
async function describe(ctx, pkg) {
  const m = pkg.manifest;
  const out = { name: clean(pkg.id, MAX_NAME), description: "" };
  const locales = (m.contributes && m.contributes.locales) || {};
  const rel = locales[ctx.locale] || locales["en-US"];
  if (typeof rel !== "string" || rel.startsWith("/") || rel.split("/").includes("..")) return out;
  try {
    const file = await ctx.host.files.readText(`${pkg.folder}/${rel}`);
    const table = JSON.parse(file.text);
    const name = clean(table[m.name], MAX_NAME);
    const description = clean(table[m.description], MAX_DESCRIPTION);
    if (name) out.name = name;
    if (description) out.description = description;
  } catch (e) {
    // no translation: keep the fallbacks
  }
  return out;
}

function statusText(ctx, st) {
  if (st.kind === "installed") return tr(ctx, "status.installed", { version: st.version });
  if (st.kind === "update") return tr(ctx, "status.update", { version: st.version });
  return tr(ctx, "status.notInstalled");
}

// What the table needs of a scanned package, already cleaned (this is what is cached).
async function entryOf(ctx, pkg) {
  if (pkg.unavailable) return { folder: pkg.folder, name: pkg.label, description: "", unavailable: pkg.unavailable };
  if (pkg.file) return { folder: pkg.folder, id: clean(pkg.id, MAX_NAME), version: clean(pkg.version, MAX_NAME), name: clean(pkg.id, MAX_NAME), description: tr(ctx, "file.description", { file: pkg.label }) };
  const info = await describe(ctx, pkg);
  // Stage 1 (D-6): a package that runs programs on this computer is marked in the list (the manifest says so).
  const req = pkg.manifest.requires;
  const programs = !!(req && Array.isArray(req.programs) && req.programs.length > 0);
  return { folder: pkg.folder, id: clean(pkg.id, MAX_NAME), version: clean(pkg.version, MAX_NAME), name: info.name, description: info.description, programs };
}

// `scan2`: entries carry `programs` (0.1.1); older caches are scanned again.
const cacheKey = (ctx, root) => `scan2:${ctx.locale}:${root.path}`;

// The scan of each authorized folder is cached in storage; `rescan` forces a new one. The probe limit is shared by
// all folders, so a rescan always goes over all of them together.
async function scanAll(ctx, roots) {
  const { packages, truncated, capped } = await scan(ctx, roots);
  const byRoot = new Map(roots.map((r) => [r.path, []]));
  for (const pkg of packages) {
    const root = roots.find((r) => pkg.folder === r.path || pkg.folder.startsWith(r.path.endsWith("/") ? r.path : `${r.path}/`));
    if (root) byRoot.get(root.path).push(await entryOf(ctx, pkg));
  }
  for (const r of roots) {
    const entries = byRoot.get(r.path);
    try {
      await ctx.host.storage.set(cacheKey(ctx, r), JSON.stringify({ entries, truncated, capped }));
    } catch (e) {
      // not cached: the next render scans again
    }
  }
  return { entries: roots.flatMap((r) => byRoot.get(r.path)), truncated, capped };
}

async function cached(ctx, roots) {
  const entries = [];
  let truncated = false;
  let capped = false;
  for (const r of roots) {
    let raw = null;
    try {
      raw = await ctx.host.storage.get(cacheKey(ctx, r));
    } catch (e) {
      return null;
    }
    if (!raw) return null;
    try {
      const v = JSON.parse(raw);
      if (!Array.isArray(v.entries)) return null;
      entries.push(...v.entries);
      truncated = truncated || !!v.truncated;
      capped = capped || !!v.capped;
    } catch (e) {
      return null;
    }
  }
  return { entries, truncated, capped };
}

export async function loadLocal(ctx, rescan) {
  const roots = await ctx.host.files.roots();
  if (roots.length === 0) return { roots, truncated: false, capped: false, rows: [] };
  const installed = await ctx.host.plugins.list();
  const found = (!rescan && (await cached(ctx, roots))) || (await scanAll(ctx, roots));
  const rows = found.entries.map((e) => {
    if (e.unavailable) return { folder: e.folder, name: e.name, description: tr(ctx, e.unavailable), version: "", status: tr(ctx, "status.unavailable"), installable: false };
    const st = statusOf(e, installed);
    const status = e.programs ? `${statusText(ctx, st)} · ${tr(ctx, "badge.programs")}` : statusText(ctx, st);
    return { folder: e.folder, name: e.name, description: e.description, version: e.version, status, installable: st.kind !== "installed" };
  });
  return { roots, truncated: found.truncated, rows, capped: found.capped };
}

