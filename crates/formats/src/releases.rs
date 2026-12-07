//! The release list `releases.json` (stage 3 §6, 插-27, 插-31 to 插-34): what a publisher offers in one place that holds
//! files — packages (a reader gets a read-only copy or, `starter`, one of their own), plugin packages, and the app's
//! latest version — plus what was withdrawn and why. Format 1.
//!
//! `{ format: 1, signed: "<the list as JSON text>", seal: <signature block format 2> }`: the signature covers the text's
//! own bytes (`onedesk-releases/1\n<SHA-256 of signed>`), so nothing has to be written again byte for byte (D505).
//! Unknown keys inside `signed` are ignored and so are items of a type this reader does not know (R3).
//!
//! What the reader checks beyond the signature — the publisher it subscribed to (L4), the serial against replays (L5),
//! each file's size and SHA-256 (L6), the package's own signer (L7) — needs what the reader keeps; it is done there.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::error::{FormatError, Reason};
use crate::keys::sha256_hex;
use crate::seal::{self, Known, Sealer};
use crate::sigfile::Signing;

pub const RELEASES_FORMAT: u64 = 1;
pub const DOMAIN: &str = "onedesk-releases/1";
/// The file's name in the place it describes.
pub const FILE: &str = "releases.json";
pub const MAX_BYTES: usize = 2 * 1024 * 1024;
pub const MAX_ITEMS: usize = 1000;
/// The longest `changed` of a package item ("what changed in this edition").
pub const MAX_CHANGED: usize = 4000;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Publisher {
    /// Shown only; who it is is `root`.
    pub name: String,
    /// The root fingerprint of the person or organisation the list is signed in the name of.
    pub root: String,
}

/// A plugin a package needs (书-18): this version or a newer one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Requirement {
    pub id: String,
    pub version: String,
    /// The plugin's publisher's root fingerprint; absent for an unsigned plugin.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub root: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PackageItem {
    pub file: String,
    pub bytes: u64,
    pub sha256: String,
    pub root: String,
    pub title: String,
    pub edition: u32,
    pub printing: u32,
    pub variant: String,
    #[serde(default)]
    pub published_at: i64,
    #[serde(default)]
    pub requires: Vec<Requirement>,
    /// What changed in this edition (书-23).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub changed: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Dependency {
    pub id: String,
    pub version: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginItem {
    pub file: String,
    pub bytes: u64,
    pub sha256: String,
    pub id: String,
    pub version: String,
    /// The plugin's name by language tag, as its locales give it.
    #[serde(default)]
    pub name: BTreeMap<String, String>,
    #[serde(default)]
    pub depends: Vec<Dependency>,
    /// The permission ids it asks for.
    #[serde(default)]
    pub permissions: Vec<String>,
    /// It runs programs on the computer (插-17).
    #[serde(default)]
    pub programs: bool,
}

/// 7-5 §8.2 (D660): the release place's algorithm status table (`algorithms.json`, signed by the list's publisher).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AlgorithmsItem {
    pub file: String,
    pub bytes: u64,
    pub sha256: String,
}

/// Stage 6.5 §6.4 (D697): a call put into the place — a letter to anyone with a `letter.call`, signed in the list's
/// publisher's name. `call` is the letter's, copied by the kernel, without `ballotKey`: a reader can match before it
/// fetches.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LetterItem {
    pub file: String,
    pub bytes: u64,
    pub sha256: String,
    /// `letter.id`.
    pub id: String,
    #[serde(default)]
    pub subject: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub due: Option<String>,
    #[serde(default)]
    pub published_at: i64,
    #[serde(default)]
    pub call: serde_json::Value,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppItem {
    pub version: String,
    pub platform: String,
    #[serde(rename = "minOS", default)]
    pub min_os: String,
    /// Where to download it (stage 3 §0.3: shown, not fetched).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum Item {
    /// The reader gets a read-only copy.
    Copy(PackageItem),
    /// The reader gets one of their own, to change (书-24).
    Starter(PackageItem),
    Plugin(PluginItem),
    App(AppItem),
    Algorithms(AlgorithmsItem),
    /// Stage 6.5 (D697): a call.
    Letter(LetterItem),
    /// A type this reader does not know: skipped.
    #[serde(other)]
    Unknown,
}

impl Item {
    /// The file it names, if any.
    pub fn file(&self) -> Option<&str> {
        match self {
            Item::Copy(p) | Item::Starter(p) => Some(&p.file),
            Item::Plugin(p) => Some(&p.file),
            Item::Algorithms(a) => Some(&a.file),
            Item::Letter(l) => Some(&l.file),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Withdrawn {
    pub file: String,
    #[serde(default)]
    pub reason: String,
    #[serde(default)]
    pub at: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReleaseList {
    pub title: String,
    #[serde(default)]
    pub description: String,
    pub publisher: Publisher,
    /// Only ever grows: a reader refuses a list with a smaller one than it has seen (插-31).
    pub serial: u64,
    #[serde(default)]
    pub updated_at: i64,
    #[serde(default)]
    pub items: Vec<Item>,
    #[serde(default)]
    pub withdrawn: Vec<Withdrawn>,
}

impl ReleaseList {
    /// Whether `file` was withdrawn, and why.
    pub fn withdrawn(&self, file: &str) -> Option<&Withdrawn> {
        self.withdrawn.iter().find(|w| w.file == file)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct ReleasesFile {
    format: u64,
    signed: String,
    seal: serde_json::Value,
}

/// The bytes the signature block covers.
pub fn message(signed: &str) -> Vec<u8> {
    format!("{DOMAIN}\n{}", sha256_hex(signed.as_bytes())).into_bytes()
}

/// A file name a list may name: a plain name in the same place (no folders), visible characters only.
pub fn file_name_ok(name: &str) -> bool {
    !name.is_empty()
        && name.chars().count() <= 200
        && !name.starts_with('.')
        && !name.contains(['/', '\\', ':'])
        && !name.chars().any(|c| c.is_control())
        && name != FILE
}

fn check(list: &ReleaseList) -> Result<(), FormatError> {
    if list.items.len() > MAX_ITEMS {
        return Err(FormatError::new(Reason::TooBig));
    }
    if list.publisher.root.trim().is_empty() {
        return Err(FormatError::new(Reason::Schema("publisher")));
    }
    let mut seen = std::collections::HashSet::new();
    for item in &list.items {
        let ext = match item {
            Item::Copy(p) | Item::Starter(p) => {
                if p.changed.as_ref().is_some_and(|n| n.chars().count() > MAX_CHANGED) {
                    return Err(FormatError::new(Reason::Schema("changed")));
                }
                ".odpack"
            }
            Item::Plugin(_) => ".odplugin",
            Item::Algorithms(_) => ".json",
            Item::Letter(l) => {
                if l.subject.chars().count() > crate::call::MAX_TEXT || l.call.to_string().len() > 64 * 1024 {
                    return Err(FormatError::new(Reason::Schema("call")));
                }
                ".odletter"
            }
            _ => continue,
        };
        let f = item.file().unwrap_or_default();
        if !file_name_ok(f) || !f.to_lowercase().ends_with(ext) {
            return Err(FormatError::with(Reason::UnsafePath, f.to_string()));
        }
        if !seen.insert(f.to_lowercase()) {
            return Err(FormatError::with(Reason::Duplicate, f.to_string()));
        }
    }
    for w in &list.withdrawn {
        if !file_name_ok(&w.file) {
            return Err(FormatError::with(Reason::UnsafePath, w.file.clone()));
        }
    }
    Ok(())
}

/// `releases.json` for `list`, signed by `sealer` (in its organisation's name when it carries a membership). The list's
/// `publisher.root` must be whose name it is signed in.
pub fn write(sealer: &dyn Sealer, list: &ReleaseList) -> Result<Vec<u8>, FormatError> {
    check(list)?;
    let signed = serde_json::to_string(list).map_err(|e| FormatError::with(Reason::BadJson, e.to_string()))?;
    let block = seal::make_block(sealer, &message(&signed), true)?;
    if !crate::identity::same(&block.as_root, &list.publisher.root) {
        return Err(FormatError::with(Reason::BadSignature, "publisher"));
    }
    let file = ReleasesFile { format: RELEASES_FORMAT, signed, seal: serde_json::to_value(&block).map_err(|e| FormatError::with(Reason::BadJson, e.to_string()))? };
    let out = serde_json::to_vec_pretty(&file).map_err(|e| FormatError::with(Reason::BadJson, e.to_string()))?;
    if out.len() > MAX_BYTES {
        return Err(FormatError::new(Reason::TooBig));
    }
    Ok(out)
}

/// A list read and checked (L1–L3): its content and who signed it (`Signing::Valid`, whose fingerprint is
/// `publisher.root`).
#[derive(Debug, Clone)]
pub struct Read {
    pub list: ReleaseList,
    pub signing: Signing,
}

/// Reads `releases.json` (L1–L3). `known` gives the cards the reader keeps (revoked devices, V6).
pub fn read(bytes: &[u8], known: Known) -> Result<Read, FormatError> {
    if bytes.len() > MAX_BYTES {
        return Err(FormatError::new(Reason::TooBig));
    }
    let raw: serde_json::Value = serde_json::from_slice(bytes).map_err(|e| FormatError::with(Reason::BadJson, e.to_string()))?;
    let format = raw.get("format").and_then(serde_json::Value::as_u64).ok_or(FormatError::new(Reason::Schema("format")))?;
    if format > RELEASES_FORMAT {
        return Err(FormatError::new(Reason::TooNew { what: "releases", format, known: RELEASES_FORMAT }));
    }
    let file: ReleasesFile = serde_json::from_value(raw).map_err(|e| FormatError::with(Reason::Schema("releases"), e.to_string()))?;
    let list: ReleaseList = serde_json::from_str(&file.signed).map_err(|e| FormatError::with(Reason::Schema("signed"), e.to_string()))?;
    check(&list)?;
    let signing = seal::verify_with(&file.seal, &message(&file.signed), "publish", known);
    match &signing {
        Signing::Valid { fingerprint, .. } if crate::identity::same(fingerprint, &list.publisher.root) => Ok(Read { list, signing }),
        Signing::Valid { .. } => Err(FormatError::with(Reason::BadSignature, "publisher")),
        Signing::Invalid { why } => Err(FormatError::new(why.clone())),
        Signing::Unsigned => Err(FormatError::new(Reason::BadSignature)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::card2::tests as ct;
    use crate::keys::test_key::TestSigner;
    use crate::seal::tests::sealer;

    fn none(_: &str) -> Option<crate::card2::Person> {
        None
    }

    fn list(root: &str) -> ReleaseList {
        ReleaseList {
            title: "Mine".into(),
            description: String::new(),
            publisher: Publisher { name: "Zhang".into(), root: root.into() },
            serial: 3,
            updated_at: 1,
            items: vec![
                Item::Copy(PackageItem { file: "手册-2.1-student.odpack".into(), bytes: 10, sha256: "ab".into(), root: "r1".into(), title: "手册".into(), edition: 2, printing: 1, variant: "student".into(), published_at: 0, requires: vec![Requirement { id: "org.x.a".into(), version: "0.1.0".into(), root: None }], changed: Some("改了第 3 章".into()) }),
                Item::Plugin(PluginItem { file: "org.x.a-0.1.0.odplugin".into(), bytes: 5, sha256: "cd".into(), id: "org.x.a".into(), version: "0.1.0".into(), name: BTreeMap::new(), depends: vec![], permissions: vec!["files".into()], programs: false }),
                Item::App(AppItem { version: "1.2.0".into(), platform: "macos".into(), min_os: "11.3".into(), page: Some("https://example.org/".into()) }),
            ],
            withdrawn: vec![Withdrawn { file: "手册-2.0-student.odpack".into(), reason: "错了".into(), at: 2 }],
        }
    }

    fn root() -> String {
        ct::fp(&TestSigner::new(1))
    }

    #[test]
    fn written_and_read_back() {
        let s = sealer(1, 2, 100);
        let bytes = write(&s, &list(&root())).unwrap();
        let r = read(&bytes, &none).unwrap();
        assert_eq!(r.list, list(&root()));
        assert!(matches!(r.signing, Signing::Valid { .. }));
        assert_eq!(r.list.withdrawn("手册-2.0-student.odpack").map(|w| w.reason.as_str()), Some("错了"));
    }

    #[test]
    fn one_byte_changed_or_another_publisher_is_refused() {
        let s = sealer(1, 2, 100);
        let bytes = write(&s, &list(&root())).unwrap();
        let mut v: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        let text = v["signed"].as_str().unwrap().replace("\"serial\":3", "\"serial\":4");
        v["signed"] = serde_json::json!(text);
        assert_eq!(read(&serde_json::to_vec(&v).unwrap(), &none).unwrap_err().reason, Reason::BadSignature);
        // A list saying it is someone else's: refused when written, and when read.
        assert_eq!(write(&s, &list("SOMEONE ELSE")).unwrap_err().reason, Reason::BadSignature);
        let mut w: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        let mut l = list(&root());
        l.publisher.root = ct::fp(&TestSigner::new(9));
        w["signed"] = serde_json::json!(serde_json::to_string(&l).unwrap());
        assert_eq!(read(&serde_json::to_vec(&w).unwrap(), &none).unwrap_err().reason, Reason::BadSignature);
    }

    #[test]
    fn newer_formats_unknown_items_and_unknown_keys() {
        let s = sealer(1, 2, 100);
        let bytes = write(&s, &list(&root())).unwrap();
        let mut v: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        v["format"] = serde_json::json!(2);
        assert!(matches!(read(&serde_json::to_vec(&v).unwrap(), &none).unwrap_err().reason, Reason::TooNew { what: "releases", .. }));
        // Written by a later OneDesk: an item type and a key this one does not know (both inside the signature).
        let mut l = serde_json::to_value(list(&root())).unwrap();
        l["items"].as_array_mut().unwrap().push(serde_json::json!({ "type": "font", "file": "x.otf" }));
        l["later"] = serde_json::json!(true);
        let text = serde_json::to_string(&l).unwrap();
        let block = seal::make_block(&s, &message(&text), true).unwrap();
        let f = serde_json::json!({ "format": 1, "signed": text, "seal": block, "also": 1 });
        let r = read(&serde_json::to_vec(&f).unwrap(), &none).unwrap();
        assert_eq!(r.list.items.last(), Some(&Item::Unknown));
    }

    #[test]
    fn file_names_stay_in_their_place() {
        let s = sealer(1, 2, 100);
        for bad in ["../x.odpack", "a/b.odpack", ".hidden.odpack", "releases.json", "x.odplugin", ""] {
            let mut l = list(&root());
            if let Item::Copy(p) = &mut l.items[0] {
                p.file = bad.into();
            }
            assert!(write(&s, &l).is_err(), "{bad}");
        }
        let mut l = list(&root());
        l.items.push(l.items[0].clone());
        assert_eq!(write(&s, &l).unwrap_err().reason, Reason::Duplicate);
    }

    #[test]
    fn the_publisher_root_in_lower_case_or_with_more_spaces_is_still_the_signer() {
        // D642.
        let s = sealer(1, 2, 100);
        let l = list(&ct::loose(&root()));
        let r = read(&write(&s, &l).unwrap(), &none).unwrap();
        assert_eq!(r.list, l);
    }
}
