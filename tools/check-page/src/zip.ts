/**
 * The strict zip reader of `crates/formats/src/zip.rs` (spec §9.1, Z1–Z12): no encryption, no zip64, one part; every
 * name a plain relative path; local headers agree with the central directory; sizes and CRC-32 must match. Packages
 * and letters are stored only; deflate (for plugin packages) only when the limits allow it.
 */
import { err } from "./crypto";
import { inflateRaw } from "./inflate";

export type Entry = { name: string; data: Uint8Array };

export type Limits = { maxBytes: number; maxEntries: number; allowDeflate: boolean; allowDescriptor: boolean };

/** A package or a letter (`package::LIMITS`). */
export const PACKAGE_LIMITS: Limits = { maxBytes: 512 * 1024 * 1024, maxEntries: 50_000 + 2, allowDeflate: false, allowDescriptor: false };

const LOCAL = 0x04034b50;
const CENTRAL = 0x02014b50;
const END = 0x06054b50;

let crcTable: Uint32Array | null = null;

export function crc32(data: Uint8Array): number {
  if (!crcTable) {
    crcTable = new Uint32Array(256);
    for (let n = 0; n < 256; n++) {
      let c = n;
      for (let k = 0; k < 8; k++) c = c & 1 ? 0xedb88320 ^ (c >>> 1) : c >>> 1;
      crcTable[n] = c >>> 0;
    }
  }
  let c = 0xffffffff;
  for (let i = 0; i < data.length; i++) c = crcTable[(c ^ data[i]!) & 0xff]! ^ (c >>> 8);
  return (c ^ 0xffffffff) >>> 0;
}

/** AppleDouble `._*`, `.DS_Store`, `__MACOSX`: never part of a package (Z12). */
export function isJunk(segment: string): boolean {
  return segment.startsWith("._") || segment === ".DS_Store" || segment === "__MACOSX";
}

/** Z9: a plain relative path; `false` for junk (Z12). */
function safeName(name: string): boolean {
  if (name === "" || name.startsWith("/") || name.includes("\\") || name.includes("\0") || name.includes(":")) throw err("unsafePath", { detail: name });
  const trimmed = name.endsWith("/") ? name.slice(0, -1) : name;
  for (const seg of trimmed.split("/")) {
    if (seg === "" || seg === "." || seg === "..") throw err("unsafePath", { detail: name });
    if (isJunk(seg)) return false;
  }
  return true;
}

const names = new TextDecoder("utf-8", { fatal: true, ignoreBOM: true });

type Central = { name: string; dir: boolean; flags: number; method: number; crc: number; csize: number; size: number; local: number };

/** Every check of Z1–Z12; entries in the order of the central directory, directories and junk left out. */
export async function readZip(b: Uint8Array, limits: Limits): Promise<Entry[]> {
  const dv = new DataView(b.buffer, b.byteOffset, b.byteLength);
  const u16 = (i: number) => {
    if (i < 0 || i + 2 > b.length) throw err("corrupt");
    return dv.getUint16(i, true);
  };
  const u32 = (i: number) => {
    if (i < 0 || i + 4 > b.length) throw err("corrupt");
    return dv.getUint32(i, true);
  };
  if (b.length > limits.maxBytes) throw err("tooBig");
  // Z1
  if (b.length < 22) throw err("notZip");
  const from = Math.max(0, b.length - (22 + 0xffff));
  let eocd = -1;
  for (let i = b.length - 22; i >= from; i--) {
    if (u32(i) === END && i + 22 + u16(i + 20) === b.length) {
      eocd = i;
      break;
    }
  }
  if (eocd < 0) throw err("notZip");
  // Z2
  const disk = u16(eocd + 4);
  const cdDisk = u16(eocd + 6);
  const here = u16(eocd + 8);
  const total = u16(eocd + 10);
  const cdSize = u32(eocd + 12);
  const cdOff = u32(eocd + 16);
  if (disk !== 0 || cdDisk !== 0 || here !== total || total === 0xffff || cdOff === 0xffffffff || cdSize === 0xffffffff) throw err("unsupported");
  // Z3
  if (total > limits.maxEntries) throw err("tooBig");
  // Z4
  const cdStart = cdOff;
  const cdEnd = cdStart + cdSize;
  if (cdEnd > eocd) throw err("corrupt");
  let at = cdStart;
  const list: Central[] = [];
  let declared = 0;
  for (let k = 0; k < total; k++) {
    if (at + 46 > cdEnd || u32(at) !== CENTRAL) throw err("corrupt");
    const madeBy = u16(at + 4);
    const flags = u16(at + 8);
    const method = u16(at + 10);
    const crc = u32(at + 16);
    const csize = u32(at + 20);
    const size = u32(at + 24);
    const nlen = u16(at + 28);
    const xlen = u16(at + 30);
    const clen = u16(at + 32);
    const diskStart = u16(at + 34);
    const external = u32(at + 38);
    const local = u32(at + 42);
    if (at + 46 + nlen > b.length) throw err("corrupt");
    const nameBytes = b.subarray(at + 46, at + 46 + nlen);
    at += 46 + nlen + xlen + clen;
    if (at > cdEnd) throw err("corrupt");
    // Z2
    if (diskStart !== 0 || csize === 0xffffffff || size === 0xffffffff || local === 0xffffffff) throw err("unsupported");
    // Z5
    if (flags & 0x0001 || flags & 0x0040 || (flags & 0x0008 && !limits.allowDescriptor)) throw err("unsupported");
    // Z9
    let name: string;
    try {
      name = names.decode(nameBytes);
    } catch {
      throw err("unsafePath");
    }
    // Z11: a Unix link.
    if (madeBy >> 8 === 3 && ((external >>> 16) & 0o170000) === 0o120000) throw err("unsafePath", { detail: name });
    if (!safeName(name)) continue; // Z12
    const dir = name.endsWith("/");
    // Z6
    if (!dir && method !== 0 && !(method === 8 && limits.allowDeflate)) throw err("unsupported", { detail: name });
    declared += size;
    list.push({ name, dir, flags, method, crc, csize, size, local });
  }
  // Z3
  if (declared > limits.maxBytes) throw err("tooBig");
  // Z10
  const seen = new Set<string>();
  for (const c of list) {
    if (c.dir) continue;
    const key = c.name.toLowerCase();
    if (seen.has(key)) throw err("duplicateEntry", { detail: c.name });
    seen.add(key);
  }
  const out: Entry[] = [];
  for (const c of list) {
    if (c.dir) continue;
    // Z7
    const l = c.local;
    if (l + 30 > cdStart || u32(l) !== LOCAL) throw err("corrupt", { detail: c.name });
    const lflags = u16(l + 6);
    const lmethod = u16(l + 8);
    const lcrc = u32(l + 14);
    const lcsize = u32(l + 18);
    const lsize = u32(l + 22);
    const lnlen = u16(l + 26);
    const lxlen = u16(l + 28);
    if (l + 30 + lnlen > b.length) throw err("corrupt", { detail: c.name });
    const lname = b.subarray(l + 30, l + 30 + lnlen);
    const cname = new TextEncoder().encode(c.name);
    const descriptor = (c.flags & 0x0008) !== 0;
    const sameName = lname.length === cname.length && lname.every((x, i) => x === cname[i]);
    if (!sameName || lmethod !== c.method || lflags & 0x0041 || ((lflags & 0x0008) !== 0) !== descriptor || (!descriptor && (lcrc !== c.crc || lcsize !== c.csize || lsize !== c.size))) {
      throw err("corrupt", { detail: c.name });
    }
    const start = l + 30 + lnlen + lxlen;
    const end = start + c.csize;
    if (end > cdStart || end > b.length) throw err("corrupt", { detail: c.name });
    const raw = b.subarray(start, end);
    // Z8
    let data: Uint8Array;
    if (c.method === 0) data = raw.slice();
    else {
      try {
        data = await inflateRaw(raw, c.size + 1);
      } catch {
        throw err("corrupt", { detail: c.name });
      }
    }
    if ((c.method === 0 && c.csize !== c.size) || data.length !== c.size || crc32(data) !== c.crc) throw err("corrupt", { detail: c.name });
    out.push({ name: c.name, data });
  }
  return out;
}

/** Stored entries sorted by name, as `zip::write_stored` writes them (tests build changed letters with it). */
export function writeStored(entries: Entry[]): Uint8Array {
  const enc = new TextEncoder();
  const sorted = [...entries].sort((a, b) => {
    const x = enc.encode(a.name);
    const y = enc.encode(b.name);
    for (let i = 0; i < Math.min(x.length, y.length); i++) if (x[i] !== y[i]) return x[i]! - y[i]!;
    return x.length - y.length;
  });
  const parts: number[] = [];
  const central: number[] = [];
  const le16 = (a: number[], v: number) => a.push(v & 0xff, (v >>> 8) & 0xff);
  const le32 = (a: number[], v: number) => a.push(v & 0xff, (v >>> 8) & 0xff, (v >>> 16) & 0xff, (v >>> 24) & 0xff);
  for (const e of sorted) {
    const offset = parts.length;
    const crc = crc32(e.data);
    const n = enc.encode(e.name);
    le32(parts, LOCAL);
    le16(parts, 20);
    le16(parts, 0x0800);
    le16(parts, 0);
    le32(parts, 0);
    le32(parts, crc);
    le32(parts, e.data.length);
    le32(parts, e.data.length);
    le16(parts, n.length);
    le16(parts, 0);
    parts.push(...n);
    for (const x of e.data) parts.push(x);
    le32(central, CENTRAL);
    le16(central, 20);
    le16(central, 20);
    le16(central, 0x0800);
    le16(central, 0);
    le32(central, 0);
    le32(central, crc);
    le32(central, e.data.length);
    le32(central, e.data.length);
    le16(central, n.length);
    for (let i = 0; i < 8; i++) central.push(0);
    le32(central, 0);
    le32(central, offset);
    central.push(...n);
  }
  const start = parts.length;
  parts.push(...central);
  le32(parts, END);
  le32(parts, 0);
  le16(parts, sorted.length);
  le16(parts, sorted.length);
  le32(parts, central.length);
  le32(parts, start);
  le16(parts, 0);
  return Uint8Array.from(parts);
}
