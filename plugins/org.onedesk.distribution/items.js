// How the items of a release list are shown to a reader and fetched (stage 3 §1.2, §7.3, §7.4): one row each, with
// what it is, its version, what it needs and how it stands here; "Get" asks the framework to install or import the
// picked one — first the plugins a book needs that this computer lacks, each with its own confirmation (插-23).

import { fileOf } from "./place.js";
import { MAX_NAME, MAX_TEXT, clean, compareVersions, fileItems, nameOf, request, statusOf, tr } from "./shared.js";

/** The plugins a package item needs that are missing here or older here (书-18). */
export function missingFor(item, installed) {
  return (Array.isArray(item.requires) ? item.requires : []).filter((r) => {
    const e = installed.find((p) => p.id === r.id);
    const have = e && (e.active || (e.versions || [])[0]);
    return !have || compareVersions(have, r.version) < 0;
  });
}

function kindText(ctx, item) {
  if (item.type === "plugin") return tr(ctx, "type.plugin");
  return tr(ctx, item.type === "starter" ? "type.starter" : "type.copy");
}

function versionText(ctx, item) {
  if (item.type === "plugin") return clean(item.version, MAX_NAME);
  const v = tr(ctx, "edition", { edition: item.edition, printing: item.printing });
  return item.variant === "teacher" ? `${v} · ${tr(ctx, "variant.teacher")}` : v;
}

function statusText(ctx, state, item, installed, here) {
  if (!fileOf(state, item)) return tr(ctx, "status.notFetched");
  if (item.type === "plugin") {
    const st = statusOf(item, installed);
    const base = st.kind === "installed" ? tr(ctx, "status.installed", { version: st.version }) : st.kind === "update" ? tr(ctx, "status.update", { version: st.version }) : tr(ctx, "status.notInstalled");
    return item.programs ? `${base} · ${tr(ctx, "badge.programs")}` : base;
  }
  const missing = missingFor(item, installed);
  if (missing.length > 0) return tr(ctx, "status.needs", { plugins: missing.map((m) => `${m.id} ${m.version}`).join(", ") });
  // A copy already here: getting it again updates it when this printing is newer (the import says).
  if (item.type === "copy" && here && here.has(item.root)) return tr(ctx, "status.here");
  return tr(ctx, "status.ready");
}

/** Which of the roots of a list's copies are already in this workspace. */
export async function presentRoots(ctx, lists) {
  const ids = [...new Set(lists.flatMap((l) => fileItems(l).filter((i) => i.type === "copy").map((i) => i.root)).filter((r) => typeof r === "string"))].slice(0, 200);
  const out = new Set();
  if (ids.length === 0) return out;
  try {
    const r = await ctx.host.resources.search({ ids, limit: ids.length });
    for (const info of (r && r.items) || []) if (!info.deleted) out.add(info.id);
  } catch {
    // not known: shown as ready to get
  }
  return out;
}

/** Rows of one place's list: `{ key, cells }`; `prefix` tells the place (the key is `<prefix>|<file>`). */
export function rowsOf(ctx, state, installed, prefix, label, here) {
  return fileItems(state && state.list).map((item) => ({
    key: `${prefix}|${item.file}`,
    cells: [
      item.type === "plugin" ? nameOf(ctx, item) : clean(item.title, MAX_NAME),
      kindText(ctx, item),
      versionText(ctx, item),
      ...(label ? [label] : []),
      statusText(ctx, state, item, installed, here),
    ],
    changed: clean(item.changed || "", MAX_TEXT),
  }));
}

/** What a list withdrew, as lines (插-34): the reader's copies are not removed. */
export function withdrawnLines(ctx, state) {
  const w = (state && state.list && state.list.withdrawn) || [];
  return w.map((x) => tr(ctx, "withdrawn.line", { file: clean(x.file, MAX_NAME), reason: clean(x.reason, MAX_TEXT) || "—" }));
}

/**
 * "Get" for the item `file` of the place `state`: the plugins it needs first (from the same list), then the item.
 * Returns `{ message, done }` (see `request`).
 */
export async function get(ctx, state, file) {
  const items = fileItems(state && state.list);
  const item = items.find((i) => i.file === file);
  if (!item) return { message: tr(ctx, "message.nothing") };
  const path = fileOf(state, item);
  if (!path) return { message: tr(ctx, "message.notFetched") };
  if (item.type === "plugin") {
    const st = statusOf(item, await ctx.host.plugins.list());
    if (st.kind === "installed") return { message: tr(ctx, "message.notInstallable", { name: nameOf(ctx, item), status: tr(ctx, "status.installed", { version: st.version }) }) };
    return request(ctx, item, path);
  }
  // 插-23: the plugins a book needs, from the same place, each confirmed on its own; declining one still imports
  // (its pages say which plugin they need).
  for (const need of missingFor(item, await ctx.host.plugins.list())) {
    const offer = items.filter((i) => i.type === "plugin" && i.id === need.id && compareVersions(i.version, need.version) >= 0).sort((a, b) => compareVersions(b.version, a.version))[0];
    const p = offer && fileOf(state, offer);
    if (p) await request(ctx, offer, p);
  }
  return request(ctx, item, path);
}
