// The market (市场, stage 3 §0.5, §7.4): everything the user can get, in one place — the official release place (its
// address comes with OneDesk), the places the workspace subscribes to (their last check), and the plugin packages in
// folders the user authorized (插-30). Plugins, books and starters; the buttons are the subscription page's.

import { check } from "./place.js";
import { get, presentRoots, rowsOf, withdrawnLines } from "./items.js";
import { loadLocal } from "./local.js";
import { stateOf as subState } from "./subscription.js";
import { MAX_NAME, answer, clean, newerApp, request, tr } from "./shared.js";

export const PICK = "view.pick";
const OFFICIAL = "official";
const MAX_SUBSCRIPTIONS = 50;

/** The official place: its address and publisher come with OneDesk; what was found is kept in storage. */
export async function officialState(ctx) {
  let o = {};
  try {
    o = (await ctx.host.listing.official()) || {};
  } catch {
    o = {};
  }
  if (!o.url) return null;
  let kept = {};
  try {
    kept = JSON.parse((await ctx.host.storage.get(OFFICIAL)) || "{}") || {};
  } catch {
    kept = {};
  }
  return { files: {}, ...kept, address: o.url, root: o.root || "", name: kept.name || "OneDesk", appVersion: o.appVersion || "" };
}

async function subscriptions(ctx) {
  let list = [];
  try {
    list = await ctx.host.resources.list({ kind: "subscription" });
  } catch {
    return [];
  }
  return (Array.isArray(list) ? list : [])
    .filter((r) => r && !r.deleted)
    .slice(0, MAX_SUBSCRIPTIONS)
    .map((res) => ({ id: res.id, label: clean(res.name, MAX_NAME), state: subState(res) }));
}

export async function renderMarket(ctx) {
  const head = { title: tr(ctx, "tree.market"), icon: "store" };
  const view = [];
  const installed = await ctx.host.plugins.list();
  const rows = [];
  const official = await officialState(ctx);
  const subs = await subscriptions(ctx);
  const here = await presentRoots(ctx, [official && official.list, ...subs.map((x) => x.state.list)].filter(Boolean));
  if (official) {
    const app = newerApp(official.list, official.appVersion);
    if (app) view.push({ type: "text", id: "app", text: tr(ctx, "app.newer", { version: clean(app.version, MAX_NAME), page: clean(app.page || "", 300) }) });
    if (official.error) view.push({ type: "text", id: "officialError", text: tr(ctx, "market.officialError", { reason: official.error }), tone: "danger" });
    rows.push(...rowsOf(ctx, official, installed, OFFICIAL, tr(ctx, "market.official"), here));
    const w = withdrawnLines(ctx, official);
    if (w.length) view.push({ type: "text", id: "officialWithdrawn", text: w.join("\n\n"), tone: "muted" });
  }
  for (const s of subs) {
    if (s.state.root && s.state.list) rows.push(...rowsOf(ctx, s.state, installed, `s:${s.id}`, s.label, here));
  }
  const local = await loadLocal(ctx);
  // A package in an authorized folder says which file or folder it is; one that cannot be installed says why.
  for (const r of local.rows) {
    const where = `${tr(ctx, "market.local")} · ${clean(String(r.folder).split("/").filter(Boolean).slice(-2).join("/"), MAX_NAME)}`;
    const status = !r.installable && !r.version && r.description ? `${r.status} · ${r.description}` : r.status;
    rows.push({ key: `local|${r.folder}`, cells: [r.name, tr(ctx, "type.plugin"), r.version, where, status] });
  }
  if (rows.length === 0) {
    view.push({ type: "text", id: "empty", text: tr(ctx, "market.empty"), tone: "muted" });
    view.push({ type: "text", id: "hint", text: tr(ctx, "market.hint"), tone: "muted" });
  } else {
    view.push({
      type: "table",
      id: "items",
      columns: [
        { key: "name", label: tr(ctx, "col.name") },
        { key: "type", label: tr(ctx, "col.type") },
        { key: "version", label: tr(ctx, "col.version") },
        { key: "from", label: tr(ctx, "col.from") },
        { key: "status", label: tr(ctx, "col.status") },
      ],
      rows: rows.map((r) => r.cells),
      rowKeys: rows.map((r) => r.key),
      selectParam: PICK,
    });
  }
  return { ...head, view };
}

export async function marketEvent(ctx, event) {
  if (event === "refresh") {
    await loadLocal(ctx, true);
    return { message: tr(ctx, "message.refreshed") };
  }
  if (event !== "get") throw new Error(`unknown event ${event}`);
  const key = ctx.params && typeof ctx.params[PICK] === "string" ? ctx.params[PICK] : "";
  if (!key) return { message: tr(ctx, "message.nothing") };
  const bar = key.indexOf("|");
  const from = key.slice(0, bar);
  const rest = key.slice(bar + 1);
  if (from === "local") {
    const row = (await loadLocal(ctx)).rows.find((r) => r.folder === rest);
    if (row && !row.installable) return { message: tr(ctx, "message.notInstallable", { name: row.name, status: row.status }) };
    return answer(await request(ctx, { type: "plugin" }, rest), PICK);
  }
  if (from === OFFICIAL) return answer(await get(ctx, await officialState(ctx), rest), PICK);
  if (from.startsWith("s:")) {
    const res = await ctx.host.resources.get(from.slice(2));
    return answer(await get(ctx, subState(res), rest), PICK);
  }
  return { message: tr(ctx, "message.nothing") };
}

/** The market's "check" run: the official place and every subscription the user has confirmed. */
export async function checkAllAction(ctx) {
  const lines = [];
  const official = await officialState(ctx);
  if (official) {
    const next = await check(ctx, official, OFFICIAL);
    // The official publisher is known from OneDesk itself: nothing to confirm (a key change still needs one, below).
    const stored = { ...next, pending: next.pending && next.pending.relation === "first" ? null : next.pending };
    await ctx.host.storage.set(OFFICIAL, JSON.stringify({ name: stored.name, serial: stored.serial, listSha: stored.listSha, checkedAt: stored.checkedAt, list: stored.list, error: stored.error || (stored.pending ? "officialRotated" : ""), files: stored.files }));
    lines.push(`${tr(ctx, "market.official")}: ${next.error ? tr(ctx, "error.other", { reason: next.error }) : tr(ctx, "market.checked")}`);
  }
  for (const s of await subscriptions(ctx)) {
    if (!s.state.root) continue;
    const next = await check(ctx, s.state, s.id);
    const changes = {};
    for (const k of ["root", "name", "serial", "listSha", "checkedAt", "list", "pending", "error", "files"]) changes[`body.${k}`] = next[k] === undefined ? null : next[k];
    await ctx.host.resources.update(s.id, changes);
    lines.push(`${s.label}: ${next.error ? tr(ctx, "error.other", { reason: next.error }) : tr(ctx, "market.checked")}`);
  }
  return { output: { type: "text", text: lines.length ? lines.join("\n") : tr(ctx, "market.nothingToCheck") } };
}
