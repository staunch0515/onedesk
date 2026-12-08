/**
 * C1 to C4 of the public specification §25.4, as `check` in `crates/formats/src/readable.rs`, in order; the first that
 * fails is the answer. C5 (optional, online): `lookupCard` asks an identity registry for the signer's latest card
 * (only the root fingerprint is sent), and `check` is run again with it known.
 *
 * The result is a plain object; the page (`ui.ts`) only shows it.
 */
import { checkNumber, compact, FormatError, isTooNew, type Why } from "./crypto";
import { isObject, parseJson, type JValue } from "./json";
import { unwrap } from "./pdf";
import { isOrWas, noCards, openPerson, readPackage, type By, type Card2, type Known, type Person, type ReadPackage, type Target } from "./verify";

/** What the page can say went wrong (§25.4). */
export type Reason = "noLetter" | "badPackage" | "tooNew" | "badSignature" | "revokedDevice" | "notMember" | "memberExpired" | "notReadable";

export type Fact = { key: string; value: string };
export type KeptPage = { page: string; name: string; facts: Fact[]; text: string };

export type Checked = {
  ok: true;
  /** The check number of the embedded letter's bytes (§25.3). */
  code: string;
  /** The name signed in (a person, or an organisation), as its card says: written by the issuer. */
  name: string;
  /** The root fingerprint of that name (8 groups of 4 hex digits). */
  fingerprint: string;
  /** Signed in an organisation's name: the member (person) who signed. */
  member: { name: string; fingerprint: string } | null;
  /** The time the signature says (ms); for format 1, when the package was written. */
  at: number;
  /** The device was revoked after it signed (V7). */
  revokedLater: boolean;
  /** The signature block of format 2 (with the card it carries); false for the older direct signature. */
  block: boolean;
  subject: string;
  comment: string;
  kept: KeptPage[];
  /** The attached pages' names (the letter's children), for a letter without `kept`. */
  pages: string[];
  /** D822: what it refers to that it does not carry (the package's `targets`): only shown. */
  elsewhere: Target[];
  /** The roots whose cards matter for C5 (the person, and the organisation). */
  roots: string[];
};

export type Failed = { ok: false; reason: Reason; why: Why };

export type CheckResult = Checked | Failed;

const FACT_KEYS = ["issuer", "number", "date", "amount", "currency", "reverses"];

const fail = (reason: Reason, why: Why): Failed => ({ ok: false, reason, why });

/** The reasons C3 may give as they are; any other trouble with the signature is a bad signature (§9.7.1). */
const C3_REASONS: Reason[] = ["tooNew", "badSignature", "revokedDevice", "notMember", "memberExpired"];

/** C1–C4 for a PDF's bytes. `known`: cards had from elsewhere (C5). */
export async function check(pdf: Uint8Array, known: Known = noCards): Promise<CheckResult> {
  // C1
  let bytes: Uint8Array;
  try {
    bytes = await unwrap(pdf);
  } catch (e) {
    if (!(e instanceof FormatError)) throw e;
    // A stream that cannot be read (bad compression, an unknown filter): the letter cannot be read.
    return fail(e.why.code === "noLetter" ? "noLetter" : "badPackage", e.why);
  }
  return checkLetter(bytes, known);
}

/** C2–C4 for the embedded letter's bytes. */
export async function checkLetter(bytes: Uint8Array, known: Known = noCards): Promise<CheckResult> {
  // C2
  let letter: ReadPackage;
  try {
    letter = await readPackage(bytes, known);
  } catch (e) {
    if (!(e instanceof FormatError)) throw e;
    // Only a newer package format is `tooNew` here (as the reference implementation).
    return fail(e.why.code === "tooNew" && e.why.what !== "alg" ? "tooNew" : "badPackage", e.why);
  }
  return checkRead(letter, bytes);
}

/** C2 (the variant) to C4 for a package already read. */
export function checkRead(letter: ReadPackage, bytes: Uint8Array): CheckResult {
  const p = letter.pkg;
  if (p.variant !== "letter") return fail("badPackage", { code: "badPackage", detail: `variant ${p.variant}` });
  // C3
  const s = letter.signing;
  if (s.status === "unsigned") return fail("badSignature", { code: "badSignature", detail: "unsigned" });
  if (s.status === "invalid") {
    const r = s.why.code as Reason;
    return fail(C3_REASONS.includes(r) ? r : isTooNew(s.why) ? "tooNew" : "badSignature", s.why);
  }
  // C4
  if (!p.letter || p.letter.to.length > 0) return fail("notReadable", { code: "notReadable" });
  const by: By | null = s.by;
  const names = new Map(p.resources.map((r) => [r.id, r.name]));
  const kept: KeptPage[] = [];
  for (const k of p.letter.kept) {
    if (!isObject(k)) continue;
    const page = typeof k["page"] === "string" ? k["page"] : "";
    const factsObj = isObject(k["facts"]) ? k["facts"] : {};
    const facts: Fact[] = [];
    for (const key of FACT_KEYS) {
      const v: JValue | undefined = factsObj[key];
      if (typeof v === "string" && v.trim() !== "") facts.push({ key, value: v });
    }
    kept.push({ page, name: names.get(page) ?? "", facts, text: typeof k["text"] === "string" ? k["text"] : "" });
  }
  const roots = [s.fingerprint];
  if (by && by.org !== null) roots.push(by.person);
  return {
    ok: true,
    code: checkNumber(bytes),
    name: s.name,
    fingerprint: s.fingerprint,
    member: by && by.org !== null ? { name: by.personName, fingerprint: by.person } : null,
    at: by ? by.at : p.publishedAt,
    revokedLater: by ? by.revokedLater : false,
    block: by !== null,
    subject: p.letter.subject,
    comment: p.letter.comment,
    kept,
    pages: p.resources.filter((r) => r.parent === p.root).map((r) => r.name),
    elsewhere: p.targets,
    roots,
  };
}

/* ------------------------------------------------------------------ C5: the identity registry (§12.10, design §6.2) */

/**
 * The registry the page asks (`GET <base>/v1/card?fp=<root fingerprint>`). Not decided yet: empty, and the page hides
 * the button while it is.
 */
export const REGISTRY = "";

export type Lookup =
  | { status: "found"; person: Person }
  /** The card has another root now, with a key change from the one asked for. */
  | { status: "rotated"; person: Person }
  | { status: "notFound" }
  | { status: "failed" };

type Fetch = (url: string, init?: { method?: string; credentials?: "omit"; cache?: "no-store"; referrerPolicy?: "no-referrer" }) => Promise<{ ok: boolean; status: number; text(): Promise<string> }>;

/** Asks `base` for the latest card of `root` (only the fingerprint is sent, no cookies, no referrer). */
export async function lookupCard(base: string, root: string, fetchFn: Fetch): Promise<Lookup> {
  const url = `${base.replace(/\/+$/, "")}/v1/card?fp=${encodeURIComponent(compact(root))}`;
  let res: Awaited<ReturnType<Fetch>>;
  try {
    res = await fetchFn(url, { method: "GET", credentials: "omit", cache: "no-store", referrerPolicy: "no-referrer" });
  } catch {
    return { status: "failed" };
  }
  if (res.status === 404) return { status: "notFound" };
  if (!res.ok) return { status: "failed" };
  try {
    const body = parseJson(await res.text());
    const cardText = isObject(body) ? body["card"] : undefined;
    const c = typeof cardText === "string" ? parseJson(cardText) : cardText;
    if (!isObject(c)) return { status: "failed" };
    const card: Card2 = { format: Number(c["format"]), signed: String(c["signed"]), signature: String(c["signature"]) };
    if (typeof c["signed"] !== "string" || typeof c["signature"] !== "string") return { status: "failed" };
    const person = openPerson(card);
    if (person.root === root) return { status: "found", person };
    if (isOrWas(person, root)) return { status: "rotated", person };
    return { status: "failed" };
  } catch {
    return { status: "failed" };
  }
}

/** The cards found, as `known` for `check` (only those of the same root are merged; V6, V7 again). */
export function knownFrom(found: Lookup[]): Known {
  const people = found.flatMap((l) => (l.status === "found" ? [l.person] : []));
  return (root) => people.find((p) => p.root === root) ?? null;
}
