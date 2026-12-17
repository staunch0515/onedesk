/**
 * The browser as a device (stage 4.5 §8.2): the few identity formats the web login needs, written again in TypeScript
 * from `crates/formats` (b32, recovery, keys, doc, card2, identity). Everything here is checked against data the Rust
 * side made (`identity-vectors.json`, written and checked by `crates/host/tests/web_vectors.rs`).
 *
 * WebCrypto only: Ed25519 for signing, SHA-256 for fingerprints. The root key from a recovery card lives only inside
 * `recoverCard` and is never stored (网-8).
 */

const ALPHABET = "0123456789ABCDEFGHJKMNPQRSTVWXYZ";

/** One character as people type it: either case; `I`, `L` read as 1, `O` as 0. */
function value(c: string): number | null {
  let u = c.toUpperCase();
  if (u === "I" || u === "L") u = "1";
  if (u === "O") u = "0";
  const i = ALPHABET.indexOf(u);
  return i < 0 ? null : i;
}

/** Text made canonical: spaces and dashes dropped, look-alikes mapped; null when another character is in it. */
export function normalize(text: string): string | null {
  let out = "";
  for (const c of text) {
    if (/\s/.test(c) || c === "-") continue;
    const v = value(c);
    if (v === null) return null;
    out += ALPHABET[v];
  }
  return out;
}

export function encodeBits(bytes: Uint8Array, chars: number): string {
  const bit = (i: number) => ((bytes[i >> 3] ?? 0) >> (7 - (i % 8))) & 1;
  let out = "";
  for (let c = 0; c < chars; c++) {
    let v = 0;
    for (let k = 0; k < 5; k++) v = (v << 1) | bit(c * 5 + k);
    out += ALPHABET[v];
  }
  return out;
}

export function decodeBits(text: string): Uint8Array | null {
  const vals: number[] = [];
  for (const c of text) {
    const v = value(c);
    if (v === null) return null;
    vals.push(v);
  }
  const bits = vals.length * 5;
  const out = new Uint8Array(bits >> 3);
  for (let i = 0; i < out.length * 8; i++) {
    const b = (vals[Math.floor(i / 5)]! >> (4 - (i % 5))) & 1;
    out[i >> 3]! |= b << (7 - (i % 8));
  }
  return out;
}

export function grouped(s: string, n: number): string {
  const parts: string[] = [];
  for (let i = 0; i < s.length; i += n) parts.push(s.slice(i, i + n));
  return parts.join("-");
}

export function hex(bytes: Uint8Array): string {
  return Array.from(bytes, (b) => b.toString(16).padStart(2, "0")).join("");
}

export function unhex(text: string): Uint8Array | null {
  if (text.length % 2 !== 0 || !/^[0-9a-fA-F]*$/.test(text)) return null;
  const out = new Uint8Array(text.length / 2);
  for (let i = 0; i < out.length; i++) out[i] = parseInt(text.slice(i * 2, i * 2 + 2), 16);
  return out;
}

const utf8 = (s: string) => new TextEncoder().encode(s);
/** WebCrypto takes bytes backed by a plain ArrayBuffer; every array here is one. */
const bytesOf = (b: Uint8Array) => b as Uint8Array<ArrayBuffer>;

export async function sha256(bytes: Uint8Array): Promise<Uint8Array> {
  return new Uint8Array(await crypto.subtle.digest("SHA-256", bytesOf(bytes)));
}

/** A fingerprint without spaces, lower case (how ids are compared). */
export function compact(fingerprint: string): string {
  return fingerprint.replace(/\s+/g, "").toLowerCase();
}

/** `keys::fingerprint`: the first 16 bytes of SHA-256 of the public key, upper-case hex in groups of 4. */
export async function fingerprint(publicKeyHex: string): Promise<string> {
  const b = unhex(publicKeyHex);
  if (!b || b.length !== 32) throw new Error("badKey");
  const h = hex((await sha256(b)).slice(0, 16)).toUpperCase();
  return h.match(/.{4}/g)!.join(" ");
}

/** `identity::check_code`: the 12 characters both screens show when a device asks to join. */
export async function checkCode(device: string): Promise<string> {
  return grouped(encodeBits(await sha256(utf8(compact(device))), 12), 4);
}

/** An identity number as people type it, canonical (`ABCD2345`); null when it is not one. */
export function canonicalNumber(text: string): string | null {
  const n = normalize(text);
  return n && n.length === 8 ? n : null;
}

// ---- Recovery card ----

const GROUPS = 13;

async function checkChar(index: number, group: string): Promise<string> {
  const msg = new Uint8Array([...utf8("onedesk-recovery/1"), index, ...utf8(group)]);
  return encodeBits(await sha256(msg), 1);
}

export type RecoveryResult = { seed: Uint8Array } | { error: "length" } | { error: "group"; group: number };

/** `recovery::decode`: the root seed from a recovery card as typed; a wrong group is named (1-based). */
export async function decodeRecovery(text: string): Promise<RecoveryResult> {
  const s = normalize(text);
  if (!s || s.length !== GROUPS * 5) return { error: "length" };
  let data = "";
  for (let i = 0; i < GROUPS; i++) {
    const g = s.slice(i * 5, i * 5 + 5);
    const body = g.slice(0, 4);
    if (g[4] !== (await checkChar(i + 1, body))) return { error: "group", group: i + 1 };
    data += body;
  }
  const bytes = decodeBits(data);
  if (!bytes || bytes.length < 32) return { error: "length" };
  return { seed: bytes.slice(0, 32) };
}

// ---- Ed25519 with WebCrypto ----

/** PKCS #8 of an Ed25519 seed (RFC 8410): a fixed prefix, then the 32 bytes. */
const PKCS8_PREFIX = unhex("302e020100300506032b657004220420")!;

export interface SigningKey {
  privateKey: CryptoKey;
  /** Hex of the 32-byte public key. */
  publicKey: string;
}

function fromBase64Url(s: string): Uint8Array {
  const b = atob(s.replace(/-/g, "+").replace(/_/g, "/").padEnd(Math.ceil(s.length / 4) * 4, "="));
  return Uint8Array.from(b, (c) => c.charCodeAt(0));
}

/** A signing key from a 32-byte seed (the root from a recovery card; test keys). Not stored anywhere. */
export async function keyFromSeed(seed: Uint8Array): Promise<SigningKey> {
  const pkcs8 = new Uint8Array([...PKCS8_PREFIX, ...seed]);
  const privateKey = await crypto.subtle.importKey("pkcs8", pkcs8, { name: "Ed25519" }, true, ["sign"]);
  const jwk = await crypto.subtle.exportKey("jwk", privateKey);
  return { privateKey, publicKey: hex(fromBase64Url(jwk.x!)) };
}

/** A new device key; the private half cannot be taken out of the browser. */
export async function newDeviceKey(): Promise<SigningKey> {
  const pair = (await crypto.subtle.generateKey({ name: "Ed25519" }, false, ["sign", "verify"])) as CryptoKeyPair;
  return { privateKey: pair.privateKey, publicKey: hex(new Uint8Array(await crypto.subtle.exportKey("raw", pair.publicKey))) };
}

/** A new X25519 key for letters to this browser (D518); only its public half is used during login. The certificate
 * still carries it (`boxKey` is required), but says the browser opens nothing (D920, `receives: false`): the host
 * device opens and signs for the web version, so nothing is ever sealed to this key. */
export async function newBoxKey(): Promise<{ privateKey: CryptoKey; publicKey: string }> {
  const pair = (await crypto.subtle.generateKey({ name: "X25519" }, false, ["deriveBits"])) as CryptoKeyPair;
  return { privateKey: pair.privateKey, publicKey: hex(new Uint8Array(await crypto.subtle.exportKey("raw", pair.publicKey))) };
}

export async function sign(key: CryptoKey, message: string | Uint8Array): Promise<string> {
  const bytes = typeof message === "string" ? utf8(message) : message;
  return hex(new Uint8Array(await crypto.subtle.sign({ name: "Ed25519" }, key, bytesOf(bytes))));
}

export async function verify(publicKeyHex: string, message: string, signatureHex: string): Promise<boolean> {
  const pub = unhex(publicKeyHex);
  const sig = unhex(signatureHex);
  if (!pub || !sig) return false;
  const k = await crypto.subtle.importKey("raw", bytesOf(pub), { name: "Ed25519" }, false, ["verify"]);
  return crypto.subtle.verify({ name: "Ed25519" }, k, bytesOf(sig), utf8(message));
}

// ---- Signed notes ----

export interface Doc {
  signed: string;
  signature: string;
}

/** `Doc::make`: the body as JSON text, signed as `<domain>\n<signed>`. */
export async function makeDoc(body: unknown, domain: string, key: CryptoKey): Promise<Doc> {
  const signed = JSON.stringify(body);
  return { signed, signature: await sign(key, `${domain}\n${signed}`) };
}

export const PAIR = "onedesk-pair/1";
export const DEVICE = "onedesk-device/1";
export const CARD = "onedesk-card/2";
export const LOGIN = "onedesk-login/1";
export const REGISTRY = "onedesk-registry/1";

/** The login request a new browser sends (`identity::PairRequest`), signed by its own key; `receives: false` (D920):
 * the computer that approves it writes that into the certificate. */
export async function pairRequest(number: string, name: string, device: SigningKey, boxKey: string, at: number): Promise<Doc> {
  return makeDoc({ number, name, signKey: device.publicKey, boxKey, at, receives: false }, PAIR, device.privateKey);
}

/** The answer to a host's login challenge (`onedesk-login/1`, the host's address, the challenge). */
export function loginAnswer(key: CryptoKey, origin: string, challenge: string): Promise<string> {
  return sign(key, `${LOGIN}\n${origin}\n${challenge}`);
}

/** The registry's `onedesk-sig` header: `<device> <time> <signature>` over method, path, time and the body's SHA-256. */
export async function registrySignature(device: SigningKey, method: string, path: string, at: number, body: string): Promise<string> {
  const digest = hex(await sha256(utf8(body)));
  const sig = await sign(device.privateKey, `${REGISTRY}\n${method} ${path}\n${at}\n${digest}`);
  return `${compact(await fingerprint(device.publicKey))} ${at} ${sig}`;
}

export type RecoverError = "length" | "group" | "badCard" | "notMine";

/**
 * The person's card again, with this browser on it, signed by the root from the recovery card (§8.2 step 2). `cardText`
 * is the latest card (`card2` format 2); every note on it is kept, the serial goes up by one. The root is dropped when
 * this returns.
 */
export async function recoverCard(
  cardText: string,
  code: string,
  device: { publicKey: string; boxKey: string; name: string },
  now: number,
): Promise<{ card: string } | { error: RecoverError; group?: number }> {
  const r = await decodeRecovery(code);
  if ("error" in r) return r.error === "group" ? { error: "group", group: r.group } : { error: "length" };
  let body: Record<string, unknown>;
  try {
    const card = JSON.parse(cardText) as { format?: number; signed?: string };
    if (card.format !== 2 || typeof card.signed !== "string") return { error: "badCard" };
    body = JSON.parse(card.signed) as Record<string, unknown>;
  } catch {
    return { error: "badCard" };
  }
  const root = await keyFromSeed(r.seed);
  r.seed.fill(0);
  const rootFp = await fingerprint(root.publicKey);
  if (compact(rootFp) !== compact(String(body.fingerprint ?? ""))) return { error: "notMine" };
  const cert = {
    root: rootFp,
    rootKey: root.publicKey,
    device: await fingerprint(device.publicKey),
    name: device.name,
    signKey: device.publicKey,
    boxKey: device.boxKey,
    since: now,
    issued: now,
    // D920: this browser opens nothing; the host device does.
    receives: false,
  };
  const devices = [...((body.devices as Doc[] | undefined) ?? []), await makeDoc(cert, DEVICE, root.privateKey)];
  const next = {
    kind: body.kind ?? "person",
    name: body.name ?? "",
    org: body.org ?? "",
    rootKey: root.publicKey,
    fingerprint: rootFp,
    serial: Number(body.serial ?? 0) + 1,
    updatedAt: now,
    devices,
    revoked: body.revoked ?? [],
    previous: body.previous ?? [],
    ...(Array.isArray(body.memberOf) && body.memberOf.length > 0 ? { memberOf: body.memberOf } : {}),
  };
  const doc = await makeDoc(next, CARD, root.privateKey);
  return { card: JSON.stringify({ format: 2, signed: doc.signed, signature: doc.signature }) };
}
