/**
 * Packages and their signatures, as the reference implementation reads them (`crates/formats/src/package.rs` `read`,
 * `sigfile.rs`, `seal.rs` `verify_block`, `doc.rs`, `identity.rs`, `card2.rs`; spec §9, §12.5–§12.7):
 *
 * - `readPackage`: the zip (Z1–Z12), `package.json` (format 1 or 2), blobs named by their hash, and the signing.
 * - `checkFor`: `signature.json` of format 1 (one key signs) or 2 (the signature block: V1–V7).
 * - `openPerson`: an identity card of format 2 and every note in it; `merge`, `revokedAt` for V6/V7.
 *
 * Errors are `FormatError`s carrying the reference implementation's reason codes.
 */
import { checkSig, compact, err, fingerprint, FormatError, isPublicKey, isTooNew, knownAlgs, sha256Hex, unhex, verify, type Why } from "./crypto";
import { compareUtf8, isObject, JNum, JsonError, parseJson, parseJsonBytes, utf8, writeCanonical, writeString, type JValue } from "./json";
import { PACKAGE_LIMITS, readZip, type Entry } from "./zip";

/* ------------------------------------------------------------------ typing JSON as serde does */

type Obj = { [k: string]: JValue };

class SchemaError extends Error {}

const schemaFail = (what: string): never => {
  throw new SchemaError(what);
};

/** A required string (`String`). */
function str(o: Obj, k: string): string {
  const v = o[k];
  return typeof v === "string" ? v : schemaFail(k);
}

/** `#[serde(default)] String`: missing → "", present → must be a string. */
function strDefault(o: Obj, k: string): string {
  return k in o ? str(o, k) : "";
}

/** `Option<String>`: missing or null → null. */
function optStr(o: Obj, k: string): string | null {
  const v = o[k];
  if (v === undefined || v === null) return null;
  return typeof v === "string" ? v : schemaFail(k);
}

/** An integer in `[min, max]` (`u32`, `u64`, `i64`); only safe integers are taken. */
function int(o: Obj, k: string, min: number, max = Number.MAX_SAFE_INTEGER): number {
  const v = o[k];
  if (typeof v === "number" && Number.isInteger(v) && v >= min && v <= max) return v;
  return schemaFail(k);
}

const U32 = 0xffffffff;
const I64 = Number.MIN_SAFE_INTEGER;

function bool(o: Obj, k: string): boolean {
  const v = o[k];
  if (v === undefined) return false;
  return typeof v === "boolean" ? v : schemaFail(k);
}

/** `#[serde(default)] Vec<T>`. */
function arr<T>(o: Obj, k: string, each: (v: JValue) => T, required = false): T[] {
  const v = o[k];
  if (v === undefined) return required ? schemaFail(k) : [];
  if (!Array.isArray(v)) return schemaFail(k);
  return v.map(each);
}

function obj(v: JValue | undefined, what: string): Obj {
  return isObject(v) ? v : schemaFail(what);
}

const asStr = (v: JValue): string => (typeof v === "string" ? v : schemaFail("string"));

/** `#[serde(default)] BTreeMap<String, String>`. */
function strMap(o: Obj, k: string): Record<string, string> {
  const v = o[k];
  if (v === undefined) return {};
  const m = obj(v, k);
  const out: Record<string, string> = {};
  for (const key of Object.keys(m)) out[key] = asStr(m[key]!);
  return out;
}

/** `#[serde(default)] BTreeMap<String, Value>`. */
function anyMap(o: Obj, k: string): Obj {
  const v = o[k];
  if (v === undefined) return Object.create(null) as Obj;
  return obj(v, k);
}

/* ------------------------------------------------------------------ signed notes (§12.5) */

export type Doc = { signed: string; signature: string };
export type Card2 = { format: number; signed: string; signature: string };

export const MAX_DOC_BYTES = 64 * 1024;

function docOf(v: JValue | undefined): Doc {
  const o = obj(v, "doc");
  return { signed: str(o, "signed"), signature: str(o, "signature") };
}

function card2Of(v: JValue | undefined): Card2 {
  const o = obj(v, "card");
  return { format: int(o, "format", 0), signed: str(o, "signed"), signature: str(o, "signature") };
}

function docVerify(d: Doc, domain: string, publicKey: string): boolean {
  const signed = utf8(d.signed);
  if (signed.length > MAX_DOC_BYTES) return false;
  return verify(publicKey, utf8(`${domain}\n${d.signed}`), d.signature);
}

/** What a note says, NOT checked; typed by `shape` (any error is `schema`). */
function docBody<T>(d: Doc, shape: (o: Obj) => T): T {
  if (utf8(d.signed).length > MAX_DOC_BYTES) throw err("tooBig");
  try {
    return shape(obj(parseJson(d.signed), "signed"));
  } catch (e) {
    if (e instanceof SchemaError || e instanceof JsonError) throw err("schema", { what: "signed" });
    throw e;
  }
}

function docOpen<T>(d: Doc, domain: string, publicKey: string, shape: (o: Obj) => T): T {
  knownAlgs([publicKey, d.signature]);
  if (!docVerify(d, domain, publicKey)) throw err("badSignature");
  return docBody(d, shape);
}

const keyMatches = (fp: string, key: string) => isPublicKey(key) && fingerprint(key) === fp;
const isBoxKey = (key: string) => unhex(key)?.length === 32;
const nameOk = (n: string) => n.trim() !== "" && [...n].length <= 100;

/* ------------------------------------------------------------------ identity notes (identity.rs) */

export type DeviceCert = { root: string; rootKey: string; device: string; name: string; signKey: string; boxKey: string; since: number; issued: number };

const deviceShape = (o: Obj): DeviceCert => {
  arr(o, "formerIds", asStr);
  return {
  root: str(o, "root"),
  rootKey: str(o, "rootKey"),
  device: str(o, "device"),
  name: str(o, "name"),
  signKey: str(o, "signKey"),
  boxKey: str(o, "boxKey"),
  since: int(o, "since", I64),
  issued: int(o, "issued", I64),
  };
};

export function openDevice(d: Doc): DeviceCert {
  const c = docBody(d, deviceShape);
  knownAlgs([c.rootKey, c.signKey, c.boxKey]);
  if (!keyMatches(c.root, c.rootKey) || !keyMatches(c.device, c.signKey) || !isBoxKey(c.boxKey) || !nameOk(c.name)) throw err("schema", { what: "device" });
  docOpen(d, "onedesk-device/1", c.rootKey, deviceShape);
  return c;
}

export type Revocation = { root: string; rootKey: string; target: string; id: string; at: number; reason: string; issued: number };

const revocationShape = (o: Obj): Revocation => ({
  root: str(o, "root"),
  rootKey: str(o, "rootKey"),
  target: str(o, "target"),
  id: str(o, "id"),
  at: int(o, "at", I64),
  reason: strDefault(o, "reason"),
  issued: int(o, "issued", I64),
});

export function openRevocation(d: Doc): Revocation {
  const r = docBody(d, revocationShape);
  knownAlgs([r.rootKey]);
  if (!keyMatches(r.root, r.rootKey) || (r.target !== "device" && r.target !== "member") || r.id === "") throw err("schema", { what: "revocation" });
  docOpen(d, "onedesk-revoke/1", r.rootKey, revocationShape);
  return r;
}

export type Rotation = { old: string; oldKey: string; new: string; newKey: string; at: number; reason: string };

const rotationShape = (o: Obj): Rotation => ({
  old: str(o, "old"),
  oldKey: str(o, "oldKey"),
  new: str(o, "new"),
  newKey: str(o, "newKey"),
  at: int(o, "at", I64),
  reason: str(o, "reason"),
});

export function openRotation(d: Doc): Rotation {
  const r = docBody(d, rotationShape);
  knownAlgs([r.oldKey, r.newKey]);
  if (!keyMatches(r.old, r.oldKey) || !keyMatches(r.new, r.newKey) || r.old === r.new) throw err("schema", { what: "rotation" });
  docOpen(d, "onedesk-rotate/1", r.oldKey, rotationShape);
  return r;
}

export type Membership = {
  id: string;
  org: string;
  orgKey: string;
  orgName: string;
  member: string;
  memberKey: string;
  memberName: string;
  title: string;
  may: string[];
  since: number;
  until: number | null;
  issued: number;
};

const membershipShape = (o: Obj): Membership => {
  const u = o["until"];
  return {
    id: str(o, "id"),
    org: str(o, "org"),
    orgKey: str(o, "orgKey"),
    orgName: str(o, "orgName"),
    member: str(o, "member"),
    memberKey: str(o, "memberKey"),
    memberName: str(o, "memberName"),
    title: strDefault(o, "title"),
    may: arr(o, "may", asStr, true),
    since: int(o, "since", I64),
    until: u === undefined || u === null ? null : int(o, "until", I64),
    issued: int(o, "issued", I64),
  };
};

const MAY = ["publish", "stamp", "letters"];

export function openMembership(d: Doc): Membership {
  const m = docBody(d, membershipShape);
  knownAlgs([m.orgKey, m.memberKey]);
  if (!keyMatches(m.org, m.orgKey) || !keyMatches(m.member, m.memberKey) || m.may.length === 0 || m.may.some((x) => !MAY.includes(x)) || m.id === "") {
    throw err("schema", { what: "membership" });
  }
  docOpen(d, "onedesk-member/1", m.orgKey, membershipShape);
  return m;
}

/** Whether a membership lets its member do `action` at `at`: the reason when not. */
export function allows(m: Membership, action: string, at: number): string | null {
  if (!m.may.includes(action)) return "notMember";
  if (at < m.since || (m.until !== null && at > m.until)) return "memberExpired";
  return null;
}

/* ------------------------------------------------------------------ identity cards, format 2 (card2.rs) */

export type Person = {
  kind: string;
  name: string;
  org: string;
  root: string;
  rootKey: string;
  serial: number;
  updatedAt: number;
  card: Card2;
  devices: Map<string, DeviceCert>;
  revoked: Map<string, Revocation>;
  previous: Map<string, Rotation>;
};

type CardBody = { kind: string; name: string; org: string; rootKey: string; fingerprint: string; serial: number; updatedAt: number; devices: Doc[]; revoked: Doc[]; previous: Doc[] };

const cardShape = (o: Obj): CardBody => {
  arr(o, "memberOf", docOf);
  return {
  kind: str(o, "kind"),
  name: str(o, "name"),
  org: strDefault(o, "org"),
  rootKey: str(o, "rootKey"),
  fingerprint: str(o, "fingerprint"),
  serial: int(o, "serial", 0),
  updatedAt: int(o, "updatedAt", I64),
  devices: arr(o, "devices", docOf),
  revoked: arr(o, "revoked", docOf),
  previous: arr(o, "previous", docOf),
  };
};

const badCard = () => err("badCard");

/** A card of format 2, checked: its own signature, then every note in it. One bad note and the card is refused. */
export function openPerson(c: Card2): Person {
  if (c.format !== 2) throw badCard();
  let body: CardBody;
  try {
    body = docBody(c, cardShape);
  } catch {
    throw badCard();
  }
  knownAlgs([body.rootKey, c.signature]);
  if (fingerprint(body.rootKey) !== body.fingerprint || !docVerify(c, "onedesk-card/2", body.rootKey)) throw badCard();
  if ((body.kind !== "person" && body.kind !== "org") || body.name.trim() === "" || [...body.name].length > 100 || [...body.org].length > 100) throw badCard();
  if (body.devices.length > 50) throw badCard();
  const devices = new Map<string, DeviceCert>();
  for (const d of body.devices) {
    let cert: DeviceCert;
    try {
      cert = openDevice(d);
    } catch (e) {
      // D599: a device of an algorithm not known here is passed over; the others are used.
      if (e instanceof FormatError && isTooNew(e.why)) continue;
      throw badCard();
    }
    if (cert.root !== body.fingerprint) throw badCard();
    devices.set(cert.device, cert);
  }
  const revoked = new Map<string, Revocation>();
  for (const d of body.revoked) {
    let r: Revocation;
    try {
      r = openRevocation(d);
    } catch {
      throw badCard();
    }
    if (r.root !== body.fingerprint) throw badCard();
    revoked.set(d.signature, r);
  }
  const previous = new Map<string, Rotation>();
  for (const d of body.previous) {
    try {
      previous.set(d.signature, openRotation(d));
    } catch {
      throw badCard();
    }
  }
  const olds = new Set([...previous.values()].map((r) => r.old));
  if ([...previous.values()].some((r) => r.new !== body.fingerprint && !olds.has(r.new))) throw badCard();
  return {
    kind: body.kind,
    name: body.name,
    org: body.org,
    root: body.fingerprint,
    rootKey: body.rootKey,
    serial: body.serial,
    updatedAt: body.updatedAt,
    card: c,
    devices,
    revoked,
    previous,
  };
}

/** Another card of the same root put in: notes together; name and organisation follow the higher serial. */
export function merge(into: Person, other: Person): Person {
  if (other.root !== into.root) throw badCard();
  const out: Person = { ...into, devices: new Map(into.devices), revoked: new Map(into.revoked), previous: new Map(into.previous) };
  for (const [k, v] of other.devices) if (!out.devices.has(k)) out.devices.set(k, v);
  for (const [k, v] of other.revoked) if (!out.revoked.has(k)) out.revoked.set(k, v);
  for (const [k, v] of other.previous) if (!out.previous.has(k)) out.previous.set(k, v);
  if (other.serial > out.serial) {
    out.serial = other.serial;
    out.name = other.name;
    out.org = other.org;
    out.updatedAt = other.updatedAt;
    out.card = other.card;
  }
  return out;
}

/** When a device or a membership was revoked from (the earliest), or null. */
export function revokedAt(p: Person, target: string, id: string): number | null {
  let min: number | null = null;
  for (const r of p.revoked.values()) {
    if (r.target === target && compact(r.id) === compact(id) && (min === null || r.at < min)) min = r.at;
  }
  return min;
}

/** Whether `root` is this card's root or one it was before (a key change). */
export function isOrWas(p: Person, root: string): boolean {
  return p.root === root || [...p.previous.values()].some((r) => r.old === root);
}

/* ------------------------------------------------------------------ the signature block (seal.rs) */

export type SealFile = { format: number; as: string; at: number; device: Doc; member: Doc | null; card: Card2 | null; orgCard: Card2 | null; publisher: string; signature: string };

function sealShape(o: Obj): SealFile {
  const opt = <T>(k: string, f: (v: JValue) => T): T | null => (o[k] === undefined || o[k] === null ? null : f(o[k]!));
  return {
    format: int(o, "format", 0),
    as: str(o, "as"),
    at: int(o, "at", I64),
    device: docOf(o["device"]),
    member: opt("member", docOf),
    card: opt("card", card2Of),
    orgCard: opt("orgCard", card2Of),
    publisher: strDefault(o, "publisher"),
    signature: str(o, "signature"),
  };
}

/** Who signed, beyond the name signed in. */
export type By = {
  person: string;
  personKey: string;
  personName: string;
  device: string;
  deviceName: string;
  org: string | null;
  memberId: string | null;
  at: number;
  /** The device (or membership) was revoked after `at` (V7). */
  revokedLater: boolean;
};

export type Signing =
  | { status: "unsigned" }
  | { status: "invalid"; why: Why }
  | { status: "valid"; publicKey: string; fingerprint: string; name: string; by: By | null };

/** The cards a reader already has, by root (the page: none, or what the registry gave, §25.4 C5). */
export type Known = (root: string) => Person | null;
export const noCards: Known = () => null;

/** The bytes a block signs (`seal::message`). */
export function sealMessage(asRoot: string, at: number, device: string, member: string | null, content: Uint8Array): Uint8Array {
  let s = `onedesk-sig/2\nas ${asRoot}\nat ${at}\ndevice ${device}\n`;
  if (member !== null) s += `member ${member}\n`;
  const head = utf8(s);
  const out = new Uint8Array(head.length + content.length);
  out.set(head);
  out.set(content, head.length);
  return out;
}

const whyOf = (e: unknown): Why => {
  if (e instanceof FormatError) return e.why;
  throw e;
};

/** A root's merged view: the reader's, with the carried card put in. */
function personOf(root: string, carried: Card2 | null, known: Known): Person | null {
  let view = known(root);
  if (carried) {
    let p: Person;
    try {
      p = openPerson(carried);
    } catch (e) {
      const w = whyOf(e);
      throw new FormatError(isTooNew(w) ? w : { code: "badSignature" });
    }
    if (p.root !== root) throw err("badSignature");
    if (view) {
      try {
        view = merge(view, p);
      } catch {
        throw err("badSignature");
      }
    } else view = p;
  }
  return view;
}

/** V2–V7 of a block over `content`, for `action` (`publish`, `stamp`, `letters`). */
export function verifyBlock(s: SealFile, content: Uint8Array, action: string, known: Known): Signing {
  const invalid = (why: Why): Signing => ({ status: "invalid", why });
  // V2
  let cert: DeviceCert;
  try {
    cert = openDevice(s.device);
  } catch (e) {
    const w = whyOf(e);
    return invalid(isTooNew(w) ? w : { code: "badSignature" });
  }
  let person: Person | null;
  try {
    person = personOf(cert.root, s.card, known);
  } catch (e) {
    return invalid(whyOf(e));
  }
  // V3
  let asKey: string;
  let asName: string;
  let member: Membership | null = null;
  let orgView: Person | null = null;
  if (!s.member) {
    if (s.as !== cert.root) return invalid({ code: "badSignature" });
    asKey = cert.rootKey;
    asName = person ? person.name : s.publisher;
  } else {
    try {
      member = openMembership(s.member);
    } catch (e) {
      const w = whyOf(e);
      return invalid(isTooNew(w) ? w : { code: "notMember" });
    }
    if (member.org !== s.as || member.member !== cert.root) return invalid({ code: "notMember" });
    try {
      orgView = personOf(member.org, s.orgCard, known);
    } catch (e) {
      return invalid(whyOf(e));
    }
    asKey = member.orgKey;
    asName = orgView ? orgView.name : member.orgName;
  }
  // V4
  try {
    checkSig(cert.signKey, sealMessage(s.as, s.at, cert.device, member ? member.id : null, content), s.signature);
  } catch (e) {
    return invalid(whyOf(e));
  }
  // V5
  if (s.at < cert.since) return invalid({ code: "badSignature" });
  if (member) {
    const why = allows(member, action, s.at);
    if (why) return invalid({ code: why });
  }
  // V6 / V7
  let revokedLater = false;
  const revs: number[] = [];
  if (person) {
    const r = revokedAt(person, "device", cert.device);
    if (r !== null) revs.push(r);
  }
  if (orgView && member) {
    const r = revokedAt(orgView, "member", member.id);
    if (r !== null) revs.push(r);
  }
  for (const at of revs) {
    if (at <= s.at) return invalid({ code: "revokedDevice" });
    revokedLater = true;
  }
  return {
    status: "valid",
    publicKey: asKey,
    fingerprint: s.as,
    name: asName,
    by: {
      person: cert.root,
      personKey: cert.rootKey,
      personName: person ? person.name : "",
      device: cert.device,
      deviceName: cert.name,
      org: member ? member.org : null,
      memberId: member ? member.id : null,
      at: s.at,
      revokedLater,
    },
  };
}

/* ------------------------------------------------------------------ signature.json (sigfile.rs) */

export const SIGFILE = "signature.json";

/** `<domain>\n<header…>\n<path> <sha256>…`, paths in byte order, `signature.json` left out. */
export function entriesMessage(domain: string, header: string[], files: Entry[]): Uint8Array {
  const list = files.filter((f) => f.name !== SIGFILE).sort((a, b) => compareUtf8(a.name, b.name));
  let s = domain;
  for (const h of header) s += "\n" + h;
  for (const f of list) s += `\n${f.name} ${sha256Hex(f.data)}`;
  return utf8(s);
}

/** A `signature.json` of either format checked against `message`; `action` is what a membership must allow. */
export function checkFor(sigfile: Uint8Array, message: Uint8Array, action: string, known: Known = noCards): Signing {
  const invalid = (why: Why): Signing => ({ status: "invalid", why });
  let v: JValue;
  try {
    v = parseJsonBytes(sigfile);
  } catch {
    return invalid({ code: "badJson" });
  }
  const f = isObject(v) ? v["format"] : undefined;
  const fmt = typeof f === "number" && Number.isInteger(f) && f >= 0 ? f : f instanceof JNum && /^\d+$/.test(f.raw) ? Number(f.raw) : null;
  if (fmt !== null && fmt > 2) return invalid({ code: "tooNew", what: "signature", format: fmt, known: 2 });
  if (fmt === 2) {
    let s: SealFile;
    try {
      s = sealShape(v as Obj);
    } catch {
      return invalid({ code: "schema", what: "signature" });
    }
    return verifyBlock(s, message, action, known);
  }
  if (fmt !== 1) return invalid({ code: "schema", what: "format" });
  let s: { publisher: string; publicKey: string; fingerprint: string; signature: string };
  try {
    const o = v as Obj;
    s = { publisher: str(o, "publisher"), publicKey: str(o, "publicKey"), fingerprint: str(o, "fingerprint"), signature: str(o, "signature") };
  } catch {
    return invalid({ code: "schema", what: "signature" });
  }
  try {
    knownAlgs([s.publicKey, s.signature]);
  } catch (e) {
    return invalid(whyOf(e));
  }
  if (fingerprint(s.publicKey) !== s.fingerprint || !verify(s.publicKey, message, s.signature)) return invalid({ code: "badSignature" });
  return { status: "valid", publicKey: s.publicKey, fingerprint: s.fingerprint, name: s.publisher, by: null };
}

/* ------------------------------------------------------------------ packages (package.rs) */

export type Row = { id: string; kind: string; parent: string | null; pos: number; name: string; description: string; tags: string[]; body: Obj };

export type Kept = { page: string; facts: Record<string, string>; text: string };

export type LetterMeta = { id: string; subject: string; comment: string; due: string | null; to: string[]; kept: JValue[] };

export type PackageFile = {
  format: number;
  publisher: string;
  publisherName: string;
  root: string;
  title: string;
  edition: number;
  printing: number;
  variant: string;
  publishedAt: number;
  resources: Row[];
  letter: LetterMeta | null;
  /** §9.2 (D822): what each target outside the package is — read and shown, never followed. */
  targets: Target[];
};

export type Target = { id: string; name: string; title: string | null; publisherName: string | null; edition: number | null };

/** D822: the longest text in a target's description (characters), and the most targets a package has. */
const MAX_TARGET_TEXT = 1000;
const MAX_TARGETS = 500_000;

function targetsShape(o: Obj): Target[] {
  const m = anyMap(o, "targets");
  const ids = Object.keys(m);
  if (ids.length > MAX_TARGETS) throw err("tooBig");
  const long = (s: string | null) => s !== null && [...s].length > MAX_TARGET_TEXT;
  return ids.map((id) => {
    const t = obj(m[id], "targets");
    const name = str(t, "name");
    const place = t["in"] === undefined || t["in"] === null ? null : obj(t["in"], "targets");
    const root = place ? str(place, "root") : null;
    const out: Target = {
      id,
      name,
      title: place ? strDefault(place, "title") : null,
      publisherName: place ? optStr(place, "publisherName") : null,
      edition: place && place["edition"] !== undefined && place["edition"] !== null ? int(place, "edition", 0, U32) : null,
    };
    const publisher = place ? optStr(place, "publisher") : null;
    if (id === "" || root === "" || [id, name, root, out.title, out.publisherName, publisher].some(long)) throw err("schema", { what: "targets" });
    return out;
  });
}

export type ReadPackage = { format: number; pkg: PackageFile; blobs: string[]; signing: Signing };

const rowShape = (v1: boolean) => (v: JValue): Row => {
  const o = obj(v, "resource");
  if (!v1) strMap(o, "links");
  return {
    id: str(o, "id"),
    kind: str(o, "kind"),
    parent: optStr(o, "parent"),
    pos: int(o, "pos", I64),
    name: str(o, "name"),
    description: strDefault(o, "description"),
    tags: arr(o, "tags", asStr),
    body: anyMap(o, "body"),
  };
};

const sealedShape = (v: JValue) => {
  const o = obj(v, "sealed");
  return { resource: str(o, "resource"), field: str(o, "field"), salt: str(o, "salt"), hashes: arr(o, "hashes", asStr, true), value: str(o, "value") };
};

const anyValue = (v: JValue) => v;
const optAny = (o: Obj, k: string) => o[k] ?? null;

function letterShape(v: JValue, v1: boolean): LetterMeta {
  const o = obj(v, "letter");
  const out: LetterMeta = { id: str(o, "id"), subject: strDefault(o, "subject"), comment: strDefault(o, "comment"), due: optStr(o, "due"), to: arr(o, "to", asStr), kept: [] };
  arr(o, "tasks", anyValue);
  optStr(o, "inReplyTo");
  optAny(o, "reply");
  strMap(o, "pages");
  if (!v1) {
    out.kept = arr(o, "kept", anyValue);
    bool(o, "receipt");
    arr(o, "stamps", anyValue);
  }
  return out;
}

function packageShape(o: Obj, v1: boolean): PackageFile {
  const p: PackageFile = {
    format: int(o, "format", 0, v1 ? U32 : undefined),
    publisher: str(o, "publisher"),
    publisherName: str(o, "publisherName"),
    root: str(o, "root"),
    title: str(o, "title"),
    edition: int(o, "edition", 0, U32),
    printing: int(o, "printing", 0, U32),
    variant: str(o, "variant"),
    publishedAt: int(o, "publishedAt", I64),
    resources: arr(o, "resources", rowShape(v1), true),
    letter: o["letter"] === undefined || o["letter"] === null ? null : letterShape(o["letter"], v1),
    targets: v1 ? [] : targetsShape(o),
  };
  arr(o, "sealed", sealedShape);
  optStr(o, "publisherKey");
  optStr(o, "signature");
  if (!v1) {
    arr(o, "requires", (r) => {
      const x = obj(r, "requires");
      return [str(x, "id"), str(x, "version"), optStr(x, "root")];
    });
    bool(o, "starter");
    optStr(o, "changed");
  }
  return p;
}

const isBlobName = (h: string) => /^[0-9a-f]{64}$/.test(h);

/** Reads and checks a package file (format 1 or 2), as `package::read`. */
export async function readPackage(bytes: Uint8Array, known: Known = noCards): Promise<ReadPackage> {
  const entries = await readZip(bytes, PACKAGE_LIMITS);
  const json = entries.find((e) => e.name === "package.json");
  if (!json) throw err("missing", { detail: "package.json" });
  let top: JValue;
  try {
    top = parseJsonBytes(json.data);
  } catch {
    throw err("badJson");
  }
  const f = isObject(top) ? top["format"] : undefined;
  let format: number;
  if (typeof f === "number" || f instanceof JNum) {
    const u = typeof f === "number" ? (Number.isInteger(f) && f >= 0 ? f : null) : /^\d+$/.test(f.raw) ? Number(f.raw) : null;
    if (u !== null && u > 2) throw err("tooNew", { what: "package", format: u, known: 2 });
    if (u !== 1 && u !== 2) throw err("schema", { what: "format" });
    format = u;
  } else throw err("badJson", { detail: "format is not a number" });
  // Blobs named by their content's hash; other `blobs/…` names are ignored.
  const blobs: string[] = [];
  for (const e of entries) {
    if (!e.name.startsWith("blobs/")) continue;
    const h = e.name.slice(6);
    if (!isBlobName(h)) continue;
    if (sha256Hex(e.data) !== h) throw err("blobMismatch", { detail: e.name });
    blobs.push(h);
  }
  const o = top as Obj;
  let pkg: PackageFile;
  try {
    pkg = packageShape(o, format === 1);
  } catch (e) {
    if (e instanceof SchemaError) throw err("schema", { what: "package", detail: e.message });
    throw e;
  }
  let signing: Signing;
  if (format === 1) {
    signing = verifyV1(o, pkg, blobs);
  } else {
    const sig = entries.find((e) => e.name === SIGFILE);
    if (!sig) signing = { status: "unsigned" };
    else {
      const msg = entriesMessage("onedesk-package/2", [], entries);
      const action = ["letter", "reply", "proposal"].includes(pkg.variant) ? "letters" : "publish";
      signing = checkFor(sig.data, msg, action, known);
      // Format 1 of signature.json: the name is package.json's.
      if (signing.status === "valid" && signing.by === null) signing = { ...signing, name: pkg.publisherName };
    }
  }
  if (pkg.resources.length > 50_000) throw err("tooBig");
  if (!["reply", "proposal"].includes(pkg.variant) && pkg.resources[0]?.id !== pkg.root) throw err("schema", { what: "root" });
  return { format, pkg, blobs, signing };
}

/* ------------------------------------------------------------------ format 1 (read only, frozen; spec §9.7.2) */

/** `package.json` of format 1 written again from its known keys, without the signature (what its digest covers). */
export function v1Json(o: Obj): string {
  const s = writeString;
  const parts: string[] = [];
  const put = (k: string, v: string) => parts.push(`${s(k)}:${v}`);
  const intOf = (v: JValue | undefined) => String(v);
  put("format", intOf(o["format"]));
  for (const k of ["publisher", "publisherName", "root", "title"]) put(k, s(o[k] as string));
  put("edition", intOf(o["edition"]));
  put("printing", intOf(o["printing"]));
  put("variant", s(o["variant"] as string));
  put("publishedAt", intOf(o["publishedAt"]));
  const rows = (o["resources"] as JValue[]).map((r0) => {
    const r = r0 as Obj;
    const body = r["body"] === undefined ? {} : (r["body"] as Obj);
    const tags = (r["tags"] as string[] | undefined) ?? [];
    return (
      "{" +
      [
        `"id":${s(r["id"] as string)}`,
        `"kind":${s(r["kind"] as string)}`,
        `"parent":${r["parent"] === undefined || r["parent"] === null ? "null" : s(r["parent"] as string)}`,
        `"pos":${intOf(r["pos"])}`,
        `"name":${s(r["name"] as string)}`,
        `"description":${s((r["description"] as string | undefined) ?? "")}`,
        `"tags":[${tags.map(s).join(",")}]`,
        `"body":${writeCanonical(body)}`,
      ].join(",") +
      "}"
    );
  });
  put("resources", `[${rows.join(",")}]`);
  const sealed = ((o["sealed"] as Obj[] | undefined) ?? []).map(
    (x) =>
      `{"resource":${s(x["resource"] as string)},"field":${s(x["field"] as string)},"salt":${s(x["salt"] as string)},"hashes":[${(x["hashes"] as string[]).map(s).join(",")}],"value":${s(x["value"] as string)}}`,
  );
  put("sealed", `[${sealed.join(",")}]`);
  if (typeof o["publisherKey"] === "string") put("publisherKey", s(o["publisherKey"]));
  const l = o["letter"];
  if (isObject(l)) {
    const lp: string[] = [];
    lp.push(`"id":${s(l["id"] as string)}`);
    lp.push(`"subject":${s((l["subject"] as string | undefined) ?? "")}`);
    lp.push(`"comment":${s((l["comment"] as string | undefined) ?? "")}`);
    if (typeof l["due"] === "string") lp.push(`"due":${s(l["due"])}`);
    lp.push(`"to":[${((l["to"] as string[] | undefined) ?? []).map(s).join(",")}]`);
    lp.push(`"tasks":[${((l["tasks"] as JValue[] | undefined) ?? []).map(writeCanonical).join(",")}]`);
    if (typeof l["inReplyTo"] === "string") lp.push(`"inReplyTo":${s(l["inReplyTo"])}`);
    if (l["reply"] !== undefined && l["reply"] !== null) lp.push(`"reply":${writeCanonical(l["reply"])}`);
    const pages = (l["pages"] as Obj | undefined) ?? {};
    lp.push(`"pages":${writeCanonical(pages)}`);
    put("letter", `{${lp.join(",")}}`);
  }
  return `{${parts.join(",")}}`;
}

/** Format 1's signature (the publisher's key signs directly, `onedesk-package/1`). */
function verifyV1(o: Obj, pkg: PackageFile, blobs: string[]): Signing {
  const key = typeof o["publisherKey"] === "string" ? o["publisherKey"] : null;
  const sig = typeof o["signature"] === "string" ? o["signature"] : null;
  if (key === null && sig === null) return { status: "unsigned" };
  if (key === null || sig === null) return { status: "invalid", why: { code: "badSignature" } };
  const names = [...blobs].sort();
  const msg = ["onedesk-package/1", pkg.root, String(pkg.edition), String(pkg.printing), pkg.variant, sha256Hex(utf8(v1Json(o))), names.join(",")].join("\n");
  if (!verify(key, utf8(msg), sig)) return { status: "invalid", why: { code: "badSignature" } };
  return { status: "valid", publicKey: key, fingerprint: fingerprint(key) ?? "", name: pkg.publisherName, by: null };
}
