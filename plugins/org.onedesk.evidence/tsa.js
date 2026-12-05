// RFC 3161 in the few bytes the register needs (7-0 §8.2, D629): a request for a digest, and the token out of an answer.
// The token itself is checked by the kernel when it is kept (`evidence.witness`); here only its envelope is opened.

const hexOf = (b) => Array.from(b, (x) => x.toString(16).padStart(2, "0")).join("");
const bytesOf = (h) => {
  const s = typeof h === "string" ? h : "";
  if (s.length % 2 || /[^0-9a-f]/i.test(s)) return null;
  const out = new Uint8Array(s.length / 2);
  for (let i = 0; i < out.length; i += 1) out[i] = parseInt(s.slice(i * 2, i * 2 + 2), 16);
  return out;
};

function tlv(tag, body) {
  const n = body.length;
  const len = n < 0x80 ? [n] : n < 0x100 ? [0x81, n] : [0x82, n >> 8, n & 0xff];
  return [tag, ...len, ...body];
}

/** A positive INTEGER's content: no leading zero byte unless the next one has its top bit set. */
function integer(bytes) {
  let b = Array.from(bytes);
  while (b.length > 1 && b[0] === 0 && b[1] < 0x80) b = b.slice(1);
  if (b[0] >= 0x80) b = [0, ...b];
  return b;
}

const SHA256 = [0x06, 0x09, 0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02, 0x01, 0x05, 0x00];

/**
 * A `TimeStampReq` for a SHA-256 digest (hex), asking for the service's certificate in the answer; `nonce` (hex, up to
 * 8 bytes) makes it one of a kind. The same bytes as the format library's `tsa::request`. Hex, or null for a bad digest.
 */
export function tsaRequest(digestHex, nonceHex) {
  const d = bytesOf(digestHex);
  const n = bytesOf(nonceHex);
  if (!d || d.length !== 32 || !n || n.length === 0 || n.length > 8) return null;
  const imprint = tlv(0x30, [...tlv(0x30, SHA256), ...tlv(0x04, Array.from(d))]);
  return hexOf(tlv(0x30, [...tlv(0x02, [1]), ...imprint, ...tlv(0x02, integer(n)), 0x01, 0x01, 0xff]));
}

/** One DER element at `at`: `{ tag, start, end, next }` (content `start..end`), or null. */
function element(b, at) {
  if (at + 2 > b.length) return null;
  const tag = b[at];
  let len = b[at + 1];
  let start = at + 2;
  if (len & 0x80) {
    const k = len & 0x7f;
    if (k === 0 || k > 3 || start + k > b.length) return null;
    len = 0;
    for (let i = 0; i < k; i += 1) len = len * 256 + b[start + i];
    start += k;
  }
  const end = start + len;
  return end > b.length ? null : { tag, start, end, next: end };
}

/**
 * The token (hex) of a service's answer (`TimeStampResp`): `{ token }`, or `{ error }` — `refused` when the service said
 * no (status other than granted), `bad` when it is not an answer at all.
 */
export function tokenOfResponse(respHex) {
  const b = bytesOf(respHex);
  if (!b) return { error: "bad" };
  const outer = element(b, 0);
  if (!outer || outer.tag !== 0x30) return { error: "bad" };
  const status = element(b, outer.start);
  if (!status || status.tag !== 0x30) return { error: "bad" };
  const code = element(b, status.start);
  if (!code || code.tag !== 0x02 || code.end - code.start !== 1) return { error: "bad" };
  if (b[code.start] > 1) return { error: "refused" };
  const token = element(b, status.next);
  if (!token || token.tag !== 0x30 || token.end > outer.end) return { error: "refused" };
  return { token: hexOf(b.slice(status.next, token.end)) };
}

/** Eight random bytes, hex (a request's nonce). */
export function nonce() {
  let out = "";
  for (let i = 0; i < 8; i += 1) out += Math.floor(Math.random() * 256).toString(16).padStart(2, "0");
  return out;
}
