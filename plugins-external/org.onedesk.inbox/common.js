// Shared by the letters plugin's roles: names, words, the interface, where files go.

export const PLUGIN = "org.onedesk.inbox";
export const IFACE = "onedesk.letter/1";
export const full = (k) => `${PLUGIN}:${k}`;
export const NONE = { type: "none" };
export const str = (v) => (typeof v === "string" ? v : v === null || v === undefined ? "" : String(v));

/** A plugin text as a string in the context's language, `{name}` filled from `vars`. */
export function say(ctx, key, vars) {
  const label = ctx.t(key);
  let text = typeof label === "string" ? label : (label && (label[ctx.locale] || label["en-US"])) || key;
  for (const k of Object.keys(vars || {})) text = text.split(`{${k}}`).join(String(vars[k]));
  return text;
}

/**
 * 8-0 §8.3 (D867, D880): after sending, which computers got the old lock (`weak`) and which were left out (`skipped`),
 * from the result of `letters.write`; empty when every copy went in the new one.
 */
export function sealedNotes(ctx, w) {
  const list = (ds) => (Array.isArray(ds) ? ds : []).map((d) => say(ctx, "sealed.device", { device: str(d && d.deviceName), person: str(d && d.personName) })).join(say(ctx, "list.sep"));
  const out = [];
  if (w && Array.isArray(w.weak) && w.weak.length) out.push(say(ctx, "sealed.weak", { devices: list(w.weak) }));
  if (w && Array.isArray(w.skipped) && w.skipped.length) out.push(say(ctx, "sealed.skipped", { devices: list(w.skipped) }));
  return out;
}

/** The body as the person sees it now: what is typed and not saved over what is saved. */
export function bodyNow(ctx) {
  const b = Object.assign({}, (ctx.resource && ctx.resource.body) || {});
  if (ctx.draft) for (const [k, v] of Object.entries(ctx.draft)) if (k.startsWith("body.")) b[k.slice(5)] = v;
  return b;
}

/** Who signed, in words (`known`: self, checked, unchecked, unknown). */
export function whoText(ctx, who) {
  if (!who) return say(ctx, "who.nobody");
  // Stage 6.5 §9.3: an anonymous answer — nobody's name; with a ballot, the first four of its mark.
  if (who.anonymous || who.known === "anonymous") return who.ballot ? say(ctx, "who.anonymousBallot", { ballot: str(who.ballot) }) : say(ctx, "who.anonymous");
  return say(ctx, `who.${who.known || "unknown"}`, { name: who.name || "", fingerprint: who.fingerprint || "" });
}

/** A day as `YYYY-MM-DD`. */
export function day(ms) {
  const d = new Date(Number(ms) || 0);
  const p = (n) => String(n).padStart(2, "0");
  return `${d.getFullYear()}-${p(d.getMonth() + 1)}-${p(d.getDate())}`;
}

/** Past its due day (and not answered). */
export const overdue = (due, at) => !!due && str(due) < day(at);

/** What a page's role offers: `[{ task, label }]` (none when it implements nothing). */
export async function tasksOf(ctx, page) {
  try {
    const r = await ctx.host.interfaces.call(IFACE, "tasks", {}, { resource: page });
    return r && r.data && Array.isArray(r.data.tasks) ? r.data.tasks.filter((t) => t && typeof t.task === "string") : [];
  } catch {
    return [];
  }
}

/** Whether what was asked of a page is done: `{ state, summary }`. */
export async function todoOf(ctx, page, task) {
  try {
    const r = await ctx.host.interfaces.call(IFACE, "todo", { task }, { resource: page });
    return r && r.data && typeof r.data.state === "string" ? r.data : { state: "todo", summary: "" };
  } catch {
    return { state: "todo", summary: "" };
  }
}

/** What goes back for a page: `{ data, summary }`, or null when there is nothing (yet). */
export async function replyOf(ctx, page, task) {
  try {
    const r = await ctx.host.interfaces.call(IFACE, "reply", { task }, { resource: page });
    return r && r.data && r.data.data !== undefined ? r.data : null;
  } catch {
    return null;
  }
}

/** The folder letters are written to: the first one granted (asked for when there is none). */
export async function folderOf(ctx) {
  const roots = await ctx.host.files.roots();
  if (roots && roots.length > 0) return roots[0].path;
  try {
    await ctx.host.files.addRoot();
  } catch {
    // The dialog could not be shown: the message says what to do.
  }
  return null;
}

/** The mailboxes set up in this workspace (stage 6 §6.3): `[{ id, name }]`; none on hosts without them. */
export async function mailboxesOf(ctx) {
  try {
    const m = await ctx.host.letters.mailboxes();
    return Array.isArray(m) ? m : [];
  } catch {
    return [];
  }
}

/** The mailbox a letter goes through: the one chosen, else the first; `null` = written as a file ("file", or none set up). */
export function mailboxFor(via, boxes) {
  if (via === "file") return null;
  return boxes.find((b) => b.id === via) || boxes[0] || null;
}

/** Stage 6.5 §6.4 (D714): the release plugin's interface — its listings, and making a list again. */
export const RELEASE = "onedesk.release/1";
export const LISTING = "listing:";

/** This workspace's release places (`[{ id, name, folder }]`); none without the release plugin. */
export async function listingsOf(ctx) {
  try {
    const r = await ctx.host.interfaces.call(RELEASE, "listings", {});
    const l = r && r.data && r.data.listings;
    return Array.isArray(l) ? l.filter((x) => x && typeof x.id === "string" && typeof x.folder === "string" && x.folder) : [];
  } catch {
    return [];
  }
}

/** The release place a letter goes into (`via` is `listing:<id>`), or null. */
export function listingFor(via, listings) {
  const v = str(via);
  if (!v.startsWith(LISTING)) return null;
  return (listings || []).find((l) => l.id === v.slice(LISTING.length)) || null;
}

/**
 * "Send through": each mailbox, or a file to hand over; absent while there is nothing to choose. Stage 6.5 §6.4: a
 * letter to anyone with a call slip may also go into one of the release places (`listings`).
 */
export function viaField(ctx, boxes, bind, listings) {
  const places = Array.isArray(listings) ? listings : [];
  if (boxes.length === 0 && places.length === 0) return null;
  const options = boxes.map((b) => ({ value: b.id, label: say(ctx, "via.mailbox", { name: str(b.name) }) }));
  for (const l of places) options.push({ value: `${LISTING}${l.id}`, label: say(ctx, "via.listing", { name: str(l.name) }) });
  options.push({ value: "file", label: say(ctx, "via.file") });
  return { name: "via", label: say(ctx, "field.via"), kind: "enum", bind, options };
}

const BAD_NAME = /[\\/:*?"<>|\u0000-\u001f]/g;
export const safeName = (n) => str(n).replace(BAD_NAME, "-").trim() || "letter";

/** A file name in `folder` nothing has yet. */
export async function freePath(ctx, folder, name, ext) {
  for (let i = 1; i <= 1000; i++) {
    const p = `${folder}/${name}${i === 1 ? "" : ` ${i}`}${ext}`;
    try {
      await ctx.host.files.stat(p);
    } catch {
      return p;
    }
  }
  throw new Error("no free name");
}

export function failed(ctx, key, vars) {
  const text = say(ctx, key, vars);
  return { output: { type: "text", text }, failed: { message: text } };
}
