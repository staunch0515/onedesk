#!/usr/bin/env python3
# odcheck: checks OneDesk signatures from the public spec alone.
#
#   python3 -I tools/odcheck/odcheck.py <file>...        one plain result per file
#   python3 -I tools/odcheck/odcheck.py --samples        every sample against verify-expected.json; non-zero on a mismatch
#
# Options that go with the files (spec §26, §12.7 V6, V7):
#   --original <file>   an original for the .odproof files given: it must be one of the proof's leaves (§26.5)
#   --proof <file>      a proof record for the signed files given: lifts the V7 "revoked later" note (§26.6)
#   --card <file>       a card the reader keeps (.odid): its revocations count in V6, V7 (D642)
#   --trust <fp>        accept only these witnesses (root fingerprints); without it every witness that checks is
#                       accepted and named in the result, so the reader decides (§26.5 step 4)
#   --algorithms <file> an algorithm status table (algorithms.json, §28.4) the reader brings: it can only make the
#                       table in force stricter; signatures whose every lock it retires need an earlier proof (§28.5)
#   --drill             know the drill algorithms test-dup and test-sha256 (§28.3, §28.5); without it this program reads
#                       as today's release does, knowing only the first generation
#
# Written only from docs/book-spec/book-spec.md and the sample files in crates/formats/tests/data/, without reading any
# OneDesk source code (stage 7-0 design §10.3, D640). Where the spec was unclear, the spec was fixed, not this program.
#
# Python standard library only, nothing to install (D640): it must still run in 20 years (原-36). SHA-256 and SHA-512
# come from hashlib. Ed25519 verification is written out below from the reference algorithm of RFC 8032 §5.1 (the
# Python code in RFC 8032 §6): slow, plain, no constant-time care (it only ever handles public data).
#
# Results (spec §9.7, §12.7, §18.1 R2):
#   valid         the signature checks; who signed is printed
#   unsigned      a package without a signature (a book may be read, marked "unsigned"; letters must be refused)
#   invalid       the signature or the file is wrong (reason: badSignature, badCard, badPackage, blobMismatch, ...)
#   tooNew        a format or an algorithm this program does not know: "please update", never "invalid"
#   sealed        an encrypted envelope: only its outside can be checked without a private key
#   tooBig        over a limit a reader may enforce (spec §9.1 limits table, §26.3, D642): not "invalid"
#   unproven      the signature is right, but every lock that signed is retired and no proof is earlier (§28.5)
#
# Key rotation (§28): cards' `rootKeys`, device certificates' `signKeys`/`boxKeys` and the outer `also` of cards,
# receipts and signature blocks (V4, V4a). Valid results name the locks that signed (`algs`) and whether a key or
# signature of an algorithm not known was skipped (`alsoUnknown`).
#
# Proof records (.odproof, spec §26): the fingerprint tree (RFC 6962), `earlier` layers and `sig` witnesses; witnesses of
# kinds not known (`postmark`, `rfc3161`, ...) are listed as "this version cannot check it", not counted (§26.4).

import datetime
import hashlib
import json
import os
import struct
import sys
import time
import zlib

# ---------------------------------------------------------------------------------------------------------------------
# Ed25519 verification, RFC 8032 §5.1 (edwards25519, SHA-512). Extended homogeneous coordinates (X, Y, Z, T).

P = 2 ** 255 - 19
L = 2 ** 252 + 27742317777372353535851937790883648493
D = (-121665 * pow(121666, P - 2, P)) % P
SQRT_M1 = pow(2, (P - 1) // 4, P)


def _add(p, q):
    # RFC 8032 §5.1.4, "add-2008-hwcd-3"
    a = (p[1] - p[0]) * (q[1] - q[0]) % P
    b = (p[1] + p[0]) * (q[1] + q[0]) % P
    c = 2 * p[3] * q[3] * D % P
    d = 2 * p[2] * q[2] % P
    e, f, g, h = b - a, d - c, d + c, b + a
    return (e * f % P, g * h % P, f * g % P, e * h % P)


def _mul(s, p):
    q = (0, 1, 1, 0)  # neutral element
    while s > 0:
        if s & 1:
            q = _add(q, p)
        p = _add(p, p)
        s >>= 1
    return q


def _equal(p, q):
    return (p[0] * q[2] - q[0] * p[2]) % P == 0 and (p[1] * q[2] - q[1] * p[2]) % P == 0


def _recover_x(y, sign):
    # RFC 8032 §5.1.3 steps 2-4
    if y >= P:
        return None
    x2 = (y * y - 1) * pow(D * y * y + 1, P - 2, P)
    if x2 == 0:
        return None if sign else 0
    x = pow(x2, (P + 3) // 8, P)
    if (x * x - x2) % P != 0:
        x = x * SQRT_M1 % P
    if (x * x - x2) % P != 0:
        return None
    if (x & 1) != sign:
        x = P - x
    return x


def _decode_point(s):
    if len(s) != 32:
        return None
    y = int.from_bytes(s, "little")
    sign = y >> 255
    y &= (1 << 255) - 1
    x = _recover_x(y, sign)
    if x is None:
        return None
    return (x, y, 1, x * y % P)


_GY = 4 * pow(5, P - 2, P) % P
_G = (_recover_x(_GY, 0), _GY, 1, _recover_x(_GY, 0) * _GY % P)


def ed25519_verify(public, message, signature):
    """RFC 8032 §5.1.7: true when `signature` (64 bytes) by `public` (32 bytes) is good for `message`."""
    if len(public) != 32 or len(signature) != 64:
        return False
    a = _decode_point(public)
    if a is None:
        return False
    r = _decode_point(signature[:32])
    if r is None:
        return False
    s = int.from_bytes(signature[32:], "little")
    if s >= L:
        return False
    h = int.from_bytes(hashlib.sha512(signature[:32] + public + message).digest(), "little") % L
    return _equal(_mul(s, _G), _add(r, _mul(h, a)))


# ---------------------------------------------------------------------------------------------------------------------
# Results


class Result(Exception):
    """A verdict about one file. Raised to stop checking at the first thing that decides it."""

    def __init__(self, status, reason=None, **params):
        super().__init__(status)
        self.status = status  # valid | unsigned | invalid | tooNew | sealed | tooBig | unproven
        self.reason = reason
        self.params = params
        self.notes = []

    def line(self):
        out = self.status
        if self.reason:
            out += " (" + self.reason + ")"
        extra = ", ".join("%s=%s" % (k, v) for k, v in sorted(self.params.items()) if v is not None)
        if extra:
            out += ": " + extra
        return out


def invalid(reason, **params):
    return Result("invalid", reason, **params)


def too_new(what, **params):
    return Result("tooNew", None, what=what, **params)


def too_big(**params):
    return Result("tooBig", None, **params)


# What the reader brings besides the file (command line options): cards it keeps, proofs, originals, trusted witnesses.
# `proven` is set per file being checked: the proof time (§26.5) of that file, used by the V7 exception (§26.6).
# `tables` are the items of the algorithm status tables the reader brings (§28.4); `now` the reading time (tests fix it).
CONTEXT = {"cards": [], "proofs": [], "originals": [], "trust": None, "proven": None, "tables": [], "now": None}


# ---------------------------------------------------------------------------------------------------------------------
# Small helpers from spec §1.3, §12.2


def sha256_hex(data):
    return hashlib.sha256(data).hexdigest()


def fp_eq(a, b):
    """§12.2 (D642): fingerprints compare without whitespace and without regard to case."""
    if not isinstance(a, str) or not isinstance(b, str):
        return False
    return "".join(a.split()).upper() == "".join(b.split()).upper()


def fp_norm(a):
    return "".join(a.split()).upper() if isinstance(a, str) else a


def fingerprint(public):
    """§12.2: SHA-256 of the 32-byte key, first 16 bytes, upper-case hex in 8 groups of 4."""
    h = hashlib.sha256(public).hexdigest()[:32].upper()
    return " ".join(h[i:i + 4] for i in range(0, 32, 4))


HEX = set("0123456789abcdefABCDEF")


def is_hex(s, n):
    return isinstance(s, str) and len(s) == n and all(c in HEX for c in s)


# Signature algorithms of later generations this program knows (§12.12, §28). None for real yet. The drill algorithm
# `test-dup` (§28.3, names starting `test-` are never real ones) is known only with --drill: Ed25519's mathematics under
# another name, signing `test-dup` 0x00 <message> (§28.3, D790), so a test-dup signature is never an Ed25519 one.
DRILL = {"on": False}
DRILL_SIGN = "test-dup"
DRILL_HASH = "test-sha256"


def sign_algs():
    return {DRILL_SIGN} if DRILL["on"] else set()


def alg_of(text):
    """The algorithm a key or signature is written in (§1.3): `ed25519` for the first generation's hex, else its name."""
    if isinstance(text, str) and ":" in text:
        return text.split(":", 1)[0]
    return "ed25519"


_B64URL = set("ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_")


def b64url(content, what):
    """§1.3: base64url without `=`."""
    if not content or any(c not in _B64URL for c in content) or len(content) % 4 == 1:
        raise invalid("badSignature", detail=what + " is not base64url")
    import base64
    raw = base64.urlsafe_b64decode(content + "=" * (-len(content) % 4))
    if base64.urlsafe_b64encode(raw).decode().rstrip("=") != content:
        raise invalid("badSignature", detail=what + " is not base64url written the one way")
    return raw


def _written(text, what, size, known):
    """(algorithm, raw bytes) of a key (size 32) or signature (size 64) as §1.3, §12.5 write them.

    The first generation is hex; later ones `<name>:<base64url>`. A name not known: tooNew; `ed25519:…`: badSignature."""
    if isinstance(text, str) and ":" in text:
        name, content = text.split(":", 1)
        if name == "ed25519":
            # §12.5: the first generation has one way of writing only
            raise invalid("badSignature", detail=what + " written with a name")
        if name not in known:
            raise too_new("alg", name=name)
        raw = b64url(content, what)
        if len(raw) != size:
            raise invalid("badSignature", detail="%s is not %d bytes" % (what, size))
        return name, raw
    if not is_hex(text, size * 2):
        raise invalid("badSignature", detail="%s is not %d hex digits" % (what, size * 2))
    return "ed25519", bytes.fromhex(text)


def key_fp(text, what, box=False):
    """The fingerprint of a key written in a signed thing (§12.2): first generation SHA-256 of the 32 bytes; later
    algorithms SHA-256("onedesk-key/1" 0 name 0 key). Receiving keys (box) know no later algorithm yet."""
    name, raw = _written(text, what, 32, set() if box else sign_algs())
    if name == "ed25519":
        return fingerprint(raw)
    return later_fingerprint(name, raw)


def later_fingerprint(name, raw):
    h = hashlib.sha256(b"onedesk-key/1\x00" + name.encode() + b"\x00" + raw).hexdigest()[:32].upper()
    return " ".join(h[i:i + 4] for i in range(0, 32, 4))


def verify(key_text, sig_text, message, what):
    """Checks one signature. Key and signature must be of the same algorithm. Returns the key's fingerprint."""
    alg, key = _written(key_text, what + " key", 32, sign_algs())
    sig_alg, sig = _written(sig_text, what + " signature", 64, sign_algs())
    if sig_alg != alg:
        raise invalid("badSignature", detail="%s: a %s signature for a %s key" % (what, sig_alg, alg))
    if alg == DRILL_SIGN:
        message = DRILL_SIGN.encode() + b"\x00" + message
    if not ed25519_verify(key, message, sig):
        raise invalid("badSignature", detail=what + " does not verify")
    return fingerprint(key) if alg == "ed25519" else later_fingerprint(alg, key)


def same_key(a, b):
    """Two keys written in signed things are the same key: hex without regard to case, later ones exactly."""
    if not isinstance(a, str) or not isinstance(b, str):
        return False
    if ":" in a or ":" in b:
        return a == b
    return a.lower() == b.lower()


def later_keys(lst, reason, what):
    """§28.1 `rootKeys`, `signKeys`, `boxKeys`: `[{ key, … }]`, later algorithms only, at most one per algorithm.
    Returns the key texts. Left out is the same as empty."""
    if lst is None:
        return []
    if not isinstance(lst, list):
        raise invalid(reason, detail=what + " is not a list")
    out, seen = [], set()
    for e in lst:
        if not isinstance(e, dict) or not isinstance(e.get("key"), str):
            raise invalid(reason, detail=what + " entry has no key")
        name = alg_of(e["key"])
        if ":" not in e["key"] or name == "ed25519":
            raise invalid(reason, detail=what + " holds only later algorithms")
        if name in seen:
            raise invalid(reason, detail="%s has two keys of %s" % (what, name))
        seen.add(name)
        out.append(e["key"])
    return out


def check_also(obj, listed, required, message, reason, what):
    """§28.2: the outer `also` of a receipt, card or signature block: signatures of the same message by other keys.

    `listed` are the keys that may sign there (a key not among them is smuggled in); `required` those of them that must
    (only the ones this program knows are held to it). Keys of algorithms not known are skipped and marked.
    Returns (algorithms whose signature checked, in the order of `also`; whether anything not known was skipped)."""
    also = obj.get("also") if isinstance(obj, dict) else None
    if also is None:
        also = []
    if not isinstance(also, list):
        raise invalid(reason, detail=what + " also is not a list")
    algs, unknown, signed_by, names = [], False, [], set()
    for e in also:
        if not isinstance(e, dict) or not isinstance(e.get("key"), str) or not isinstance(e.get("signature"), str):
            raise invalid(reason, detail=what + " also entry is not {key, signature}")
        name = alg_of(e["key"])
        if name in names:
            raise invalid(reason, detail="%s also has two keys of %s" % (what, name))
        names.add(name)
        if not any(same_key(e["key"], k) for k in listed):
            # §28.2 (D791): refused also when the algorithm is not known; it shows without knowing it
            raise invalid(reason, detail="%s also has a key that is not listed (%s)" % (what, name))
        if name != "ed25519" and name not in sign_algs():
            unknown = True
            continue
        try:
            verify(e["key"], e["signature"], message, what + " also")
        except Result as r:
            if r.status == "tooNew":
                unknown = True
                continue
            raise invalid(reason, detail=r.params.get("detail"))
        algs.append(name)
        signed_by.append(e["key"])
    for k in required:
        name = alg_of(k)
        if name != "ed25519" and name not in sign_algs():
            unknown = True
            continue
        if not any(same_key(k, s) for s in signed_by):
            raise invalid(reason, detail="%s: %s has not signed in also" % (what, name))
    return algs, unknown


# ---------------------------------------------------------------------------------------------------------------------
# JSON that keeps what was written: key order (for v1 rewriting) and the literal text of every number.


class Num(str):
    """A JSON number, kept as the text it was written as (spec §9.7.2 rule 7)."""


def parse_json(data, reason):
    try:
        text = data.decode("utf-8") if isinstance(data, bytes) else data
        return json.loads(text, object_pairs_hook=Obj, parse_int=Num, parse_float=Num, parse_constant=_no_constant)
    except (ValueError, UnicodeDecodeError) as e:
        raise invalid(reason, detail="not JSON: %s" % e)


def _no_constant(name):
    raise ValueError("not JSON: " + name)


class Obj(dict):
    """A JSON object that remembers its key order (dict does) and rejects duplicate keys."""

    def __init__(self, pairs):
        super().__init__()
        for k, v in pairs:
            if k in self:
                raise ValueError("duplicate key " + k)
            self[k] = v


def as_int(v):
    """A JSON number that is a whole number written as one (no fraction, no exponent)."""
    if isinstance(v, Num) and v.lstrip("-").isdigit():
        return int(v)
    return None


def canonical(v):
    """§1.3 canonical JSON: no whitespace, keys in code point order, arrays kept, non-ASCII raw, `/` not escaped.

    Numbers are written as they were in the file (§9.7.2 rule 7). Strings escape `"`, `\\` and control characters only:
    \\b \\f \\n \\r \\t by their short form, the other ones below U+0020 as \\u00xx with lower-case hex (§1.3)."""
    if isinstance(v, dict):
        return "{" + ",".join(string(k) + ":" + canonical(v[k]) for k in sorted(v, key=_code_points)) + "}"
    return _write(v, canonical)


def ordered(v, keys=None):
    """Like canonical() but the object's own keys go in the order given (§9.7.2 rules 3-6)."""
    if keys is None:
        return canonical(v)
    return "{" + ",".join(string(k) + ":" + keys[k](v[k]) for k in keys if k in v) + "}"


def _code_points(s):
    # Python compares str by code point already; this makes the rule visible.
    return [ord(c) for c in s]


def _write(v, inner):
    if v is None:
        return "null"
    if v is True:
        return "true"
    if v is False:
        return "false"
    if isinstance(v, Num):
        return str(v)
    if isinstance(v, str):
        return string(v)
    if isinstance(v, list):
        return "[" + ",".join(inner(x) for x in v) + "]"
    raise ValueError("cannot write %r" % (v,))


_SHORT = {'"': '\\"', "\\": "\\\\", "\b": "\\b", "\f": "\\f", "\n": "\\n", "\r": "\\r", "\t": "\\t"}


def string(s):
    out = []
    for c in s:
        if c in _SHORT:
            out.append(_SHORT[c])
        elif ord(c) < 0x20:
            out.append("\\u%04x" % ord(c))
        else:
            out.append(c)
    return '"' + "".join(out) + '"'


# ---------------------------------------------------------------------------------------------------------------------
# Zip, spec §9.1 Z1-Z12 (stored entries only for packages and letters; plugins also allow deflate and data descriptors)

MiB = 1024 * 1024
# Z3, the limits table of spec §9.1 (D642): (entries, bytes). Over them the answer is tooBig.
LIMITS = {"package": (50002, 512 * MiB), "plugin": (10000, 200 * MiB), "envelope": (8, 200 * MiB)}
MAX_RESOURCES = 50000


def _skipped(name):
    # Z12
    base = name.rsplit("/", 1)[-1]
    return base.startswith("._") or base == ".DS_Store" or name.startswith("__MACOSX/") or name.endswith("/")


def read_zip(data, plugin=False, limits=None):
    """Returns {name: bytes} for the entries that count, in the order of the central directory."""
    max_entries, max_bytes = limits or LIMITS["plugin" if plugin else "package"]
    n = len(data)
    if n > max_bytes:
        raise too_big(bytes=n, limit=max_bytes)
    # Z1: end of central directory in the last 64 KB + 22 bytes, its comment reaching exactly the end
    eocd = -1
    for i in range(n - 22, max(-1, n - 22 - 65536) - 1, -1):
        if data[i:i + 4] == b"PK\x05\x06" and i + 22 + struct.unpack_from("<H", data, i + 20)[0] == n:
            eocd = i
            break
    if eocd < 0:
        raise invalid("notZip")
    disk, cd_disk, here, total, cd_size, cd_off, _ = struct.unpack_from("<HHHHIIH", data, eocd + 4)
    # Z2
    if disk != 0 or cd_disk != 0 or here != total or total == 0xFFFF or cd_size == 0xFFFFFFFF or cd_off == 0xFFFFFFFF:
        raise invalid("unsupported", detail="multi-disk or zip64")
    if total > max_entries:
        raise too_big(entries=total, limit=max_entries)
    # Z4
    if cd_off + cd_size > eocd:
        raise invalid("corrupt", detail="central directory outside the file")
    entries = {}
    lower = set()
    pos = cd_off
    declared = 0
    for _ in range(total):
        if pos + 46 > eocd or data[pos:pos + 4] != b"PK\x01\x02":
            raise invalid("corrupt", detail="central directory entry")
        (made_by, _need, flags, method, _time, _date, crc, csize, usize, nlen, xlen, clen, _disk, _iattr, eattr,
         local) = struct.unpack_from("<HHHHHHIIIHHHHHII", data, pos + 4)
        raw_name = data[pos + 46:pos + 46 + nlen]
        pos += 46 + nlen + xlen + clen
        if pos > eocd:
            raise invalid("corrupt")
        if csize == 0xFFFFFFFF or usize == 0xFFFFFFFF or local == 0xFFFFFFFF:
            raise invalid("unsupported", detail="zip64")
        declared += usize
        if declared > max_bytes:
            raise too_big(bytes=declared, limit=max_bytes)
        # Z5
        if flags & 0x41:
            raise invalid("unsupported", detail="encrypted")
        if flags & 0x08 and not plugin:
            raise invalid("unsupported", detail="data descriptor")
        # Z6
        if method != 0 and not (plugin and method == 8):
            raise invalid("unsupported", detail="compression method %d" % method)
        # Z9
        try:
            name = raw_name.decode("utf-8")
        except UnicodeDecodeError:
            raise invalid("unsafePath")
        if name.startswith("/") or "\\" in name or ":" in name or "\0" in name:
            raise invalid("unsafePath", name=name)
        is_dir = name.endswith("/")
        parts = name[:-1].split("/") if is_dir else name.split("/")
        if any(p in ("", ".", "..") for p in parts):
            raise invalid("unsafePath", name=name)
        # Z11: Unix symbolic link (made by Unix, file type 0o120000 in the high 16 bits of the external attributes)
        if (made_by >> 8) == 3 and ((eattr >> 16) & 0o170000) == 0o120000:
            raise invalid("unsafePath", name=name)
        # Z7: the local header agrees with the central directory
        if local + 30 > cd_off or data[local:local + 4] != b"PK\x03\x04":
            raise invalid("corrupt", detail="local header")
        (_lneed, lflags, lmethod, _lt, _ld, lcrc, lcsize, lusize, lnlen, lxlen) = struct.unpack_from(
            "<HHHHHIIIHH", data, local + 4)
        if data[local + 30:local + 30 + lnlen] != raw_name or lmethod != method:
            raise invalid("corrupt", detail="local header of " + name)
        if not (lflags & 0x08):
            if (lcrc, lcsize, lusize) != (crc, csize, usize):
                raise invalid("corrupt", detail="local header of " + name)
        start = local + 30 + lnlen + lxlen
        if start + csize > cd_off:
            raise invalid("corrupt", detail="data of " + name)
        body = data[start:start + csize]
        if method == 8:
            try:
                d = zlib.decompressobj(-15)
                body = d.decompress(body, usize + 1) if usize else d.decompress(body)
            except zlib.error:
                raise invalid("corrupt", detail="deflate of " + name)
        # Z8
        if len(body) != usize or zlib.crc32(body) & 0xFFFFFFFF != crc:
            raise invalid("corrupt", detail="length or CRC of " + name)
        if _skipped(name) or is_dir:
            continue
        # Z10
        if name.lower() in lower:
            raise invalid("duplicateEntry", name=name)
        lower.add(name.lower())
        entries[name] = body
    return entries


# ---------------------------------------------------------------------------------------------------------------------
# Signature blocks: signature.json format 1 (§9.7.1, §15.4) and format 2 (§12.7)

DEVICE = "onedesk-device/1"
REVOKE = "onedesk-revoke/1"
ROTATE = "onedesk-rotate/1"
MEMBER = "onedesk-member/1"
PAIR = "onedesk-pair/1"
LATER = "onedesk-later-key/1"


def receipt(obj, domain, what):
    """§12.5: `{ signed, signature }`; the signature covers `<domain>\\n<signed>`. Returns the parsed `signed`."""
    if not isinstance(obj, dict) or not isinstance(obj.get("signed"), str) or "signature" not in obj:
        raise invalid("badSignature", detail=what + " is not a receipt")
    if len(obj["signed"].encode("utf-8")) > 64 * 1024:
        raise invalid("badSignature", detail=what + " too long")
    signed = parse_json(obj["signed"], "badSignature")
    if not isinstance(signed, dict):
        raise invalid("badSignature", detail=what)
    return signed


def need(obj, keys, reason, what):
    for k in keys:
        if k not in obj:
            raise invalid(reason, detail="%s has no %s" % (what, k))


def check_name(name, reason, what):
    if not isinstance(name, str) or not name or len(name) > 100:
        raise invalid(reason, detail=what + " name empty or too long")


def device_cert(obj):
    """A device certificate (§12.5), checked against the root key it names. Returns its `signed`."""
    s = receipt(obj, DEVICE, "device certificate")
    need(s, ["root", "rootKey", "device", "name", "signKey", "boxKey", "since", "issued"], "badSignature", "device")
    root = verify(s["rootKey"], obj["signature"], (DEVICE + "\n" + obj["signed"]).encode(), "device certificate")
    if not fp_eq(root, s["root"]):
        raise invalid("badSignature", detail="device certificate root is not its rootKey's fingerprint")
    sign = key_fp(s["signKey"], "device signKey")  # tooNew here when the device's key is a newer algorithm
    if not fp_eq(sign, s["device"]):
        raise invalid("badSignature", detail="device id is not its signKey's fingerprint")
    key_fp(s["boxKey"], "device boxKey", box=True)
    check_name(s["name"], "badSignature", "device")
    # §28.1: later keys of this device; they are checked when used (V4, V4a), unknown ones skipped
    later_keys(s.get("signKeys"), "badSignature", "device signKeys")
    later_keys(s.get("boxKeys"), "badSignature", "device boxKeys")
    return s


def device_also(obj, s, root_keys, reason, required=False):
    """§28.2 device certificates (D792): an `also`, when there, must be whole: every later root key of the card this
    program knows, none else. It is required when the certificate lists later keys (`signKeys`, `boxKeys`), or when
    the caller says so (`required`: a signature block's own certificate the card does not list, see block_v2).
    Returns (algorithms, anything unknown skipped)."""
    has_later = bool(later_keys(s.get("signKeys"), reason, "device signKeys")
                     or later_keys(s.get("boxKeys"), reason, "device boxKeys"))
    also = obj.get("also") if isinstance(obj, dict) else None
    whole = has_later or required or bool(also)
    return check_also(obj, root_keys, root_keys if whole else [],
                      (DEVICE + "\n" + obj["signed"]).encode(), reason, "device certificate")


def revocation(obj):
    s = receipt(obj, REVOKE, "revocation")
    need(s, ["root", "rootKey", "target", "id", "at", "issued"], "badSignature", "revocation")
    root = verify(s["rootKey"], obj["signature"], (REVOKE + "\n" + obj["signed"]).encode(), "revocation")
    if not fp_eq(root, s["root"]):
        raise invalid("badSignature", detail="revocation root is not its rootKey's fingerprint")
    return s


def rotation(obj):
    s = receipt(obj, ROTATE, "key change")
    need(s, ["old", "oldKey", "new", "newKey", "at", "reason"], "badSignature", "key change")
    old = verify(s["oldKey"], obj["signature"], (ROTATE + "\n" + obj["signed"]).encode(), "key change")
    if not fp_eq(old, s["old"]):
        raise invalid("badSignature", detail="key change old is not its oldKey's fingerprint")
    if not fp_eq(key_fp(s["newKey"], "key change newKey"), s["new"]):
        raise invalid("badSignature", detail="key change new is not its newKey's fingerprint")
    return s


def membership(obj):
    s = receipt(obj, MEMBER, "membership")
    need(s, ["id", "org", "orgKey", "orgName", "member", "memberKey", "memberName", "may", "since", "until", "issued"],
         "badSignature", "membership")
    org = verify(s["orgKey"], obj["signature"], (MEMBER + "\n" + obj["signed"]).encode(), "membership")
    if not fp_eq(org, s["org"]):
        raise invalid("badSignature", detail="membership org is not its orgKey's fingerprint")
    if not fp_eq(key_fp(s["memberKey"], "memberKey"), s["member"]):
        raise invalid("badSignature", detail="membership member is not its memberKey's fingerprint")
    check_name(s["orgName"], "badSignature", "membership org")
    check_name(s["memberName"], "badSignature", "membership member")
    return s


class Card:
    """A format 2 card that checked (§12.6, §28.2)."""

    def __init__(self, signed, devices, revoked, skipped, root_keys, algs, also_unknown, device_texts=()):
        self.signed = signed  # the parsed `signed`
        self.device_texts = set(device_texts)  # every device certificate's `signed`, as written (D792)
        self.devices = devices  # {device id: certificate's signed} of the devices this program can use
        self.revoked = revoked  # revocations' signed
        self.skipped = skipped  # names of algorithms of devices skipped
        self.root_keys = root_keys  # §28.1 later root keys (texts)
        self.algs = algs  # §28.2 locks that signed it: the first generation, then `also`'s that checked
        self.also_unknown = also_unknown  # a signature or key of an algorithm not known was skipped


def card_v2(obj, reason="badCard"):
    """§12.6, with §28.2's `rootKeys` and `also`. Returns a Card."""
    if not isinstance(obj, dict) or not isinstance(obj.get("signed"), str) or "signature" not in obj:
        raise invalid(reason, detail="card has no signed/signature")
    s = parse_json(obj["signed"], reason)
    if not isinstance(s, dict):
        raise invalid(reason)
    need(s, ["kind", "name", "rootKey", "fingerprint", "serial", "updatedAt", "devices", "revoked", "previous"],
         reason, "card")
    if s["kind"] not in ("person", "org"):
        raise invalid(reason, detail="card kind")
    check_name(s["name"], reason, "card")
    try:
        message = ("onedesk-card/2\n" + obj["signed"]).encode()
        root = verify(s["rootKey"], obj["signature"], message, "card")
        if not fp_eq(root, s["fingerprint"]):
            raise invalid(reason, detail="card fingerprint is not its rootKey's")
        # §28.2 card steps 2-3: every later root key known must have signed in `also`; nothing else may be there
        root_keys = later_keys(s.get("rootKeys"), reason, "card rootKeys")
        also_algs, unknown = check_also(obj, root_keys, root_keys, message, reason, "card")
        if not all(isinstance(s[k], list) for k in ("devices", "revoked", "previous")):
            raise invalid(reason, detail="card lists")
        if len(s["devices"]) > 50:
            raise invalid(reason, detail="more than 50 devices")
        devices, skipped = {}, []
        for d in s["devices"]:
            try:
                dev = device_cert(d)
            except Result as r:
                if r.status == "tooNew":
                    # §12.5, §18.1 R2: a device whose key is an algorithm not known is skipped; the card still counts.
                    # README gap 6 (D641): its certificate's own signature by the root is still checked first.
                    skipped.append(r.params.get("name"))
                    continue
                raise
            if not fp_eq(dev["root"], s["fingerprint"]):
                raise invalid(reason, detail="device of another root")
            # §28.2 device certificates: not passing means not using it, and so (§12.6) refusing the card
            _a, u = device_also(d, dev, root_keys, reason)
            unknown = unknown or u
            devices[dev["device"]] = dev
        revoked = []
        for r in s["revoked"]:
            rv = revocation(r)
            if not fp_eq(rv["root"], s["fingerprint"]):
                raise invalid(reason, detail="revocation of another root")
            # §28.2 "other receipts": the card's own `also` covers it (D792); an `also` of its own must be whole
            _a, u = check_also(r, root_keys, root_keys if r.get("also") else [], (REVOKE + "\n" + r["signed"]).encode(),
                               reason, "revocation")
            unknown = unknown or u
            rv["_signed"] = r["signed"]  # D804: the revocation as an original is its signed text
            revoked.append(rv)
        rotations = [rotation(p) for p in s["previous"]]
        olds = {fp_norm(p["old"]) for p in rotations}
        for p in rotations:
            if not fp_eq(p["new"], s["fingerprint"]) and fp_norm(p["new"]) not in olds:
                raise invalid(reason, detail="key change not chained to this card")
    except Result as r:
        if r.status == "invalid" and r.reason == "badSignature":
            raise invalid(reason, detail=r.params.get("detail"))
        raise
    texts = [d["signed"] for d in s["devices"] if isinstance(d, dict) and isinstance(d.get("signed"), str)]
    return Card(s, devices, revoked, skipped, root_keys, [alg_of(s["rootKey"])] + also_algs, unknown, texts)


def block_v1(sig, message):
    """§9.7.1, §15.4: one key signs directly. Returns the signer."""
    need(sig, ["format", "publicKey", "fingerprint", "signature"], "badSignature", "signature.json")
    key = verify(sig["publicKey"], sig["signature"], message, "signature")
    if not fp_eq(key, sig["fingerprint"]):
        raise invalid("badSignature", detail="fingerprint is not the publicKey's")
    return {"signer": sig["fingerprint"], "name": None, "algs": [alg_of(sig["signature"])], "alsoUnknown": False}


def block_v2(sig, inner, action):
    """§12.7 V1-V7. `inner` is the content's own text (onedesk-package/2..., onedesk-plugin/1...)."""
    need(sig, ["as", "at", "device", "card", "signature"], "badSignature", "signature.json")
    at = as_int(sig["at"])
    if at is None or not isinstance(sig["as"], str):
        raise invalid("badSignature", detail="as/at")
    # V2
    dev = device_cert(sig["device"])
    card = sig["card"]
    if not isinstance(card, dict) or as_int(card.get("format")) != 2:
        raise invalid("badSignature", detail="card in the block is not format 2")
    c = card_v2(card, reason="badSignature")
    cs = c.signed
    if not fp_eq(cs["fingerprint"], dev["root"]):
        raise invalid("badSignature", detail="card and device certificate of different roots")
    # §28.2 device certificates (D792): the card's later root keys must have signed this one too when it lists later
    # keys, or when the card does not list the device (word for word, or by its id and first-generation `signKey`: an
    # earlier certificate of a listed device, from before it was reissued with a later key); the card's own `also`
    # covers those. Else whoever broke the first generation could make a device with no later keys and sign with it
    kept = [k for k in CONTEXT["cards"] if fp_eq(k.signed["fingerprint"], dev["root"])]

    def lists(k):
        mine = k.devices.get(dev["device"])
        return sig["device"]["signed"] in k.device_texts or (mine is not None and mine["signKey"] == dev["signKey"])

    listed = lists(c) or any(lists(k) for k in kept)
    # the root's later keys: the carried card's and those of the cards the reader keeps (merged, §12.6)
    root_keys = list(c.root_keys) + [r for k in kept for r in k.root_keys if not any(same_key(r, x) for x in c.root_keys)]
    _a, dev_unknown = device_also(sig["device"], dev, root_keys, "badSignature", required=not listed)
    revoked = c.revoked + reader_revocations(dev["root"])
    # V3
    member = None
    if "member" in sig:
        member = membership(sig["member"])
        if not fp_eq(member["org"], sig["as"]) or not fp_eq(member["member"], dev["root"]):
            raise invalid("notMember")
        if "orgCard" not in sig:
            raise invalid("badSignature", detail="no orgCard")
        oc = card_v2(sig["orgCard"], reason="badSignature")
        os_ = oc.signed
        if not fp_eq(os_["fingerprint"], sig["as"]) or os_["rootKey"] != member["orgKey"]:
            raise invalid("notMember", detail="orgCard is not the org's")
        # D792: a membership's `also`, when there, must be whole (the organisation's later root keys known here)
        m_algs, u = check_also(sig["member"], oc.root_keys, oc.root_keys if sig["member"].get("also") else [],
                               (MEMBER + "\n" + sig["member"]["signed"]).encode(), "badSignature", "membership")
        dev_unknown = dev_unknown or u or oc.also_unknown
        # D805: once the organisation's card lists a later root key this program knows, a membership issued on or after
        # the day it got the first of them must carry `also`; one issued before counts without, standing on the first
        # generation alone (`memberAlgs`), so a backdated forgery is caught when that lock retires (§28.5)
        member_algs = ["ed25519"] + [a for a in m_algs if a != "ed25519"]
        if not sig["member"].get("also"):
            since = [as_int(e.get("since")) for e in os_.get("rootKeys") or []
                     if isinstance(e, dict) and alg_of(e.get("key", "")) in sign_algs()]
            since = [t for t in since if t is not None]
            issued = as_int(member["issued"])
            if since and (issued is None or issued >= min(since)):
                raise invalid("badSignature", detail="membership issued after the organisation's later root key, "
                                                     "without its also (D805)")
        revoked = revoked + oc.revoked + reader_revocations(sig["as"])
    elif not fp_eq(sig["as"], dev["root"]):
        raise invalid("badSignature", detail="as is not the device's root")
    # V4: the text signed (§12.7); the device id is written as it is in the certificate, with its spaces (README gap 1)
    lines = ["onedesk-sig/2", "as " + sig["as"], "at " + str(at), "device " + dev["device"]]
    if member is not None:
        lines.append("member " + member["id"])
    message = ("\n".join(lines) + "\n" + inner).encode("utf-8")
    # §28.2 V4: the device's key of the signature's algorithm: `signKey` (first generation) or the one of `signKeys`
    alg = alg_of(sig["signature"])
    if not isinstance(sig["signature"], str):
        raise invalid("badSignature", detail="signature")
    keys = [dev["signKey"]] + later_keys(dev.get("signKeys"), "badSignature", "device signKeys")
    mine = [k for k in keys if alg_of(k) == alg]
    if not mine:
        if alg == "ed25519" or alg in sign_algs():
            raise invalid("badSignature", detail="the device has no key of " + alg)
        raise too_new("alg", name=alg)
    verify(mine[0], sig["signature"], message, "device signature")
    # V4a: every other later key of the device this program knows must have signed in `also`, and no other key may
    # be there (D791): only `signKeys`, never the first generation's `signKey`, never the one that made `signature`.
    # After the old lock stops signing, `signature` is the new one and `also` is empty.
    others = [k for k in keys[1:] if k is not mine[0]]
    also_algs, also_unknown = check_also(sig, others, others, message, "badSignature", "signature block")
    algs = [alg] + [a for a in also_algs if a != alg]
    # V5
    since = as_int(dev["since"])
    if since is None or at < since:
        raise invalid("notMember", detail="signed before the device's since")
    if member is not None:
        m_since, m_until = as_int(member["since"]), member["until"]
        if m_since is None or at < m_since:
            raise invalid("memberExpired")
        if m_until is not None and (as_int(m_until) is None or at >= as_int(m_until)):
            raise invalid("memberExpired")
        if not isinstance(member["may"], list) or action not in member["may"]:
            raise invalid("notMember", detail="may does not include " + action)
    # V6, V7 (D642): revocations come only from cards, checked whole and of the same root; this program keeps no
    # address book, so only the cards carried in the file. The device need not be listed in the card (V2).
    notes, later = [], {}
    for rv in revoked:
        hit = (rv["target"] == "device" and fp_eq(rv["id"], dev["device"])) or (
            member is not None and rv["target"] == "member" and rv["id"] == member["id"])
        if hit:
            r_at = as_int(rv["at"])
            if r_at is None or r_at <= at:
                raise invalid("revokedDevice", device=rv["id"])
            # D804: with proofs given, a revocation counts from the earlier of its `at` and the time they give its
            # signed text (a revocation dated ahead of when it was made cannot clear what came between)
            if CONTEXT["proven"] is not None and isinstance(rv.get("_signed"), str):
                saved = CONTEXT["proven"]
                try:
                    r_proven, _n = proven_for(rv["_signed"].encode("utf-8"))
                finally:
                    CONTEXT["proven"] = saved
                if r_proven is not None and r_proven < r_at:
                    notes.append("the %s's revocation says %s, but a proof shows it existed no later than %s (D804)"
                                 % (rv["target"], when(r_at), when(r_proven)))
                    r_at = r_proven
            later.setdefault(rv["target"], []).append(r_at)
    revoked_later = None
    for target in sorted(later):
        # §26.6: a proof time earlier than every revocation of the device lifts the note. A member's revocation is
        # treated the same way (D643: V7 covers members since D642).
        proven = CONTEXT["proven"]
        if proven is not None and proven < min(later[target]):
            notes.append("%s was revoked later, but a proof shows the signed thing existed no later than %s, before "
                         "the revocation (§26.6)" % (target, when(proven)))
            revoked_later = bool(revoked_later)
        elif proven is not None:
            notes.append("%s was revoked later; a proof shows the signed thing existed no later than %s, not before "
                         "the revocation (§26.6)" % (target, when(proven)))
            revoked_later = True
        else:
            notes.append("%s was revoked later; the signing time cannot be proven" % target)
            revoked_later = True
    out = {"signer": sig["as"], "name": (os_["name"] if member is not None else cs["name"]), "device": dev["device"],
           "notes": notes, "revokedLater": revoked_later, "at": at, "algs": algs,
           "alsoUnknown": bool(also_unknown or dev_unknown or c.also_unknown)}
    if member is not None:
        out["member"] = member["memberName"]
        out["memberAlgs"] = member_algs
    return out


def reader_revocations(root):
    """V6 (D642): revocations from the cards the reader keeps (--card), checked whole, of the same root only."""
    out = []
    for c in CONTEXT["cards"]:
        if fp_eq(c.signed["fingerprint"], root):
            out.extend(c.revoked)
    return out


def signature_block(sig_bytes_, inner, action):
    sig = parse_json(sig_bytes_, "badSignature")
    return seal_block(sig, inner, action)


def seal_block(sig, inner, action):
    if not isinstance(sig, dict):
        raise invalid("badSignature")
    fmt = as_int(sig.get("format"))
    if fmt is None or fmt < 1:
        raise invalid("badSignature", detail="format")
    if fmt > 2:
        raise too_new("signature", format=fmt, known=2)
    if fmt == 1:
        return block_v1(sig, inner.encode("utf-8"))
    return block_v2(sig, inner, action)


# ---------------------------------------------------------------------------------------------------------------------
# Algorithm status tables (algorithms.json): spec §28.4; signatures whose every lock is retired: §28.5

ALGORITHMS_TEXT = "onedesk-algorithms/1"
STATUSES = ("inUse", "verifyOnly", "retired")  # each stricter than the one before (§28.4)
KINDS = ("sign", "box", "hash", "content")  # another kind is kept: the item still applies by its name (D793)
TABLE_MAX = 256 * 1024  # §28.4 (D793): the whole file at most 256 KiB, at most 200 items; over that tooBig
TABLE_ITEMS = 200
# §28.4 item 1: the table that comes with the program, §12.12's four in use
BUILTIN = [{"name": "ed25519", "kind": "sign", "status": "inUse", "since": 0},
           {"name": "x25519-hkdf-sha256-chacha20poly1305", "kind": "box", "status": "inUse", "since": 0},
           {"name": "sha256", "kind": "hash", "status": "inUse", "since": 0},
           {"name": "xchacha20poly1305", "kind": "content", "status": "inUse", "since": 0}]


def alg_name_ok(name):
    """§12.12: lower-case letters, digits and `-`, at most 64."""
    return isinstance(name, str) and 0 < len(name) <= 64 and all(c in "abcdefghijklmnopqrstuvwxyz0123456789-"
                                                                 for c in name)


def read_table(data):
    """§28.4: `{format: 1, signed, seal}`, the seal a signature block (§12.7) for publish over
    `onedesk-algorithms/1\\n<SHA-256 hex of signed>`. Returns (who signed, issued, items)."""
    if len(data) > TABLE_MAX:
        raise too_big(bytes=len(data), limit=TABLE_MAX)
    obj = parse_json(data, "schema")
    if not isinstance(obj, dict):
        raise invalid("schema")
    fmt = as_int(obj.get("format"))
    if fmt is not None and fmt > 1:
        raise too_new("algorithms", format=fmt, known=1)
    if fmt != 1 or not isinstance(obj.get("signed"), str) or not isinstance(obj.get("seal"), dict):
        raise invalid("schema", detail="not {format: 1, signed, seal}")
    seal = obj["seal"]
    if as_int(seal.get("format")) == 1:
        # §28.4 (D793): format 2 only, like the release list (§9.9)
        raise invalid("badSignature", detail="the seal of a table is a format 2 signature block")
    who = seal_block(seal, "%s\n%s" % (ALGORITHMS_TEXT, sha256_hex(obj["signed"].encode("utf-8"))), "publish")
    t = parse_json(obj["signed"], "schema")
    if not isinstance(t, dict) or as_int(t.get("issued")) is None or not isinstance(t.get("items"), list):
        raise invalid("schema", detail="signed is not {issued, items}")
    if len(t["items"]) > TABLE_ITEMS:
        raise too_big(items=len(t["items"]), limit=TABLE_ITEMS)
    items, seen = [], set()
    for e in t["items"]:
        if not isinstance(e, dict) or not alg_name_ok(e.get("name")) or as_int(e.get("since")) is None:
            raise invalid("schema", detail="an item is not {name, kind, status, since}")
        if e.get("status") not in STATUSES or not isinstance(e.get("kind"), str):
            # §28.4 (D793): a status not known refuses the table: the reader cannot tell how strict it meant to be
            raise invalid("schema", detail="status of " + e["name"])
        if e["name"] in seen:
            raise invalid("schema", detail="two items of " + e["name"])
        seen.add(e["name"])
        items.append({"name": e["name"], "kind": e["kind"], "status": e["status"], "since": as_int(e["since"])})
    return who, as_int(t["issued"]), items


def check_algorithms(data):
    who, issued, items = read_table(data)
    r = Result("valid", None, signer=who["signer"], signerName=who.get("name"), issued=issued, items=items)
    r.notes.extend(who.get("notes", []))
    for e in items:
        r.notes.append("%s (%s): %s since %s" % (e["name"], e["kind"], e["status"], when(e["since"])))
    r.notes.append("a table counts only when signed by the official release place's publisher (§28.4); this "
                   "program does not know who that is, so it shows who signed and leaves it to the reader")
    return r


def stricter(a, b):
    """§28.4: retired over verifyOnly over inUse; of two the same, the earlier `since` (D793)."""
    ra, rb = STATUSES.index(a["status"]), STATUSES.index(b["status"])
    if ra != rb:
        return a if ra > rb else b
    return a if a["since"] <= b["since"] else b


def effective_table():
    """§28.4: the table in force, item by item the strictest of the built-in one and the ones the reader brings
    (--algorithms: taken as the user's own tightening, which can only make things stricter)."""
    out = {e["name"]: e for e in BUILTIN}
    for items in CONTEXT["tables"]:
        for e in items:
            out[e["name"]] = stricter(out[e["name"]], e) if e["name"] in out else e
    return out


def retirement(r, at):
    """§28.5: a valid signature whose every lock is retired (from T on) counts only with a proof earlier than T;
    otherwise the answer is unproven (not badSignature: the signature is right, but no longer shows it was not forged
    later). A lock retired from a day still to come is not retired yet (D793)."""
    if r.status != "valid" or not r.params.get("algs"):
        return r
    table = effective_table()
    now = CONTEXT["now"] if CONTEXT["now"] is not None else int(time.time() * 1000)

    def all_retired(algs):
        ends = []
        for a in algs:
            e = table.get(a)
            if e is None or e["status"] != "retired" or e["since"] > now:
                return None  # §28.5 case 3: a lock still counting signed it
            ends.append(e["since"])
        return max(ends) if ends else None  # §28.5 (D793): of several locks, all retired, the one retired last

    # D805: in an organisation's name the membership's locks count too: whichever set gives way first
    ts = [t for t in (all_retired(r.params["algs"]), all_retired(r.params.get("memberAlgs") or [])) if t is not None]
    if not ts:
        return r
    t = min(ts)
    proven = CONTEXT["proven"]
    if proven is not None and proven < t:
        r.notes.append("the lock (%s) was retired on %s, later than the proof (no later than %s): valid (§28.5)" % (
            ", ".join(r.params["algs"]), when(t), when(proven)))
        return r
    u = Result("unproven", None, **r.params)
    u.notes = list(r.notes)
    u.notes.append("every lock that signed (%s) is retired from %s, and %s: the signature cannot be confirmed (§28.5)"
                   % (", ".join(r.params["algs"]), when(t), "the proof is not earlier" if proven is not None
                      else "there is no proof of an earlier time (--proof)"))
    return u


# ---------------------------------------------------------------------------------------------------------------------
# Packages and letters (.odpack, .odletter): §9, §13

V1_TOP = ["format", "publisher", "publisherName", "root", "title", "edition", "printing", "variant", "publishedAt",
          "resources", "sealed", "publisherKey", "letter"]
V1_RES = ["id", "kind", "parent", "pos", "name", "description", "tags", "body"]
V1_SEALED = ["resource", "field", "salt", "hashes", "value"]
V1_LETTER = ["id", "subject", "comment", "due", "to", "tasks", "inReplyTo", "reply", "pages"]
VARIANTS = ("student", "teacher", "archive", "letter", "reply", "proposal")
LETTERS = ("letter", "reply", "proposal")


def v1_digest(pkg):
    """§9.7.2: SHA-256 of package.json rewritten by the rules 1-7."""
    res_writer = {k: canonical for k in V1_RES}

    def resource(r):
        r = dict(r)
        r.setdefault("parent", None)
        r.setdefault("description", "")
        r.setdefault("tags", [])
        r.setdefault("body", Obj([]))
        return ordered(r, res_writer)

    def letter(l):
        # §9.7.2 rule 6: due, inReplyTo, reply only when there; the others always, with §13.2's defaults (README gap 8)
        l = dict(l)
        for k, v in (("subject", ""), ("comment", ""), ("to", []), ("tasks", []), ("pages", Obj([]))):
            l.setdefault(k, v)
        return ordered(l, {k: canonical for k in V1_LETTER})

    top = {k: canonical for k in V1_TOP}
    top["resources"] = lambda rs: "[" + ",".join(resource(r) for r in rs) + "]"
    top["sealed"] = lambda ss: "[" + ",".join(ordered(s, {k: canonical for k in V1_SEALED}) for s in ss) + "]"
    top["letter"] = letter
    p = dict(pkg)
    p.pop("signature", None)
    p.setdefault("sealed", [])
    return sha256_hex(ordered(p, top).encode("utf-8"))


def check_package(data, kind):
    """kind: 'odpack' or 'odletter'. Returns a Result."""
    if data[:4] == b"PK\x03\x04" or data[:4] == b"PK\x05\x06":
        entries = read_zip(data)
    else:
        raise invalid("notZip")
    if "envelope.json" in entries:
        # an encrypted letter keeps its .odletter name; its bytes are the envelope (§13.7, D642)
        return check_envelope_entries(entries, len(data))
    if "package.json" not in entries:
        raise invalid("badPackage", detail="no package.json")
    pkg = parse_json(entries["package.json"], "badPackage")
    if not isinstance(pkg, dict):
        raise invalid("badPackage")
    fmt = as_int(pkg.get("format"))
    if fmt is None or fmt < 1:
        raise invalid("badPackage", detail="format")
    if fmt > 2:
        raise too_new("package", format=fmt, known=2)
    need(pkg, ["publisher", "publisherName", "root", "title", "edition", "printing", "variant", "publishedAt",
               "resources"], "badPackage", "package.json")
    variant = pkg["variant"]
    if variant not in VARIANTS:
        # §9.2 lists the variants; an unknown one is not a package this program can judge
        raise invalid("badPackage", detail="variant " + str(variant))
    is_letter = variant in LETTERS
    if kind == "odletter" and not is_letter:
        raise invalid("badPackage", detail="a .odletter of variant " + variant)
    if is_letter and not isinstance(pkg.get("letter"), dict):
        raise invalid("badPackage", detail="no letter object")
    check_resources(pkg)
    check_targets(pkg)
    # §9.4: blobs
    blob_ids = []
    for name, body in entries.items():
        if name.startswith("blobs/"):
            bid = name[len("blobs/"):]
            if len(bid) == 64 and all(c in "0123456789abcdef" for c in bid):
                if sha256_hex(body) != bid:
                    raise invalid("blobMismatch", blob=bid)
                blob_ids.append(bid)
    blob_ids.sort()
    info = {"variant": variant, "title": pkg["title"], "publisherName": pkg["publisherName"]}

    if fmt == 1:
        has_key, has_sig = "publisherKey" in pkg, "signature" in pkg
        if has_key != has_sig:
            raise invalid("badSignature", detail="publisherKey without signature or the other way")
        if not has_key:
            if is_letter:
                raise invalid("badSignature", detail="letters must be signed")
            return Result("unsigned", None, format=1, **info)
        lines = ["onedesk-package/1", pkg["root"], str(as_int(pkg["edition"])), str(as_int(pkg["printing"])),
                 variant, v1_digest(pkg), ",".join(blob_ids)]
        key = verify(pkg["publisherKey"], pkg["signature"], "\n".join(lines).encode("utf-8"), "package")
        r = Result("valid", None, format=1, signer=key, algs=[alg_of(pkg["signature"])], **info)
        return retirement(r, None)

    # format 2: §9.7.1
    if "signature.json" not in entries:
        if is_letter:
            raise invalid("badSignature", detail="letters must be signed")
        return Result("unsigned", None, format=2, **info)
    lines = ["onedesk-package/2"]
    for name in sorted((n for n in entries if n != "signature.json"), key=lambda n: n.encode("utf-8")):
        lines.append("%s %s" % (name, sha256_hex(entries[name])))
    who = signature_block(entries["signature.json"], "\n".join(lines),
                          "letters" if is_letter else "publish")
    r = Result("valid", None, format=2, signer=who["signer"], signerName=who.get("name"), **info)
    return signed_result(r, who)


MAX_TARGETS = 500000
MAX_TARGET_TEXT = 1000


def check_targets(pkg):
    """§9.2 `targets`: what each target outside the package is (its name, its book). Only read, not followed."""
    t = pkg.get("targets", {})
    if not isinstance(t, dict):
        raise invalid("schema", what="targets")
    if len(t) > MAX_TARGETS:
        raise too_big(targets=len(t), limit=MAX_TARGETS)

    def text(v, empty_ok=True):
        return isinstance(v, str) and (empty_ok or v != "") and len(_code_points(v)) <= MAX_TARGET_TEXT

    for key, x in t.items():
        ok = text(key, False) and isinstance(x, dict) and text(x.get("name"))
        place = x.get("in") if isinstance(x, dict) else None
        if ok and place is not None:
            ok = (isinstance(place, dict) and text(place.get("root"), False) and text(place.get("title"))
                  and all(place.get(k) is None or text(place[k]) for k in ("publisher", "publisherName"))
                  and (place.get("edition") is None or as_int(place["edition"]) is not None))
        if not ok:
            raise invalid("schema", what="targets")


def check_resources(pkg):
    """§9.3 rules 1-3 (structure only)."""
    res = pkg["resources"]
    if not isinstance(res, list):
        raise invalid("badPackage", detail="resources")
    if len(res) > MAX_RESOURCES:
        raise too_big(resources=len(res), limit=MAX_RESOURCES)
    if pkg["variant"] in ("reply", "proposal"):
        return
    if not res:
        raise invalid("badPackage", detail="no root")
    seen = set()
    for i, r in enumerate(res):
        if not isinstance(r, dict):
            raise invalid("badPackage", detail="resource")
        need(r, ["id", "kind", "parent", "pos", "name"], "badPackage", "resource")
        if r["id"] in seen:
            raise invalid("badPackage", detail="duplicate id")
        if i == 0:
            if r["id"] != pkg["root"] or r["parent"] is not None:
                raise invalid("badPackage", detail="first resource is not the root")
        elif r["parent"] not in seen:
            raise invalid("badPackage", detail="parent not before child")
        seen.add(r["id"])


# ---------------------------------------------------------------------------------------------------------------------
# Plugin packages (.odplugin): §15.3-§15.4


def check_plugin(data):
    entries = read_zip(data, plugin=True)
    if "manifest.json" not in entries:
        raise invalid("badPackage", detail="no manifest.json")
    manifest = parse_json(entries["manifest.json"], "badPackage")
    if not isinstance(manifest, dict) or not isinstance(manifest.get("id"), str) or not isinstance(
            manifest.get("version"), str):
        raise invalid("badPackage", detail="manifest id/version")
    info = {"plugin": manifest["id"], "version": manifest["version"]}
    if "signature.json" not in entries:
        return Result("unsigned", None, **info)
    lines = ["onedesk-plugin/1", manifest["id"], manifest["version"]]
    for name in sorted((n for n in entries if n != "signature.json"), key=lambda n: n.encode("utf-8")):
        lines.append("%s %s" % (name, sha256_hex(entries[name])))
    who = signature_block(entries["signature.json"], "\n".join(lines), "publish")
    r = Result("valid", None, signer=who["signer"], signerName=who.get("name"), **info)
    return signed_result(r, who)


def signed_result(r, who):
    """What a signature block adds to a valid result: V7's note, the locks that signed (§28.2), retirement (§28.5)."""
    r.params["revokedLater"] = who.get("revokedLater")
    r.params["algs"] = who.get("algs")
    r.params["alsoUnknown"] = who.get("alsoUnknown")
    if who.get("memberAlgs"):
        r.params["memberAlgs"] = who["memberAlgs"]  # D805: the locks the membership stands on
    r.notes.extend(who.get("notes", []))
    if who.get("alsoUnknown"):
        r.notes.append("also carries a signature or key of an algorithm this program does not know (§28.2)")
    return retirement(r, who.get("at"))


# ---------------------------------------------------------------------------------------------------------------------
# Identity cards (.odid): §12.3, §12.6


def check_card(data):
    if len(data) > 256 * 1024:
        raise invalid("badCard", detail="too big")
    card = parse_json(data, "badCard")
    if not isinstance(card, dict):
        raise invalid("badCard")
    fmt = as_int(card.get("format"))
    if fmt is not None and fmt > 2:
        raise too_new("card", format=fmt, known=2)
    if fmt == 2:
        c = card_v2(card)
        s = c.signed
        r = Result("valid", None, format=2, signer=s["fingerprint"], name=s["name"], kind=s["kind"],
                   devices=len(c.devices), revoked=len(c.revoked), previous=len(s["previous"]), algs=c.algs,
                   alsoUnknown=c.also_unknown)
        if c.skipped:
            r.notes.append("devices with keys of algorithms not known, skipped: " + ", ".join(sorted(set(c.skipped))))
        if c.also_unknown:
            r.notes.append("also carries a signature or key of an algorithm this program does not know (§28.2)")
        return r
    if fmt != 1:
        raise invalid("badCard", detail="format")
    if len(data) > 64 * 1024:
        raise invalid("badCard", detail="too big")
    need(card, ["name", "publicKey", "fingerprint", "createdAt", "signature"], "badCard", "card")
    check_name(card["name"], "badCard", "card")
    org = card.get("org", "")
    if not isinstance(org, str) or len(org) > 100:
        raise invalid("badCard", detail="org")
    created = as_int(card["createdAt"])
    if created is None:
        raise invalid("badCard", detail="createdAt")
    message = "\n".join(["onedesk-card/1", card["name"], org, card["publicKey"], str(created)]).encode("utf-8")
    try:
        key = verify(card["publicKey"], card["signature"], message, "card")
    except Result as r:
        if r.status == "invalid":
            raise invalid("badCard", detail=r.params.get("detail"))
        raise
    if not fp_eq(key, card["fingerprint"]):
        raise invalid("badCard", detail="fingerprint is not the publicKey's")
    return Result("valid", None, format=1, signer=card["fingerprint"], name=card["name"])


# ---------------------------------------------------------------------------------------------------------------------
# Single receipts (§12.5) given on their own, e.g. a login request. The file does not say which receipt it is (README gap 5):
# it is told by its keys.

RECEIPT_KEYS = [
    (PAIR, {"number", "name", "signKey", "boxKey", "at"}),
    (DEVICE, {"root", "rootKey", "device", "signKey", "boxKey", "since", "issued"}),
    (REVOKE, {"root", "rootKey", "target", "id", "at", "issued"}),
    (ROTATE, {"old", "oldKey", "new", "newKey", "at", "reason"}),
    (MEMBER, {"id", "org", "orgKey", "member", "memberKey", "may"}),
    (LATER, {"device", "key", "at"}),
]


def check_receipt(obj):
    s = parse_json(obj["signed"], "badSignature")
    if not isinstance(s, dict):
        raise invalid("badSignature")
    for domain, keys in RECEIPT_KEYS:
        if keys <= set(s):
            break
    else:
        raise invalid("badSignature", detail="not a receipt this program knows")
    if domain == DEVICE:
        d = device_cert(obj)
        return Result("valid", None, receipt=domain, signer=d["root"])
    if domain == REVOKE:
        d = revocation(obj)
        return Result("valid", None, receipt=domain, signer=d["root"])
    if domain == ROTATE:
        d = rotation(obj)
        return Result("valid", None, receipt=domain, signer=d["old"])
    if domain == MEMBER:
        d = membership(obj)
        return Result("valid", None, receipt=domain, signer=d["org"])
    if domain == LATER:
        return later_key_request(obj)
    # login request: signed by the new device's own signing key
    key = verify(s["signKey"], obj["signature"], (PAIR + "\n" + obj["signed"]).encode("utf-8"), "login request")
    key_fp(s["boxKey"], "boxKey", box=True)
    check_name(s["name"], "badSignature", "login request")
    return Result("valid", None, receipt=domain, signer=key, name=s["name"])


def later_key_request(obj):
    """§28.1 (D794): a device asks for its later key. Checked against that device's certificate from the person's card
    (--card): signed by its `signKey`, and in `also` by exactly the key asked for, a lock this program knows."""
    s = receipt(obj, LATER, "later-key request")
    need(s, ["device", "key", "at"], "badSignature", "later-key request")
    found = [(c, dev) for c in CONTEXT["cards"] for i, dev in c.devices.items() if fp_eq(i, s["device"])]
    if not found:
        raise invalid("unknownDevice", detail="the request can be checked only against the device's certificate: "
                                              "give the person's card (--card)")
    card, dev = found[0]
    message = (LATER + "\n" + obj["signed"]).encode()
    verify(dev["signKey"], obj["signature"], message, "later-key request")
    key = s["key"]
    if not isinstance(key, str) or ":" not in key or alg_of(key) == "ed25519":
        raise invalid("schema", detail="the key asked for is not of a later algorithm")
    if alg_of(key) not in sign_algs():
        raise too_new("alg", name=alg_of(key))
    also = obj.get("also")
    if not isinstance(also, list) or len(also) != 1:
        raise invalid("badSignature", detail="also holds exactly the key asked for")
    check_also(obj, [key], [key], message, "badSignature", "later-key request")
    for rv in card.revoked:
        if rv["target"] == "device" and fp_eq(rv["id"], s["device"]):
            raise invalid("revokedDevice", device=s["device"])
    return Result("valid", None, receipt=LATER, signer=card.signed["fingerprint"], device=dev["device"],
                  key=key_fp(key, "key"))


# ---------------------------------------------------------------------------------------------------------------------
# Encrypted envelopes: §12.11. Without a private key only the outside can be checked.

SUITES = ("x25519-hkdf-sha256-chacha20poly1305",)


def check_envelope_entries(entries, size=0):
    max_entries, max_bytes = LIMITS["envelope"]
    if len(entries) > max_entries or size > max_bytes:
        raise too_big(entries=len(entries), bytes=size)
    env = parse_json(entries["envelope.json"], "badPackage")
    if not isinstance(env, dict):
        raise invalid("badPackage", detail="envelope.json")
    fmt = as_int(env.get("format"))
    if fmt is None or fmt < 1:
        raise invalid("badPackage", detail="envelope format")
    if fmt > 1:
        raise too_new("envelope", format=fmt, known=1)
    if env.get("suite") not in SUITES:
        raise too_new("alg", name=env.get("suite"))
    if "data" not in entries or not isinstance(env.get("to"), list):
        raise invalid("badPackage", detail="envelope without data or recipients")
    if not env["to"]:
        # §12.11 (D642): writers must not; a reader finds no entry for its device, the extreme case of notForYou
        raise invalid("notForYou", detail="the envelope is addressed to no device")
    for t in env["to"]:
        if not isinstance(t, dict) or not is_hex(t.get("enc"), 64) or not is_hex(t.get("key"), 96):
            raise invalid("badPackage", detail="envelope recipient")
    # ChaCha20-Poly1305 adds a 16-byte tag; the content is at least that long
    if len(entries["data"]) < 16:
        raise invalid("badPackage", detail="envelope data shorter than its tag")
    r = Result("sealed", None, recipients=len(env["to"]))
    for t in env["to"]:
        r.notes.append("for device %s of %s" % (t.get("device"), t.get("root")))
    r.notes.append("the envelope itself is not signed; open it with a receiving key to check the letter inside")
    return r


def check_envelope(data):
    return check_envelope_entries(read_zip(data, limits=LIMITS["envelope"]), len(data))


# ---------------------------------------------------------------------------------------------------------------------
# Proof records (.odproof): spec §26. A tree of digests (§26.2, RFC 6962), witnesses signing its root (§26.4), checked
# layer by layer from the outside in (§26.5). Gaps found while writing this: README, D643.

PROOF_MAX = 64 * MiB  # §26.3 "64 MB", read as MiB like the §9.1 table (D643)
PROOF_NESTING = 16  # §26.3: `earlier` nested at most 16 deep
PATH_MAX = 64  # §26.3: `path` at most 64 steps
PROOF_TEXT = "onedesk-proof/1"


def when(ms):
    return datetime.datetime.fromtimestamp(ms / 1000, datetime.timezone.utc).strftime("%Y-%m-%d %H:%M:%S UTC")


def is_digest(s):
    """§26.1, §26.3: 64 lower-case hex digits."""
    return isinstance(s, str) and len(s) == 64 and all(c in "0123456789abcdef" for c in s)


def proof_hashes():
    """§26.3, §28.5: digests a layer's `hash` may name. The drill digest only with --drill; a real program says tooNew."""
    return {"sha256", DRILL_HASH} if DRILL["on"] else {"sha256"}


def hh(hash_, data):
    """§26.2 (D803): the hash function a layer's `hash` names, as bytes. The drill digest is SHA-256("test-sha256" 0
    bytes) (§28.5)."""
    if hash_ == DRILL_HASH:
        return hashlib.sha256(DRILL_HASH.encode() + b"\x00" + data).digest()
    return hashlib.sha256(data).digest()


def digest(hash_, data):
    """A layer's digest of what is under it: an original's bytes, or the full text of `earlier` (§26.3)."""
    return hh(hash_, data).hex()


def renewal_digest(hash_, earlier, original):
    """§26.3 (D803): a renewing layer's leaf written from D803 on: hash(earlier ‖ 0x00 ‖ original), so the new digest
    covers the original too. The form written before, hash(earlier), is read as well."""
    return digest(hash_, earlier.encode("utf-8") + b"\x00" + original)


def leaf_hash(digest, hash_="sha256"):
    """§26.2: the layer's hash over 0x00 ‖ the digest's 32 bytes (D803: the whole tree uses the layer's hash)."""
    return hh(hash_, b"\x00" + bytes.fromhex(digest))


def node_hash(left, right, hash_="sha256"):
    return hh(hash_, b"\x01" + left + right)


def tree_root(hashes, hash_="sha256"):
    """§26.2, RFC 6962 §2.1: split at the largest power of two smaller than n."""
    if len(hashes) == 1:
        return hashes[0]
    k = 1
    while k * 2 < len(hashes):
        k *= 2
    return node_hash(tree_root(hashes[:k], hash_), tree_root(hashes[k:], hash_), hash_)


def proof_witness(i, w, root, hash_="sha256"):
    """§26.4, §26.5 step 3. Returns (fingerprint, time) for a witness that checks, or None with a note.

    Witnesses are added one by one after the root is fixed, so a witness that does not check is only that witness's
    problem (D643): it is named, its time does not count, the record and the other witnesses stand. A witness whose
    device was revoked after the time it gave counts, with a note; revoked at or before it, it does not (V6, V7)."""
    if not isinstance(w, dict) or not isinstance(w.get("kind"), str):
        return None, "witness %d has no kind: not counted" % i
    if w["kind"] != "sig":
        return None, "witness %d is of kind %s: this version cannot check it (§26.4)" % (i, w["kind"])
    seal = w.get("seal")
    name = seal.get("as") if isinstance(seal, dict) and isinstance(seal.get("as"), str) else "?"
    bad = "witness %d (%s): this witness's signature is not valid (%%s); not counted" % (i, name)
    if not isinstance(seal, dict):
        return None, bad % "no seal"
    fmt = as_int(seal.get("format"))
    if fmt is not None and fmt > 2:
        return None, "witness %d (%s): signature block format %d, this version cannot check it" % (i, name, fmt)
    if fmt != 2:
        return None, bad % "the seal must be a format 2 signature block"
    saved, CONTEXT["proven"] = CONTEXT["proven"], None  # the file's own proof does not lift a witness's V7 note
    try:
        # §26.4 writes `root sha256 <root>`; a layer of another digest names its own (D794)
        who = seal_block(seal, "%s\nroot %s %s" % (PROOF_TEXT, hash_, root), "attest")
    except Result as r:
        if r.status == "tooNew":
            return None, "witness %d (%s): %s, this version cannot check it" % (i, name, r.line())
        return None, bad % r.line()
    except (TypeError, ValueError, AttributeError, KeyError, RecursionError) as e:
        # anything wrong inside one entry is only that witness's problem (D643)
        return None, bad % ("malformed: %s" % e)
    finally:
        CONTEXT["proven"] = saved
    note = None
    if who.get("revokedLater"):
        note = "witness %d (%s): this witness's device was revoked later" % (i, who["signer"])
    return (who["signer"], who["at"], who.get("algs") or ["ed25519"]), note


def proof_layers(data, depth=0):
    """Reads one record and the ones inside it. Returns the layers, outermost first: dicts with root, leaves (the
    digests), what, time (earliest accepted witness or None), by (that witness), notes."""
    obj = parse_json(data, "badProof")
    if not isinstance(obj, dict):
        raise invalid("badProof")
    fmt = as_int(obj.get("format"))
    if fmt is not None and fmt > 1:
        raise too_new("proof", format=fmt, known=1)
    if fmt != 1:
        raise invalid("badProof", detail="format")
    hash_ = obj.get("hash")
    if not isinstance(hash_, str):
        raise invalid("badProof", detail="hash")
    if hash_ not in proof_hashes():
        raise too_new("alg", name=hash_)
    need(obj, ["made", "by", "leaves", "root", "witnesses"], "badProof", "proof record")
    if as_int(obj["made"]) is None or not isinstance(obj["by"], str):
        raise invalid("badProof", detail="made/by")
    leaves = obj["leaves"]
    if not isinstance(leaves, list) or not leaves:
        raise invalid("badProof", detail="leaves")
    for leaf in leaves:
        # `ref` may be left out like null (the journal leaf of the samples has none, D643)
        if (not isinstance(leaf, dict) or not is_digest(leaf.get("digest")) or not isinstance(leaf.get("what"), str)
                or not isinstance(leaf.get("ref"), (str, type(None)))):
            raise invalid("badProof", detail="a leaf is not {digest, what, ref}")
    digests = [leaf["digest"] for leaf in leaves]
    root = obj["root"]
    if not is_digest(root):
        raise invalid("badProof", detail="root")
    # §26.5 step 1
    if "path" in obj:
        path = obj["path"]
        if len(leaves) != 1 or not isinstance(path, list):
            raise invalid("badProof", detail="a single-item proof has one leaf and a path")
        if len(path) > PATH_MAX:
            raise too_big(path=len(path), limit=PATH_MAX)
        h = leaf_hash(digests[0], hash_)
        for step in path:
            if (not isinstance(step, list) or len(step) != 2 or step[0] not in ("L", "R")
                    or not is_digest(step[1])):
                raise invalid("badProof", detail="path step")
            sib = bytes.fromhex(step[1])
            h = node_hash(sib, h, hash_) if step[0] == "L" else node_hash(h, sib, hash_)
    else:
        if any(a >= b for a, b in zip(digests, digests[1:])):
            raise invalid("badProof", detail="leaves not in order or repeated (§26.2)")
        h = tree_root([leaf_hash(d, hash_) for d in digests], hash_)
    if h.hex() != root:
        raise invalid("proofMismatch", layer=depth, detail="the leaves do not make the root")
    layer = {"root": root, "leaves": digests, "what": [leaf["what"] for leaf in leaves], "notes": [], "hash": hash_,
             "covers": True}
    # §26.5 steps 3-4
    if not isinstance(obj["witnesses"], list):
        raise invalid("badProof", detail="witnesses")
    trust = CONTEXT["trust"]
    accepted = []
    for i, w in enumerate(obj["witnesses"]):
        got, note = proof_witness(i, w, root, hash_)
        if note:
            layer["notes"].append(note)
        if got is None:
            continue
        if trust is not None and fp_norm(got[0]) not in trust:
            layer["notes"].append("witness %d (%s) checks but is not one the reader accepts (--trust)" % (i, got[0]))
            continue
        accepted.append((got[1], got[0], got[2]))
    accepted.sort()
    layer["accepted"] = accepted
    layer["time"], layer["by"] = accepted[0][:2] if accepted else (None, None)
    layers = [layer]
    # §26.5 step 2
    if "earlier" in obj:
        earlier = obj["earlier"]
        if depth + 1 > PROOF_NESTING:
            raise too_big(earlier=depth + 1, limit=PROOF_NESTING)
        if not isinstance(earlier, str):
            raise invalid("badProof", detail="earlier is not a string")
        if len(leaves) != 1 or leaves[0]["what"] != "proof":
            raise invalid("badProof", detail="a renewal has one leaf of what proof")
        # §28.5: a renewal's `hash` may be another digest; it is the one `earlier` is taken by. D803: the leaf is
        # hash(earlier ‖ 0 ‖ original), checked once the original is known (bind), or — written before — hash(earlier)
        layer["earlier"] = earlier
        layer["covers"] = digest(hash_, earlier.encode("utf-8")) != digests[0]
        inner = proof_layers(earlier, depth + 1)
        if len(inner[0]["leaves"]) != 1:
            raise invalid("badProof", detail="earlier is not a single-item proof")
        layers.extend(inner)
    if depth == 0:
        settle(layers)
    return layers


def retired_since(algs):
    """§28.5: the day from which every one of `algs` is retired by the reader's now (the latest of their days), or None
    when one of them still counts (or there are none to judge)."""
    if not algs:
        return None
    table = effective_table()
    now = CONTEXT["now"] if CONTEXT["now"] is not None else int(time.time() * 1000)
    ends = []
    for a in algs:
        e = table.get(a)
        if e is None or e["status"] != "retired" or e["since"] > now:
            return None
        ends.append(e["since"])
    return max(ends)


def settle(layers):
    """§28.5 (D800, 7-0 §7.6): a witness whose own locks are all retired (from T on) gives its time only when the layer
    over it (the one that renewed this layer, outermost first) is proven earlier than T; that layer is judged the same
    way, from the outermost down. Sets each layer's time and witness from the witnesses that stand."""
    outer = None
    for n, layer in enumerate(layers):
        standing = []
        for t, fp, algs in layer["accepted"]:
            since = retired_since(algs)
            if since is not None and not (outer is not None and outer < since):
                layer["notes"].append("layer %d: witness %s signed with %s, retired from %s, and no layer over it is "
                                      "proven earlier: its time does not count (§28.5)" % (n, fp, ", ".join(algs), when(since)))
                continue
            standing.append((t, fp))
        layer["time"], layer["by"] = standing[0] if standing else (None, None)
        outer = layer["time"]


def bind(layers, original):
    """§26.5 step 2 (D803) for one original: the innermost leaf is its digest, and each renewing layer written the new
    way has hash(earlier ‖ 0 ‖ original) for its leaf. Raises proofMismatch otherwise."""
    if digest(layers[-1]["hash"], original) not in layers[-1]["leaves"]:
        raise invalid("proofMismatch", detail="not a leaf of this proof")
    for n, layer in enumerate(layers[:-1]):
        if layer["covers"] and renewal_digest(layer["hash"], layer["earlier"], original) != layer["leaves"][0]:
            raise invalid("proofMismatch", layer=n, detail="the leaf is neither hash(earlier) nor hash(earlier 0 original)")


def proof_time(layers):
    """§26.5 step 5: the time of the innermost layer."""
    return layers[-1]["time"], layers[-1]["by"]


def check_proof(data):
    if len(data) > PROOF_MAX:
        raise too_big(size=len(data), limit=PROOF_MAX)
    layers = proof_layers(data)
    inner = layers[-1]
    # §26.5 step 2: the innermost leaf is the original (for a whole volume, one of its leaves)
    matched = 0
    for name, data in CONTEXT["originals"]:
        try:
            bind(layers, data)
        except Result as r:
            r.params["original"] = os.path.basename(name)
            raise
        matched += 1
    t, by = proof_time(layers)
    # D803: whether each layer's digest covers the original itself, outermost first (known once an original is given)
    covers = [layer["covers"] for layer in layers] if matched else None
    r = Result("valid", None, root=layers[0]["root"], layers=len(layers), leaves=len(layers[0]["leaves"]),
               notAfter=t, witness=by, originals=matched or None, covers=covers)
    for n, layer in enumerate(layers):
        r.notes.extend(layer["notes"])
        if len(layers) > 1:
            r.notes.append("layer %d: root %s, witnessed %s" % (
                n, layer["root"], when(layer["time"]) if layer["time"] is not None else "by no one accepted"))
    if t is None:
        r.notes.append("no witness this reader accepts: the proof gives no time (§26.5 step 4)")
    else:
        r.notes.append("proven to exist no later than %s (witness: %s)" % (when(t), by))
    if not matched:
        r.notes.append("no original given (--original): only the record itself was checked")
        if any(layer["covers"] for layer in layers[:-1]):
            r.notes.append("a renewing layer covers the original too (§26.3): it is checked only with the original")
    return r


def proven_for(original):
    """The proof time of a signed file from the proofs the reader gave (--proof), for the V7 exception (§26.6)."""
    best, notes = None, []
    for name, data in CONTEXT["proofs"]:
        try:
            layers = proof_layers(data)
        except Result as r:
            notes.append("proof %s: %s" % (os.path.basename(name), r.line()))
            continue
        try:
            bind(layers, original)
        except Result:
            notes.append("proof %s is not a proof of this file" % os.path.basename(name))
            continue
        t, _by = proof_time(layers)
        if t is not None and (best is None or t < best):
            best = t
    return best, notes


# ---------------------------------------------------------------------------------------------------------------------
# Dispatch


def check_bytes(data, name):
    """One file. With --proof, the proof time of this file is worked out first, for the V7 exception (§26.6)."""
    ext = os.path.splitext(name)[1].lower()
    CONTEXT["proven"], notes = None, []
    if ext != ".odproof" and CONTEXT["proofs"]:
        CONTEXT["proven"], notes = proven_for(data)
    try:
        r = _check_bytes(data, ext)
    finally:
        CONTEXT["proven"] = None
    r.notes.extend(notes)
    return r


def _check_bytes(data, ext):
    try:
        if ext == ".odproof":
            return check_proof(data)
        if ext in (".odpack", ".odletter"):
            return check_package(data, ext[1:])
        if ext == ".odplugin":
            return check_plugin(data)
        if ext == ".odid":
            return check_card(data)
        if ext == ".odenv":
            return check_envelope(data)
        if ext == ".json":
            obj = parse_json(data, "badSignature")
            if isinstance(obj, dict) and "format" in obj and "seal" in obj:
                return check_algorithms(data)  # §28.4
            if isinstance(obj, dict) and "format" in obj and "signed" in obj:
                return check_card(data)
            if isinstance(obj, dict) and isinstance(obj.get("signed"), str):
                return check_receipt(obj)
        if data[:2] == b"PK":
            entries = read_zip(data)
            if "envelope.json" in entries:
                return check_envelope_entries(entries, len(data))
            return check_package(data, "odpack")
        raise invalid("unknownFile", detail="not a OneDesk file this program checks")
    except Result as r:
        return r
    except RecursionError:
        return invalid("badPackage", detail="nested too deep")


def check_file(path):
    with open(path, "rb") as f:
        return check_bytes(f.read(), path)


def show(path, r):
    print("%s: %s" % (path, r.line()))
    for n in r.notes:
        print("    " + n)


# ---------------------------------------------------------------------------------------------------------------------
# --samples: every sample against the expected results


HERE = os.path.dirname(os.path.abspath(__file__))
REPO = os.path.dirname(os.path.dirname(HERE))
SAMPLES = os.path.join(REPO, "crates", "formats", "tests", "data")


# proof-expected.json and proof-journal.json: data of the proof samples (spec §26.8), not files this program checks
# (the journal summary is an original, checked through the proof of the volume).
NOT_SAMPLES = ("README.md", "expected.json", "v2-expected.json", "keys.json", "verify-expected.json",
               "proof-expected.json", "proof-journal.json", "proof-ahead-revocation.json", "proof-witness-expected.json",
               "rot-expected.json", "refs-expected.json", "hy-expected.json", "hy-keys.json")


def give(given, base=""):
    """Puts what the reader brings into CONTEXT: {"originals": [...], "proofs": [...], "cards": [...], "trust": [...],
    "algorithms": [...]}. Returns a list of problems (a card or table that does not check is not used).
    Whether the drill algorithms are known (DRILL) is set apart, before: it decides how the cards here read."""
    problems = []
    CONTEXT.update(cards=[], proofs=[], originals=[], trust=None, proven=None, tables=[], now=None)
    for name in given.get("originals", []):
        with open(os.path.join(base, name), "rb") as f:
            CONTEXT["originals"].append((name, f.read()))
    for name in given.get("proofs", []):
        with open(os.path.join(base, name), "rb") as f:
            CONTEXT["proofs"].append((name, f.read()))
    for name in given.get("cards", []):
        with open(os.path.join(base, name), "rb") as f:
            data = f.read()
        try:
            card = parse_json(data, "badCard")
            if not isinstance(card, dict) or as_int(card.get("format")) != 2:
                raise invalid("badCard", detail="only format 2 cards carry revocations")
            c = card_v2(card)
            CONTEXT["cards"].append(c)
        except Result as r:
            problems.append("card %s not used: %s" % (name, r.line()))
    for name in given.get("algorithms", []):
        with open(os.path.join(base, name), "rb") as f:
            data = f.read()
        try:
            CONTEXT["tables"].append(read_table(data)[2])
        except Result as r:
            problems.append("table %s not used: %s" % (name, r.line()))
    if given.get("trust"):
        CONTEXT["trust"] = {fp_norm(t) for t in given["trust"]}
    return problems


def compare(r, want):
    got = {"status": r.status}
    if r.reason:
        got["reason"] = r.reason
    for k in want:
        if k not in ("status", "reason"):
            got[k] = r.params.get(k)
    return got == want


def run_samples(verbose=True):
    with open(os.path.join(SAMPLES, "verify-expected.json"), "rb") as f:
        expected = json.load(f)
    with open(os.path.join(SAMPLES, "expected.json"), "rb") as f:
        contents = json.load(f)
    bad = 0
    waiting = {n: part for part, ns in expected.get("waiting", {}).items() if not part.startswith("_") for n in ns}
    DRILL["on"] = False
    names = sorted(n for n in os.listdir(SAMPLES) if not n.startswith("._"))
    for name in names:
        path = os.path.join(SAMPLES, name)
        if name in NOT_SAMPLES:
            continue
        # A folder holds samples of its own with their own expected results (readable/: PDFs, public specification
        # §25, which this program does not read).
        if os.path.isdir(path):
            continue
        want = expected["samples"].get(name)
        if want is None:
            print("MISMATCH %s: no expected result in verify-expected.json" % name)
            bad += 1
            continue
        want = dict(want)
        give(want.pop("given", {}), SAMPLES)
        r = check_file(path)
        ok = compare(r, want)
        # Samples of a part of the specification this program has not caught up with yet (verify-expected.json
        # "waiting": the part and its samples): said, not counted; whoever catches up takes them off the list.
        if not ok and name in waiting:
            if verbose:
                print("waiting  %s (%s): %s" % (name, waiting[name], r.line()))
            continue
        if ok and name in contents:
            ok = contents_match(path, contents[name])
        if verbose or not ok:
            print("%s %s: %s" % ("ok      " if ok else "MISMATCH", name, r.line()))
            if not ok:
                print("         expected %s" % json.dumps(want, ensure_ascii=False, sort_keys=True))
        bad += 0 if ok else 1
    for name in expected["samples"]:
        if name not in names:
            print("MISSING  %s" % name)
            bad += 1
    # Checks of a sample together with what a reader brings (V7 with a kept card and a proof, §26.6)
    for case in expected.get("with", []):
        problems = give(case["given"], SAMPLES)
        r = check_file(os.path.join(SAMPLES, case["file"]))
        ok = compare(r, case["expect"]) and not problems
        if verbose or not ok:
            print("%s %s with %s: %s" % ("ok      " if ok else "MISMATCH", case["file"],
                                         json.dumps(case["given"], sort_keys=True), r.line()))
            for p in problems:
                print("         " + p)
            if not ok:
                print("         expected %s" % json.dumps(case["expect"], ensure_ascii=False, sort_keys=True))
        bad += 0 if ok else 1
    # §28.7: the same samples read by a reader that knows the drill algorithms (test-dup, test-sha256)
    DRILL["on"] = True
    try:
        for name, want in sorted(expected.get("drill", {}).get("samples", {}).items()):
            want = dict(want)
            problems = give(want.pop("given", {}), SAMPLES)
            r = check_file(os.path.join(SAMPLES, name))
            ok = compare(r, want) and not problems
            if verbose or not ok:
                print("%s %s (drill): %s" % ("ok      " if ok else "MISMATCH", name, r.line()))
                for p in problems:
                    print("         " + p)
                if not ok:
                    print("         expected %s" % json.dumps(want, ensure_ascii=False, sort_keys=True))
            bad += 0 if ok else 1
    finally:
        DRILL["on"] = False
    give({})
    return bad


def contents_match(path, want):
    """The package reads back as the format library read it when the sample was written (samples' expected.json)."""
    with open(path, "rb") as f:
        entries = read_zip(f.read())
    pkg = json.loads(entries["package.json"])
    pkg.pop("signature", None)
    blobs = sorted(n[6:] for n in entries if n.startswith("blobs/"))
    got = dict(pkg)
    got["blobs"] = blobs
    got.setdefault("sealed", [])
    if got != want:
        print("         contents differ from the samples' expected.json")
        return False
    return True


def main(argv):
    if not argv or argv[0] in ("-h", "--help"):
        print(__doc__ if __doc__ else "usage: odcheck.py <file>... | --samples")
        print("usage: python3 -I odcheck.py [--drill] [--original F] [--proof F] [--card F] [--trust FP] "
              "[--algorithms F] <file>...")
        print("       python3 -I odcheck.py --samples")
        return 2
    if argv[0] == "--samples":
        bad = run_samples(verbose="-q" not in argv)
        print("odcheck: %s" % ("all samples as expected" if bad == 0 else "%d mismatch(es)" % bad))
        return 1 if bad else 0
    given, files, i = {}, [], 0
    options = {"--original": "originals", "--proof": "proofs", "--card": "cards", "--trust": "trust",
               "--algorithms": "algorithms"}
    while i < len(argv):
        if argv[i] == "--drill":
            DRILL["on"] = True
            i += 1
        elif argv[i] in options:
            if i + 1 >= len(argv):
                print("%s needs a value" % argv[i])
                return 2
            given.setdefault(options[argv[i]], []).append(argv[i + 1])
            i += 2
        else:
            files.append(argv[i])
            i += 1
    try:
        for p in give(given):
            print(p)
    except OSError as e:
        print("cannot read %s (%s)" % (e.filename, e.strerror))
        return 2
    worst = 0
    for path in files:
        try:
            r = check_file(path)
        except OSError as e:
            print("%s: cannot read (%s)" % (path, e.strerror))
            worst = 2
            continue
        show(path, r)
        if r.status in ("invalid", "unproven"):
            worst = max(worst, 1)
    return worst


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
