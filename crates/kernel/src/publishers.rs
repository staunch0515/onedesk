//! Stage 1 (D-5, design §4.4, §4.5): who publishes each plugin, and the rules a plugin package's signature must meet.
//!
//! - `<plugins>/.publishers.json`: for each plugin id, the public key of the first signed version seen. Written only by
//!   the main process (install, index refresh); read here by the worker. Kept when every version is removed (or one
//!   could be talked into removing a plugin and then install another publisher's).
//! - [`decide`]: the rule table of an install, shared by the worker's `plugin.inspect` (what the confirmation shows)
//!   and the main process's own check of the copy it is about to install.
//! - [`load_refusal`]: the rules a version copied in by hand must meet to be loaded (rules 2–5).
//!
//! Knows no plugin.

use std::collections::BTreeMap;
use std::path::Path;

use onedesk_formats::{Reason, Signing};

use crate::identity::{among, same};
use serde::{Deserialize, Serialize};

pub const FILE_NAME: &str = ".publishers.json";
/// Stage 2 (design §10.6): format 2 adds the prefixes, the publisher's latest card and the roots it had; a record's
/// `publicKey` is the publisher's root key (a key recorded in format 1 is that person's root since stage 2, 身-10).
pub const FORMAT: u64 = 2;

/// One plugin's publisher.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Record {
    pub public_key: String,
    pub fingerprint: String,
    /// The name the first signed package gave (shown only; judged by the key).
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub since: i64,
    #[serde(default)]
    pub first_version: String,
    /// The highest unsigned version installed when the record was made: versions up to it were there before the plugin
    /// was signed and stay usable (design §13). None: no unsigned version is loaded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unsigned_up_to: Option<String>,
    /// Stage 2 (身-14): roots this publisher had before (`rotated`: confirmed key change; `accepted`: taken on by hand).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub history: Vec<RootChange>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RootChange {
    pub root: String,
    pub root_key: String,
    pub until: i64,
    pub how: String,
}

/// Whether version `a` is newer than `b` (semantic versions; plain text order for anything else).
pub fn newer(a: &str, b: &str) -> bool {
    match (semver::Version::parse(a), semver::Version::parse(b)) {
        (Ok(x), Ok(y)) => x > y,
        _ => a > b,
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Publishers {
    pub format: u64,
    #[serde(default)]
    pub plugins: BTreeMap<String, Record>,
    /// Stage 2 (插-19): the first two parts of plugin ids, and whose they are.
    #[serde(default)]
    pub prefixes: BTreeMap<String, PrefixRecord>,
}

/// Stage 2 (插-19): a prefix's publisher (the first signed plugin under it).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PrefixRecord {
    pub root: String,
    pub root_key: String,
    #[serde(default)]
    pub since: i64,
    #[serde(default)]
    pub first_plugin: String,
}

/// The prefix of a plugin id: its first two parts (`org.onedesk.book` → `org.onedesk`); none with fewer than three.
pub fn prefix_of(id: &str) -> Option<String> {
    let parts: Vec<&str> = id.split('.').collect();
    (parts.len() >= 3).then(|| format!("{}.{}", parts[0], parts[1]))
}

/// `<plugins>/.publishers.json`; `None` when it is missing or cannot be read (the main process rebuilds it). Format 1
/// is read as format 2 without prefixes (the main process fills them in and writes format 2).
pub fn read(plugin_root: &Path) -> Option<Publishers> {
    let bytes = std::fs::read(plugin_root.join(FILE_NAME)).ok()?;
    let mut p = serde_json::from_slice::<Publishers>(&bytes).ok().filter(|p| p.format == 1 || p.format == FORMAT)?;
    if p.format == 1 {
        p.format = FORMAT;
        p.prefixes = prefixes_from(&p.plugins);
    }
    Some(p)
}

/// Prefixes as the records say them: a prefix whose plugins have one root; two roots: none (design §10.7).
pub fn prefixes_from(plugins: &BTreeMap<String, Record>) -> BTreeMap<String, PrefixRecord> {
    let mut by: BTreeMap<String, Vec<(&String, &Record)>> = BTreeMap::new();
    for (id, r) in plugins {
        if let Some(p) = prefix_of(id) {
            by.entry(p).or_default().push((id, r));
        }
    }
    let mut out = BTreeMap::new();
    for (prefix, rs) in by {
        let roots: std::collections::BTreeSet<&str> = rs.iter().map(|(_, r)| r.public_key.as_str()).collect();
        if roots.len() == 1 {
            let (id, r) = rs.iter().min_by_key(|(_, r)| r.since).expect("one");
            out.insert(prefix, PrefixRecord { root: r.fingerprint.clone(), root_key: r.public_key.clone(), since: r.since, first_plugin: id.to_string() });
        }
    }
    out
}

/// A signature's check as `plugins/.index` keeps it (version 2, design §4.8): `status` and, when valid, the key, its
/// fingerprint and the name; when invalid, the reason (and for `tooNew` what the reader needs).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StoredSigning {
    pub status: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub public_key: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fingerprint: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub format: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub known: Option<u64>,
    /// 7-0 §4.5 (D599): `tooNew` because of an algorithm this OneDesk does not know: its name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alg: Option<String>,
    /// Stage 2: a signature block's device, person and organisation (none: signed by a key directly, format 1).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by: Option<StoredBy>,
}

/// Stage 2: who signed a version, beyond its publisher (`StoredSigning.by`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StoredBy {
    pub person: String,
    pub person_key: String,
    #[serde(default)]
    pub person_name: String,
    pub device: String,
    #[serde(default)]
    pub device_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub org: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub member_id: Option<String>,
    pub at: i64,
    #[serde(default)]
    pub revoked_later: bool,
    /// D657: the algorithms that signed; whether something unknown here came with it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub algs: Vec<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub also_unknown: bool,
    /// D805: in an organisation's name, the locks the membership stands on.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub member_algs: Vec<String>,
}

impl From<&Signing> for StoredSigning {
    fn from(s: &Signing) -> Self {
        match s {
            Signing::Unsigned => StoredSigning { status: "unsigned".into(), ..Default::default() },
            Signing::Valid { public_key, fingerprint, name, by } => StoredSigning {
                status: "valid".into(),
                public_key: Some(public_key.clone()),
                fingerprint: Some(fingerprint.clone()),
                name: Some(name.clone()),
                by: by.as_ref().map(|b| StoredBy {
                    person: b.person.clone(),
                    person_key: b.person_key.clone(),
                    person_name: b.person_name.clone(),
                    device: b.device.clone(),
                    device_name: b.device_name.clone(),
                    org: b.org.clone(),
                    member_id: b.member_id.clone(),
                    at: b.at,
                    revoked_later: b.revoked_later,
                    algs: b.algs.clone(),
                    also_unknown: b.also_unknown,
                    member_algs: b.member_algs.clone(),
                }),
                ..Default::default()
            },
            Signing::Invalid { why } => {
                let (format, known) = match why {
                    Reason::TooNew { format, known, .. } => (Some(*format), Some(*known)),
                    _ => (None, None),
                };
                let alg = match why {
                    Reason::TooNewAlg(n) => Some(n.clone()),
                    _ => None,
                };
                StoredSigning { status: "invalid".into(), problem: Some(why.code().into()), format, known, alg, ..Default::default() }
            }
        }
    }
}

impl StoredSigning {
    pub fn to_signing(&self) -> Signing {
        match (self.status.as_str(), &self.public_key, &self.fingerprint) {
            ("unsigned", ..) => Signing::Unsigned,
            ("valid", Some(k), Some(f)) => Signing::Valid {
                public_key: k.clone(),
                fingerprint: f.clone(),
                name: self.name.clone().unwrap_or_default(),
                by: self.by.as_ref().map(|b| {
                    Box::new(onedesk_formats::seal::By {
                        person: b.person.clone(),
                        person_key: b.person_key.clone(),
                        person_name: b.person_name.clone(),
                        device: b.device.clone(),
                        device_name: b.device_name.clone(),
                        org: b.org.clone(),
                        member_id: b.member_id.clone(),
                        at: b.at,
                        revoked_later: b.revoked_later,
                        card: None,
                        org_card: None,
                        algs: b.algs.clone(),
                        also_unknown: b.also_unknown,
                        member_algs: b.member_algs.clone(),
                    })
                }),
            },
            _ if self.problem.as_deref() == Some("tooNew") && self.alg.is_some() => Signing::Invalid { why: Reason::TooNewAlg(self.alg.clone().unwrap_or_default()) },
            _ if self.problem.as_deref() == Some("tooNew") => {
                Signing::Invalid { why: Reason::TooNew { what: "signature", format: self.format.unwrap_or(0), known: self.known.unwrap_or(0) } }
            }
            _ => Signing::Invalid { why: Reason::BadSignature },
        }
    }
}

/// The signing of the package files in `dir` (design §4.2): every regular file, junk left out, links refused.
pub fn signing_of_folder(dir: &Path) -> Signing {
    match onedesk_formats::plugin::read_folder(dir, crate::util::MAX_PLUGIN_PACKAGE_BYTES) {
        Ok(files) => onedesk_formats::plugin::verify_files(&files),
        // A folder that cannot be read whole: what a signature would cover cannot be checked.
        Err(_) => Signing::Invalid { why: Reason::BadSignature },
    }
}

/// Where an install comes from (design §4.5).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    /// The user chose the file or folder (“Install a plugin…”).
    Local,
    /// Another plugin asked (`host.plugins.requestInstall`); `builtin`: that plugin comes with OneDesk (the market).
    Request { builtin: bool },
}

/// Why a package may not be installed or loaded: a reason code and its parameters.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal {
    pub reason: &'static str,
    pub params: Vec<(&'static str, String)>,
}

impl Refusal {
    fn of(reason: &'static str) -> Self {
        Refusal { reason, params: vec![] }
    }

    /// As the protocol says it (`invalid`, `reason` and its parameters).
    pub fn to_error(&self) -> onedesk_protocol::ProtocolError {
        let mut e = crate::util::invalid(self.reason);
        for (k, v) in &self.params {
            e.params.insert(k.to_string(), v.clone());
        }
        e
    }
}

fn invalid_signature(why: &Reason) -> Refusal {
    match why {
        Reason::TooNew { what, format, known } => Refusal {
            reason: "tooNew",
            params: vec![("what", what.to_string()), ("format", format.to_string()), ("known", known.to_string())],
        },
        Reason::TooNewAlg(name) => Refusal { reason: "tooNew", params: vec![("what", "alg".into()), ("name", name.clone())] },
        _ => Refusal::of("badSignature"),
    }
}

fn other_publisher(r: &Record) -> Refusal {
    Refusal { reason: "otherPublisher", params: vec![("name", r.name.clone()), ("fingerprint", r.fingerprint.clone())] }
}

/// What the rule table needs besides the signature (stage 2, design §10.6).
#[derive(Debug, Clone, Default)]
pub struct Checks<'a> {
    /// The id is one of a plugin that comes with OneDesk.
    pub builtin_id: bool,
    pub record: Option<&'a Record>,
    /// The publisher the id's prefix belongs to: (root fingerprint, name) (插-19).
    pub prefix_owner: Option<(String, String)>,
    /// A version of this plugin without a signature is installed.
    pub unsigned_installed: bool,
    /// The root the user agreed to take on (a confirmed key change, or one checked by hand).
    pub accept_root: Option<&'a str>,
    /// The roots that are this device's person's (theirs, before and now): changes among them are no change.
    pub mine: &'a [String],
}

/// The publisher's root of a valid signing, and the roots it says it was before (from the card it carries).
fn roots_of(signing: &Signing) -> Option<(String, Vec<String>)> {
    let Signing::Valid { fingerprint, by, .. } = signing else { return None };
    let before = by
        .as_ref()
        .and_then(|b| if b.org.is_some() { b.org_card.as_ref() } else { b.card.as_ref() })
        .and_then(|c| onedesk_formats::card2::Person::open(c).ok())
        .map(|p| p.previous_roots())
        .unwrap_or_default();
    Some((fingerprint.clone(), before))
}

fn prefix_owner_refusal(owner: &(String, String), prefix: Option<String>) -> Refusal {
    Refusal { reason: "prefixOwner", params: vec![("prefix", prefix.unwrap_or_default()), ("name", owner.1.clone()), ("fingerprint", owner.0.clone())] }
}

/// The rule table of an install (stage 1 §4.5, stage 2 §10.6), first match wins. `Ok` is how the package stands to
/// the recorded publisher: `same`, `first`, `firstSigned`, `unsigned`, and (with `accept_root`) `rotated`, `accepted`.
/// A key change not agreed to yet is refused as `rotated` (the confirmation asks), another root as `otherPublisher`.
pub fn decide(signing: &Signing, source: Source, c: &Checks, id: &str) -> Result<&'static str, Refusal> {
    if c.builtin_id {
        return Err(Refusal::of("builtinPlugin"));
    }
    if let Signing::Invalid { why } = signing {
        return Err(invalid_signature(why));
    }
    let roots = roots_of(signing);
    // 3: the prefix's publisher (插-19) — for a plugin with no publisher of its own yet (one on record already decides,
    // with its own reasons: `signedBefore`, `otherPublisher`, `rotated`).
    if let (Some(owner), None) = (&c.prefix_owner, c.record) {
        let ok = match &roots {
            Some((root, before)) => same(root, &owner.0) || among(before, &owner.0) || (among(c.mine, root) && among(c.mine, &owner.0)),
            None => false,
        };
        if !ok {
            return Err(prefix_owner_refusal(owner, prefix_of(id)));
        }
    }
    match (c.record, &roots) {
        (Some(_), None) => Err(Refusal::of("signedBefore")),
        (Some(r), Some((root, before))) if !same(root, &r.fingerprint) => {
            if among(c.mine, root) && among(c.mine, &r.fingerprint) {
                return Ok("same");
            }
            let rotated = among(before, &r.fingerprint);
            match (rotated, c.accept_root.is_some_and(|a| same(a, root))) {
                (true, true) => Ok("rotated"),
                (true, false) => Err(Refusal { reason: "rotated", params: vec![("name", r.name.clone()), ("fingerprint", r.fingerprint.clone())] }),
                (false, true) => Ok("accepted"),
                (false, false) => {
                    let mut o = other_publisher(r);
                    o.params.push(("canAccept", "true".into()));
                    Err(o)
                }
            }
        }
        (Some(_), _) => Ok("same"),
        (None, Some(_)) => Ok(if c.unsigned_installed { "firstSigned" } else { "first" }),
        (None, None) => match source {
            Source::Request { builtin: false } => Err(Refusal::of("unsignedRequest")),
            _ => Ok("unsigned"),
        },
    }
}

/// Whether a version found in the plugins folder may be loaded (rules 2, 3, 4, 6; there is no source to speak of, and
/// a key change is agreed to only in the install confirmation). An unsigned version up to `unsigned_up_to` was there
/// before the plugin was signed and stays usable (stage 1 §13); so does one under a prefix that got a publisher later.
pub fn load_refusal(version: &str, signing: &Signing, record: Option<&Record>) -> Option<Refusal> {
    if let Signing::Invalid { why } = signing {
        return Some(invalid_signature(why));
    }
    let r = record?;
    match signing {
        Signing::Valid { fingerprint, .. } if !same(fingerprint, &r.fingerprint) && !r.history.iter().any(|h| same(&h.root, fingerprint)) => {
            let rotated = roots_of(signing).is_some_and(|(_, before)| among(&before, &r.fingerprint));
            Some(if rotated { Refusal { reason: "rotated", params: vec![("name", r.name.clone()), ("fingerprint", r.fingerprint.clone())] } } else { other_publisher(r) })
        }
        Signing::Unsigned => {
            let from_before = r.unsigned_up_to.as_deref().is_some_and(|up| !newer(version, up));
            (!from_before).then(|| Refusal::of("signedBefore"))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A signing whose root fingerprint is `k` (format 1: the root signed directly).
    fn valid(k: &str) -> Signing {
        Signing::Valid { public_key: format!("key-{k}"), fingerprint: k.into(), name: "n".into(), by: None }
    }

    fn rec(k: &str) -> Record {
        Record { public_key: format!("key-{k}"), fingerprint: k.into(), name: "Zhang".into(), since: 1, first_version: "0.2.0".into(), unsigned_up_to: Some("0.1.0".into()), history: vec![] }
    }

    fn checks(record: Option<&Record>) -> Checks<'_> {
        Checks { record, ..Default::default() }
    }

    #[test]
    fn the_rule_table_in_order() {
        let bad = Signing::Invalid { why: Reason::BadSignature };
        let local = Source::Local;
        let r = rec("k");
        assert_eq!(decide(&valid("k"), local, &Checks { builtin_id: true, ..Default::default() }, "a.b.c").unwrap_err().reason, "builtinPlugin");
        assert_eq!(decide(&bad, local, &checks(Some(&r)), "a.b.c").unwrap_err().reason, "badSignature");
        let new = Signing::Invalid { why: Reason::TooNew { what: "signature", format: 3, known: 2 } };
        assert_eq!(decide(&new, local, &checks(None), "a.b.c").unwrap_err().params[0], ("what", "signature".to_string()));
        assert_eq!(decide(&Signing::Unsigned, local, &checks(Some(&r)), "a.b.c").unwrap_err().reason, "signedBefore");
        let other = decide(&valid("k2"), local, &checks(Some(&r)), "a.b.c").unwrap_err();
        assert_eq!((other.reason, other.params.clone()), ("otherPublisher", vec![("name", "Zhang".to_string()), ("fingerprint", "k".to_string()), ("canAccept", "true".to_string())]));
        // Taken on by hand once the user checked (身-14, third row).
        assert_eq!(decide(&valid("k2"), local, &Checks { record: Some(&r), accept_root: Some("k2"), ..Default::default() }, "a.b.c"), Ok("accepted"));
        // Two roots that are both this person's: no change.
        let mine = vec!["k".to_string(), "k2".to_string()];
        assert_eq!(decide(&valid("k2"), local, &Checks { record: Some(&r), mine: &mine, ..Default::default() }, "a.b.c"), Ok("same"));
        assert_eq!(decide(&valid("k"), local, &checks(Some(&r)), "a.b.c"), Ok("same"));
        assert_eq!(decide(&valid("k"), local, &checks(None), "a.b.c"), Ok("first"));
        assert_eq!(decide(&valid("k"), Source::Request { builtin: false }, &Checks { unsigned_installed: true, ..Default::default() }, "a.b.c"), Ok("firstSigned"));
        assert_eq!(decide(&Signing::Unsigned, Source::Request { builtin: false }, &checks(None), "a.b.c").unwrap_err().reason, "unsignedRequest");
        assert_eq!(decide(&Signing::Unsigned, Source::Request { builtin: true }, &checks(None), "a.b.c"), Ok("unsigned"));
        assert_eq!(decide(&Signing::Unsigned, local, &checks(None), "a.b.c"), Ok("unsigned"));
        // The prefix's publisher (插-19): another root, or no signature, is refused.
        let owned = Checks { prefix_owner: Some(("off".into(), "OneDesk".into())), ..Default::default() };
        let e = decide(&valid("k"), local, &owned, "org.onedesk.fake").unwrap_err();
        assert_eq!((e.reason, e.params[0].clone()), ("prefixOwner", ("prefix", "org.onedesk".to_string())));
        assert_eq!(decide(&Signing::Unsigned, local, &owned, "org.onedesk.fake").unwrap_err().reason, "prefixOwner");
        assert_eq!(decide(&valid("off"), local, &owned, "org.onedesk.fake"), Ok("first"));
    }

    #[test]
    fn a_key_change_is_asked_about_once() {
        use onedesk_formats::card2::{self, CardBody};
        use onedesk_formats::doc::Doc;
        use onedesk_formats::identity::{Rotation, ROTATE};
        use onedesk_formats::keys::Signer as _;
        let (old, new) = (crate::person::SeedSigner::new([1; 32], "o"), crate::person::SeedSigner::new([2; 32], "n"));
        let rot = Rotation { old: old.fingerprint(), old_key: old.public_key(), new: new.fingerprint(), new_key: new.public_key(), at: 1, reason: "suspected".into() };
        let body = CardBody { kind: "person".into(), name: "Zhang".into(), org: String::new(), root_key: String::new(), fingerprint: String::new(), serial: 1, updated_at: 1, devices: vec![], revoked: vec![], previous: vec![Doc::make(&rot, ROTATE, &old).unwrap()], member_of: vec![], ..Default::default() };
        let card = card2::make(&new, &body).unwrap();
        let by = onedesk_formats::seal::By {
            person: new.fingerprint(),
            person_key: new.public_key(),
            person_name: "Zhang".into(),
            device: "D".into(),
            device_name: "Mac".into(),
            org: None,
            member_id: None,
            at: 1,
            revoked_later: false,
            card: Some(card),
            org_card: None,
            algs: vec![],
            also_unknown: false,
            member_algs: vec![],
        };
        let s = Signing::Valid { public_key: new.public_key(), fingerprint: new.fingerprint(), name: "Zhang".into(), by: Some(Box::new(by)) };
        let r = rec(&old.fingerprint());
        assert_eq!(decide(&s, Source::Local, &checks(Some(&r)), "a.b.c").unwrap_err().reason, "rotated");
        let fp = new.fingerprint();
        assert_eq!(decide(&s, Source::Local, &Checks { record: Some(&r), accept_root: Some(&fp), ..Default::default() }, "a.b.c"), Ok("rotated"));
        assert_eq!(load_refusal("0.3.0", &s, Some(&r)).unwrap().reason, "rotated");
        let mut moved = r.clone();
        moved.history.push(RootChange { root: fp.clone(), root_key: String::new(), until: 0, how: "rotated".into() });
        assert_eq!(load_refusal("0.3.0", &s, Some(&moved)), None);
    }

    #[test]
    fn what_is_loaded() {
        assert_eq!(load_refusal("0.3.0", &valid("k2"), Some(&rec("k"))).unwrap().reason, "otherPublisher");
        assert_eq!(load_refusal("0.3.0", &Signing::Unsigned, Some(&rec("k"))).unwrap().reason, "signedBefore");
        assert_eq!(load_refusal("0.1.0", &Signing::Unsigned, Some(&rec("k"))), None, "from before it was signed");
        let none_before = Record { unsigned_up_to: None, ..rec("k") };
        assert_eq!(load_refusal("0.1.0", &Signing::Unsigned, Some(&none_before)).unwrap().reason, "signedBefore");
        assert_eq!(load_refusal("0.3.0", &valid("k"), Some(&rec("k"))), None);
        assert_eq!(load_refusal("0.3.0", &Signing::Unsigned, None), None);
        assert_eq!(load_refusal("0.3.0", &Signing::Invalid { why: Reason::BadSignature }, None).unwrap().reason, "badSignature");
    }
}
