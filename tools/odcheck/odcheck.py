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
#
# Proof records (.odproof, spec §26): the fingerprint tree (RFC 6962), `earlier` layers and `sig` witnesses; witnesses of
# kinds not known (`postmark`, `rfc3161`, ...) are listed as "this version cannot check it", not counted (§26.4).

import datetime
import hashlib
import json
import os
import struct
import sys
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
        self.status = status  # valid | unsigned | invalid | tooNew | sealed | tooBig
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
CONTEXT = {"cards": [], "proofs": [], "originals": [], "trust": None, "proven": None}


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


def key_bytes(text, what):
    """A key written in a signed thing (§1.3, §12.5): first generation is 64 hex digits; later ones are `<name>:...`.

    Returns the 32 bytes of an Ed25519 key; raises tooNew for a name not known, badSignature otherwise."""
    if isinstance(text, str) and ":" in text:
        name = text.split(":", 1)[0]
        if name == "ed25519":
            # §12.5: the first generation has one way of writing only
            raise invalid("badSignature", detail=what + " written with a name")
        raise too_new("alg", name=name)
    if not is_hex(text, 64):
        raise invalid("badSignature", detail=what + " is not 64 hex digits")
    return bytes.fromhex(text)


def sig_bytes(text, what):
    if isinstance(text, str) and ":" in text:
        name = text.split(":", 1)[0]
        if name == "ed25519":
            raise invalid("badSignature", detail=what + " written with a name")
        raise too_new("alg", name=name)
    if not is_hex(text, 128):
        raise invalid("badSignature", detail=what + " is not 128 hex digits")
    return bytes.fromhex(text)


def verify(key_text, sig_text, message, what):
    key = key_bytes(key_text, what + " key")
    sig = sig_bytes(sig_text, what + " signature")
    if not ed25519_verify(key, message, sig):
        raise invalid("badSignature", detail=what + " does not verify")
    return key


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
    if not fp_eq(fingerprint(root), s["root"]):
        raise invalid("badSignature", detail="device certificate root is not its rootKey's fingerprint")
    sign = key_bytes(s["signKey"], "device signKey")  # tooNew here when the device's key is a newer algorithm
    if not fp_eq(fingerprint(sign), s["device"]):
        raise invalid("badSignature", detail="device id is not its signKey's fingerprint")
    key_bytes(s["boxKey"], "device boxKey")
    check_name(s["name"], "badSignature", "device")
    return s


def revocation(obj):
    s = receipt(obj, REVOKE, "revocation")
    need(s, ["root", "rootKey", "target", "id", "at", "issued"], "badSignature", "revocation")
    root = verify(s["rootKey"], obj["signature"], (REVOKE + "\n" + obj["signed"]).encode(), "revocation")
    if not fp_eq(fingerprint(root), s["root"]):
        raise invalid("badSignature", detail="revocation root is not its rootKey's fingerprint")
    return s


def rotation(obj):
    s = receipt(obj, ROTATE, "key change")
    need(s, ["old", "oldKey", "new", "newKey", "at", "reason"], "badSignature", "key change")
    old = verify(s["oldKey"], obj["signature"], (ROTATE + "\n" + obj["signed"]).encode(), "key change")
    if not fp_eq(fingerprint(old), s["old"]):
        raise invalid("badSignature", detail="key change old is not its oldKey's fingerprint")
    new = key_bytes(s["newKey"], "key change newKey")
    if not fp_eq(fingerprint(new), s["new"]):
        raise invalid("badSignature", detail="key change new is not its newKey's fingerprint")
    return s


def membership(obj):
    s = receipt(obj, MEMBER, "membership")
    need(s, ["id", "org", "orgKey", "orgName", "member", "memberKey", "memberName", "may", "since", "until", "issued"],
         "badSignature", "membership")
    org = verify(s["orgKey"], obj["signature"], (MEMBER + "\n" + obj["signed"]).encode(), "membership")
    if not fp_eq(fingerprint(org), s["org"]):
        raise invalid("badSignature", detail="membership org is not its orgKey's fingerprint")
    if not fp_eq(fingerprint(key_bytes(s["memberKey"], "memberKey")), s["member"]):
        raise invalid("badSignature", detail="membership member is not its memberKey's fingerprint")
    check_name(s["orgName"], "badSignature", "membership org")
    check_name(s["memberName"], "badSignature", "membership member")
    return s


def card_v2(obj, reason="badCard"):
    """§12.6. Returns (signed, devices {id: signed}, revoked [signed], skipped [names of algorithms not known])."""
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
        root = verify(s["rootKey"], obj["signature"], ("onedesk-card/2\n" + obj["signed"]).encode(), "card")
        if not fp_eq(fingerprint(root), s["fingerprint"]):
            raise invalid(reason, detail="card fingerprint is not its rootKey's")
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
            devices[dev["device"]] = dev
        revoked = []
        for r in s["revoked"]:
            rv = revocation(r)
            if not fp_eq(rv["root"], s["fingerprint"]):
                raise invalid(reason, detail="revocation of another root")
            revoked.append(rv)
        olds = []
        rotations = [rotation(p) for p in s["previous"]]
        olds = {fp_norm(p["old"]) for p in rotations}
        for p in rotations:
            if not fp_eq(p["new"], s["fingerprint"]) and fp_norm(p["new"]) not in olds:
                raise invalid(reason, detail="key change not chained to this card")
    except Result as r:
        if r.status == "invalid" and r.reason == "badSignature":
            raise invalid(reason, detail=r.params.get("detail"))
        raise
    return s, devices, revoked, skipped


def block_v1(sig, message):
    """§9.7.1, §15.4: one key signs directly. Returns the signer."""
    need(sig, ["format", "publicKey", "fingerprint", "signature"], "badSignature", "signature.json")
    key = verify(sig["publicKey"], sig["signature"], message, "signature")
    if not fp_eq(fingerprint(key), sig["fingerprint"]):
        raise invalid("badSignature", detail="fingerprint is not the publicKey's")
    return {"signer": sig["fingerprint"], "name": None}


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
    cs, _devices, revoked, _skipped = card_v2(card, reason="badSignature")
    if not fp_eq(cs["fingerprint"], dev["root"]):
        raise invalid("badSignature", detail="card and device certificate of different roots")
    revoked = revoked + reader_revocations(dev["root"])
    # V3
    member = None
    if "member" in sig:
        member = membership(sig["member"])
        if not fp_eq(member["org"], sig["as"]) or not fp_eq(member["member"], dev["root"]):
            raise invalid("notMember")
        if "orgCard" not in sig:
            raise invalid("badSignature", detail="no orgCard")
        os_, _, org_revoked, _ = card_v2(sig["orgCard"], reason="badSignature")
        if not fp_eq(os_["fingerprint"], sig["as"]) or os_["rootKey"] != member["orgKey"]:
            raise invalid("notMember", detail="orgCard is not the org's")
        revoked = revoked + org_revoked + reader_revocations(sig["as"])
    elif not fp_eq(sig["as"], dev["root"]):
        raise invalid("badSignature", detail="as is not the device's root")
    # V4: the text signed (§12.7); the device id is written as it is in the certificate, with its spaces (README gap 1)
    lines = ["onedesk-sig/2", "as " + sig["as"], "at " + str(at), "device " + dev["device"]]
    if member is not None:
        lines.append("member " + member["id"])
    message = ("\n".join(lines) + "\n" + inner).encode("utf-8")
    verify(dev["signKey"], sig["signature"], message, "device signature")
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
        else:
            notes.append("%s was revoked later; the signing time cannot be proven" % target)
            revoked_later = True
    out = {"signer": sig["as"], "name": (os_["name"] if member is not None else cs["name"]), "device": dev["device"],
           "notes": notes, "revokedLater": revoked_later, "at": at}
    if member is not None:
        out["member"] = member["memberName"]
    return out


def reader_revocations(root):
    """V6 (D642): revocations from the cards the reader keeps (--card), checked whole, of the same root only."""
    out = []
    for cs, revoked in CONTEXT["cards"]:
        if fp_eq(cs["fingerprint"], root):
            out.extend(revoked)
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
        r = Result("valid", None, format=1, signer=fingerprint(key), **info)
        return r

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
    r.params["revokedLater"] = who.get("revokedLater")
    r.notes.extend(who.get("notes", []))
    return r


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
    r.params["revokedLater"] = who.get("revokedLater")
    r.notes.extend(who.get("notes", []))
    return r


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
        s, devices, revoked, skipped = card_v2(card)
        r = Result("valid", None, format=2, signer=s["fingerprint"], name=s["name"], kind=s["kind"],
                   devices=len(devices), revoked=len(revoked), previous=len(s["previous"]))
        if skipped:
            r.notes.append("devices with keys of algorithms not known, skipped: " + ", ".join(sorted(set(skipped))))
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
    if not fp_eq(fingerprint(key), card["fingerprint"]):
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
    # login request: signed by the new device's own signing key
    key = verify(s["signKey"], obj["signature"], (PAIR + "\n" + obj["signed"]).encode("utf-8"), "login request")
    key_bytes(s["boxKey"], "boxKey")
    check_name(s["name"], "badSignature", "login request")
    return Result("valid", None, receipt=domain, signer=fingerprint(key), name=s["name"])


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


def leaf_hash(digest):
    return hashlib.sha256(b"\x00" + bytes.fromhex(digest)).digest()


def node_hash(left, right):
    return hashlib.sha256(b"\x01" + left + right).digest()


def tree_root(hashes):
    """§26.2, RFC 6962 §2.1: split at the largest power of two smaller than n."""
    if len(hashes) == 1:
        return hashes[0]
    k = 1
    while k * 2 < len(hashes):
        k *= 2
    return node_hash(tree_root(hashes[:k]), tree_root(hashes[k:]))


def proof_witness(i, w, root):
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
        who = seal_block(seal, "%s\nroot sha256 %s" % (PROOF_TEXT, root), "attest")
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
    return (who["signer"], who["at"]), note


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
    if obj.get("hash") != "sha256":
        if isinstance(obj.get("hash"), str):
            raise too_new("alg", name=obj["hash"])
        raise invalid("badProof", detail="hash")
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
        h = leaf_hash(digests[0])
        for step in path:
            if (not isinstance(step, list) or len(step) != 2 or step[0] not in ("L", "R")
                    or not is_digest(step[1])):
                raise invalid("badProof", detail="path step")
            sib = bytes.fromhex(step[1])
            h = node_hash(sib, h) if step[0] == "L" else node_hash(h, sib)
    else:
        if any(a >= b for a, b in zip(digests, digests[1:])):
            raise invalid("badProof", detail="leaves not in order or repeated (§26.2)")
        h = tree_root([leaf_hash(d) for d in digests])
    if h.hex() != root:
        raise invalid("proofMismatch", layer=depth, detail="the leaves do not make the root")
    layer = {"root": root, "leaves": digests, "what": [leaf["what"] for leaf in leaves], "notes": []}
    # §26.5 steps 3-4
    if not isinstance(obj["witnesses"], list):
        raise invalid("badProof", detail="witnesses")
    trust = CONTEXT["trust"]
    accepted = []
    for i, w in enumerate(obj["witnesses"]):
        got, note = proof_witness(i, w, root)
        if note:
            layer["notes"].append(note)
        if got is None:
            continue
        if trust is not None and fp_norm(got[0]) not in trust:
            layer["notes"].append("witness %d (%s) checks but is not one the reader accepts (--trust)" % (i, got[0]))
            continue
        accepted.append((got[1], got[0]))
    accepted.sort()
    layer["time"], layer["by"] = accepted[0] if accepted else (None, None)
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
        if sha256_hex(earlier.encode("utf-8")) != digests[0]:
            raise invalid("proofMismatch", layer=depth, detail="earlier is not the leaf's digest")
        inner = proof_layers(earlier, depth + 1)
        if len(inner[0]["leaves"]) != 1:
            raise invalid("badProof", detail="earlier is not a single-item proof")
        layers.extend(inner)
    return layers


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
    for name, digest in CONTEXT["originals"]:
        if digest not in inner["leaves"]:
            raise invalid("proofMismatch", original=os.path.basename(name), detail="not a leaf of this proof")
        matched += 1
    t, by = proof_time(layers)
    r = Result("valid", None, root=layers[0]["root"], layers=len(layers), leaves=len(layers[0]["leaves"]),
               notAfter=t, witness=by, originals=matched or None)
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
    return r


def proven_for(digest):
    """The proof time of a signed file from the proofs the reader gave (--proof), for the V7 exception (§26.6)."""
    best, notes = None, []
    for name, data in CONTEXT["proofs"]:
        try:
            layers = proof_layers(data)
        except Result as r:
            notes.append("proof %s: %s" % (os.path.basename(name), r.line()))
            continue
        if digest not in layers[-1]["leaves"]:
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
        CONTEXT["proven"], notes = proven_for(sha256_hex(data))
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
               "proof-expected.json", "proof-journal.json", "proof-witness-expected.json",
               "rot-expected.json")


def give(given, base=""):
    """Puts what the reader brings into CONTEXT: {"originals": [...], "proofs": [...], "cards": [...], "trust": [...]}.
    Returns a list of problems (a card that does not check is not used)."""
    problems = []
    CONTEXT.update(cards=[], proofs=[], originals=[], trust=None, proven=None)
    for name in given.get("originals", []):
        with open(os.path.join(base, name), "rb") as f:
            CONTEXT["originals"].append((name, sha256_hex(f.read())))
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
            cs, _devices, revoked, _skipped = card_v2(card)
            CONTEXT["cards"].append((cs, revoked))
        except Result as r:
            problems.append("card %s not used: %s" % (name, r.line()))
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
        print("usage: python3 -I odcheck.py [--original F] [--proof F] [--card F] [--trust FP] <file>...")
        print("       python3 -I odcheck.py --samples")
        return 2
    if argv[0] == "--samples":
        bad = run_samples(verbose="-q" not in argv)
        print("odcheck: %s" % ("all samples as expected" if bad == 0 else "%d mismatch(es)" % bad))
        return 1 if bad else 0
    given, files, i = {}, [], 0
    options = {"--original": "originals", "--proof": "proofs", "--card": "cards", "--trust": "trust"}
    while i < len(argv):
        if argv[i] in options:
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
        if r.status in ("invalid",):
            worst = max(worst, 1)
    return worst


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
