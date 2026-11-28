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
