#!/usr/bin/env python3
# Tests of odcheck.py, standard library only:  python3 -I -B tools/odcheck/test_odcheck.py
#
# 1. Ed25519 against the test vectors of RFC 8032 §7.1.
# 2. Every sample checks as crates/formats/tests/data/verify-expected.json says.
# 3. Changing one byte of a signed part of every signed sample makes it fail (status invalid).
# 4. Formats and algorithms not known say tooNew, never invalid (spec §18.1 R2).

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
               "proof-v7-letter.odletter"]
SIGNED_JSON = ["v1-card.odid", "v2-card.odid", "v2-org-card.odid", "v2-pair.json", "proof-v7-card.odid", "proof-witness.odid"]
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

    def test_proof_records_wait_for_section_26(self):
        self.assertEqual(od.check_bytes(b"{}", "x.odproof").status, "tooNew")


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


class Canonical(unittest.TestCase):
    def test_rules_of_section_1_3(self):
        v = od.parse_json('{"b":1e+21,"a":["/é",-2.25,"\\u0001\\n"],"A":{"z":null,"y":true}}', "x")
        self.assertEqual(od.canonical(v), '{"A":{"y":true,"z":null},"a":["/é",-2.25,"\\u0001\\n"],"b":1e+21}')


if __name__ == "__main__":
    unittest.main(verbosity=1)
