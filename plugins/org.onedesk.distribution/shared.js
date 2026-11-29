// Shared by the release pages (stage 3, docs/blueprint/stages/3-distribution.md): text, versions, untrusted strings,
// where downloaded files go, and how one item of a release list stands here.

export const PLUGIN = "org.onedesk.distribution";
export const LISTING = `${PLUGIN}:listing`;
export const SUBSCRIPTION = `${PLUGIN}:subscription`;
// Files fetched from the web: in this plugin's own folder, named by their SHA-256 (the list says what they must be).
export const DOWNLOADS = "dl";
export const MAX_NAME = 120;
export const MAX_TEXT = 600;

export function tr(ctx, key, vars) {
  const label = ctx.t(key);
  let text = typeof label === "string" ? label : label[ctx.locale] || label["en-US"] || key;
  for (const k of Object.keys(vars || {})) text = text.split(`{${k}}`).join(String(vars[k]));
  return text;
}

// Untrusted text (a list, a manifest, a file name): only strings, no control or bidi-control characters, cut to `max`.
const UNSAFE = /[\u0000-\u001f\u007f-\u009f؜‎‏‪-‮⁦-⁩]/g;
export function clean(value, max) {
  if (typeof value !== "string") return "";
  return Array.from(value.replace(UNSAFE, "").trim()).slice(0, max).join("");
}

// Numeric semver comparison of the x.y.z part; a pre-release sorts below its release. Returns -1, 0 or 1.
export function compareVersions(a, b) {
  const split = (v) => {
    const [core, pre] = String(v).split("+")[0].split("-", 2);
    return { nums: core.split(".").map((n) => Number(n) || 0), pre };
  };
  const x = split(a);
  const y = split(b);
  for (let i = 0; i < 3; i++) {
    const d = (x.nums[i] || 0) - (y.nums[i] || 0);
    if (d !== 0) return d < 0 ? -1 : 1;
  }
  if (x.pre === y.pre) return 0;
  if (x.pre === undefined) return 1;
  if (y.pre === undefined) return -1;
  return x.pre < y.pre ? -1 : 1;
}

// How a plugin package stands against `host.plugins.list()` entries ({ id, name, versions, active }).
export function statusOf(pkg, installed) {
  const entry = installed.find((p) => p.id === pkg.id);
  if (!entry || !entry.versions || entry.versions.length === 0) return { kind: "notInstalled" };
  if (entry.versions.includes(pkg.version)) return { kind: "installed", version: pkg.version };
  const newest = entry.versions.reduce((m, v) => (compareVersions(v, m) > 0 ? v : m), entry.versions[0]);
  if (compareVersions(pkg.version, newest) > 0) return { kind: "update", version: entry.active || newest };
  return { kind: "installed", version: entry.active || newest };
}

/** The plugin's name in the reader's language, from the list (`{ tag: text }`), else its id. */
export function nameOf(ctx, item) {
  const n = item && item.name && typeof item.name === "object" ? item.name : {};
  return clean(n[ctx.locale] || n["en-US"] || Object.values(n)[0] || item.id || item.file, MAX_NAME);
}

/** Whether `address` is a web address (else: a folder on this computer). */
export function isWeb(address) {
  return /^https?:\/\//i.test(String(address || "").trim());
}

/** `file` in the place `address` names. */
export function itemAddress(address, file) {
  const a = String(address || "").trim();
  if (isWeb(a)) return `${a.endsWith("/") ? a : `${a}/`}${encodeURIComponent(file)}`;
  return `${a.replace(/\/+$/, "")}/${file}`;
}

/** The address of the list itself: a web folder or a local folder gets `releases.json`; a full file address stays. */
export function listAddress(address) {
  const a = String(address || "").trim();
  if (/releases\.json$/i.test(a)) return a;
  return itemAddress(a, "releases.json");
}

/** The place's folder, for a list address that names the file. */
export function placeOf(address) {
  const a = String(address || "").trim();
  return /releases\.json$/i.test(a) ? a.replace(/\/?releases\.json$/i, "") : a;
}

export function stamp(ms) {
  if (!ms) return "";
  const d = new Date(ms);
  const p = (n) => String(n).padStart(2, "0");
  return `${d.getFullYear()}-${p(d.getMonth() + 1)}-${p(d.getDate())} ${p(d.getHours())}:${p(d.getMinutes())}`;
}

/** The items of a list a reader can act on (packages and plugins; the app's own version is shown elsewhere). */
export function fileItems(list) {
  return (list && Array.isArray(list.items) ? list.items : []).filter((i) => i && (i.type === "copy" || i.type === "starter" || i.type === "plugin") && typeof i.file === "string");
}

/** The newest app version a list offers that is newer than `current`. */
export function newerApp(list, current) {
  const apps = (list && Array.isArray(list.items) ? list.items : []).filter((i) => i && i.type === "app" && typeof i.version === "string");
  const best = apps.reduce((m, a) => (!m || compareVersions(a.version, m.version) > 0 ? a : m), null);
  return best && current && compareVersions(best.version, current) > 0 ? best : null;
}

/**
 * Asks the user to install a plugin package or import a resource package (the confirmation is the framework's).
 * Returns `{ message, done }`: the page's message, and whether it was installed or imported.
 */
export async function request(ctx, item, path) {
  let res;
  try {
    res = item.type === "plugin" ? await ctx.host.plugins.requestInstall({ folder: path }) : await ctx.host.packages.requestImport({ path });
  } catch (err) {
    if (err && err.code === "conflict") {
      const reason = err.params && err.params.reason;
      if (reason === "cooldown") return { message: tr(ctx, "message.cooldown", { seconds: (err.params && err.params.seconds) || "" }) };
      return { message: tr(ctx, "message.pending") };
    }
    throw err;
  }
  switch (res.outcome) {
    case "installed":
      return { message: tr(ctx, "message.installed", { name: res.id || "", version: res.version || "" }), done: true };
    case "imported":
      return { message: tr(ctx, "message.imported"), done: true };
    case "declined":
      return { message: tr(ctx, "message.declined") };
    case "expired":
      return { message: tr(ctx, "message.expired") };
    default:
      return { message: res.reason ? tr(ctx, "message.failed", { reason: res.reason }) : tr(ctx, "message.failedNoReason") };
  }
}

/** A page event's answer to "Get": the message, and the pick cleared once it was installed or imported. */
export function answer(out, pick) {
  return out.done ? { params: { [pick]: "" }, message: out.message } : { message: out.message };
}
