//! Packages (`.odpack`) and letters (`.odletter`, variants `letter` and `reply`): a zip of `package.json`, `blobs/<hash>`
//! and, from format 2, `signature.json` (spec §9, §13; stage 1 §3.5).
//!
//! - Format 2 (written): the signature is in `signature.json` and covers every other entry's bytes as they are
//!   (`onedesk-package/2`, rule R4); `package.json` has no `publisherKey` / `signature`; unknown keys are ignored and are
//!   inside the signature.
//! - Format 1 (read only, frozen, R7): the signature is in `package.json` and covers `package.json` as the known keys
//!   write it again. Its code below never changes; the samples in `tests/data` guard it.

use std::collections::{BTreeMap, HashSet};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::{FormatError, Reason};
use crate::keys;
use crate::sigfile::{self, Signing, SIGFILE};
use crate::zip::{self, Entry, Limits};

pub type JsonMap = BTreeMap<String, Value>;

/// The format written.
pub const WRITE_FORMAT: u64 = 2;
/// The formats read (R2, R7).
pub const READ_FORMATS: [u64; 2] = [1, 2];
/// What format 2's signature starts with (R6).
pub const DOMAIN: &str = "onedesk-package/2";
/// The largest package file read (images included).
pub const MAX_PACKAGE_BYTES: u64 = 512 * 1024 * 1024;
/// Most resources one package holds.
pub const MAX_PACKAGE_RESOURCES: usize = 50_000;
pub const PACKAGE_JSON: &str = "package.json";

/// The zip limits of a package file.
pub const LIMITS: Limits = Limits { max_bytes: MAX_PACKAGE_BYTES, max_entries: MAX_PACKAGE_RESOURCES + 2, allow_deflate: false, allow_descriptor: false };

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PackRow {
    pub id: String,
    pub kind: String,
    pub parent: Option<String>,
    pub pos: i64,
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub body: JsonMap,
    /// Stage 3: what each `[[name]]` in the body pointed to when it was published (name → id), so the reader's copy
    /// links to the same resources instead of finding them by name again.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub links: BTreeMap<String, String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SealedEntry {
    pub resource: String,
    pub field: String,
    pub salt: String,
    pub hashes: Vec<String>,
    /// The original text; on import it goes to the keychain, never to the database.
    pub value: String,
}

/// What a letter or reply says beside its resources (`package.json` → `letter`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LetterMeta {
    pub id: String,
    #[serde(default)]
    pub subject: String,
    #[serde(default)]
    pub comment: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub due: Option<String>,
    /// Fingerprints of the recipients; empty: anyone may take it.
    #[serde(default)]
    pub to: Vec<String>,
    /// `[{ page, task, label }]`: what is asked of which page (ids as sent).
    #[serde(default)]
    pub tasks: Vec<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub in_reply_to: Option<String>,
    /// A reply's content: `{ pages: [{ page, task, data, summary }], response }` (page ids as sent).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reply: Option<Value>,
    /// A letter's pages: the id each has in the letter → the id it has where it was sent from.
    #[serde(default)]
    pub pages: BTreeMap<String, String>,
    /// Stage 6 §7.3 (D573): each page to keep, readable without its plugin: `[{ page, facts, text }]` (letter ids).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub kept: Vec<Value>,
    /// Stage 6 §7.8: the sender asks to be told it arrived.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub receipt: bool,
    /// Stage 6 §7.2: the stamps of the pages as the issuer has them (signed for the ids there, `pages` maps back):
    /// `[{ page, label, signer, at, signerKey, signerName, contentHash, signature?, seal?, frozen: [[key, result]] }]`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub stamps: Vec<Value>,
    /// Stage 6 §9.4 (variant `proposal`): a reader's proposal of changes to the publisher's book: `{ title, comment,
    /// copy, edition, printing, items: [{ op: "update", id, changes, was }] }` (ids as the publisher has them).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proposal: Option<Value>,
    /// Stage 6 §11.3 (D581): one step of a routing (依次会签): `{ of, step, ofTotal, before: [{ who, name, at,
    /// response, reply }] }` — `of` is this letter's id, `before` the earlier people's replies as they signed them
    /// (`reply`: the signed reply package, hex), so later people can check them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chain: Option<Value>,
    /// Stage 6.5 §6.3 (D695, spec §28): a call's public part — whom it is for, who may answer and how, by when, where
    /// answers go ([`crate::call`]). Inside the signature.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub call: Option<Value>,
    /// Stage 6.5 §9.4 (D702): an anonymous reply — `{ key }`, the one-time key it is signed with (signature format 1,
    /// that key directly; no card, no device).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub anonymous: Option<Value>,
    /// Stage 6.5 §9.3 (D703): a ballot — `{ ask }`, `{ issued }`, `{ refused }` or `{ key, sig }` ([`crate::call::Ballot`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ballot: Option<Value>,
    /// Stage 7 §6.6 (D723): an invitation to a shared book ([`crate::share::Invite`]). Inside the signature.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub invite: Option<Value>,
}

/// The known keys of `package.json`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PackageFile {
    pub format: u64,
    pub publisher: String,
    pub publisher_name: String,
    pub root: String,
    pub title: String,
    pub edition: u32,
    pub printing: u32,
    /// `archive` (kept by the publisher), `student`, `teacher`, `letter`, `reply`.
    pub variant: String,
    pub published_at: i64,
    pub resources: Vec<PackRow>,
    #[serde(default)]
    pub sealed: Vec<SealedEntry>,
    /// Format 1: the publisher's key and signature as read. Format 2: the key of the valid `signature.json` (set by
    /// `read`), never a signature; neither is written.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub publisher_key: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signature: Option<String>,
    /// A letter's or a reply's own part.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub letter: Option<LetterMeta>,
    /// Stage 3 (书-18): the plugins its kinds belong to, as the publisher had them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub requires: Vec<crate::releases::Requirement>,
    /// Stage 3 (书-24): the reader gets one of their own (new ids, to change), not a read-only copy.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub starter: bool,
    /// Stage 3 (书-23): what changed in this edition, in the publisher's words.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub changed: Option<String>,
    /// D822: what each target outside the package is (its name and the copy or top-level resource it is in), by id —
    /// the targets of `links` and of `{ref}` fields that are not rows of this package (spec §9.2, §9.3.1).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub targets: BTreeMap<String, PackTarget>,
}

/// D822: a reference's target outside the package, described like a citation: its name and where it is.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PackTarget {
    pub name: String,
    #[serde(default, rename = "in", skip_serializing_if = "Option::is_none")]
    pub place: Option<PackPlace>,
}

/// D822: the copy a target is in (`root`, `title`, the publisher's root fingerprint or workspace id, name, edition), or
/// its top-level resource (`root`, `title` only: then the package's own publisher).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PackPlace {
    pub root: String,
    #[serde(default)]
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub publisher: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub publisher_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub edition: Option<u32>,
}

/// D822: the longest name or title a target's description may have (characters), and the most targets a package has.
pub const MAX_TARGET_TEXT: usize = 1000;
pub const MAX_TARGETS: usize = 500_000;

/// D822: a package's `targets` are within the limits (else the package is refused as `schema`).
fn check_targets(t: &BTreeMap<String, PackTarget>) -> Result<(), FormatError> {
    let long = |s: &str| s.chars().count() > MAX_TARGET_TEXT;
    if t.len() > MAX_TARGETS {
        return Err(Reason::TooBig.into());
    }
    for (id, x) in t {
        let p = x.place.as_ref();
        if id.is_empty()
            || long(id)
            || long(&x.name)
            || p.is_some_and(|p| p.root.is_empty() || long(&p.root) || long(&p.title) || p.publisher.as_deref().is_some_and(long) || p.publisher_name.as_deref().is_some_and(long))
        {
            return Err(Reason::Schema("targets").into());
        }
    }
    Ok(())
}

/// A package as read.
#[derive(Debug, Clone)]
pub struct ReadPackage {
    /// 1 or 2.
    pub format: u64,
    pub pkg: PackageFile,
    /// Every `blobs/<hash>`, each already checked against its hash (P2).
    pub blobs: Vec<(String, Vec<u8>)>,
    /// §3.5.3 for format 2; `v1::verify` for format 1.
    pub signing: Signing,
}

/// The fingerprint of an accepted writing of a withheld field (spec §9.6).
pub fn sealed_fingerprint(salt: &str, resource: &str, field: &str, text: &str) -> String {
    keys::sha256_hex(format!("{salt}\u{1f}{resource}\u{1f}{field}\u{1f}{text}").as_bytes())
}

/// The id a resource has in a letter: the same each time that letter is sent, never one of a workspace's own (§13.2).
pub fn letter_resource_id(letter: &str, sent: &str) -> String {
    keys::sha256_hex(format!("letter\u{1f}{letter}\u{1f}{sent}").as_bytes())[..32].to_string()
}

fn is_blob_name(h: &str) -> bool {
    h.len() == 64 && h.bytes().all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
}

fn bad_json(e: serde_json::Error) -> FormatError {
    FormatError::with(Reason::BadJson, e.to_string())
}

/// Reads and checks a package file (any format of `READ_FORMATS`).
pub fn read(bytes: &[u8]) -> Result<ReadPackage, FormatError> {
    let entries = zip::read(bytes, &LIMITS)?;
    let json = entries.iter().find(|e| e.name == PACKAGE_JSON).ok_or(Reason::Missing(PACKAGE_JSON))?;
    let top: Value = serde_json::from_slice(&json.data).map_err(bad_json)?;
    let format = match top.get("format") {
        Some(Value::Number(n)) => match n.as_u64() {
            Some(f) if f > WRITE_FORMAT => return Err(Reason::TooNew { what: "package", format: f, known: WRITE_FORMAT }.into()),
            Some(f) if READ_FORMATS.contains(&f) => f,
            _ => return Err(Reason::Schema("format").into()),
        },
        _ => return Err(FormatError::with(Reason::BadJson, "format is not a number")),
    };
    // P2 / P3: blobs named by their content's hash; other `blobs/…` names are ignored.
    let mut blobs = Vec::new();
    for e in &entries {
        if let Some(h) = e.name.strip_prefix("blobs/").filter(|h| is_blob_name(h)) {
            if keys::sha256_hex(&e.data) != h {
                return Err(FormatError::with(Reason::BlobMismatch, e.name.clone()));
            }
            blobs.push((h.to_string(), e.data.clone()));
        }
    }
    let (pkg, signing) = if format == 1 {
        let p: v1::Package = serde_json::from_slice(&json.data).map_err(|e| FormatError::with(Reason::Schema("package"), e.to_string()))?;
        let names: Vec<String> = blobs.iter().map(|(h, _)| h.clone()).collect();
        let signing = v1::verify(&p, &names);
        (p.into_current()?, signing)
    } else {
        let mut p: PackageFile = serde_json::from_value(top).map_err(|e| FormatError::with(Reason::Schema("package"), e.to_string()))?;
        // These two keys mean nothing in format 2 (§3.5.2): the signature is `signature.json`'s.
        p.publisher_key = None;
        p.signature = None;
        let signing = match entries.iter().find(|e| e.name == SIGFILE) {
            None => Signing::Unsigned,
            Some(s) => {
                let files: Vec<(&str, &[u8])> = entries.iter().map(|e| (e.name.as_str(), e.data.as_slice())).collect();
                let msg = sigfile::entries_message(DOMAIN, &[], &files);
                // A letter, a reply or a proposal (stage 6 §9.4) is signed for `letters`, the rest for `publish` (stage 2:
                // what a membership allows).
                let action = if matches!(p.variant.as_str(), "letter" | "reply" | "proposal") { "letters" } else { "publish" };
                match sigfile::check_for(&s.data, msg.as_bytes(), action) {
                    // Format 1: the name inside the signature is `package.json`'s (format 2 names the signer from their card).
                    Signing::Valid { public_key, fingerprint, by: None, .. } => Signing::Valid { public_key, fingerprint, name: p.publisher_name.clone(), by: None },
                    other => other,
                }
            }
        };
        p.publisher_key = signing.public_key().map(str::to_string);
        (p, signing)
    };
    if pkg.resources.len() > MAX_PACKAGE_RESOURCES {
        return Err(Reason::TooBig.into());
    }
    check_targets(&pkg.targets)?;
    // A reply and a proposal (stage 6 §9.4) carry no resources.
    if !matches!(pkg.variant.as_str(), "reply" | "proposal") && pkg.resources.first().map(|r| r.id.as_str()) != Some(pkg.root.as_str()) {
        return Err(Reason::Schema("root").into());
    }
    Ok(ReadPackage { format, pkg, blobs, signing })
}

/// A package file of the newest format (2), signed with a signature block (stage 2). `signer: None` only for the
/// publisher's own archive (and tests).
pub fn write(pkg: &PackageFile, blobs: &[(String, Vec<u8>)], signer: Option<&dyn crate::seal::Sealer>) -> Result<Vec<u8>, FormatError> {
    let mut p = pkg.clone();
    p.format = WRITE_FORMAT;
    p.publisher_key = None;
    p.signature = None;
    let mut entries = vec![Entry::new(PACKAGE_JSON, serde_json::to_vec(&p).map_err(bad_json)?)];
    let mut seen = HashSet::new();
    for (h, b) in blobs {
        if seen.insert(h.clone()) {
            entries.push(Entry::new(format!("blobs/{h}"), b.clone()));
        }
    }
    if let Some(s) = signer {
        let files: Vec<(&str, &[u8])> = entries.iter().map(|e| (e.name.as_str(), e.data.as_slice())).collect();
        let msg = sigfile::entries_message(DOMAIN, &[], &files);
        entries.push(Entry::new(SIGFILE, crate::seal::make(s, msg.as_bytes())?));
    }
    Ok(zip::write_stored(&entries))
}

/// Stage 6.5 §9.4 (D702): an anonymous reply, signed by a one-time key directly (`signature.json` format 1, whose
/// name is empty): no device, no card, nothing that says who.
pub fn write_anonymous(pkg: &PackageFile, blobs: &[(String, Vec<u8>)], one_time: &dyn crate::keys::Signer) -> Result<Vec<u8>, FormatError> {
    let mut p = pkg.clone();
    p.format = WRITE_FORMAT;
    p.publisher_key = None;
    p.publisher_name = String::new();
    p.signature = None;
    let mut entries = vec![Entry::new(PACKAGE_JSON, serde_json::to_vec(&p).map_err(bad_json)?)];
    let mut seen = HashSet::new();
    for (h, b) in blobs {
        if seen.insert(h.clone()) {
            entries.push(Entry::new(format!("blobs/{h}"), b.clone()));
        }
    }
    let files: Vec<(&str, &[u8])> = entries.iter().map(|e| (e.name.as_str(), e.data.as_slice())).collect();
    let msg = sigfile::entries_message(DOMAIN, &[], &files);
    entries.push(Entry::new(SIGFILE, sigfile::make(one_time, msg.as_bytes())?));
    Ok(zip::write_stored(&entries))
}

/// Format 1, read only. FROZEN (rule R7): never change what is here; `tests/data` holds samples it must keep reading.
pub mod v1 {
    use super::*;

    /// The domain of format 1's signature.
    pub const DOMAIN: &str = "onedesk-package/1";

    #[derive(Debug, Clone, Serialize, Deserialize)]
    #[serde(rename_all = "camelCase")]
    pub struct Row {
        pub id: String,
        pub kind: String,
        pub parent: Option<String>,
        pub pos: i64,
        pub name: String,
        #[serde(default)]
        pub description: String,
        #[serde(default)]
        pub tags: Vec<String>,
        #[serde(default)]
        pub body: JsonMap,
    }

    #[derive(Debug, Clone, Serialize, Deserialize)]
    #[serde(rename_all = "camelCase")]
    pub struct Sealed {
        pub resource: String,
        pub field: String,
        pub salt: String,
        pub hashes: Vec<String>,
        pub value: String,
    }

    #[derive(Debug, Clone, Default, Serialize, Deserialize)]
    #[serde(rename_all = "camelCase")]
    pub struct Letter {
        pub id: String,
        #[serde(default)]
        pub subject: String,
        #[serde(default)]
        pub comment: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub due: Option<String>,
        #[serde(default)]
        pub to: Vec<String>,
        #[serde(default)]
        pub tasks: Vec<Value>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub in_reply_to: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub reply: Option<Value>,
        #[serde(default)]
        pub pages: BTreeMap<String, String>,
    }

    /// `package.json` of format 1: only these keys, in this order, are what its signature covers.
    #[derive(Debug, Clone, Serialize, Deserialize)]
    #[serde(rename_all = "camelCase")]
    pub struct Package {
        pub format: u32,
        pub publisher: String,
        pub publisher_name: String,
        pub root: String,
        pub title: String,
        pub edition: u32,
        pub printing: u32,
        pub variant: String,
        pub published_at: i64,
        pub resources: Vec<Row>,
        #[serde(default)]
        pub sealed: Vec<Sealed>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub publisher_key: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub signature: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub letter: Option<Letter>,
    }

    impl Package {
        /// As the current types hold it.
        pub fn into_current(self) -> Result<PackageFile, FormatError> {
            let v = serde_json::to_value(&self).map_err(bad_json)?;
            let mut p: PackageFile = serde_json::from_value(v).map_err(bad_json)?;
            p.format = 1;
            Ok(p)
        }

        /// From the current types (tests making format-1 files; nothing in OneDesk writes format 1 any more).
        pub fn from_current(p: &PackageFile) -> Result<Package, FormatError> {
            let v = serde_json::to_value(p).map_err(bad_json)?;
            let mut out: Package = serde_json::from_value(v).map_err(bad_json)?;
            out.format = 1;
            Ok(out)
        }
    }

    /// What format 1's signature covers: root, edition, printing, variant, the SHA-256 of `package.json` written again
    /// from its known keys without the signature, and the names (hashes) of its images in order.
    pub fn message(pkg: &Package, blobs: &[String]) -> String {
        let mut unsigned = pkg.clone();
        unsigned.signature = None;
        let json = serde_json::to_vec(&unsigned).unwrap_or_default();
        let mut names: Vec<&String> = blobs.iter().collect();
        names.sort();
        let names: Vec<&str> = names.into_iter().map(String::as_str).collect();
        format!(
            "{DOMAIN}\n{}\n{}\n{}\n{}\n{}\n{}",
            pkg.root,
            pkg.edition,
            pkg.printing,
            pkg.variant,
            keys::sha256_hex(&json),
            names.join(",")
        )
    }

    /// Signed (valid or not), or published before there were signatures (neither key).
    pub fn verify(pkg: &Package, blobs: &[String]) -> Signing {
        match (&pkg.publisher_key, &pkg.signature) {
            (Some(k), Some(s)) if keys::verify(k, message(pkg, blobs).as_bytes(), s) => Signing::Valid {
                public_key: k.clone(),
                fingerprint: keys::fingerprint(k).unwrap_or_default(),
                name: pkg.publisher_name.clone(),
                by: None,
            },
            (None, None) => Signing::Unsigned,
            _ => Signing::Invalid { why: Reason::BadSignature },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keys::test_key::TestSigner;
    use crate::keys::Signer;

    fn pkg() -> PackageFile {
        let mut body = JsonMap::new();
        body.insert("x".into(), serde_json::json!(1.5));
        PackageFile {
            format: 2,
            publisher: "w".into(),
            publisher_name: "Zhang 张".into(),
            root: "r".into(),
            title: "Book".into(),
            edition: 1,
            printing: 1,
            variant: "student".into(),
            published_at: 5,
            resources: vec![PackRow { id: "r".into(), kind: "k".into(), parent: None, pos: 0, name: "n".into(), description: String::new(), tags: vec![], body, links: Default::default() }],
            sealed: vec![],
            publisher_key: None,
            signature: None,
            letter: None,
            requires: vec![],
            starter: false,
            changed: None,
            targets: Default::default(),
        }
    }

    fn blob() -> (String, Vec<u8>) {
        let b = b"image bytes".to_vec();
        (keys::sha256_hex(&b), b)
    }

    fn entries(bytes: &[u8]) -> Vec<Entry> {
        zip::read(bytes, &LIMITS).unwrap()
    }

    fn rezip(entries: &[Entry]) -> Vec<u8> {
        zip::write_stored(entries)
    }

    /// D822: `targets` describe what is outside the package; written only when there are some, read back the same,
    /// checked for size; a package without them reads as before.
    #[test]
    fn targets_read_back_and_are_checked() {
        let mut p = pkg();
        let bytes = write(&p, &[], None).unwrap();
        assert!(!String::from_utf8_lossy(&bytes).contains("targets"), "none: not written");
        assert!(read(&bytes).unwrap().pkg.targets.is_empty());
        p.targets.insert("t1".into(), PackTarget { name: "Units".into(), place: Some(PackPlace { root: "b".into(), title: "Tables".into(), publisher: Some("AAAA".into()), publisher_name: Some("Math".into()), edition: Some(2) }) });
        p.targets.insert("t2".into(), PackTarget { name: "Other".into(), place: None });
        let bytes = write(&p, &[], None).unwrap();
        assert!(String::from_utf8_lossy(&bytes).contains(r#""in":{"root":"b""#));
        assert_eq!(read(&bytes).unwrap().pkg.targets, p.targets);
        for bad in [PackTarget { name: "x".repeat(MAX_TARGET_TEXT + 1), place: None }, PackTarget { name: "n".into(), place: Some(PackPlace::default()) }] {
            let mut q = pkg();
            q.targets.insert("t".into(), bad);
            assert!(read(&write(&q, &[], None).unwrap()).is_err());
        }
    }

    #[test]
    fn format_2_written_reads_back_signed_and_a_change_anywhere_breaks_it() {
        let k = TestSigner::new(1);
        let s = crate::seal::tests::sealer(1, 2, 100);
        let bytes = write(&pkg(), &[blob()], Some(&s)).unwrap();
        let r = read(&bytes).unwrap();
        assert_eq!(r.format, 2);
        // Format 2: whose it is comes from the signature block (the root of the device that signed, named by its card).
        assert!(matches!(r.signing, Signing::Valid { ref name, ref public_key, by: Some(_), .. } if name == "Zhang" && *public_key == k.public_key()));
        assert_eq!(r.pkg.publisher_key.as_deref(), Some(k.public_key().as_str()));
        assert_eq!(r.blobs, vec![blob()]);
        let names: Vec<String> = entries(&bytes).into_iter().map(|e| e.name).collect();
        assert_eq!(names, vec![format!("blobs/{}", blob().0), "package.json".into(), "signature.json".into()]);
        // One byte of package.json.
        let mut e = entries(&bytes);
        let j = e.iter_mut().find(|x| x.name == PACKAGE_JSON).unwrap();
        j.data = String::from_utf8(j.data.clone()).unwrap().replace("Book", "Boek").into_bytes();
        assert_eq!(read(&rezip(&e)).unwrap().signing, Signing::Invalid { why: Reason::BadSignature });
        // An image left out.
        let e: Vec<Entry> = entries(&bytes).into_iter().filter(|x| !x.name.starts_with("blobs/")).collect();
        assert_eq!(read(&rezip(&e)).unwrap().signing, Signing::Invalid { why: Reason::BadSignature });
        // An entry added.
        let mut e = entries(&bytes);
        e.push(Entry::new("extra.txt", b"x".to_vec()));
        assert_eq!(read(&rezip(&e)).unwrap().signing, Signing::Invalid { why: Reason::BadSignature });
        // Unsigned: readable, shown as such.
        let r = read(&write(&pkg(), &[], None).unwrap()).unwrap();
        assert_eq!((r.signing, r.pkg.publisher_key), (Signing::Unsigned, None));
    }

    /// R3: a key this reader does not know, added and signed, is read past and its signature checks.
    #[test]
    fn an_unknown_key_signed_in_is_ignored_and_the_signature_holds() {
        let k = TestSigner::new(2);
        let mut v = serde_json::to_value(pkg()).unwrap();
        // (Stage 3 made `requires` a known key; nothing wrote it before, so the unknown key here has another name.)
        v["laterKey"] = serde_json::json!([{ "plugin": "org.example.x", "version": ">=1" }]);
        let json = serde_json::to_vec(&v).unwrap();
        let mut e = vec![Entry::new(PACKAGE_JSON, json), Entry::new(format!("blobs/{}", blob().0), blob().1)];
        let files: Vec<(&str, &[u8])> = e.iter().map(|x| (x.name.as_str(), x.data.as_slice())).collect();
        let msg = sigfile::entries_message(DOMAIN, &[], &files);
        e.push(Entry::new(SIGFILE, sigfile::make(&k, msg.as_bytes()).unwrap()));
        let r = read(&rezip(&e)).unwrap();
        assert!(matches!(r.signing, Signing::Valid { .. }), "{:?}", r.signing);
        assert_eq!(r.pkg.title, "Book");
        // And changing it breaks the signature (it is inside).
        let j = e.iter_mut().find(|x| x.name == PACKAGE_JSON).unwrap();
        j.data = String::from_utf8(j.data.clone()).unwrap().replace(">=1", ">=2").into_bytes();
        assert_eq!(read(&rezip(&e)).unwrap().signing, Signing::Invalid { why: Reason::BadSignature });
    }

    #[test]
    fn a_signature_key_inside_package_json_of_format_2_is_ignored() {
        let k = TestSigner::new(3);
        let other = TestSigner::new(4);
        let mut v = serde_json::to_value(pkg()).unwrap();
        v["publisherKey"] = serde_json::json!(other.public_key());
        v["signature"] = serde_json::json!("00");
        let mut e = vec![Entry::new(PACKAGE_JSON, serde_json::to_vec(&v).unwrap())];
        let files: Vec<(&str, &[u8])> = e.iter().map(|x| (x.name.as_str(), x.data.as_slice())).collect();
        let msg = sigfile::entries_message(DOMAIN, &[], &files);
        e.push(Entry::new(SIGFILE, sigfile::make(&k, msg.as_bytes()).unwrap()));
        let r = read(&rezip(&e)).unwrap();
        assert_eq!(r.signing.public_key(), Some(k.public_key().as_str()));
        assert_eq!((r.pkg.publisher_key.as_deref(), r.pkg.signature.as_deref()), (Some(k.public_key().as_str()), None));
        // Without signature.json those keys do not make it signed.
        e.retain(|x| x.name != SIGFILE);
        let r = read(&rezip(&e)).unwrap();
        assert_eq!((r.signing, r.pkg.publisher_key), (Signing::Unsigned, None));
    }

    #[test]
    fn what_is_refused() {
        let one = |json: &str| read(&zip::write_stored(&[Entry::new(PACKAGE_JSON, json.as_bytes().to_vec())])).unwrap_err().reason;
        let mut v = serde_json::to_value(pkg()).unwrap();
        v["format"] = serde_json::json!(3);
        assert_eq!(one(&v.to_string()), Reason::TooNew { what: "package", format: 3, known: 2 });
        v["format"] = serde_json::json!(0);
        assert_eq!(one(&v.to_string()), Reason::Schema("format"));
        v["format"] = serde_json::json!(-1);
        assert_eq!(one(&v.to_string()), Reason::Schema("format"));
        v["format"] = serde_json::json!("2");
        assert_eq!(one(&v.to_string()), Reason::BadJson);
        assert_eq!(one("{"), Reason::BadJson);
        v["format"] = serde_json::json!(2);
        v["root"] = serde_json::json!("other");
        assert_eq!(one(&v.to_string()), Reason::Schema("root"));
        assert_eq!(read(&zip::write_stored(&[Entry::new("x", b"y".to_vec())])).unwrap_err().reason, Reason::Missing(PACKAGE_JSON));
        // P2: an image whose content is not its name: the whole package.
        let (h, _) = blob();
        let bad = zip::write_stored(&[Entry::new(PACKAGE_JSON, serde_json::to_vec(&pkg()).unwrap()), Entry::new(format!("blobs/{h}"), b"other".to_vec())]);
        assert_eq!(read(&bad).unwrap_err().reason, Reason::BlobMismatch);
        // P3: other names under blobs/ are ignored.
        let odd = zip::write_stored(&[Entry::new(PACKAGE_JSON, serde_json::to_vec(&pkg()).unwrap()), Entry::new("blobs/readme", b"x".to_vec())]);
        assert!(read(&odd).unwrap().blobs.is_empty());
    }

    #[test]
    fn format_1_reads_and_verifies_as_it_always_did() {
        use ed25519_dalek::Signer as _;
        let k = TestSigner::new(5);
        let mut p = v1::Package::from_current(&pkg()).unwrap();
        p.publisher_key = Some(k.public_key());
        let names = vec![blob().0];
        p.signature = Some(keys::hex(&k.0.sign(v1::message(&p, &names).as_bytes()).to_bytes()));
        let file = |p: &v1::Package| zip::write_stored(&[Entry::new(PACKAGE_JSON, serde_json::to_vec(p).unwrap()), Entry::new(format!("blobs/{}", blob().0), blob().1)]);
        let r = read(&file(&p)).unwrap();
        assert_eq!(r.format, 1);
        assert!(matches!(r.signing, Signing::Valid { .. }));
        assert_eq!(r.pkg.signature, p.signature);
        let mut changed = p.clone();
        changed.title = "Other".into();
        assert_eq!(read(&file(&changed)).unwrap().signing, Signing::Invalid { why: Reason::BadSignature });
        let mut none = p.clone();
        none.publisher_key = None;
        none.signature = None;
        assert_eq!(read(&file(&none)).unwrap().signing, Signing::Unsigned);
        let mut half = p;
        half.signature = None;
        assert_eq!(read(&file(&half)).unwrap().signing, Signing::Invalid { why: Reason::BadSignature });
    }

    /// R4: in format 2, every byte of every signed entry is under the signature.
    #[test]
    fn any_byte_changed_in_format_2_breaks_the_signature() {
        let s = crate::seal::tests::sealer(8, 9, 100);
        let base = entries(&write(&pkg(), &[blob()], Some(&s)).unwrap());
        for (i, e) in base.iter().enumerate().filter(|(_, e)| e.name != SIGFILE) {
            for at in 0..e.data.len() {
                let mut changed = base.clone();
                changed[i].data[at] ^= 0x01;
                if let Ok(r) = read(&rezip(&changed)) {
                    assert!(!matches!(r.signing, Signing::Valid { .. }), "{} byte {at}", e.name);
                }
            }
        }
    }

    #[test]
    fn fingerprints_and_letter_ids() {
        let a = sealed_fingerprint("s", "r", "f", "8");
        assert_eq!(a, sealed_fingerprint("s", "r", "f", "8"));
        assert_ne!(a, sealed_fingerprint("t", "r", "f", "8"));
        assert_ne!(a, sealed_fingerprint("s", "r", "f", "9"));
        assert_eq!(letter_resource_id("l", "p").len(), 32);
        assert_ne!(letter_resource_id("l", "p"), letter_resource_id("l", "q"));
    }
}
