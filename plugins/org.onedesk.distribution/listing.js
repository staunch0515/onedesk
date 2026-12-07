// The listing page (发行目录, stage 3 §1.1, §7.2): the publisher's register of what they offer in one folder. "Make the
// release list" has the kernel look at the folder and sign `releases.json` for what in it is signed in the chosen name.
// Things that are not books are published from here (stage 3 §0.1: their edition and printing are kept on their row,
// as a publisher's register keeps a leaflet's); books are published from their colophon and only listed here.

import { MAX_NAME, MAX_TEXT, clean, stamp, tr } from "./shared.js";

const MAX_ITEMS = 200;
const MAX_WITHDRAWN = 500;
const MAX_HISTORY = 50;
export const ADD = "newItem";
export const REASON = "reason";

function bodyOf(res) {
  return (res && res.body) || {};
}

function itemsOf(body) {
  return Array.isArray(body.items) ? body.items.filter((i) => i && typeof i.resource === "string") : [];
}

function withdrawnOf(body) {
  return Array.isArray(body.withdrawn) ? body.withdrawn.filter((w) => w && typeof w.file === "string") : [];
}

function lastOf(item) {
  const h = Array.isArray(item.history) ? item.history : [];
  return h.length ? h[h.length - 1] : null;
}

// "Myself" in the signer choice: a dropdown cannot choose an empty value; the kernel takes "" for the user's own name.
export const ME = "me";

/** A listing from 0.1.0: the empty signer ("myself") becomes `ME`; nothing else changes. */
export function migrateListing(body) {
  const b = body && typeof body === "object" ? body : {};
  return b.as ? b : { ...b, as: ME };
}

async function filesIn(ctx, folder) {
  if (!folder) return [];
  try {
    const page = await ctx.host.files.list(folder, { limit: 500 });
    return page.entries.filter((e) => !e.dir && !e.name.startsWith(".") && /\.(odpack|odplugin|odletter)$/i.test(e.name)).map((e) => e.name).sort();
  } catch {
    return [];
  }
}

async function nameOfResource(ctx, id) {
  try {
    const r = await ctx.host.resources.search({ ids: [id], limit: 1 });
    const hit = r && Array.isArray(r.items) ? r.items[0] : null;
    return hit ? clean(hit.name, MAX_NAME) : "";
  } catch {
    return "";
  }
}

export async function renderListing(ctx) {
  const res = ctx.resource;
  const b = bodyOf(res);
  const roots = await ctx.host.files.roots();
  let who = [];
  try {
    who = await ctx.host.listing.identities();
  } catch {
    who = [];
  }
  const view = [];
  if (roots.length === 0) view.push({ type: "text", id: "noFolder", text: tr(ctx, "listing.noFolder"), tone: "muted" });
  if (who.length === 0) view.push({ type: "text", id: "noIdentity", text: tr(ctx, "listing.noIdentity"), tone: "muted" });
  view.push({
    type: "form",
    id: "listing",
    layout: "stack",
    fields: [
      { name: "folder", label: ctx.t("field.folder"), kind: "enum", bind: "body.folder", options: roots.map((r) => ({ value: r.path, label: r.path })), hint: ctx.t("field.folder.hint") },
      { name: "title", label: ctx.t("field.title"), kind: "text", bind: "body.title" },
      { name: "description", label: ctx.t("field.description"), kind: "longtext", bind: "body.description" },
      { name: "as", label: ctx.t("field.as"), kind: "enum", bind: "body.as", options: who.map((w) => ({ value: w.kind === "person" ? ME : w.root, label: w.kind === "person" ? tr(ctx, "as.me", { name: clean(w.name, MAX_NAME) }) : clean(w.name, MAX_NAME) })) },
      { name: "appVersion", label: ctx.t("field.appVersion"), kind: "text", bind: "body.appVersion", hint: ctx.t("field.appVersion.hint") },
      { name: "appPage", label: ctx.t("field.appPage"), kind: "text", bind: "body.appPage" },
      { name: ADD, label: ctx.t("field.newItem"), kind: "ref", param: true, hint: ctx.t("field.newItem.hint") },
      { name: REASON, label: ctx.t("field.reason"), kind: "text", param: true, hint: ctx.t("field.reason.hint") },
    ],
  });
  if (b.result && typeof b.result === "object") {
    const r = b.result;
    const lines = [tr(ctx, "listing.made", { serial: r.serial, items: r.items, at: stamp(r.at) })];
    for (const s of Array.isArray(r.skipped) ? r.skipped : []) lines.push(tr(ctx, "listing.skipped", { file: clean(s.file, MAX_NAME), reason: tr(ctx, `skip.${s.reason}`) }));
    view.push({ type: "text", id: "result", text: lines.join("\n\n") });
  }
  // What is in the folder (the kernel decides what goes into the list when it is made).
  const files = await filesIn(ctx, b.folder);
  const gone = new Set(withdrawnOf(b).map((w) => w.file));
  const packs = files.filter((f) => !/\.odletter$/i.test(f));
  if (packs.length) {
    view.push({ type: "text", id: "filesTitle", text: `### ${tr(ctx, "listing.files")}`, format: "markdown" });
    view.push({
      type: "table",
      id: "files",
      columns: [{ key: "file", label: tr(ctx, "col.file") }, { key: "state", label: tr(ctx, "col.status") }],
      rows: packs.map((f) => [clean(f, MAX_NAME), gone.has(f) ? tr(ctx, "listing.withdrawn") : tr(ctx, "listing.offered")]),
      rowKeys: packs,
      rowActions: [{ id: "withdraw", label: ctx.t("action.withdraw"), icon: "undo-2" }],
    });
  }
  view.push(...(await callsTable(ctx, b, files, gone)));
  const items = itemsOf(b);
  if (items.length) {
    view.push({ type: "text", id: "itemsTitle", text: `### ${tr(ctx, "listing.alone")}`, format: "markdown" });
    const rows = [];
    for (const it of items) {
      const last = lastOf(it);
      rows.push([
        (await nameOfResource(ctx, it.resource)) || it.resource,
        last ? tr(ctx, "edition", { edition: last.edition, printing: last.printing }) : tr(ctx, "listing.never"),
        tr(ctx, it.starter ? "type.starter" : "type.copy"),
      ]);
    }
    view.push({
      type: "table",
      id: "items",
      columns: [{ key: "name", label: tr(ctx, "col.name") }, { key: "edition", label: tr(ctx, "col.version") }, { key: "as", label: tr(ctx, "col.type") }],
      rows,
      rowKeys: items.map((i) => i.resource),
      rowActions: [
        { id: "publish", label: ctx.t("action.publishNew"), icon: "book-up" },
        { id: "reprint", label: ctx.t("action.reprint"), icon: "printer" },
        { id: "starter", label: ctx.t("action.toggleStarter"), icon: "notebook-pen" },
        { id: "drop", label: ctx.t("action.dropItem"), icon: "x" },
      ],
    });
  }
  const w = withdrawnOf(b);
  if (w.length) {
    view.push({ type: "text", id: "wTitle", text: `### ${tr(ctx, "withdrawn.title")}`, format: "markdown" });
    view.push({
      type: "table",
      id: "withdrawn",
      columns: [{ key: "file", label: tr(ctx, "col.file") }, { key: "reason", label: tr(ctx, "col.reason") }, { key: "at", label: tr(ctx, "col.at") }],
      rows: w.map((x) => [clean(x.file, MAX_NAME), clean(x.reason, MAX_TEXT), stamp(x.at)]),
      rowKeys: w.map((x) => x.file),
      rowActions: [{ id: "restore", label: ctx.t("action.restore"), icon: "rotate-ccw" }],
    });
  }
  return { view };
}

/** A file name from a resource's name, an edition and a printing: no folders, nothing hidden. */
export function fileName(name, edition, printing) {
  const base = String(name || "item").replace(/[\/\\:\u0000-\u001f]/g, "-").replace(/^\.+/, "").trim().slice(0, 80) || "item";
  return `${base}-${edition}.${printing}.odpack`;
}

async function freeFile(ctx, folder, name) {
  let n = name;
  for (let i = 2; i < 100; i++) {
    try {
      await ctx.host.files.stat(`${folder}/${n}`);
      n = name.replace(/\.odpack$/, ` (${i}).odpack`);
    } catch {
      return n;
    }
  }
  return n;
}

async function printItem(ctx, b, it, op) {
  const folder = b.folder;
  if (!folder) return { message: tr(ctx, "listing.chooseFolder") };
  const last = lastOf(it);
  const edition = op === "publish" ? (last ? last.edition + 1 : 1) : last ? last.edition : 0;
  if (edition < 1) return { message: tr(ctx, "listing.publishFirst") };
  const printing = op === "publish" ? 1 : last.printing + 1;
  const name = (await nameOfResource(ctx, it.resource)) || "item";
  const file = await freeFile(ctx, folder, fileName(name, edition, printing));
  const opts = { edition, printing, variant: "teacher", starter: !!it.starter, path: `${folder}/${file}` };
  try {
    await ctx.host.packages[op](it.resource, opts);
  } catch (e) {
    return { message: tr(ctx, "message.failed", { reason: (e && e.params && e.params.reason) || (e && e.code) || "" }) };
  }
  const history = [...(Array.isArray(it.history) ? it.history : []), { edition, printing, at: Date.now(), file }].slice(-MAX_HISTORY);
  return { item: { ...it, history }, message: tr(ctx, "listing.printed", { file }) };
}

export async function listingEvent(ctx, event) {
  const res = ctx.resource;
  const b = bodyOf(res);
  const items = itemsOf(b);
  const save = (changes) => ctx.host.resources.update(res.id, changes);
  if (event === "add") {
    const id = ctx.params && typeof ctx.params[ADD] === "string" ? ctx.params[ADD] : "";
    if (!id) return { message: tr(ctx, "listing.pickFirst") };
    if (id === res.id) return { message: tr(ctx, "listing.notItself") };
    if (items.some((i) => i.resource === id)) return { message: tr(ctx, "listing.already") };
    if (items.length >= MAX_ITEMS) return { message: tr(ctx, "listing.full") };
    await save({ "body.items": [...items, { resource: id, starter: false, history: [] }] });
    return { params: { [ADD]: "" }, message: tr(ctx, "listing.added") };
  }
  if (["publish", "reprint", "starter", "drop"].includes(event)) {
    const it = items.find((i) => i.resource === ctx.row);
    if (!it) return { message: tr(ctx, "message.nothing") };
    if (event === "drop") {
      await save({ "body.items": items.filter((i) => i !== it) });
      return {};
    }
    if (event === "starter") {
      await save({ "body.items": items.map((i) => (i === it ? { ...i, starter: !i.starter } : i)) });
      return {};
    }
    const out = await printItem(ctx, b, it, event);
    if (out.item) await save({ "body.items": items.map((i) => (i === it ? out.item : i)) });
    return { message: out.message };
  }
  if (event === "withdraw") {
    const file = String(ctx.row || "");
    const reason = ctx.params && typeof ctx.params[REASON] === "string" ? ctx.params[REASON].trim() : "";
    if (!reason) return { message: tr(ctx, "listing.reasonFirst") };
    const w = withdrawnOf(b).filter((x) => x.file !== file);
    await save({ "body.withdrawn": [...w, { file, reason: reason.slice(0, 500), at: Date.now() }].slice(-MAX_WITHDRAWN) });
    return { params: { [REASON]: "" }, message: tr(ctx, "listing.withdrawnNow") };
  }
  if (event === "restore") {
    await save({ "body.withdrawn": withdrawnOf(b).filter((x) => x.file !== ctx.row) });
    return {};
  }
  throw new Error(`unknown event ${event}`);
}

/**
 * Stage 6.5 §6.4: the calls in the folder (letters to anyone asking for answers, `.odletter`), with what the last list
 * made of them — subject and date from the list, else just the file; withdrawn as any file is ("…" → withdraw).
 */
async function callsTable(ctx, b, files, gone) {
  const letters = files.filter((f) => /\.odletter$/i.test(f));
  if (letters.length === 0) return [];
  const listed = {};
  try {
    const r = await ctx.host.listing.read({ path: `${b.folder}/releases.json` });
    for (const i of (r && r.list && r.list.items) || []) if (i && i.type === "letter" && typeof i.file === "string") listed[i.file] = i;
  } catch {
    // no list yet: the files alone
  }
  return [
    { type: "text", id: "callsTitle", text: `### ${tr(ctx, "listing.calls")}`, format: "markdown" },
    {
      type: "table",
      id: "calls",
      columns: [{ key: "subject", label: tr(ctx, "col.subject") }, { key: "due", label: tr(ctx, "col.due") }, { key: "state", label: tr(ctx, "col.status") }],
      rows: letters.map((f) => {
        const i = listed[f];
        const state = gone.has(f) ? tr(ctx, "listing.withdrawn") : i ? tr(ctx, "listing.offered") : tr(ctx, "listing.notListed");
        return [clean(i ? i.subject : f, MAX_NAME), clean((i && i.due) || "", 40) || "—", state];
      }),
      rowKeys: letters,
      rowActions: [{ id: "withdraw", label: ctx.t("action.withdraw"), icon: "undo-2" }],
    },
  ];
}

/** Has the kernel make the list of a listing resource: `{ r }` or `{ reason }`; the result is kept on the resource. */
async function makeList(ctx, res) {
  const b = bodyOf(res);
  if (!b.folder) return { reason: "noFolder" };
  const app = typeof b.appVersion === "string" && b.appVersion.trim() ? { version: b.appVersion.trim(), platform: "macos", minOS: "11.3", ...(typeof b.appPage === "string" && b.appPage.trim() ? { page: b.appPage.trim() } : {}) } : undefined;
  let r;
  try {
    r = await ctx.host.listing.write({ folder: b.folder, title: clean(b.title || res.name, 200), description: clean(b.description || "", 4000), as: b.as && b.as !== ME ? b.as : "", withdrawn: withdrawnOf(b), serial: Number(b.serial) || 0, ...(app ? { app } : {}) });
  } catch (e) {
    return { reason: (e && e.params && e.params.reason) || (e && e.code) || "" };
  }
  await ctx.host.resources.update(res.id, { "body.serial": r.serial, "body.result": { serial: r.serial, items: r.items, skipped: r.skipped, at: Date.now() } });
  return { r };
}

/** The "make the release list" run. */
export async function generateAction(ctx) {
  const out = await makeList(ctx, ctx.resource);
  if (out.reason === "noFolder") return { output: { type: "text", text: tr(ctx, "listing.chooseFolder") }, failed: { message: tr(ctx, "listing.chooseFolder") } };
  if (!out.r) {
    const text = tr(ctx, "message.failed", { reason: out.reason });
    return { output: { type: "text", text }, failed: { message: text } };
  }
  return { output: { type: "text", text: tr(ctx, "listing.made", { serial: out.r.serial, items: out.r.items, at: stamp(Date.now()) }) } };
}

/**
 * `onedesk.release/1` → `listings` (stage 6.5 §6.4, D714): this workspace's listings that have a folder, for the inbox's
 * "send via my release place": `{ listings: [{ id, name, folder }] }`.
 */
export async function listingsAction(ctx) {
  const all = (await ctx.host.resources.list({ kind: "listing" })) || [];
  const listings = all.filter((r) => r && !r.deleted && bodyOf(r).folder).map((r) => ({ id: r.id, name: clean(bodyOf(r).title || r.name, MAX_NAME), folder: String(bodyOf(r).folder) }));
  return { output: { type: "none" }, data: { listings } };
}

/**
 * `onedesk.release/1` → `refresh` on a listing: the list made again (the inbox, right after it put a call in the
 * folder, in the same click). `{ serial, items, skipped }`, or `{ error }` when it could not be made.
 */
export async function refreshAction(ctx) {
  const out = await makeList(ctx, ctx.resource);
  if (!out.r) return { output: { type: "none" }, data: { error: out.reason || "failed" } };
  return { output: { type: "none" }, data: { serial: out.r.serial, items: out.r.items, skipped: out.r.skipped || [] } };
}
