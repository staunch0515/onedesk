// A release place as a reader sees it (stage 3 §6.2, §7.3): fetch `releases.json`, have the kernel check it, compare it
// with what this reader confirmed before (the publisher, L4; the serial, L5), and bring the files it lists here,
// checked against their size and SHA-256 (L6). The package's own signature is checked again when the user installs or
// imports it (L7: the kernel and the main process).
//
// The state of a place (a subscription's body, or the official place's in storage):
//   { address, root, name, serial, listSha, checkedAt, list, pending, error, files: { sha256: path } }

import { DOWNLOADS, fileItems, isWeb, itemAddress, listAddress } from "./shared.js";

/** Most bytes fetched in one check (the files of a list together). */
export const MAX_CHECK_BYTES = 500 * 1024 * 1024;
const EXT = { copy: "odpack", starter: "odpack", plugin: "odplugin" };

function errOf(e, fallback) {
  return (e && e.params && e.params.reason) || (e && e.code) || fallback;
}

/** What of a list is kept between checks: what the pages show and what fetching needs. */
function keep(list) {
  return {
    title: list.title || "",
    description: list.description || "",
    publisher: list.publisher || {},
    serial: list.serial,
    updatedAt: list.updatedAt || 0,
    items: Array.isArray(list.items) ? list.items : [],
    withdrawn: Array.isArray(list.withdrawn) ? list.withdrawn : [],
  };
}

/** A local copy of the list file: the file itself for a folder, a download for a web address. */
async function fetchList(ctx, address, key) {
  const where = listAddress(address);
  if (!isWeb(where)) return where;
  // The plugin's own folder for downloads (made on first use).
  await ctx.host.files.mkdir(DOWNLOADS, { recursive: true }).catch(() => undefined);
  const res = await ctx.host.transfer.download({ url: where, to: `${DOWNLOADS}/list-${key}.json`, overwrite: true });
  // Only a 2xx answer is written: anything else (404: no list there yet) is said, not handed on.
  if (!res || !res.path || res.status < 200 || res.status >= 300) throw { code: "invalid", params: { reason: res && res.status === 404 ? "noList" : "unreachable" } };
  return res.path;
}

/**
 * Checks the place: returns the new state. Never throws for what the page should say (`error`). A first check, or a
 * publisher who changed keys, leaves `pending` for the user to confirm (`trust`); nothing is fetched until then.
 */
export async function check(ctx, state, key) {
  const s = { ...state, error: "", checkedAt: Date.now() };
  const address = String(s.address || "").trim();
  if (!address) return { ...s, error: "noAddress" };
  let path;
  try {
    path = await fetchList(ctx, address, key);
    if (!isWeb(address)) {
      // A folder here without a list yet.
      try {
        await ctx.host.files.stat(path);
      } catch {
        return { ...s, error: "noList" };
      }
    }
  } catch (e) {
    return { ...s, error: errOf(e, "unreachable") };
  }
  let read;
  try {
    read = await ctx.host.listing.read({ path, root: s.root || undefined });
  } catch (e) {
    return { ...s, error: errOf(e, "badList") };
  }
  const list = read.list;
  const signer = read.signer || {};
  const listSha = String(list.serial) + ":" + String(list.updatedAt);
  // L4: whose it is.
  if (!s.root) return { ...s, pending: { root: list.publisher.root, name: list.publisher.name, relation: "first", fingerprint: signer.fingerprint || list.publisher.root }, list: keep(list) };
  if (read.relation === "rotated") return { ...s, pending: { root: list.publisher.root, name: list.publisher.name, relation: "rotated", fingerprint: list.publisher.root }, list: keep(list) };
  if (read.relation !== "same") return { ...s, error: "otherPublisher" };
  // L5: never an older list than one seen (the same serial must be the same list).
  if (typeof s.serial === "number" && (list.serial < s.serial || (list.serial === s.serial && s.listSha && s.listSha !== listSha))) {
    return { ...s, error: "olderListing" };
  }
  const out = { ...s, pending: null, name: list.publisher.name, serial: list.serial, listSha, list: keep(list) };
  out.files = await bringFiles(ctx, out);
  out.algorithms = await offerAlgorithms(ctx, out, path, key);
  return out;
}

/**
 * 7-5 §8.2: the algorithm status table a list names (`algorithms.json`), brought here like any file and handed to the
 * kernel with the list read again: only the official publisher's counts, and only a stricter one is taken without the
 * user. Says what the kernel did (`taken`, `waiting`, `stale`, `notOfficial`…), or "" without one.
 */
async function offerAlgorithms(ctx, s, listPath, key) {
  const item = (s.list.items || []).find((i) => i && i.type === "algorithms" && typeof i.file === "string");
  if (!item) return "";
  const want = String(item.sha256 || "").toLowerCase();
  let path;
  if (!isWeb(s.address)) {
    path = itemAddress(s.address, item.file);
  } else {
    try {
      await ctx.host.files.mkdir(DOWNLOADS, { recursive: true }).catch(() => undefined);
      const res = await ctx.host.transfer.download({ url: itemAddress(s.address, item.file), to: `${DOWNLOADS}/algorithms-${key}.json`, overwrite: true });
      if (!res || res.sha256 !== want || res.bytes !== item.bytes) return "mismatch";
      path = res.path;
    } catch {
      return "unreachable";
    }
  }
  try {
    const r = await ctx.host.listing.read({ path: listPath, root: s.root || undefined, algorithms: path });
    return String((r && r.algorithms) || "");
  } catch (e) {
    return errOf(e, "bad");
  }
}

/** The user confirmed the publisher (first check, or a key change with a proof): it is the one from now on. */
export function trust(state) {
  if (!state.pending) return state;
  return { ...state, root: state.pending.root, name: state.pending.name, pending: null, serial: 0, listSha: "" };
}

/**
 * Brings each listed file here (a folder's are already here): checked against the list's size and SHA-256 (L6).
 * Files withdrawn are not brought. Returns `{ sha256: path }` of the files that are here and right.
 */
async function bringFiles(ctx, s) {
  const files = {};
  const withdrawn = new Set((s.list.withdrawn || []).map((w) => w.file));
  let total = 0;
  for (const item of fileItems(s.list)) {
    if (withdrawn.has(item.file)) continue;
    const want = String(item.sha256 || "").toLowerCase();
    if (!want) continue;
    if (!isWeb(s.address)) {
      const p = itemAddress(s.address, item.file);
      try {
        const st = await ctx.host.files.stat(p, { sha256: true });
        if (st.sha256 === want && st.size === item.bytes) files[want] = st.path || p;
      } catch {
        // not there, or not readable: the page says so
      }
      continue;
    }
    const to = `${DOWNLOADS}/${want}.${EXT[item.type]}`;
    try {
      const st = await ctx.host.files.stat(to, { sha256: true });
      if (st.sha256 === want) {
        files[want] = st.path;
        continue;
      }
    } catch {
      // not fetched yet
    }
    total += Number(item.bytes) || 0;
    if (total > MAX_CHECK_BYTES) break;
    try {
      const res = await ctx.host.transfer.download({ url: itemAddress(s.address, item.file), to, overwrite: true });
      if (res.sha256 === want && res.bytes === item.bytes) files[want] = res.path;
      else await ctx.host.files.remove(to).catch(() => undefined);
    } catch {
      // the page shows it as not fetched
    }
  }
  return files;
}

/** The local file of an item, when it was brought and checked. */
export function fileOf(state, item) {
  const files = (state && state.files) || {};
  return files[String(item.sha256 || "").toLowerCase()] || "";
}
