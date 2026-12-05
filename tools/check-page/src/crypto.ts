/**
 * Keys, fingerprints, SHA-256, Ed25519 and Crockford Base32, as `crates/formats/src/keys.rs` and `b32.rs` (spec §12.2,
 * §12.9, §12.12, §25.3). Ed25519 and SHA-256 come from the bundled noble libraries, not WebCrypto (which some
 * browsers lack for Ed25519, and which may be missing under `file://`).
 */
import * as ed from "@noble/ed25519";
import { sha256 as nobleSha256, sha512 } from "@noble/hashes/sha2.js";

ed.hashes.sha512 = sha512;

export function sha256(data: Uint8Array): Uint8Array {
  return nobleSha256(data);
}

/** Lower-case hex. */
export function hex(bytes: Uint8Array): string {
  let s = "";
  for (const b of bytes) s += b.toString(16).padStart(2, "0");
  return s;
}

/** Bytes of a hex string (either case); `null` when it is not hex. */
export function unhex(s: string): Uint8Array | null {
  if (s.length % 2 !== 0 || !/^[0-9a-fA-F]*$/.test(s)) return null;
  const out = new Uint8Array(s.length / 2);
  for (let i = 0; i < out.length; i++) out[i] = parseInt(s.slice(2 * i, 2 * i + 2), 16);
  return out;
}

export function sha256Hex(data: Uint8Array): string {
  return hex(sha256(data));
}

/** Whether `key` (hex) is an Ed25519 public key (a point on the curve). */
export function isPublicKey(key: string): boolean {
  const b = unhex(key);
  if (!b || b.length !== 32) return false;
  try {
    ed.Point.fromBytes(b, true);
    return true;
  } catch {
    return false;
  }
}

/** First 16 bytes of the key's SHA-256, 8 groups of 4 upper-case hex digits (spec §12.2). */
export function fingerprint(publicKeyHex: string): string | null {
  const b = unhex(publicKeyHex);
  if (!b || b.length !== 32) return null;
  const h = hex(sha256(b).slice(0, 16)).toUpperCase();
  return h.match(/.{4}/g)!.join(" ");
}

/** A fingerprint without spaces, lower case (`identity::compact`). */
export function compact(fp: string): string {
  return fp.replace(/\s/g, "").toLowerCase();
}

/** The algorithm's name when `s` is written `<name>:<content>` (7-0 §4.3, D599). */
export function namedAlg(s: string): string | null {
  const at = s.indexOf(":");
  if (at < 0) return null;
  const name = s.slice(0, at);
  const rest = s.slice(at + 1);
  const ok = name.length > 0 && name.length <= 64 && /^[a-z0-9-]+$/.test(name);
  return ok && rest.length > 0 ? name : null;
}

/** The later algorithms this page knows (none yet: only Ed25519, written as hex). */
export const KNOWN_ALGS: readonly string[] = [];

export type Why = { code: string; what?: string; format?: number; known?: number; alg?: string; detail?: string };

export class FormatError extends Error {
  constructor(readonly why: Why) {
    super(why.detail ? `${why.code}: ${why.detail}` : why.code);
  }
}

export const err = (code: string, extra: Partial<Why> = {}): FormatError => new FormatError({ code, ...extra });

export function isTooNew(w: Why): boolean {
  return w.code === "tooNew";
}

/** D599: keys and signatures of algorithms this page knows; `tooNew` (`alg`) otherwise; `ed25519:` → bad signature. */
export function knownAlgs(parts: string[]): void {
  for (const p of parts) {
    const name = namedAlg(p);
    if (name === null) continue;
    if (name === "ed25519") throw err("badSignature");
    if (!KNOWN_ALGS.includes(name)) throw err("tooNew", { what: "alg", alg: name });
  }
}

/** Whether `signatureHex` is `publicKeyHex`'s Ed25519 signature of `message`. */
export function verify(publicKeyHex: string, message: Uint8Array, signatureHex: string): boolean {
  const k = unhex(publicKeyHex);
  const s = unhex(signatureHex);
  if (!k || k.length !== 32 || !s || s.length !== 64) return false;
  try {
    return ed.verify(s, message, k, { zip215: false });
  } catch {
    return false;
  }
}

/** `verify`, saying why not: `tooNew` (`alg`) for an algorithm not known here, else `badSignature`. */
export function checkSig(publicKey: string, message: Uint8Array, signature: string): void {
  knownAlgs([publicKey, signature]);
  if (!verify(publicKey, message, signature)) throw err("badSignature");
}

/* ------------------------------------------------------------------ Crockford Base32 */

export const ALPHABET = "0123456789ABCDEFGHJKMNPQRSTVWXYZ";

/** The first `chars` × 5 bits of `bytes` as Crockford Base32. */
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

export function grouped(s: string, n: number): string {
  return (s.match(new RegExp(`.{1,${n}}`, "g")) ?? []).join("-");
}

/** Text as people type it, canonical: spaces and dashes dropped, either case, `I`/`L` → 1, `O` → 0. */
export function normalizeCode(text: string): string | null {
  let out = "";
  for (const ch of text) {
    if (/\s/.test(ch) || ch === "-") continue;
    let c = ch.toUpperCase();
    if (c === "I" || c === "L") c = "1";
    if (c === "O") c = "0";
    if (!ALPHABET.includes(c) || c.length !== 1) return null;
    out += c;
  }
  return out;
}

/** The check number (核对号, spec §25.3): the letter's SHA-256, first 60 bits, 12 characters in groups of 4. */
export function checkNumber(letter: Uint8Array): string {
  return grouped(encodeBits(sha256(letter), 12), 4);
}
