/**
 * The embedded letter of a readable letter (spec §25.1, §25.4 C1), as `unwrap` in `crates/formats/src/readable.rs`:
 * the file specification named `onedesk-letter.odletter` (the last one: a later update wins), else the last
 * `/EmbeddedFile` stream that is a zip. Objects inside object streams are read too; a stream may be stored or
 * `/FlateDecode`d. Only as much of PDF as this needs.
 */
import { err } from "./crypto";
import { inflateZlib } from "./inflate";

export const LETTER_NAME = "onedesk-letter.odletter";
export const MAX_PDF_BYTES = 512 * 1024 * 1024;

type B = Uint8Array;

const latin = (s: string): B => Uint8Array.from(s, (c) => c.charCodeAt(0));
const ascii = (b: B): string => {
  let s = "";
  for (const x of b) s += String.fromCharCode(x);
  return s;
};
const lossy = new TextDecoder("utf-8");

/** First index of `needle` in `hay[from..to)`, or -1. */
export function find(hay: B, needle: B, from = 0, to = hay.length): number {
  const first = needle[0]!;
  const last = to - needle.length;
  for (let i = hay.indexOf(first, from); i !== -1 && i <= last; i = hay.indexOf(first, i + 1)) {
    let ok = true;
    for (let k = 1; k < needle.length; k++) {
      if (hay[i + k] !== needle[k]) {
        ok = false;
        break;
      }
    }
    if (ok) return i;
  }
  return -1;
}

const isWs = (b: number | undefined) => b === 0x20 || b === 0x0a || b === 0x0d || b === 0x09 || b === 0x0c || b === 0x00;
const isDelim = (b: number | undefined) =>
  b === 0x28 || b === 0x29 || b === 0x3c || b === 0x3e || b === 0x5b || b === 0x5d || b === 0x7b || b === 0x7d || b === 0x2f || b === 0x25;
const isDigit = (b: number | undefined) => b !== undefined && b >= 0x30 && b <= 0x39;

function trim(v: B): B {
  let s = 0;
  while (s < v.length && isWs(v[s])) s++;
  let e = v.length;
  while (e > s && isWs(v[e - 1])) e--;
  return v.subarray(s, e);
}

function startsWith(v: B, p: string, at = 0): boolean {
  if (at + p.length > v.length) return false;
  for (let k = 0; k < p.length; k++) if (v[at + k] !== p.charCodeAt(k)) return false;
  return true;
}

function eq(v: B | undefined, s: string): boolean {
  return v !== undefined && v.length === s.length && startsWith(v, s);
}

/** Past whitespace and comments. */
function skipWs(s: B, i: number): number {
  while (i < s.length) {
    if (isWs(s[i])) i++;
    else if (s[i] === 0x25) {
      while (i < s.length && s[i] !== 0x0a && s[i] !== 0x0d) i++;
    } else break;
  }
  return i;
}

function word(s: B, at: number): number {
  let j = at;
  while (j < s.length && !isWs(s[j]) && !isDelim(s[j])) j++;
  return j;
}

/** The end of the value starting at `i` (after whitespace), or -1. */
function valueEnd(s: B, i0: number, depth = 0): number {
  if (depth > 512) return -1;
  const i = skipWs(s, i0);
  if (i >= s.length) return -1;
  const c = s[i];
  if (c === 0x3c && s[i + 1] === 0x3c) {
    let j = i + 2;
    for (;;) {
      j = skipWs(s, j);
      if (s[j] === 0x3e && s[j + 1] === 0x3e) return j + 2;
      j = valueEnd(s, j, depth + 1);
      if (j < 0) return -1;
    }
  }
  if (c === 0x3c) {
    const p = s.indexOf(0x3e, i + 1);
    return p < 0 ? -1 : p + 1;
  }
  if (c === 0x5b) {
    let j = i + 1;
    for (;;) {
      j = skipWs(s, j);
      if (j >= s.length) return -1;
      if (s[j] === 0x5d) return j + 1;
      j = valueEnd(s, j, depth + 1);
      if (j < 0) return -1;
    }
  }
  if (c === 0x28) {
    let d = 0;
    let j = i;
    while (j < s.length) {
      const x = s[j];
      if (x === 0x5c) j++;
      else if (x === 0x28) d++;
      else if (x === 0x29) {
        d--;
        if (d === 0) return j + 1;
      }
      j++;
    }
    return -1;
  }
  if (c === 0x2f) return word(s, i + 1);
  const end = word(s, i);
  if (end === i) return -1;
  // `n g R`
  let allDigits = true;
  for (let k = i; k < end; k++) if (!isDigit(s[k])) allDigits = false;
  if (allDigits) {
    const a = skipWs(s, end);
    const b = word(s, a);
    let digits = b > a;
    for (let k = a; k < b; k++) if (!isDigit(s[k])) digits = false;
    if (digits) {
      const r = skipWs(s, b);
      if (s[r] === 0x52 && (r + 1 >= s.length || isWs(s[r + 1]) || isDelim(s[r + 1]))) return r + 1;
    }
  }
  return end;
}

/** A dictionary's entries in order, each value as its bytes. */
class Dict {
  constructor(readonly entries: [string, B][]) {}

  static parse(v0: B | undefined): Dict | null {
    if (!v0) return null;
    const v = trim(v0);
    if (!startsWith(v, "<<")) return null;
    const out: [string, B][] = [];
    let i = 2;
    for (;;) {
      i = skipWs(v, i);
      if (startsWith(v, ">>", i)) return new Dict(out);
      if (v[i] !== 0x2f) return null;
      const ke = valueEnd(v, i);
      if (ke < 0) return null;
      const key = lossy.decode(v.subarray(i + 1, ke));
      const ve = valueEnd(v, ke);
      if (ve < 0) return null;
      out.push([key, trim(v.subarray(ke, ve))]);
      i = ve;
    }
  }

  get(k: string): B | undefined {
    for (let x = this.entries.length - 1; x >= 0; x--) if (this.entries[x]![0] === k) return this.entries[x]![1];
    return undefined;
  }
}

const parseUint = (v: B | undefined): number | null => {
  if (!v) return null;
  const s = ascii(trim(v));
  return /^\d+$/.test(s) ? Number(s) : null;
};

/** `n g R` → n. */
function refOf(v: B | undefined): number | null {
  if (!v) return null;
  const parts = ascii(trim(v)).split(/[ \t\n\r\f\v]+/).filter((x) => x !== "");
  if (parts.length !== 3 || parts[2] !== "R" || !/^\d+$/.test(parts[0]!) || !/^\d+$/.test(parts[1]!)) return null;
  const n = Number(parts[0]);
  const g = Number(parts[1]);
  return n <= 0xffffffff && g <= 0xffff ? n : null;
}

function literal(s: B): number[] {
  const out: number[] = [];
  let i = 0;
  while (i < s.length) {
    if (s[i] !== 0x5c) {
      out.push(s[i]!);
      i++;
      continue;
    }
    i++;
    if (i >= s.length) break;
    const c = s[i]!;
    if (c === 0x6e) out.push(0x0a);
    else if (c === 0x72) out.push(0x0d);
    else if (c === 0x74) out.push(0x09);
    else if (c === 0x62) out.push(8);
    else if (c === 0x66) out.push(12);
    else if (c === 0x0d) {
      if (s[i + 1] === 0x0a) i++;
    } else if (c === 0x0a) {
      // a line continuation
    } else if (c >= 0x30 && c <= 0x37) {
      let v = 0;
      let k = 0;
      while (k < 3 && i < s.length && s[i]! >= 0x30 && s[i]! <= 0x37) {
        v = v * 8 + (s[i]! - 0x30);
        i++;
        k++;
      }
      out.push(v & 0xff);
      continue;
    } else out.push(c);
    i++;
  }
  return out;
}

/** A string's text: `(…)` with its escapes, or `<hex>`; UTF-16BE with a byte order mark is decoded. */
function textOf(v0: B | undefined): string | null {
  if (!v0) return null;
  const v = trim(v0);
  let raw: number[];
  if (v[0] === 0x28 && v[v.length - 1] === 0x29 && v.length >= 2) raw = literal(v.subarray(1, v.length - 1));
  else if (v[0] === 0x3c && v[v.length - 1] === 0x3e && !startsWith(v, "<<") && v.length >= 2) {
    const hexd: number[] = [];
    for (const b of v.subarray(1, v.length - 1)) if (!isWs(b)) hexd.push(b);
    raw = [];
    for (let k = 0; k < hexd.length; k += 2) {
      let s = String.fromCharCode(hexd[k]!) + (k + 1 < hexd.length ? String.fromCharCode(hexd[k + 1]!) : "0");
      if (!/^[0-9a-fA-F]{2}$/.test(s)) return null;
      raw.push(parseInt(s, 16));
      s = "";
    }
  } else return null;
  if (raw[0] === 0xfe && raw[1] === 0xff) {
    const units: number[] = [];
    for (let k = 2; k + 1 < raw.length; k += 2) units.push((raw[k]! << 8) | raw[k + 1]!);
    // Rust's String::from_utf16: a lone surrogate is an error.
    for (let k = 0; k < units.length; k++) {
      const u = units[k]!;
      if (u >= 0xd800 && u <= 0xdbff) {
        const lo = units[k + 1];
        if (lo === undefined || lo < 0xdc00 || lo > 0xdfff) return null;
        k++;
      } else if (u >= 0xdc00 && u <= 0xdfff) return null;
    }
    let out = "";
    for (const u of units) out += String.fromCharCode(u);
    return out;
  }
  return lossy.decode(Uint8Array.from(raw));
}

/** One object: its number, and where its value is (in the file, or in a decompressed object stream). */
type Obj = { num: number; src: B; at: number; inFile: boolean };

function objValue(o: Obj): B {
  const end = valueEnd(o.src, o.at);
  return o.src.subarray(o.at, end < 0 ? o.at : end);
}

function objDict(o: Obj): Dict | null {
  return Dict.parse(objValue(o));
}

/** The `n` of `n g` before an `obj` at `at`. */
function objHeader(s: B, at: number): number | null {
  let j = at;
  const backWord = (): [number, number] | null => {
    while (j > 0 && isWs(s[j - 1])) j--;
    const e = j;
    while (j > 0 && isDigit(s[j - 1])) j--;
    return j < e ? [j, e] : null;
  };
  const g = backWord();
  if (!g) return null;
  const n = backWord();
  if (!n) return null;
  if (j > 0 && !isWs(s[j - 1]) && !isDelim(s[j - 1])) return null;
  const num = Number(ascii(s.subarray(n[0], n[1])));
  const gen = Number(ascii(s.subarray(g[0], g[1])));
  if (num > 0xffffffff || gen > 0xffff) return null;
  return num;
}

const OBJ = latin("obj");
const STREAM = "stream";
const ENDSTREAM = latin("endstream");

class Doc {
  objs: Obj[] = [];
  constructor(readonly pdf: B) {}

  static async open(pdf: B): Promise<Doc> {
    const d = new Doc(pdf);
    d.objs = d.fileObjects();
    const inner = await d.streamObjects();
    d.objs.push(...inner);
    return d;
  }

  /** Every `n g obj` in the file, in order; a stream's data is passed over. */
  fileObjects(): Obj[] {
    const s = this.pdf;
    const out: Obj[] = [];
    let i = 0;
    for (;;) {
      const at = find(s, OBJ, i);
      if (at < 0) break;
      i = at + 3;
      if (at >= 3 && s[at - 3] === 0x65 && s[at - 2] === 0x6e && s[at - 1] === 0x64) continue;
      if (at + 3 < s.length && !isWs(s[at + 3]) && !isDelim(s[at + 3])) continue;
      const num = objHeader(s, at);
      if (num === null) continue;
      const o: Obj = { num, src: s, at: at + 3, inFile: true };
      const end = valueEnd(s, o.at);
      if (end >= 0) {
        const k = skipWs(s, end);
        if (startsWith(s, STREAM, k)) {
          const dict = Dict.parse(s.subarray(o.at, end));
          const direct = dict ? parseUint(dict.get("Length")) : null;
          const body = k + 6;
          if (direct !== null && body + direct <= s.length && find(s, ENDSTREAM, body + direct, Math.min(body + direct + 40, s.length)) >= 0) i = body + direct;
          else {
            const e = find(s, ENDSTREAM, body);
            i = e >= 0 ? e : s.length;
          }
        }
      }
      out.push(o);
    }
    return out;
  }

  /** The objects inside the object streams (`/Type /ObjStm`). */
  async streamObjects(): Promise<Obj[]> {
    const inner: Obj[] = [];
    for (const o of this.objs) {
      const d = objDict(o);
      if (!d || !eq(trimOpt(d.get("Type")), "/ObjStm")) continue;
      let data: B | null;
      try {
        data = await this.streamData(o);
      } catch {
        continue;
      }
      if (!data) continue;
      const n = parseUint(d.get("N")) ?? 0;
      const first = parseUint(d.get("First")) ?? 0;
      const head = lossy.decode(data.subarray(0, Math.min(first, data.length)));
      const nums = head
        .split(/[ \t\n\r\f]+/)
        .filter((x) => /^\d+$/.test(x))
        .map(Number);
      for (let k = 0; k + 1 < nums.length && k / 2 < n; k += 2) {
        const num = nums[k]!;
        const off = nums[k + 1]!;
        if (first + off < data.length) inner.push({ num, src: data, at: first + off, inFile: false });
      }
    }
    return inner;
  }

  /** The latest object `n`: the last in the file, else one in an object stream. */
  object(n: number): Obj | undefined {
    for (let k = this.objs.length - 1; k >= 0; k--) if (this.objs[k]!.inFile && this.objs[k]!.num === n) return this.objs[k];
    for (let k = this.objs.length - 1; k >= 0; k--) if (this.objs[k]!.num === n) return this.objs[k];
    return undefined;
  }

  /** The data of a stream object, decoded (none or `/FlateDecode`); `null` when it is not a stream. */
  async streamData(o: Obj): Promise<B | null> {
    if (!o.inFile) return null;
    const s = o.src;
    const end = valueEnd(s, o.at);
    if (end < 0) return null;
    const d = Dict.parse(s.subarray(o.at, end));
    if (!d) return null;
    const k = skipWs(s, end);
    if (!startsWith(s, STREAM, k)) return null;
    let start = k + 6;
    if (s[start] === 0x0d) start++;
    if (s[start] === 0x0a) start++;
    let len: number | null = null;
    const lv = d.get("Length");
    if (lv) {
      const r = refOf(lv);
      if (r !== null) {
        const x = this.object(r);
        len = x ? parseUint(objValue(x)) : null;
      } else len = parseUint(lv);
    }
    let raw: B;
    if (len !== null && start + len <= s.length && find(s, ENDSTREAM, start + len, Math.min(start + len + 32, s.length)) >= 0) raw = s.subarray(start, start + len);
    else {
      // A wrong length: up to `endstream`, without the line end before it.
      const e = find(s, ENDSTREAM, start);
      if (e < 0) throw err("corrupt", { detail: "no endstream" });
      raw = s.subarray(start, e);
      if (raw[raw.length - 1] === 0x0a) raw = raw.subarray(0, raw.length - 1);
      if (raw[raw.length - 1] === 0x0d) raw = raw.subarray(0, raw.length - 1);
    }
    const fv = d.get("Filter");
    const filter = fv ? ascii(trim(fv)).replace(/[[\]]/g, "").trim() : "";
    if (filter === "") return raw.slice();
    if (filter === "/FlateDecode" || filter === "/Fl") {
      try {
        return await inflateZlib(raw, MAX_PDF_BYTES);
      } catch (e) {
        throw err(e instanceof Error && e.message === "too big" ? "tooBig" : "corrupt");
      }
    }
    throw err("unsupported", { detail: `filter ${filter}` });
  }
}

function trimOpt(v: B | undefined): B | undefined {
  return v ? trim(v) : undefined;
}

/**
 * The letter embedded in `pdf` (C1). Throws `noLetter` when there is none, or `corrupt` / `unsupported` / `tooBig`
 * when a stream it must read cannot be read (as the reference implementation does).
 */
export async function unwrap(pdf: B): Promise<B> {
  if (pdf.length > MAX_PDF_BYTES) throw err("tooBig");
  if (find(pdf, latin("%PDF-"), 0, Math.min(pdf.length, 1024)) < 0) throw err("noLetter");
  const doc = await Doc.open(pdf);
  let found: number | null = null;
  for (const o of doc.objs) {
    const d = objDict(o);
    if (!d) continue;
    const named = ["F", "UF"].some((k) => textOf(d.get(k)) === LETTER_NAME);
    if (!named) continue;
    const ef = Dict.parse(d.get("EF"));
    if (ef) {
      const n = refOf(ef.get("F") ?? ef.get("UF"));
      if (n !== null) found = n;
    }
  }
  if (found !== null) {
    const o = doc.object(found);
    if (o) {
      const data = await doc.streamData(o);
      if (data) return data;
    }
  }
  // Else: the last embedded file that is a zip (a reader that lost the name tree).
  let last: B | null = null;
  for (const o of doc.objs) {
    const d = objDict(o);
    if (!d || !eq(trimOpt(d.get("Type")), "/EmbeddedFile")) continue;
    const data = await doc.streamData(o);
    if (data && data[0] === 0x50 && data[1] === 0x4b) last = data;
  }
  if (!last) throw err("noLetter");
  return last;
}
