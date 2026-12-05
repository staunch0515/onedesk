/**
 * JSON as the reference implementation (Rust, `serde_json` 1.0) reads and writes it, as far as checking a letter needs:
 *
 * - `parseJson`: strict (no BOM, no lone surrogate escapes, nesting at most 128 deep, like serde_json). A number whose
 *   lexeme is an integer and safe in JavaScript is a `number`; any other number (a fraction, an exponent, a big
 *   integer) is kept as a `JNum` with its lexeme, so it is neither rounded nor taken for an integer (serde_json does
 *   not take `2.0` for an integer either). Objects have no prototype, so a key `__proto__` is just a key.
 * - `writeCanonical`: what serde_json writes for a `serde_json::Value` without `preserve_order` (object keys in UTF-8
 *   byte order, no whitespace, its string escapes and float notation). Format 1 packages need it: their signature
 *   covers `package.json` written again (spec §9.7.2).
 */

/** A number kept as written (not a safe integer). */
export class JNum {
  constructor(readonly raw: string) {}
  /** Whether the lexeme is an integer (no fraction, no exponent). */
  get isInteger(): boolean {
    return /^-?\d+$/.test(this.raw);
  }
}

export type JValue = null | boolean | number | string | JNum | JValue[] | { [k: string]: JValue };

export class JsonError extends Error {}

const MAX_DEPTH = 128;

export function parseJson(text: string): JValue {
  let i = 0;
  const n = text.length;
  const fail = (what: string): never => {
    throw new JsonError(`${what} at ${i}`);
  };
  const ws = () => {
    while (i < n) {
      const c = text.charCodeAt(i);
      if (c === 0x20 || c === 0x0a || c === 0x0d || c === 0x09) i++;
      else break;
    }
  };
  const value = (depth: number): JValue => {
    ws();
    if (i >= n) fail("end of text");
    const c = text[i];
    if (c === "{") {
      if (depth >= MAX_DEPTH) fail("too deep");
      i++;
      const out: { [k: string]: JValue } = Object.create(null) as { [k: string]: JValue };
      ws();
      if (text[i] === "}") {
        i++;
        return out;
      }
      for (;;) {
        ws();
        if (text[i] !== '"') fail("key");
        const k = str();
        ws();
        if (text[i] !== ":") fail("colon");
        i++;
        out[k] = value(depth + 1);
        ws();
        if (text[i] === ",") {
          i++;
          continue;
        }
        if (text[i] === "}") {
          i++;
          return out;
        }
        fail("object");
      }
    }
    if (c === "[") {
      if (depth >= MAX_DEPTH) fail("too deep");
      i++;
      const out: JValue[] = [];
      ws();
      if (text[i] === "]") {
        i++;
        return out;
      }
      for (;;) {
        out.push(value(depth + 1));
        ws();
        if (text[i] === ",") {
          i++;
          continue;
        }
        if (text[i] === "]") {
          i++;
          return out;
        }
        fail("array");
      }
    }
    if (c === '"') return str();
    if (text.startsWith("true", i)) {
      i += 4;
      return true;
    }
    if (text.startsWith("false", i)) {
      i += 5;
      return false;
    }
    if (text.startsWith("null", i)) {
      i += 4;
      return null;
    }
    const m = /^-?(?:0|[1-9]\d*)(?:\.\d+)?(?:[eE][+-]?\d+)?/.exec(text.slice(i, i + 400));
    if (!m) fail("value");
    const raw = m![0];
    i += raw.length;
    if (/^-?\d+$/.test(raw)) {
      const v = Number(raw);
      if (Number.isSafeInteger(v) && raw !== "-0") return v;
    }
    return new JNum(raw);
  };
  const hex4 = (): number => {
    const h = text.slice(i, i + 4);
    if (!/^[0-9a-fA-F]{4}$/.test(h)) fail("escape");
    i += 4;
    return parseInt(h, 16);
  };
  const str = (): string => {
    i++; // the opening quote
    let out = "";
    for (;;) {
      if (i >= n) fail("unterminated string");
      const c = text.charCodeAt(i);
      if (c === 0x22) {
        i++;
        return out;
      }
      if (c < 0x20) fail("control character in string");
      if (c !== 0x5c) {
        // Plain run.
        let j = i + 1;
        while (j < n) {
          const d = text.charCodeAt(j);
          if (d === 0x22 || d === 0x5c || d < 0x20) break;
          j++;
        }
        out += text.slice(i, j);
        i = j;
        continue;
      }
      i++;
      const e = text[i++];
      switch (e) {
        case '"':
          out += '"';
          break;
        case "\\":
          out += "\\";
          break;
        case "/":
          out += "/";
          break;
        case "b":
          out += "\b";
          break;
        case "f":
          out += "\f";
          break;
        case "n":
          out += "\n";
          break;
        case "r":
          out += "\r";
          break;
        case "t":
          out += "\t";
          break;
        case "u": {
          const u = hex4();
          if (u >= 0xd800 && u <= 0xdbff) {
            if (text[i] !== "\\" || text[i + 1] !== "u") fail("lone leading surrogate");
            i += 2;
            const lo = hex4();
            if (lo < 0xdc00 || lo > 0xdfff) fail("lone leading surrogate");
            out += String.fromCharCode(u, lo);
          } else if (u >= 0xdc00 && u <= 0xdfff) {
            fail("lone trailing surrogate");
          } else {
            out += String.fromCharCode(u);
          }
          break;
        }
        default:
          fail("escape");
      }
    }
  };
  const v = value(0);
  ws();
  if (i !== n) fail("trailing characters");
  return v;
}

const decoder = new TextDecoder("utf-8", { fatal: true, ignoreBOM: true });
const encoder = new TextEncoder();

export function utf8(s: string): Uint8Array {
  return encoder.encode(s);
}

/** Strict UTF-8 (as Rust's `from_utf8`); throws on bad bytes. */
export function fromUtf8(b: Uint8Array): string {
  return decoder.decode(b);
}

/** JSON from bytes, as `serde_json::from_slice`: the bytes must be UTF-8. */
export function parseJsonBytes(b: Uint8Array): JValue {
  let text: string;
  try {
    text = fromUtf8(b);
  } catch {
    throw new JsonError("not UTF-8");
  }
  return parseJson(text);
}

export function isObject(v: unknown): v is { [k: string]: JValue } {
  return typeof v === "object" && v !== null && !Array.isArray(v) && !(v instanceof JNum);
}

/* ------------------------------------------------------------------ writing as serde_json does */

/** UTF-8 byte order of two strings (serde_json's BTreeMap order). */
export function compareUtf8(a: string, b: string): number {
  const x = utf8(a);
  const y = utf8(b);
  const len = Math.min(x.length, y.length);
  for (let k = 0; k < len; k++) {
    if (x[k] !== y[k]) return x[k]! - y[k]!;
  }
  return x.length - y.length;
}

/** A string as serde_json writes it: `"` and `\` escaped, control characters as short or `\u00xx` escapes. */
export function writeString(s: string): string {
  let out = '"';
  for (let k = 0; k < s.length; k++) {
    const c = s.charCodeAt(k);
    if (c === 0x22) out += '\\"';
    else if (c === 0x5c) out += "\\\\";
    else if (c < 0x20) {
      if (c === 0x08) out += "\\b";
      else if (c === 0x0c) out += "\\f";
      else if (c === 0x0a) out += "\\n";
      else if (c === 0x0d) out += "\\r";
      else if (c === 0x09) out += "\\t";
      else out += "\\u00" + c.toString(16).padStart(2, "0");
    } else out += s[k];
  }
  return out + '"';
}

/** An f64 as serde_json writes it (shortest digits; `1.0`, `0.001`, `1e+21`, `1.5e-7`; checked against the format 1 samples). */
export function writeFloat(x: number): string {
  if (!Number.isFinite(x)) return "null";
  if (x === 0) return Object.is(x, -0) ? "-0.0" : "0.0";
  const sign = x < 0 ? "-" : "";
  const [mant, expStr] = Math.abs(x).toExponential().split("e") as [string, string];
  const digits = mant.replace(".", "");
  const len = digits.length;
  const e = Number(expStr);
  const k = e - (len - 1); // value = digits × 10^k
  const kk = len + k; // = e + 1
  let body: string;
  if (k >= 0 && kk <= 16) body = digits + "0".repeat(k) + ".0";
  else if (kk > 0 && kk <= 16) body = digits.slice(0, kk) + "." + digits.slice(kk);
  else if (kk > -5 && kk <= 0) body = "0." + "0".repeat(-kk) + digits;
  else {
    const exp = kk - 1;
    body = (len === 1 ? digits : digits[0] + "." + digits.slice(1)) + (exp < 0 ? "e" : "e+") + String(exp);
  }
  return sign + body;
}

const U64_MAX = 18446744073709551615n;
const I64_MIN = -9223372036854775808n;

function writeNumber(v: number | JNum): string {
  if (typeof v === "number") return Number.isInteger(v) ? String(v) : writeFloat(v);
  if (v.isInteger) {
    const b = BigInt(v.raw);
    if (v.raw === "-0") return "-0.0";
    if ((b >= 0n && b <= U64_MAX) || (b < 0n && b >= I64_MIN)) return b.toString();
  }
  return writeFloat(Number(v.raw));
}

/** A value as serde_json writes a `serde_json::Value` (compact, keys sorted by UTF-8 bytes). */
export function writeCanonical(v: JValue): string {
  if (v === null) return "null";
  if (typeof v === "boolean") return v ? "true" : "false";
  if (typeof v === "number" || v instanceof JNum) return writeNumber(v);
  if (typeof v === "string") return writeString(v);
  if (Array.isArray(v)) return "[" + v.map(writeCanonical).join(",") + "]";
  const keys = Object.keys(v).sort(compareUtf8);
  return "{" + keys.map((k) => writeString(k) + ":" + writeCanonical(v[k]!)).join(",") + "}";
}
