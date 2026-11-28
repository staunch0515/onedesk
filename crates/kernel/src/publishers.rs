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
use serde::{Deserialize, Serialize};

pub const FILE_NAME: &str = ".publishers.json";
pub const FORMAT: u64 = 1;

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
}

/// `<plugins>/.publishers.json`; `None` when it is missing or cannot be read (the main process rebuilds it).
pub fn read(plugin_root: &Path) -> Option<Publishers> {
    let bytes = std::fs::read(plugin_root.join(FILE_NAME)).ok()?;
    serde_json::from_slice::<Publishers>(&bytes).ok().filter(|p| p.format == FORMAT)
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
}

impl From<&Signing> for StoredSigning {
    fn from(s: &Signing) -> Self {
        match s {
            Signing::Unsigned => StoredSigning { status: "unsigned".into(), ..Default::default() },
            Signing::Valid { public_key, fingerprint, name } => StoredSigning {
                status: "valid".into(),
                public_key: Some(public_key.clone()),
                fingerprint: Some(fingerprint.clone()),
                name: Some(name.clone()),
                ..Default::default()
            },
            Signing::Invalid { why } => {
                let (format, known) = match why {
                    Reason::TooNew { format, known, .. } => (Some(*format), Some(*known)),
                    _ => (None, None),
                };
                StoredSigning { status: "invalid".into(), problem: Some(why.code().into()), format, known, ..Default::default() }
            }
        }
    }
}

impl StoredSigning {
    pub fn to_signing(&self) -> Signing {
        match (self.status.as_str(), &self.public_key, &self.fingerprint) {
            ("unsigned", ..) => Signing::Unsigned,
            ("valid", Some(k), Some(f)) => Signing::Valid { public_key: k.clone(), fingerprint: f.clone(), name: self.name.clone().unwrap_or_default() },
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
        _ => Refusal::of("badSignature"),
    }
}

fn other_publisher(r: &Record) -> Refusal {
    Refusal { reason: "otherPublisher", params: vec![("name", r.name.clone()), ("fingerprint", r.fingerprint.clone())] }
}

/// The rule table of an install (design §4.5), first match wins. `Ok` is how the package stands to the recorded
/// publisher: `same`, `first`, `firstSigned`, `unsigned`. `builtin_id`: the id is one of a plugin that comes with
/// OneDesk; `unsigned_installed`: a version of this plugin without a signature is installed.
pub fn decide(builtin_id: bool, signing: &Signing, record: Option<&Record>, source: Source, unsigned_installed: bool) -> Result<&'static str, Refusal> {
    if builtin_id {
        return Err(Refusal::of("builtinPlugin"));
    }
    if let Signing::Invalid { why } = signing {
        return Err(invalid_signature(why));
    }
    match (record, signing) {
        (Some(_), Signing::Unsigned) => Err(Refusal::of("signedBefore")),
        (Some(r), Signing::Valid { public_key, .. }) if *public_key != r.public_key => Err(other_publisher(r)),
        (Some(_), _) => Ok("same"),
        (None, Signing::Valid { .. }) => Ok(if unsigned_installed { "firstSigned" } else { "first" }),
        (None, _) => match source {
            Source::Request { builtin: false } => Err(Refusal::of("unsignedRequest")),
            _ => Ok("unsigned"),
        },
    }
}

/// Whether a version found in the plugins folder may be loaded (rules 2–5; there is no source to speak of). An unsigned
/// version up to `unsigned_up_to` was there before the plugin was signed and stays usable (design §13).
pub fn load_refusal(version: &str, signing: &Signing, record: Option<&Record>) -> Option<Refusal> {
    if let Signing::Invalid { why } = signing {
        return Some(invalid_signature(why));
    }
    let r = record?;
    match signing {
        Signing::Valid { public_key, .. } if *public_key != r.public_key => Some(other_publisher(r)),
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

    fn valid(k: &str) -> Signing {
        Signing::Valid { public_key: k.into(), fingerprint: "F".into(), name: "n".into() }
    }

    fn rec(k: &str) -> Record {
        Record { public_key: k.into(), fingerprint: "FP".into(), name: "Zhang".into(), since: 1, first_version: "0.2.0".into(), unsigned_up_to: Some("0.1.0".into()) }
    }

    #[test]
    fn the_rule_table_in_order() {
        let bad = Signing::Invalid { why: Reason::BadSignature };
        let local = Source::Local;
        assert_eq!(decide(true, &valid("k"), None, local, false).unwrap_err().reason, "builtinPlugin");
        assert_eq!(decide(false, &bad, Some(&rec("k")), local, false).unwrap_err().reason, "badSignature");
        let new = Signing::Invalid { why: Reason::TooNew { what: "signature", format: 2, known: 1 } };
        assert_eq!(decide(false, &new, None, local, false).unwrap_err().params[0], ("what", "signature".to_string()));
        assert_eq!(decide(false, &Signing::Unsigned, Some(&rec("k")), local, false).unwrap_err().reason, "signedBefore");
        let other = decide(false, &valid("k2"), Some(&rec("k")), local, false).unwrap_err();
        assert_eq!((other.reason, other.params.clone()), ("otherPublisher", vec![("name", "Zhang".to_string()), ("fingerprint", "FP".to_string())]));
        assert_eq!(decide(false, &valid("k"), Some(&rec("k")), local, false), Ok("same"));
        assert_eq!(decide(false, &valid("k"), None, local, false), Ok("first"));
        assert_eq!(decide(false, &valid("k"), None, Source::Request { builtin: false }, true), Ok("firstSigned"));
        assert_eq!(decide(false, &Signing::Unsigned, None, Source::Request { builtin: false }, false).unwrap_err().reason, "unsignedRequest");
        assert_eq!(decide(false, &Signing::Unsigned, None, Source::Request { builtin: true }, false), Ok("unsigned"));
        assert_eq!(decide(false, &Signing::Unsigned, None, local, false), Ok("unsigned"));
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
