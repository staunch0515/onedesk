/**
 * “Seen before” (design §7.3): which signers this browser has checked, kept in its own `localStorage` only (name →
 * fingerprint, how many times, since when). Like SSH remembering a server's key: the first time says “compare the
 * fingerprint some other way”; a known name with another fingerprint is a warning. Nothing leaves the browser.
 */

export const SEEN_KEY = "onedesk-check-seen";

export type SeenRecord = { name: string; fingerprint: string; count: number; first: number };

/** What this browser knew before this check. */
export type Seen =
  | { kind: "first" }
  | { kind: "again"; count: number; first: number }
  /** The same name was seen with other fingerprints (and maybe this one too). */
  | { kind: "otherFingerprint"; others: string[]; count: number; first: number | null };

/** The part of `Storage` used (so tests can give a plain object). */
export type Store = { getItem(k: string): string | null; setItem(k: string, v: string): void; removeItem(k: string): void };

export function load(store: Store | null): SeenRecord[] {
  if (!store) return [];
  try {
    const v: unknown = JSON.parse(store.getItem(SEEN_KEY) ?? "[]");
    if (!Array.isArray(v)) return [];
    return v.filter(
      (r): r is SeenRecord =>
        typeof r === "object" && r !== null && typeof r.name === "string" && typeof r.fingerprint === "string" && typeof r.count === "number" && typeof r.first === "number",
    );
  } catch {
    return [];
  }
}

/** What was known about `name` with `fingerprint`, before this check. */
export function lookup(records: SeenRecord[], name: string, fingerprint: string): Seen {
  const same = records.find((r) => r.fingerprint === fingerprint);
  const others = records.filter((r) => r.name === name && r.fingerprint !== fingerprint).map((r) => r.fingerprint);
  if (others.length > 0) return { kind: "otherFingerprint", others, count: same?.count ?? 0, first: same?.first ?? null };
  if (same) return { kind: "again", count: same.count, first: same.first };
  return { kind: "first" };
}

/** Records this check (one record per fingerprint; the name as last seen). */
export function remember(records: SeenRecord[], name: string, fingerprint: string, now: number): SeenRecord[] {
  const out = records.map((r) => ({ ...r }));
  const same = out.find((r) => r.fingerprint === fingerprint);
  if (same) {
    same.count += 1;
    same.name = name;
  } else out.push({ name, fingerprint, count: 1, first: now });
  return out;
}

export function save(store: Store | null, records: SeenRecord[]): void {
  try {
    store?.setItem(SEEN_KEY, JSON.stringify(records));
  } catch {
    // Storage full or not allowed (a private window): nothing is remembered.
  }
}

export function forget(store: Store | null): void {
  try {
    store?.removeItem(SEEN_KEY);
  } catch {
    // not allowed
  }
}
