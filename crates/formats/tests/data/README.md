# Samples of the formats as written before stage 1

Written once, on 2026-11-28, by the code of `main` at `479098e` (before any change of stage 1), through the real
kernel: two workspaces with fresh identities, a test plugin with a withheld field and a `seal`, a published book
(teacher edition, then a student printing), its archive, a letter with two pages and its reply, an identity card, a
plugin package built by `host.plugins.build`. `v1-unsigned.odpack` is the student printing without `publisherKey` and
`signature`, written by the same zip writer.

**Never regenerate them** (stage 1 design §3.9, rule R7): they keep format 1 readable and its signatures checkable.

- `keys.json`: the public keys that signed them. The private keys lived only in the test's in-memory keychain.
- `expected.json`: what each package holds, as read back when it was written (without the signature), and the ids.
- The book's description and one page's body carry decimals, non-ASCII text and characters that need escaping: they
  fix how format 1 writes JSON (`serde_json` 1.0), which its signature depends on (spec §1.3, appendix C1, C2).

# Samples of format 2 (stage 2)

Written once, on 2026-11-28, by `tests/samples_v2.rs` (`write_format_2_samples`, run by hand): an identity card of
format 2 (a person with two devices, one revoked, and a key change from an older root), an organisation's card, a login
request, a plugin package signed by a device for its person and one signed in an organisation's name, the format-1
student printing written again as format 2 and signed by a device, and an envelope to one device.

**Never regenerate them** (rule R7). `v2-expected.json` holds the fingerprints they carry and, for the envelope only, the
test receiving key that opens it (no signing key was ever written down).

# Samples of a newer algorithm (before stage 7, D599)

Written once, on 2026-12-05, by `tests/samples_alg.rs` (`write_algorithm_samples`, run by hand), with the practice
algorithm `test-dup` (names starting `test-` are never real ones, spec §12.12): `alg-letter.odletter`, a letter whose
signature block names a device whose keys and signature are `test-dup:…` (its card also holds an ordinary Ed25519
device); `alg-card.odid`, an identity card whose root key is `test-dup:…`; `alg-envelope.odenv`, an envelope of a
suite not known. Today's reader must answer each with `tooNew` (`what: alg`), never `badSignature` (spec §18.1 R2).

**Never regenerate them** (rule R7).

# What each sample must check as (D642)

`verify-expected.json` says, for every sample here, what a checker written from the spec must answer: `valid` (and who
signed), `unsigned`, `invalid`, `tooNew` or `sealed`. It was put together from the spec and these notes only, not from
the code. `tools/odcheck` (the Python checker, D640) runs against it in `pnpm check`; a Rust test is meant to read the same
file, so both implementations share one source of truth. A new sample needs a line in it.
# Samples of proof records (stage 7 step 3, D620)

Written once, on 2026-12-05, by `tests/samples_proof.rs` (run by hand): a volume of five originals
(`v1-letter.odletter`, `v1-reply.odletter`, `v2-student.odpack`, `proof-v7-letter.odletter` signed by a device revoked
later, `proof-journal.json` an account-page summary), witnessed (`sig`) by the person of `proof-witness.odid`;
`proof-letter.odproof`, the single-item proof of the first letter; `proof-renewed.odproof`, that proof renewed (one
layer more, `earlier`); `proof-v7-before.odproof` and `proof-v7-after.odproof`, proofs of the revoked device's letter
witnessed before and after its revocation (`proof-v7-card.odid`). `proof-expected.json` holds the roots, times and V7
results a reader must find (spec §26).

Written once, on 2026-12-07, by `write_revocation_proof_samples` (D804): `proof-ahead-letter.odletter`, signed by a
device whose revocation (`proof-ahead-card.odid`) is dated ahead of when it was made; `proof-ahead-revocation.json`, that
revocation's signed text (an original, `what: revocation`); `proof-ahead-revocation.odproof` and
`proof-ahead-letter.odproof`, their proofs (the revocation's earlier). The answers are `with` cases of
`verify-expected.json`.

**Never regenerate them** (rule R7). A copy is in `docs/book-spec/samples/` for readers of the spec.

# Samples of changing locks (stage 7, step 5)

Written once, on 2026-12-06, by `tests/samples_rotation.rs` (`write_rotation_samples`, `write_algorithms_sample`, run
by hand), with the drill algorithm `test-dup` (spec §28.7, D657–D660): `rot-card.odid`, `rot-letter-both.odletter`,
`rot-letter-new.odletter`, `rot-letter-stripped.odletter`, the derivation vectors in `rot-expected.json`, and
`rot-algorithms.json`, a status table signed by a sample publisher (first written into a folder of its own while the
Python checker did not read tables; moved here once it did, D790). **Never regenerate them** (rule R7).
Written once, on 2026-12-07, by `write_rotation_proof_sample` (D803): `rot-proof-renewed.odproof`, `proof-letter.odproof`
renewed with the drill digest `test-sha256` — its whole tree made with that digest, its leaf
`test-sha256(earlier ‖ 0x00 ‖ v1-letter.odletter)` — witnessed by a person who signs with `test-dup` only.

Written once, on 2026-12-07, by `write_org_rotation_samples` (D805): `rot-org-card.odid`, an organisation's card with a
later root key, and `rot-org-early.odletter`, `rot-org-forged.odletter`, `rot-org-full.odletter`, letters signed in its
name with a membership issued before that key, after it without `also`, and after it with `also`. **Never regenerate
them** (rule R7).

# Samples of matching and push (stage 6.5 step 2, D707)

Written once, on 2026-12-08, by `tests/samples_s65.rs` (`write_s65_samples`, run by hand), into `s65/`: a call to
anyone (`call-letter.odletter`, its `letter.call` inside the signature), the release list naming it (`releases.json`,
a `letter` item), an anonymous reply to it (`anonymous-reply.odletter`, signed by a one-time key directly), a call that
takes one answer each (`ballot-call.odletter`, with its `ballotKey`) and an anonymous answer carrying its ballot
(`ballot-reply.odletter`). `s65/expected.json` says what each must read as. **Never regenerate them** (rule R7).
`rfc9474-a1/` holds the numbers of RFC 9474 appendix A.1, checked against the blind-signature library.

# Samples of references across packages (D828)

Written once, on 2026-12-07, by `tests/samples_refs.rs` (`write_reference_samples`, run by hand): two unsigned
packages, `refs-a.odpack` (“Units”: Seconds, Minutes, Hours) and `refs-b.odpack` (“Clock”: a page whose `[[…]]` point
into “Units”, into a book in neither package, and to a page of its own, with `links` and the `targets` describing
what is outside it; “Hours” is linked by an id another printing of “Units” no longer has), and `refs-expected.json`:
where each reference points after importing b, then a, then with the reader's switch on and off (spec §9.3.1). The
kernel's `tests/packages.rs` (`the_reference_samples_connect_as_the_spec_says`) holds the kernel to it. **Never
regenerate them** (rule R7).
