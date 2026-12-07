#!/usr/bin/env python3
# Tests of odcheck.py, standard library only:  python3 -I -B tools/odcheck/test_odcheck.py
#
# 1. Ed25519 against the test vectors of RFC 8032 §7.1.
# 2. Every sample checks as crates/formats/tests/data/verify-expected.json says.
# 3. Changing one byte of a signed part of every signed sample makes it fail (status invalid).
# 4. Formats and algorithms not known say tooNew, never invalid (spec §18.1 R2).
# 5. Proof records (spec §26): a changed byte of what the tree or a witness covers, or of the original, fails.
# 6. Key rotation (spec §28): `also`, `rootKeys`, `signKeys` (V4, V4a), the drill algorithms, status tables, unproven.

import hashlib
import importlib.util
import json
import os
import struct
import sys
import unittest
import zlib

sys.dont_write_bytecode = True
HERE = os.path.dirname(os.path.abspath(__file__))
_spec = importlib.util.spec_from_file_location("odcheck", os.path.join(HERE, "odcheck.py"))
od = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(od)
SAMPLES = od.SAMPLES

# RFC 8032 §7.1, TEST 1, 2, 3: (public key, message, signature)
VECTORS = [
    ("d75a980182b10ab7d54bfed3c964073a0ee172f3daa62325af021a68f707511a", "",
     "e5564300c360ac729086e2cc806e828a84877f1eb8e5d974d873e065224901555fb8821590a33bacc61e39701cf9b46bd25bf5f0595bbe24"
     "655141438e7a100b"),
    ("3d4017c3e843895a92b70aa74d1b7ebc9c982ccf2ec4968cc0cd55f12af4660c", "72",
     "92a009a9f0d4cab8720e820b5f642540a2b27b5416503f8fb3762223ebdb69da085ac1e43e15996e458f3613d0f11d8c387b2eaeb4302aee"
     "b00d291612bb0c00"),
    ("fc51cd8e6218a1a38da47ed00230f0580816ed13ba3303ac5deb911548908025", "af82",
     "6291d657deec24024827e69c3abe01a30ce548a284743a445e3680d7db5ac3ac18ff9b538d16f290ae67f760984dc6594a7c15e9716ed28d"
     "c027beceea1ec40a"),
]


def zip_of(entries):
    """A stored zip in the spec's way (§9.1): no compression, flag 0x0800, times 0, no extras."""
    local, central, off = b"", b"", 0
    for name, body in entries.items():
        n = name.encode("utf-8")
        crc = zlib.crc32(body) & 0xFFFFFFFF
        head = struct.pack("<IHHHHHIIIHH", 0x04034B50, 20, 0x0800, 0, 0, 0, crc, len(body), len(body), len(n), 0)
        central += struct.pack("<IHHHHHHIIIHHHHHII", 0x02014B50, 20, 20, 0x0800, 0, 0, 0, crc, len(body), len(body),
                               len(n), 0, 0, 0, 0, 0, off) + n
        local += head + n + body
        off += len(head) + len(n) + len(body)
    end = struct.pack("<IHHHHIIH", 0x06054B50, 0, 0, len(entries), len(entries), len(central), off, 0)
    return local + central + end


def flip_text(b):
    """Change one hex digit near the middle, so JSON stays JSON and the change is a real one."""
    a = bytearray(b)
    mid = len(a) // 2
    for d in range(len(a)):
        for i in (mid + d, mid - d):
            if 0 <= i < len(a) and chr(a[i]) in "0123456789abcdef":
                a[i] = ord("0123456789abcdef"[("0123456789abcdef".index(chr(a[i])) + 1) % 16])
                return bytes(a)
    raise AssertionError("nothing to flip")


def flip_binary(b):
    a = bytearray(b)
    a[len(a) // 2] ^= 0x01
    return bytes(a)


def read(name):
    with open(os.path.join(SAMPLES, name), "rb") as f:
        return f.read()


def entries_of(name):
    return od.read_zip(read(name), plugin=name.endswith(".odplugin"))


SIGNED_ZIPS = ["signed-plugin.odplugin", "v1-letter.odletter", "v1-reply.odletter", "v1-student.odpack",
               "v1-teacher.odpack", "v2-org-signed-plugin.odplugin", "v2-signed-plugin.odplugin", "v2-student.odpack",
               "proof-v7-letter.odletter", "rot-letter-both.odletter", "rot-letter-stripped.odletter"]
SIGNED_JSON = ["v1-card.odid", "v2-card.odid", "v2-org-card.odid", "v2-pair.json", "proof-v7-card.odid", "proof-witness.odid",
               "rot-algorithms.json"]
UNSIGNED_ZIPS = ["v1-archive.odpack", "v1-unsigned.odpack"]


class Ed25519(unittest.TestCase):
    def test_rfc8032_vectors(self):
        for pk, msg, sig in VECTORS:
            pk, msg, sig = bytes.fromhex(pk), bytes.fromhex(msg), bytes.fromhex(sig)
            self.assertTrue(od.ed25519_verify(pk, msg, sig))
            self.assertFalse(od.ed25519_verify(pk, msg + b"x", sig))
            self.assertFalse(od.ed25519_verify(pk, msg, flip_binary(sig)))

    def test_s_not_reduced_is_refused(self):
        pk, msg, sig = (bytes.fromhex(x) for x in VECTORS[0])
        s = int.from_bytes(sig[32:], "little") + od.L
        self.assertFalse(od.ed25519_verify(pk, msg, sig[:32] + s.to_bytes(32, "little")))


class Samples(unittest.TestCase):
    def test_every_sample_as_expected(self):
        self.assertEqual(od.run_samples(verbose=False), 0)

    def test_expected_covers_every_sample(self):
        with open(os.path.join(SAMPLES, "verify-expected.json"), "rb") as f:
            want = set(json.load(f)["samples"])
        names = [n for n in os.listdir(SAMPLES) if not n.startswith("._")]
        have = {n for n in names if not os.path.isdir(os.path.join(SAMPLES, n))} - set(od.NOT_SAMPLES)
        self.assertEqual(want, have)


class OneByte(unittest.TestCase):
    def assertFails(self, data, name, label):
        r = od.check_bytes(data, name)
        self.assertEqual(r.status, "invalid", "%s %s: %s" % (name, label, r.line()))

    def test_raw_byte_in_every_signed_zip(self):
        # a byte changed in the file as it is: the zip's own checks (CRC, Z7, Z8) or the signature catch it
        for name in SIGNED_ZIPS:
            self.assertFails(flip_binary(read(name)), name, "raw")

    def test_each_signed_entry_with_crc_fixed(self):
        # the zip made right again around the changed entry: only the signature can catch it
        for name in SIGNED_ZIPS:
            entries = entries_of(name)
            for entry in entries:
                if entry == "signature.json":
                    continue
                changed = dict(entries)
                changed[entry] = flip_binary(entries[entry]) if entry.startswith("blobs/") else flip_text(
                    entries[entry])
                self.assertFails(zip_of(changed), name, entry)

    def test_signature_itself(self):
        for name in SIGNED_ZIPS:
            entries = entries_of(name)
            if "signature.json" in entries:
                sig = json.loads(entries["signature.json"])
                sig["signature"] = flip_text(sig["signature"].encode()).decode()
                changed = dict(entries)
                changed["signature.json"] = json.dumps(sig, ensure_ascii=False).encode()
                self.assertFails(zip_of(changed), name, "signature")
            else:
                pkg = json.loads(entries["package.json"])
                pkg["signature"] = flip_text(pkg["signature"].encode()).decode()
                changed = dict(entries)
                changed["package.json"] = json.dumps(pkg, ensure_ascii=False, separators=(",", ":")).encode()
                self.assertFails(zip_of(changed), name, "signature")

    def test_signed_json_files(self):
        for name in SIGNED_JSON:
            self.assertFails(flip_text(read(name)), name, "text")
        # format 1 card: a signed field that is not the fingerprint
        card = json.loads(read("v1-card.odid"))
        card["createdAt"] += 1
        self.assertFails(json.dumps(card, ensure_ascii=False).encode(), "v1-card.odid", "createdAt")

    def test_unsigned_package_blob(self):
        for name in UNSIGNED_ZIPS:
            entries = entries_of(name)
            changed = dict(entries)
            for entry in entries:
                if entry.startswith("blobs/"):
                    changed[entry] = flip_binary(entries[entry])
            r = od.check_bytes(zip_of(changed), name)
            self.assertEqual((r.status, r.reason), ("invalid", "blobMismatch"))

    def test_zip_writer_reproduces_samples(self):
        # the helper above writes zips as the spec says; check it on a sample, so the tests test what they claim
        for name in ["v1-student.odpack", "v2-student.odpack"]:
            self.assertEqual(od.check_bytes(zip_of(entries_of(name)), name).status, "valid")


class TooNew(unittest.TestCase):
    def test_package_format(self):
        entries = entries_of("v2-student.odpack")
        pkg = entries["package.json"].replace(b'"format":2', b'"format":3', 1)
        r = od.check_bytes(zip_of(dict(entries, **{"package.json": pkg})), "x.odpack")
        self.assertEqual((r.status, r.params.get("what")), ("tooNew", "package"))

    def test_signature_format(self):
        entries = entries_of("v2-student.odpack")
        sig = json.loads(entries["signature.json"])
        sig["format"] = 3
        r = od.check_bytes(zip_of(dict(entries, **{"signature.json": json.dumps(sig).encode()})), "x.odpack")
        self.assertEqual((r.status, r.params.get("what")), ("tooNew", "signature"))

    def test_card_format(self):
        r = od.check_bytes(read("v2-card.odid").replace(b'"format": 2', b'"format": 3', 1), "x.odid")
        self.assertEqual((r.status, r.params.get("what")), ("tooNew", "card"))

    def test_envelope_format(self):
        entries = entries_of("v2-envelope.odenv")
        env = entries["envelope.json"].replace(b'"format":1', b'"format":2', 1)
        r = od.check_bytes(zip_of(dict(entries, **{"envelope.json": env})), "x.odenv")
        self.assertEqual((r.status, r.params.get("what")), ("tooNew", "envelope"))

    def test_first_generation_with_a_name_is_refused(self):
        # §12.5: `ed25519:…` is not a way of writing the first generation
        entries = entries_of("signed-plugin.odplugin")
        sig = json.loads(entries["signature.json"])
        sig["signature"] = "ed25519:" + sig["signature"]
        r = od.check_bytes(zip_of(dict(entries, **{"signature.json": json.dumps(sig).encode()})), "x.odplugin")
        self.assertEqual((r.status, r.reason), ("invalid", "badSignature"))

    def test_unknown_signature_algorithm(self):
        entries = entries_of("signed-plugin.odplugin")
        sig = json.loads(entries["signature.json"])
        sig["signature"] = "mldsa65:AAAA"
        r = od.check_bytes(zip_of(dict(entries, **{"signature.json": json.dumps(sig).encode()})), "x.odplugin")
        self.assertEqual((r.status, r.params.get("what"), r.params.get("name")), ("tooNew", "alg", "mldsa65"))

    def test_proof_format_and_hash(self):
        p = json.loads(read("proof-letter.odproof"))
        r = od.check_bytes(json.dumps(dict(p, format=2)).encode(), "x.odproof")
        self.assertEqual((r.status, r.params.get("what")), ("tooNew", "proof"))
        r = od.check_bytes(json.dumps(dict(p, hash="sha3-256")).encode(), "x.odproof")
        self.assertEqual((r.status, r.params.get("what"), r.params.get("name")), ("tooNew", "alg", "sha3-256"))
        self.assertEqual(od.check_bytes(b"{}", "x.odproof").reason, "badProof")


class Decisions642(unittest.TestCase):
    def test_fingerprints_compare_without_spaces_or_case(self):
        self.assertTrue(od.fp_eq("38CD CCC6 92DE 4055 3D82 EC04 13A2 A8EE", "38cdccc692de40553d82ec0413a2a8ee"))
        self.assertFalse(od.fp_eq("38CD CCC6 92DE 4055 3D82 EC04 13A2 A8EE", "38CD CCC6 92DE 4055 3D82 EC04 13A2 A8EF"))

    def test_card_with_a_lower_case_fingerprint_still_checks(self):
        card = json.loads(read("v1-card.odid"))
        card["fingerprint"] = card["fingerprint"].lower().replace(" ", "")
        self.assertEqual(od.check_bytes(json.dumps(card).encode(), "x.odid").status, "valid")

    def test_envelope_to_nobody_is_not_for_you(self):
        entries = entries_of("v2-envelope.odenv")
        env = json.loads(entries["envelope.json"])
        env["to"] = []
        r = od.check_bytes(zip_of(dict(entries, **{"envelope.json": json.dumps(env).encode()})), "x.odletter")
        self.assertEqual((r.status, r.reason), ("invalid", "notForYou"))

    def test_too_many_entries_is_too_big_not_invalid(self):
        entries = entries_of("v2-envelope.odenv")
        many = dict(entries, **{"pad/%d" % i: b"" for i in range(8)})
        self.assertEqual(od.check_bytes(zip_of(many), "x.odenv").status, "tooBig")
        plugin = dict(entries_of("signed-plugin.odplugin"), **{"pad/%d" % i: b"" for i in range(10001)})
        self.assertEqual(od.check_bytes(zip_of(plugin), "x.odplugin").status, "tooBig")


class Targets(unittest.TestCase):
    """§9.2: `targets` is read (and checked), never followed."""

    def pkg_with(self, targets):
        entries = entries_of("refs-b.odpack")
        pkg = json.loads(entries["package.json"])
        pkg["targets"] = targets
        return od.check_bytes(zip_of(dict(entries, **{"package.json": json.dumps(pkg).encode()})), "x.odpack")

    def test_the_sample_reads(self):
        pkg = json.loads(entries_of("refs-b.odpack")["package.json"])
        self.assertTrue(pkg["targets"])
        self.assertEqual(self.pkg_with(pkg["targets"]).status, "unsigned")

    def test_an_empty_root_or_a_long_name_is_refused(self):
        r = self.pkg_with({"x": {"name": "a", "in": {"root": "", "title": "t"}}})
        self.assertEqual((r.status, r.reason), ("invalid", "schema"))
        r = self.pkg_with({"x": {"name": "a" * 1001}})
        self.assertEqual((r.status, r.reason), ("invalid", "schema"))
        self.assertEqual(self.pkg_with({"x": {"name": "a" * 1000}}).status, "unsigned")


PROOFS = ["proof-letter.odproof", "proof-renewed.odproof", "proof-v7-after.odproof", "proof-v7-before.odproof",
          "proof-volume.odproof"]


def proof_with(name, change):
    p = json.loads(read(name))
    change(p)
    return json.dumps(p, ensure_ascii=False).encode()


def next_hex(h, i=0):
    return h[:i] + "0123456789abcdef"[("0123456789abcdef".index(h[i]) + 1) % 16] + h[i + 1:]


def ed25519_sign(seed, message):
    """RFC 8032 §5.1.6, only to build test records here. Returns (public key, signature)."""
    import hashlib
    h = hashlib.sha512(seed).digest()
    a = int.from_bytes(h[:32], "little") & ((1 << 254) - 8) | (1 << 254)

    def enc(pt):
        zi = pow(pt[2], od.P - 2, od.P)
        x, y = pt[0] * zi % od.P, pt[1] * zi % od.P
        return (y | ((x & 1) << 255)).to_bytes(32, "little")
    pub = enc(od._mul(a, od._G))
    r = int.from_bytes(hashlib.sha512(h[32:] + message).digest(), "little") % od.L
    big_r = enc(od._mul(r, od._G))
    k = int.from_bytes(hashlib.sha512(big_r + pub + message).digest(), "little") % od.L
    return pub, big_r + ((r + k * a) % od.L).to_bytes(32, "little")


def signed(domain, seed, obj):
    text = json.dumps(obj, ensure_ascii=False, separators=(",", ":"))
    _pub, sig = ed25519_sign(seed, (domain + "\n" + text).encode())
    return {"signed": text, "signature": sig.hex()}


def identity(revoked_at=None, n=1):
    """A person built from the spec alone: own keys, a card (§12.6) with one device certificate (§12.5), and a
    revocation of that device at revoked_at. Returns a function sealing a content text at a time (§12.7)."""
    root_seed, dev_seed = bytes([n]) * 32, bytes([n + 1]) * 32
    root_key = ed25519_sign(root_seed, b"")[0].hex()
    dev_key = ed25519_sign(dev_seed, b"")[0].hex()
    root_fp, dev_fp = od.fingerprint(bytes.fromhex(root_key)), od.fingerprint(bytes.fromhex(dev_key))
    device = signed("onedesk-device/1", root_seed, {
        "root": root_fp, "rootKey": root_key, "device": dev_fp, "name": "test", "signKey": dev_key,
        "boxKey": "07" * 32, "since": 1, "issued": 1})
    revoked = [] if revoked_at is None else [signed("onedesk-revoke/1", root_seed, {
        "root": root_fp, "rootKey": root_key, "target": "device", "id": dev_fp, "at": revoked_at, "reason": "lost",
        "issued": revoked_at})]
    card = dict(format=2, **signed("onedesk-card/2", root_seed, {
        "kind": "person", "name": "test", "org": "", "rootKey": root_key, "fingerprint": root_fp, "serial": 2,
        "updatedAt": revoked_at or 1, "devices": [device], "revoked": revoked, "previous": []}))

    def seal(t, inner):
        text = "onedesk-sig/2\nas %s\nat %d\ndevice %s\n%s" % (root_fp, t, dev_fp, inner)
        return {"format": 2, "as": root_fp, "at": t, "device": device, "card": card,
                "signature": ed25519_sign(dev_seed, text.encode())[1].hex()}
    seal.root = root_fp
    return seal


def witnessed_by_revoked_device(t, revoked_at):
    """A one-leaf record of v1-letter.odletter witnessed at t by a device its own card revokes at revoked_at."""
    seal = identity(revoked_at)
    digest = od.sha256_hex(read("v1-letter.odletter"))
    root = od.leaf_hash(digest).hex()
    return json.dumps({"format": 1, "hash": "sha256", "made": t, "by": seal.root, "root": root,
                       "leaves": [{"digest": digest, "what": "letter-in", "ref": None}],
                       "witnesses": [{"kind": "sig", "seal": seal(t, "onedesk-proof/1\nroot sha256 %s" % root)}]},
                      ensure_ascii=False).encode()


class Proofs(unittest.TestCase):
    """Spec §26 (D643)."""

    def tearDown(self):
        od.give({})

    def check(self, data, given=None):
        od.give(given or {}, SAMPLES)
        return od.check_bytes(data, "x.odproof")

    def assertFails(self, data, label, reason=None):
        r = self.check(data)
        self.assertEqual(r.status, "invalid", "%s: %s" % (label, r.line()))
        if reason:
            self.assertEqual(r.reason, reason, label)

    def test_one_hex_digit_of_root_leaf_path_or_witness(self):
        for name in PROOFS:
            p = json.loads(read(name))
            self.assertFails(proof_with(name, lambda p: p.update(root=next_hex(p["root"]))), name + " root")
            for i in range(len(p["leaves"])):
                def leaf(p, i=i):
                    p["leaves"][i]["digest"] = next_hex(p["leaves"][i]["digest"], 10)
                self.assertFails(proof_with(name, leaf), "%s leaf %d" % (name, i))
            for i in range(len(p.get("path", []))):
                def step(p, i=i):
                    p["path"][i][1] = next_hex(p["path"][i][1], 5)
                self.assertFails(proof_with(name, step), "%s path %d" % (name, i), "proofMismatch")

            # D643: a witness that does not check is only that witness's problem: named, its time not counted
            def seal(p):
                p["witnesses"][0]["seal"]["signature"] = next_hex(p["witnesses"][0]["seal"]["signature"], 7)

            def at(p):
                p["witnesses"][0]["seal"]["at"] += 1
            for change, label in ((seal, "signature"), (at, "time")):
                r = self.check(proof_with(name, change))
                # the time is the innermost layer's (§26.5 step 5): a renewal's bad outer witness leaves it
                want = 1796600100000 if "earlier" in p else None
                self.assertEqual((r.status, r.params["notAfter"]), ("valid", want), name + " witness " + label)
                self.assertTrue(any("signature is not valid" in n for n in r.notes), name + " witness " + label)

    def test_inner_layer_of_a_renewal(self):
        def inner(p):
            e = json.loads(p["earlier"])
            e["witnesses"][0]["seal"]["at"] += 1
            p["earlier"] = json.dumps(e, ensure_ascii=False)
        # D803: a renewing leaf may be hash(earlier 0 original): it is checked against the original, given here
        r = self.check(proof_with("proof-renewed.odproof", inner), {"originals": ["v1-letter.odletter"]})
        self.assertEqual((r.status, r.reason), ("invalid", "proofMismatch"), r.line())
        # without the original only the record itself is checked, and that is said
        r = self.check(proof_with("proof-renewed.odproof", inner))
        self.assertTrue(any("checked only with the original" in n for n in r.notes), r.notes)

    def test_anything_wrong_in_one_entry_is_only_that_witness(self):
        # D643: malformed, unknown kind, version-1 string seal, too-new block, unknown algorithm, wrong types
        good = json.loads(read("proof-letter.odproof"))["witnesses"][0]
        seal = good["seal"]
        bad = ["x", {}, {"kind": 3}, {"kind": "sig"}, {"kind": "sig", "seal": "a version 1 seal"},
               {"kind": "sig", "seal": dict(seal, format=3)}, {"kind": "sig", "seal": dict(seal, format=1)},
               {"kind": "sig", "seal": dict(seal, signature="mldsa65:AAAA")},
               {"kind": "sig", "seal": dict(seal, device="nonsense", card=[1, 2])},
               {"kind": "sig", "seal": dict(seal, at="soon")}, {"kind": "notary"}]
        for w in bad:
            r = self.check(proof_with("proof-letter.odproof", lambda p, w=w: p.update(witnesses=[w, good])))
            self.assertEqual((r.status, r.params["notAfter"]), ("valid", 1796600100000), "%s: %s" % (w, r.line()))
            self.assertTrue(any(n.startswith("witness 0") for n in r.notes), w)
        r = self.check(proof_with("proof-letter.odproof", lambda p: p.update(witnesses="none")))
        self.assertEqual((r.status, r.reason), ("invalid", "badProof"))

    def test_a_bad_witness_does_not_spoil_the_good_one(self):
        # D643 (decision 7): a forged extra witness gains nothing and takes nothing away
        def forged(p):
            fake = json.loads(json.dumps(p["witnesses"][0]))
            fake["seal"]["at"] -= 10 ** 9
            p["witnesses"].append(fake)
        r = self.check(proof_with("proof-letter.odproof", forged))
        self.assertEqual((r.status, r.params["notAfter"]), ("valid", 1796600100000))
        self.assertTrue(any("witness 1 (5FE3" in n and "not valid" in n for n in r.notes))

    def test_witness_whose_device_was_revoked(self):
        # D643 (decision 8): revoked after the time it gave, the time counts with a note; at or before, not counted.
        # Built from the spec alone: own keys, card (§12.6), device certificate and revocation (§12.5), seal (§12.7).
        t = 1796600100000
        for revoked_at, counts in ((t + 1, True), (t, False), (t - 1, False)):
            r = self.check(witnessed_by_revoked_device(t, revoked_at))
            self.assertEqual(r.status, "valid", r.line())
            if counts:
                self.assertEqual(r.params["notAfter"], t)
                self.assertTrue(any("device was revoked later" in n for n in r.notes), r.notes)
            else:
                self.assertEqual(r.params["notAfter"], None)
                self.assertTrue(any("revokedDevice" in n and "not valid" in n for n in r.notes), r.notes)

    def test_a_card_is_an_original_like_any_other(self):
        # §26.1 (D830): a card kept as it came (`what: card`, its .odid bytes); D832: a stamp's base backed later is
        # the same bytes as one kept at the time, so nothing here tells them apart (its proof proves only that day)
        digest = od.sha256_hex(read("v2-card.odid"))
        one = json.dumps({"format": 1, "hash": "sha256", "made": 1, "by": "x", "witnesses": [],
                          "leaves": [{"digest": digest, "what": "card", "ref": None}],
                          "root": od.leaf_hash(digest).hex()}).encode()
        self.assertEqual(self.check(one, {"originals": ["v2-card.odid"]}).status, "valid")
        r = self.check(one, {"originals": ["v1-card.odid"]})
        self.assertEqual((r.status, r.reason), ("invalid", "proofMismatch"))

    def test_original_changed_one_byte(self):
        # proof-expected.json "tampered"
        import tempfile
        with tempfile.TemporaryDirectory() as d:
            path = os.path.join(d, "x.odletter")
            with open(path, "wb") as f:
                f.write(flip_binary(read("v1-letter.odletter")))
            r = self.check(read("proof-letter.odproof"), {"originals": [path]})
        self.assertEqual((r.status, r.reason), ("invalid", "proofMismatch"))
        r = self.check(read("proof-letter.odproof"), {"originals": ["v1-reply.odletter"]})
        self.assertEqual((r.status, r.reason), ("invalid", "proofMismatch"))

    def test_volume_leaves_in_order_without_repeats(self):
        def swap(p):
            p["leaves"][0], p["leaves"][1] = p["leaves"][1], p["leaves"][0]
        self.assertEqual(self.check(proof_with("proof-volume.odproof", swap)).reason, "badProof")

    def test_unknown_witness_kind_is_listed_not_failed(self):
        def postmark(p):
            p["witnesses"].insert(0, {"kind": "postmark", "anything": 1})
        r = self.check(proof_with("proof-letter.odproof", postmark))
        self.assertEqual((r.status, r.params["notAfter"]), ("valid", 1796600100000))
        self.assertTrue(any("postmark" in n and "cannot check" in n for n in r.notes))

        def only_postmark(p):
            p["witnesses"] = [{"kind": "rfc3161", "token": "AA"}]
        r = self.check(proof_with("proof-letter.odproof", only_postmark))
        self.assertEqual((r.status, r.params["notAfter"]), ("valid", None))

    def test_the_reader_decides_which_witnesses(self):
        r = self.check(read("proof-letter.odproof"), {"trust": ["C13F 65FB 0FCE B661 E768 55C4 3C82 B975"]})
        self.assertEqual((r.status, r.params["notAfter"]), ("valid", None))
        r = self.check(read("proof-letter.odproof"), {"trust": ["5fe3be41a8c28d7862dba0d13dbd2675"]})
        self.assertEqual(r.params["notAfter"], 1796600100000)

    def test_fields_outside_the_root_are_not_protected(self):
        # §26.3 (D643): `made`, `by`, `what`, `ref` are records only; a reader must not rely on them
        def records(p):
            p["made"] += 1
            p["leaves"][0]["what"] = "stamp"
            p["leaves"][0]["ref"] = None
        self.assertEqual(self.check(proof_with("proof-letter.odproof", records)).status, "valid")

    def test_limits_are_too_big(self):
        def long_path(p):
            p["path"] = p["path"] + [["L", "00" * 32]] * 62
        self.assertEqual(self.check(proof_with("proof-letter.odproof", long_path)).status, "tooBig")
        text = read("proof-letter.odproof").decode("utf-8")
        for _ in range(17):
            digest = od.sha256_hex(text.encode("utf-8"))
            text = json.dumps({"format": 1, "hash": "sha256", "made": 1, "by": "x", "witnesses": [],
                               "leaves": [{"digest": digest, "what": "proof", "ref": None}],
                               "root": od.leaf_hash(digest).hex(), "earlier": text})
        self.assertEqual(self.check(text.encode()).status, "tooBig")

    def test_tree_of_rfc_6962(self):
        # RFC 6962 §2.1 split: 5 leaves are (4)(1); 3 leaves are (2)(1)
        h = [od.leaf_hash("%064x" % i) for i in range(5)]
        n = od.node_hash
        self.assertEqual(od.tree_root(h), n(n(n(h[0], h[1]), n(h[2], h[3])), h[4]))
        self.assertEqual(od.tree_root(h[:3]), n(n(h[0], h[1]), h[2]))


def b64(raw):
    import base64
    return base64.urlsafe_b64encode(raw).decode().rstrip("=")


def hkdf_sha256(ikm, info, length=32):
    """RFC 5869 with an empty salt (spec §28.3)."""
    import hashlib
    import hmac
    prk = hmac.new(b"\x00" * 32, ikm, hashlib.sha256).digest()
    out, t, i = b"", b"", 1
    while len(out) < length:
        t = hmac.new(prk, t + info + bytes([i]), hashlib.sha256).digest()
        out += t
        i += 1
    return out[:length]


def json_with(name, change):
    v = json.loads(read(name))
    change(v)
    return json.dumps(v, ensure_ascii=False).encode()


def letter_with(name, change):
    """A letter sample with its signature.json changed (the parts outside what the device signs)."""
    entries = entries_of(name)
    sig = json.loads(entries["signature.json"])
    change(sig)
    return zip_of(dict(entries, **{"signature.json": json.dumps(sig, ensure_ascii=False).encode()}))


def table(items, seal=None, at=1796000000000):
    """An algorithms.json (§28.4) signed by a person of the tests' own."""
    text = json.dumps({"issued": at, "items": items}, separators=(",", ":"))
    seal = seal or identity(n=5)
    inner = "onedesk-algorithms/1\n" + od.sha256_hex(text.encode())
    return json.dumps({"format": 1, "signed": text, "seal": seal(at, inner)}, ensure_ascii=False).encode()


def item(name, status, since, kind="sign"):
    return {"name": name, "kind": kind, "status": status, "since": since}


class Rotation(unittest.TestCase):
    """Spec §28, read as only the first generation (today's release) and with the drill algorithms (--drill)."""

    def tearDown(self):
        od.DRILL["on"] = False
        od.give({})

    def read(self, data, name, drill, given=None, tables=(), now=None):
        od.DRILL["on"] = drill
        od.give(given or {}, SAMPLES)
        od.CONTEXT["tables"] = [od.read_table(t)[2] for t in tables]
        od.CONTEXT["now"] = now
        return od.check_bytes(data, name)

    def test_derivation_vectors(self):
        # §28.3, from the spec's table (rot-expected.json's derive holds the same)
        seed = bytes(range(32))
        pub = ed25519_sign(seed, b"")[0]
        self.assertEqual(pub.hex(), "03a107bff3ce10be1d70dd18e74bc09967e4d6309ba50d5f1ddc8664125531b8")
        self.assertEqual(od.fingerprint(pub), "5647 5AA7 5463 474C 0285 DF5D BF2B CAB7")
        later = hkdf_sha256(seed, b"onedesk-root/test-dup")
        self.assertEqual(later.hex(), "781098075ec26b52f83d29709a5f1b7d8d3889da74f13dd430384ad072350c67")
        pub2 = ed25519_sign(later, b"")[0]
        self.assertEqual("test-dup:" + b64(pub2), "test-dup:hT2izVbJOfteZgyjK03Scaz4hSOjQnzeirPDdrOR8WQ")
        self.assertEqual(od.later_fingerprint("test-dup", pub2), "1389 1DE2 F1F3 4889 30AB C6F8 71E8 99E2")
        d = json.loads(read("rot-expected.json"))["derive"]
        self.assertEqual((d["rootSeed"], d["test-dup"]["key"]), (later.hex(), "test-dup:" + b64(pub2)))

    def test_as_rot_expected_says(self):
        e = json.loads(read("rot-expected.json"))
        for mode, drill in (("firstOnly", False), ("drill", True)):
            for case in [e["card"]] + e["letters"]:
                want = case[mode]
                r = self.read(read(case["file"]), case["file"], drill)
                label = "%s %s: %s" % (case["file"], mode, r.line())
                if want.get("reason") == "tooNew":
                    # the format library writes tooNew as a reason; here it is a result of its own (§18.1 R2)
                    self.assertEqual((r.status, r.params.get("name")), ("tooNew", want["name"]), label)
                    continue
                self.assertEqual((r.status, r.reason), (want["status"], want.get("reason")), label)
                if "alsoUnknown" in want:
                    self.assertEqual(r.params.get("alsoUnknown"), want["alsoUnknown"], label)
                if "algs" in want:
                    self.assertEqual(r.params.get("algs"), want["algs"], label)

    def test_card_also(self):
        def stripped(c):
            c.pop("also")

        def smuggled(c):
            c["also"].append({"key": "test-dup:" + b64(bytes(32)), "signature": "test-dup:" + b64(bytes(64))})

        def other(c):
            c["also"][0]["key"] = "mldsa65:AAAA"

        def first_generation(c):
            c["also"].append({"key": "00" * 32, "signature": "00" * 64})

        def flipped(c):
            c["also"][0]["signature"] = c["also"][0]["signature"][:20] + "A" + c["also"][0]["signature"][21:]
        for change, first_only in ((stripped, "valid"), (smuggled, "invalid"), (other, "invalid"),
                                   (first_generation, "invalid"), (flipped, "valid")):
            data = json_with("rot-card.odid", change)
            r = self.read(data, "x.odid", True)
            self.assertEqual((r.status, r.reason), ("invalid", "badCard"), change.__name__ + ": " + r.line())
            r = self.read(data, "x.odid", False)
            self.assertEqual(r.status, first_only, change.__name__ + " first only: " + r.line())

    def test_letter_also_v4a(self):
        def stripped(s):
            s["also"] = []

        def smuggled(s):
            s["also"].append({"key": "mldsa65:AAAA", "signature": "mldsa65:AAAA"})

        def twice(s):
            s["also"].append(dict(s["also"][0]))

        def flipped(s):
            s["also"][0]["signature"] = s["also"][0]["signature"][:20] + "A" + s["also"][0]["signature"][21:]

        def device_also_stripped(s):
            # §28.2 device certificates: it lists signKeys, so the card's later root key must have signed it
            s["device"].pop("also")
        for change in (stripped, smuggled, twice, flipped, device_also_stripped):
            r = self.read(letter_with("rot-letter-both.odletter", change), "x.odletter", True)
            self.assertEqual((r.status, r.reason), ("invalid", "badSignature"), change.__name__ + ": " + r.line())
        # the first generation may stop signing (§28.2 V4a): the second step's letter needs no ed25519 in also
        r = self.read(read("rot-letter-new.odletter"), "x.odletter", True)
        self.assertEqual(r.status, "valid", r.line())

    def test_v4_no_key_of_the_algorithm(self):
        # a device without signKeys: a test-dup signature is badSignature when known, tooNew when not (§28.2 V4)
        data = letter_with("proof-v7-letter.odletter", lambda s: s.update(signature="test-dup:" + b64(bytes(64))))
        r = self.read(data, "x.odletter", True)
        self.assertEqual((r.status, r.reason), ("invalid", "badSignature"), r.line())
        r = self.read(data, "x.odletter", False)
        self.assertEqual((r.status, r.params.get("name")), ("tooNew", "test-dup"), r.line())

    def test_drill_signature_is_not_an_ed25519_one(self):
        # test-dup signs `test-dup` 0x00 <message> (§28.3, D790): the card's also checks only so
        card = json.loads(read("rot-card.odid"))
        message = ("onedesk-card/2\n" + card["signed"]).encode()
        also = card["also"][0]
        key, sig = od.b64url(also["key"][9:], "key"), od.b64url(also["signature"][9:], "signature")
        self.assertTrue(od.ed25519_verify(key, b"test-dup\x00" + message, sig))
        self.assertFalse(od.ed25519_verify(key, message, sig))
        od.DRILL["on"] = True
        self.assertEqual(od.verify(also["key"], also["signature"], message, "x"), "8211 A4A7 8E9E 6064 1FD7 BEB0 02F8 FA1A")
        with self.assertRaises(od.Result):
            od.verify(also["key"], sig.hex(), message, "x")  # the same bytes as a first-generation signature

    def test_every_byte_matters_with_the_drill(self):
        for name in ("rot-letter-both.odletter", "rot-letter-new.odletter"):
            entries = entries_of(name)
            changed = dict(entries, **{"package.json": flip_text(entries["package.json"])})
            r = self.read(zip_of(changed), name, True)
            self.assertEqual(r.status, "invalid", name + ": " + r.line())
        r = self.read(flip_text(read("rot-card.odid")), "x.odid", True)
        self.assertEqual(r.status, "invalid", r.line())

    def test_algorithms_table(self):
        r = self.read(read("rot-algorithms.json"), "rot-algorithms.json", False)
        self.assertEqual((r.status, r.params["issued"], len(r.params["items"])), ("valid", 1797000000000, 4))
        bad = (lambda v: v.update(format=2), "tooNew"), (lambda v: v["seal"].update(at=v["seal"]["at"] + 1), "invalid")
        for change, status in bad:
            self.assertEqual(self.read(json_with("rot-algorithms.json", change), "x.json", False).status, status)
        for items in ([item("ed25519", "gone", 1)], [item("ed25519", "retired", 1), item("ed25519", "inUse", 1)],
                      [item("Ed25519", "retired", 1)]):
            r = self.read(table(items), "x.json", False)
            self.assertEqual((r.status, r.reason), ("invalid", "schema"), r.line())

    def test_strictest_table(self):
        od.CONTEXT["tables"] = [[item("ed25519", "verifyOnly", 5)], [item("ed25519", "retired", 9)],
                                [item("ed25519", "retired", 7)], [item("ed25519", "inUse", 1)]]
        self.assertEqual(od.effective_table()["ed25519"], item("ed25519", "retired", 7))

    def test_unproven(self):
        # proof-v7-letter: signed by ed25519; proof-v7-before proves it no later than 1796600100000, -after 1796800100000
        letter = read("proof-v7-letter.odletter")
        retired = table([item("ed25519", "retired", 1796700000000)])
        later = 1797000000000
        cases = [({}, [retired], later, "unproven"),
                 # D800: its witness signed with ed25519 too, retired as well: its time no longer counts
                 ({"proofs": ["proof-v7-before.odproof"]}, [retired], later, "unproven"),
                 # ... unless a layer renewing it is witnessed, before that day, with a lock still counting
                 ({"proofs": [renewed_by_later_lock(1796650000000)]}, [retired], later, "valid"),
                 ({"proofs": [renewed_by_later_lock(1796750000000)]}, [retired], later, "unproven"),
                 # one witnessed with the retired lock proves nothing either
                 ({"proofs": [renewed_by_later_lock(1796650000000, later_lock=False)]}, [retired], later, "unproven"),
                 ({"proofs": ["proof-v7-after.odproof"]}, [retired], later, "unproven"),
                 ({}, [retired], 1796600000000, "valid"),  # retired from a day still to come: not yet
                 ({}, [table([item("ed25519", "verifyOnly", 1796700000000)])], later, "valid"),
                 ({}, [], later, "valid")]
        for given, tables, now, status in cases:
            # read knowing test-dup, so a witness of the later lock checks (the letter itself is ed25519's)
            r = self.read(letter, "x.odletter", True, given, tables, now)
            self.assertEqual(r.status, status, "%s %s: %s" % (given, now, r.line()))
        for given, *_ in cases:
            for path in given.get("proofs", []):
                if os.path.isabs(path):
                    os.unlink(path)
        # a format 1 package too (§28.5 is about every signature)
        r = self.read(read("v1-letter.odletter"), "x.odletter", False, {}, [retired], later)
        self.assertEqual(r.status, "unproven")
        # §28.5 case 3: a lock not retired signed as well
        both = read("rot-letter-both.odletter")
        r = self.read(both, "x.odletter", True, {}, [retired], later)
        self.assertEqual(r.status, "valid", r.line())
        r = self.read(both, "x.odletter", True, {}, [retired, table([item("test-dup", "retired", 1796800000000)])],
                      later)
        self.assertEqual(r.status, "unproven", r.line())

    def test_a_membership_dated_after_the_organisations_later_key_needs_its_also(self):
        # D805: rot-org-card lists test-dup from 1797100000000; the forged membership is issued after it without also
        for name, drill, status in (("rot-org-early.odletter", True, "valid"), ("rot-org-full.odletter", True, "valid"),
                                    ("rot-org-forged.odletter", True, "invalid"),
                                    ("rot-org-forged.odletter", False, "valid")):  # test-dup unknown: cannot tell
            r = self.read(read(name), "x.odletter", drill)
            self.assertEqual(r.status, status, "%s drill=%s: %s" % (name, drill, r.line()))
        # an earlier membership stands on the first generation alone: once it retires, the block's own later lock does
        # not save it (§28.5 with D805); one with the whole also does
        retired = table([item("ed25519", "retired", 1796700000000)])
        self.read(read("rot-org-early.odletter"), "x.odletter", True, {}, [retired], 1797000000000)
        for member_algs, status in ((["ed25519"], "unproven"), (["ed25519", "test-dup"], "valid")):
            r = od.Result("valid", None, algs=["test-dup"], memberAlgs=member_algs)
            self.assertEqual(od.retirement(r, 1796000000000).status, status, member_algs)

    def test_a_table_that_does_not_check_is_not_used(self):
        bad = json_with("rot-algorithms.json", lambda v: v["seal"].update(at=v["seal"]["at"] + 1))
        import tempfile
        with tempfile.TemporaryDirectory() as d:
            path = os.path.join(d, "algorithms.json")
            with open(path, "wb") as f:
                f.write(bad)
            self.assertTrue(od.give({"algorithms": [path]})[0].startswith("table"))
            self.assertEqual(od.CONTEXT["tables"], [])

    def test_renewal_by_another_digest(self):
        # §28.5: the renewing layer's hash is test-sha256 = SHA-256("test-sha256" 0 content); D803: its whole tree is
        # made with it, and its leaf is test-sha256(earlier 0 original)
        earlier = read("proof-letter.odproof").decode("utf-8")
        original = read("v1-letter.odletter")
        od.DRILL["on"] = True
        d = od.renewal_digest("test-sha256", earlier, original)
        self.assertEqual(d, hashlib.sha256(b"test-sha256\x00" + earlier.encode("utf-8") + b"\x00" + original).hexdigest())
        root = od.leaf_hash(d, "test-sha256").hex()
        self.assertNotEqual(root, od.leaf_hash(d).hex(), "not a SHA-256 tree")
        seal = identity(n=7)

        def record(text, leaf=d, root=root):
            return json.dumps({"format": 1, "hash": "test-sha256", "made": 1797000000000, "by": seal.root,
                               "root": root, "leaves": [{"digest": leaf, "what": "proof", "ref": None}],
                               "witnesses": [{"kind": "sig", "seal": seal(1797000000000, text % root)}],
                               "earlier": earlier}, ensure_ascii=False).encode()
        given = {"originals": ["v1-letter.odletter"]}
        r = self.read(record("onedesk-proof/1\nroot test-sha256 %s"), "x.odproof", True, given)
        self.assertEqual((r.status, r.params["layers"], r.params["notAfter"], r.params["covers"]),
                         ("valid", 2, 1796600100000, [True, True]), r.line())
        self.assertFalse(any("not valid" in n for n in r.notes), r.notes)
        # another original under the same earlier proof: the new layer covers the original itself
        r = self.read(record("onedesk-proof/1\nroot test-sha256 %s"), "x.odproof", True, {"originals": ["v1-reply.odletter"]})
        self.assertEqual((r.status, r.reason), ("invalid", "proofMismatch"), r.line())
        # the tree made with SHA-256 instead: its root does not check
        r = self.read(record("onedesk-proof/1\nroot test-sha256 %s", root=od.leaf_hash(d).hex()), "x.odproof", True, given)
        self.assertEqual((r.status, r.reason), ("invalid", "proofMismatch"), r.line())
        # the form written before (the earlier proof's digest alone) still reads, covering only that proof
        old = od.digest("test-sha256", earlier.encode("utf-8"))
        r = self.read(record("onedesk-proof/1\nroot test-sha256 %s", leaf=old, root=od.leaf_hash(old, "test-sha256").hex()),
                      "x.odproof", True, given)
        self.assertEqual((r.status, r.params["covers"]), ("valid", [False, True]), r.line())
        # the witness of that layer names its digest (D794); one that wrote sha256 does not check
        r = self.read(record("onedesk-proof/1\nroot sha256 %s"), "x.odproof", True, given)
        self.assertEqual(r.status, "valid")
        self.assertTrue(any("witness 0" in n and "not valid" in n for n in r.notes), r.notes)
        # a real program says tooNew (§28.5)
        r = self.read(record("onedesk-proof/1\nroot test-sha256 %s"), "x.odproof", False, given)
        self.assertEqual((r.status, r.params.get("name")), ("tooNew", "test-sha256"))

def drill_sign(seed, message):
    """test-dup (spec §28.3): Ed25519 over `test-dup` 0x00 <message>, written `test-dup:<base64url>`."""
    pub, sig = ed25519_sign(seed, b"test-dup\x00" + message)
    return "test-dup:" + b64(pub), "test-dup:" + b64(sig)


def later_only_seal(t, inner):
    """A block (§12.7) of the person of `rotated()` signed at `t` by a device that signs with test-dup only (the second
    step, §28.2): its certificate lists the test-dup key and the card's later root key signed it."""
    card, device, vouched, _seal, _d, dev2_seed, dev_fp = rotated()
    d = json.loads(device["signed"])
    d["signKeys"], d["issued"] = [{"key": drill_sign(dev2_seed, b"")[0]}], 2
    dev2 = vouched(signed("onedesk-device/1", bytes([21]) * 32, d))
    root_fp = json.loads(card["signed"])["fingerprint"]
    text = "onedesk-sig/2\nas %s\nat %d\ndevice %s\n%s" % (root_fp, t, dev_fp, inner)
    return {"format": 2, "as": root_fp, "at": t, "device": dev2, "card": card,
            "signature": drill_sign(dev2_seed, text.encode())[1]}


def renewed_by_later_lock(t, later_lock=True):
    """D800: proof-v7-before.odproof renewed (D803: the leaf covers the original proof-v7-letter.odletter too) by a
    witness at `t` signing with test-dup only (or, with later_lock False, with ed25519). The path of a file holding
    it, for --proof."""
    import tempfile
    earlier = read("proof-v7-before.odproof").decode("utf-8")
    d = od.renewal_digest("sha256", earlier, read("proof-v7-letter.odletter"))
    root = od.leaf_hash(d).hex()
    text = "onedesk-proof/1\nroot sha256 %s" % root
    seal = later_only_seal(t, text) if later_lock else identity(n=9)(t, text)
    rec = json.dumps({"format": 1, "hash": "sha256", "made": t, "by": "x", "root": root,
                      "leaves": [{"digest": d, "what": "proof", "ref": None}],
                      "witnesses": [{"kind": "sig", "seal": seal}], "earlier": earlier}, ensure_ascii=False).encode()
    f = tempfile.NamedTemporaryFile(suffix=".odproof", delete=False)
    f.write(rec)
    f.close()
    return f.name


def rotated(device_on_card=True, revoked=False):
    """A person who has added test-dup (spec §28.1), built from the spec alone: the card lists one device (no later
    keys) when `device_on_card`, and a second root key with `also`. Returns (card, device, signer of a block, device
    seeds)."""
    root_seed, root2_seed, dev_seed, dev2_seed = bytes([21]) * 32, bytes([22]) * 32, bytes([23]) * 32, bytes([24]) * 32
    root_key = ed25519_sign(root_seed, b"")[0].hex()
    root2_key = drill_sign(root2_seed, b"")[0]
    dev_key = ed25519_sign(dev_seed, b"")[0].hex()
    root_fp, dev_fp = od.fingerprint(bytes.fromhex(root_key)), od.fingerprint(bytes.fromhex(dev_key))
    device = signed("onedesk-device/1", root_seed, {
        "root": root_fp, "rootKey": root_key, "device": dev_fp, "name": "test", "signKey": dev_key,
        "boxKey": "07" * 32, "since": 1, "issued": 1})
    rv = [signed("onedesk-revoke/1", root_seed, {"root": root_fp, "rootKey": root_key, "target": "device", "id": dev_fp,
                                                  "at": 5, "issued": 5})] if revoked else []
    text = json.dumps({"kind": "person", "name": "test", "org": "", "rootKey": root_key, "fingerprint": root_fp,
                       "serial": 2, "updatedAt": 1, "devices": [device] if device_on_card else [], "revoked": rv,
                       "previous": [], "rootKeys": [{"key": root2_key, "since": 1}]}, separators=(",", ":"))
    message = ("onedesk-card/2\n" + text).encode()
    card = {"format": 2, "signed": text, "signature": ed25519_sign(root_seed, message)[1].hex(),
            "also": [{"key": root2_key, "signature": drill_sign(root2_seed, message)[1]}]}

    def vouched(d):
        d = dict(d)
        d["also"] = [{"key": root2_key, "signature": drill_sign(root2_seed, ("onedesk-device/1\n" + d["signed"]).encode())[1]}]
        return d

    def seal(dev, inner, t=10):
        text = "onedesk-sig/2\nas %s\nat %d\ndevice %s\n%s" % (root_fp, t, dev_fp, inner)
        return {"format": 2, "as": root_fp, "at": t, "device": dev, "card": card,
                "signature": ed25519_sign(dev_seed, text.encode())[1].hex()}
    return card, device, vouched, seal, dev_seed, dev2_seed, dev_fp


class Decisions791to794(unittest.TestCase):
    """The spec gaps of §28 settled by the main session (D791–D794)."""

    def setUp(self):
        od.DRILL["on"] = True
        od.give({})

    def tearDown(self):
        od.DRILL["on"] = False
        od.give({})

    def block(self, sig):
        try:
            sig = od.parse_json(json.dumps(sig, ensure_ascii=False), "badSignature")  # numbers as a file has them
            return od.seal_block(sig, "onedesk-package/2\nx", "publish")["signer"]
        except od.Result as r:
            return r.status, r.reason

    def test_30_the_first_generation_is_never_in_a_block_s_also(self):
        def first(s):
            s["also"] = [{"key": json.loads(s["device"]["signed"])["signKey"], "signature": "00" * 64}]
        r = Rotation.read(self, letter_with("rot-letter-new.odletter", first), "x.odletter", True)
        self.assertEqual((r.status, r.reason), ("invalid", "badSignature"), r.line())

    def test_32_a_device_not_on_the_card_needs_the_later_root(self):
        card, device, vouched, seal, *_ = rotated(device_on_card=False)
        with self.assertRaises(od.Result) as caught:
            od.seal_block(od.parse_json(json.dumps(seal(device, "onedesk-package/2\nx")), "x"), "onedesk-package/2\nx",
                          "publish")
        self.assertIn("has not signed in also", caught.exception.params.get("detail", ""))
        self.assertEqual(self.block(seal(device, "onedesk-package/2\nx")), ("invalid", "badSignature"))
        self.assertNotIsInstance(self.block(seal(vouched(device), "onedesk-package/2\nx")), tuple)
        partial = vouched(device)
        partial["also"][0]["signature"] = partial["also"][0]["signature"][:-3] + ("AAA" if partial["also"][0][
            "signature"][-3:] != "AAA" else "BBB")
        self.assertEqual(self.block(seal(partial, "onedesk-package/2\nx")), ("invalid", "badSignature"))
        # the same device on the card is covered by the card's own also
        card, device, vouched, seal, *_ = rotated(device_on_card=True)
        self.assertNotIsInstance(self.block(seal(device, "onedesk-package/2\nx")), tuple)
        # so is an earlier certificate of that device (same id, same first-generation key), from before a reissue
        earlier = dict(json.loads(device["signed"]), issued=0)
        earlier = signed("onedesk-device/1", bytes([21]) * 32, earlier)
        self.assertNotEqual(earlier["signed"], device["signed"])
        self.assertNotIsInstance(self.block(seal(earlier, "onedesk-package/2\nx")), tuple)
        # a reader that does not know the later lock cannot ask for it
        od.DRILL["on"] = False
        card, device, vouched, seal, *_ = rotated(device_on_card=False)
        self.assertNotIsInstance(self.block(seal(device, "onedesk-package/2\nx")), tuple)

    def test_32_an_earlier_certificate_after_the_first_generation_retires(self):
        # D792 lets an earlier certificate of a listed device through without the later root. Someone who broke the
        # first generation can forge with that device's own key too; retirement (§28.5) is the answer to that: once
        # the lock is retired, such a block is unproven unless a proof is earlier than the day
        card, device, vouched, seal, *_ = rotated(device_on_card=True)
        earlier = signed("onedesk-device/1", bytes([21]) * 32, dict(json.loads(device["signed"]), issued=0))
        sig = od.parse_json(json.dumps(seal(earlier, "onedesk-package/2\nx")), "badSignature")
        who = od.seal_block(sig, "onedesk-package/2\nx", "publish")
        self.assertEqual(who["algs"], ["ed25519"])
        od.CONTEXT["tables"] = [od.read_table(table([item("ed25519", "retired", 100)]))[2]]
        od.CONTEXT["now"] = 200
        for proven, status in [(None, "unproven"), (150, "unproven"), (50, "valid")]:
            od.CONTEXT["proven"] = proven
            r = od.signed_result(od.Result("valid", None), dict(who))
            self.assertEqual(r.status, status, "proof %s: %s" % (proven, r.line()))
        od.CONTEXT["now"] = 50  # retired from a day still to come: still counts
        od.CONTEXT["proven"] = None
        self.assertEqual(od.signed_result(od.Result("valid", None), dict(who)).status, "valid")

    def test_35_table_limits(self):
        many = table([item("x%d" % i, "inUse", 1) for i in range(201)])
        self.assertEqual(Rotation.read(self, many, "x.json", False).status, "tooBig")
        odd = table([item("ed25519", "retired", 1, kind="quantum")])
        self.assertEqual(Rotation.read(self, odd, "x.json", False).status, "valid")

    def test_40_later_key_request(self):
        for revoked, want in ((False, ("valid", None)), (True, ("invalid", "revokedDevice"))):
            card, device, vouched, seal, dev_seed, dev2_seed, dev_fp = rotated(revoked=revoked)
            key = drill_sign(dev2_seed, b"")[0]
            text = json.dumps({"device": dev_fp, "key": key, "at": 20}, separators=(",", ":"))
            message = ("onedesk-later-key/1\n" + text).encode()
            req = {"signed": text, "signature": ed25519_sign(dev_seed, message)[1].hex(),
                   "also": [{"key": key, "signature": drill_sign(dev2_seed, message)[1]}]}
            data = json.dumps(req).encode()
            r = od.check_bytes(data, "x.json")
            self.assertEqual((r.status, r.reason), ("invalid", "unknownDevice"), r.line())
            od.CONTEXT["cards"] = [od.card_v2(card)]
            r = od.check_bytes(data, "x.json")
            self.assertEqual((r.status, r.reason), want, r.line())
            if not revoked:
                self.assertEqual(r.params["receipt"], "onedesk-later-key/1")
                self.assertEqual(od.check_bytes(json.dumps(dict(req, also=[])).encode(), "x.json").reason,
                                 "badSignature")
                od.DRILL["on"] = False
                self.assertEqual(od.check_bytes(data, "x.json").status, "tooNew")
                od.DRILL["on"] = True
            od.CONTEXT["cards"] = []


class Canonical(unittest.TestCase):
    def test_rules_of_section_1_3(self):
        v = od.parse_json('{"b":1e+21,"a":["/é",-2.25,"\\u0001\\n"],"A":{"z":null,"y":true}}', "x")
        self.assertEqual(od.canonical(v), '{"A":{"y":true,"z":null},"a":["/é",-2.25,"\\u0001\\n"],"b":1e+21}')


if __name__ == "__main__":
    unittest.main(verbosity=1)
