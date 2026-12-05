#!/usr/bin/env python3
# Tests of odcheck.py, standard library only:  python3 -I -B tools/odcheck/test_odcheck.py
#
# 1. Ed25519 against the test vectors of RFC 8032 §7.1.
# 2. Every sample checks as crates/formats/tests/data/verify-expected.json says.
# 3. Changing one byte of a signed part of every signed sample makes it fail (status invalid).
# 4. Formats and algorithms not known say tooNew, never invalid (spec §18.1 R2).
# 5. Proof records (spec §26): a changed byte of what the tree or a witness covers, or of the original, fails.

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


def witnessed_by_revoked_device(t, revoked_at):
    """A one-leaf record of v1-letter.odletter witnessed at t by a device its own card revokes at revoked_at."""
    root_seed, dev_seed = bytes([1]) * 32, bytes([2]) * 32
    root_key = ed25519_sign(root_seed, b"")[0].hex()
    dev_key = ed25519_sign(dev_seed, b"")[0].hex()
    root_fp, dev_fp = od.fingerprint(bytes.fromhex(root_key)), od.fingerprint(bytes.fromhex(dev_key))
    device = signed("onedesk-device/1", root_seed, {
        "root": root_fp, "rootKey": root_key, "device": dev_fp, "name": "test", "signKey": dev_key,
        "boxKey": "07" * 32, "since": 1, "issued": 1})
    revoke = signed("onedesk-revoke/1", root_seed, {
        "root": root_fp, "rootKey": root_key, "target": "device", "id": dev_fp, "at": revoked_at, "reason": "lost",
        "issued": revoked_at})
    card = dict(format=2, **signed("onedesk-card/2", root_seed, {
        "kind": "person", "name": "test", "org": "", "rootKey": root_key, "fingerprint": root_fp, "serial": 2,
        "updatedAt": revoked_at, "devices": [device], "revoked": [revoke], "previous": []}))
    digest = od.sha256_hex(read("v1-letter.odletter"))
    root = od.leaf_hash(digest).hex()
    text = "onedesk-sig/2\nas %s\nat %d\ndevice %s\nonedesk-proof/1\nroot sha256 %s" % (root_fp, t, dev_fp, root)
    seal = {"format": 2, "as": root_fp, "at": t, "device": device, "card": card,
            "signature": ed25519_sign(dev_seed, text.encode())[1].hex()}
    return json.dumps({"format": 1, "hash": "sha256", "made": t, "by": root_fp, "root": root,
                       "leaves": [{"digest": digest, "what": "letter-in", "ref": None}],
                       "witnesses": [{"kind": "sig", "seal": seal}]}, ensure_ascii=False).encode()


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
        self.assertFails(proof_with("proof-renewed.odproof", inner), "earlier changed", "proofMismatch")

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


class Canonical(unittest.TestCase):
    def test_rules_of_section_1_3(self):
        v = od.parse_json('{"b":1e+21,"a":["/é",-2.25,"\\u0001\\n"],"A":{"z":null,"y":true}}', "x")
        self.assertEqual(od.canonical(v), '{"A":{"y":true,"z":null},"a":["/é",-2.25,"\\u0001\\n"],"b":1e+21}')


if __name__ == "__main__":
    unittest.main(verbosity=1)
