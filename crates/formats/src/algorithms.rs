//! The algorithm status table `algorithms.json` (7-0 §9, 7-5 §8, spec §28.4, D660): for each lock (signature, sealed
//! box, digest, content cipher) whether it is in use, only verified, or retired from a day on. Format 1.
//!
//! `{ format: 1, signed: "<the table as JSON text>", seal: <signature block format 2, purpose publish> }`, signed over
//! `onedesk-algorithms/1\n<SHA-256 of signed>` like the release list (D505). Three tables count: the one that comes
//! with the program ([`builtin`], unsigned: it is part of the program), the one the release place publishes (an item
//! `algorithms` of its release list) and the user's own tightening. The table in force is the strictest of them item by
//! item ([`strictest`]); a table that loosens anything is not taken without the user accepting it here ([`looser`]).

use serde::{Deserialize, Serialize};

use crate::error::{FormatError, Reason};
use crate::keys::sha256_hex;
use crate::seal::{self, Known, Sealer};
use crate::sigfile::Signing;

pub const ALGORITHMS_FORMAT: u64 = 1;
pub const DOMAIN: &str = "onedesk-algorithms/1";
/// The file's name in a release place.
pub const FILE: &str = "algorithms.json";
pub const MAX_BYTES: usize = 256 * 1024;
pub const MAX_ITEMS: usize = 200;

/// What a lock is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Kind {
    Sign,
    Box,
    Hash,
    Content,
    /// Stage 6.5 (D703): the stamp on a ballot (blind signatures) — never a signature of a person or a device.
    Ballot,
    #[serde(other)]
    Other,
}

/// Each stricter than the one before.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Status {
    InUse,
    VerifyOnly,
    Retired,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Entry {
    pub name: String,
    pub kind: Kind,
    pub status: Status,
    /// Milliseconds: since when it has this status (for `retired`, the day from which it no longer counts).
    #[serde(default)]
    pub since: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Table {
    #[serde(default)]
    pub issued: i64,
    #[serde(default)]
    pub items: Vec<Entry>,
}

impl Table {
    pub fn get(&self, name: &str) -> Option<&Entry> {
        self.items.iter().find(|e| e.name == name)
    }
    /// A lock's status at `at` (milliseconds): a later status whose day has not come yet does not count. A lock the
    /// table does not name: `None`.
    pub fn status_at(&self, name: &str, at: i64) -> Option<Status> {
        let e = self.get(name)?;
        // A day still to come: until then, in use as before.
        Some(if e.since <= at { e.status } else { Status::InUse })
    }
    /// When `name` is retired from, if it is.
    pub fn retired_from(&self, name: &str) -> Option<i64> {
        self.get(name).filter(|e| e.status == Status::Retired).map(|e| e.since)
    }
    /// The locks of `kind` in use at `at`, in the table's order.
    pub fn in_use(&self, kind: Kind, at: i64) -> Vec<&str> {
        self.items.iter().filter(|e| e.kind == kind && self.status_at(&e.name, at) == Some(Status::InUse)).map(|e| e.name.as_str()).collect()
    }
}

/// The table that comes with the program, all in use. D860: the hybrid envelope suite is in use from stage 8-0; the
/// suites of one kind are listed oldest first (D862).
pub fn builtin() -> Table {
    let e = |name: &str, kind| Entry { name: name.into(), kind, status: Status::InUse, since: 0 };
    Table {
        issued: 0,
        items: vec![e("ed25519", Kind::Sign), e(crate::envelope::SUITE, Kind::Box), e(crate::envelope::XWING, Kind::Box), e("sha256", Kind::Hash), e("xchacha20poly1305", Kind::Content), e(crate::ballot::ALG, Kind::Ballot)],
    }
}

/// Whether `a` is at least as strict as `b` for one lock.
fn stricter_or_same(a: &Entry, b: &Entry) -> bool {
    match (a.status, b.status) {
        (x, y) if x != y => x > y,
        (Status::InUse, _) => true,
        // Both only verified or both retired: the earlier day is the stricter.
        _ => a.since <= b.since,
    }
}

/// The strictest of `tables`, item by item (7-5 §8.2). An item only some name is taken from those.
pub fn strictest(tables: &[&Table]) -> Table {
    let mut out = Table::default();
    for t in tables {
        out.issued = out.issued.max(t.issued);
        for e in &t.items {
            match out.items.iter_mut().find(|o| o.name == e.name) {
                Some(o) if stricter_or_same(o, e) => {}
                Some(o) => *o = e.clone(),
                None => out.items.push(e.clone()),
            }
        }
    }
    out
}

/// The locks `new` is looser about than `now` (7-5 §8.3): one back in use, or a retirement put off. Those wait for the
/// user to accept them.
pub fn looser(new: &Table, now: &Table) -> Vec<String> {
    now.items.iter().filter(|o| new.get(&o.name).is_some_and(|n| !stricter_or_same(n, o))).map(|o| o.name.clone()).collect()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct AlgorithmsFile {
    format: u64,
    signed: String,
    seal: serde_json::Value,
}

/// The bytes the signature block covers.
pub fn message(signed: &str) -> Vec<u8> {
    format!("{DOMAIN}\n{}", sha256_hex(signed.as_bytes())).into_bytes()
}

fn check(t: &Table) -> Result<(), FormatError> {
    if t.items.len() > MAX_ITEMS {
        return Err(FormatError::new(Reason::TooBig));
    }
    let mut seen = std::collections::HashSet::new();
    for e in &t.items {
        if e.name.is_empty() || e.name.len() > 64 || !e.name.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-') {
            return Err(FormatError::with(Reason::Schema("name"), e.name.clone()));
        }
        // D793 (spec §28.4): a table written wrong is refused as `schema` (`duplicateEntry` is the zip's, Z10).
        if !seen.insert(e.name.as_str()) {
            return Err(FormatError::with(Reason::Schema("items"), e.name.clone()));
        }
    }
    Ok(())
}

/// `algorithms.json` for `table`, signed by `sealer`.
pub fn write(sealer: &dyn Sealer, table: &Table) -> Result<Vec<u8>, FormatError> {
    check(table)?;
    let signed = serde_json::to_string(table).map_err(|e| FormatError::with(Reason::BadJson, e.to_string()))?;
    let block = seal::make_block(sealer, &message(&signed), true)?;
    let file = AlgorithmsFile { format: ALGORITHMS_FORMAT, signed, seal: serde_json::to_value(&block).map_err(|e| FormatError::with(Reason::BadJson, e.to_string()))? };
    serde_json::to_vec_pretty(&file).map_err(|e| FormatError::with(Reason::BadJson, e.to_string()))
}

/// A table read and checked: its content and who signed it. Whose signature counts is the reader's to say (the
/// release place's publisher).
#[derive(Debug, Clone)]
pub struct Read {
    pub table: Table,
    pub signing: Signing,
}

/// Reads `algorithms.json`. A signature that does not check out: the error.
pub fn read(bytes: &[u8], known: Known) -> Result<Read, FormatError> {
    if bytes.len() > MAX_BYTES {
        return Err(FormatError::new(Reason::TooBig));
    }
    let raw: serde_json::Value = serde_json::from_slice(bytes).map_err(|e| FormatError::with(Reason::BadJson, e.to_string()))?;
    let format = raw.get("format").and_then(serde_json::Value::as_u64).ok_or(FormatError::new(Reason::Schema("format")))?;
    if format > ALGORITHMS_FORMAT {
        return Err(FormatError::new(Reason::TooNew { what: "algorithms", format, known: ALGORITHMS_FORMAT }));
    }
    let file: AlgorithmsFile = serde_json::from_value(raw).map_err(|e| FormatError::with(Reason::Schema("algorithms"), e.to_string()))?;
    let table: Table = serde_json::from_str(&file.signed).map_err(|e| FormatError::with(Reason::Schema("signed"), e.to_string()))?;
    check(&table)?;
    let signing = seal::verify_with(&file.seal, &message(&file.signed), "publish", known);
    match &signing {
        Signing::Valid { .. } => Ok(Read { table, signing }),
        Signing::Invalid { why } => Err(FormatError::new(why.clone())),
        Signing::Unsigned => Err(FormatError::new(Reason::BadSignature)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::seal::tests::sealer;

    fn e(name: &str, status: Status, since: i64) -> Entry {
        Entry { name: name.into(), kind: Kind::Sign, status, since }
    }

    #[test]
    fn the_strictest_wins_item_by_item() {
        let base = builtin();
        let official = Table { issued: 5, items: vec![e("ed25519", Status::VerifyOnly, 100), e("test-dup", Status::InUse, 50)] };
        let mine = Table { issued: 0, items: vec![e("ed25519", Status::Retired, 300)] };
        let t = strictest(&[&base, &official, &mine]);
        assert_eq!(t.get("ed25519").unwrap().status, Status::Retired);
        assert_eq!(t.get("test-dup").unwrap().status, Status::InUse);
        assert_eq!(t.get("sha256").unwrap().status, Status::InUse);
        // Two retirements: the earlier day.
        let other = Table { issued: 0, items: vec![e("ed25519", Status::Retired, 200)] };
        assert_eq!(strictest(&[&t, &other]).retired_from("ed25519"), Some(200));
        assert_eq!(strictest(&[&other, &t]).retired_from("ed25519"), Some(200));
    }

    #[test]
    fn loosening_is_found() {
        let now = Table { issued: 1, items: vec![e("ed25519", Status::Retired, 200), e("sha256", Status::VerifyOnly, 10)] };
        let later = Table { issued: 2, items: vec![e("ed25519", Status::Retired, 400), e("sha256", Status::VerifyOnly, 10)] };
        assert_eq!(looser(&later, &now), vec!["ed25519".to_string()]);
        let back = Table { issued: 2, items: vec![e("sha256", Status::InUse, 0)] };
        assert_eq!(looser(&back, &now), vec!["sha256".to_string()]);
        let tighter = Table { issued: 2, items: vec![e("ed25519", Status::Retired, 100)] };
        assert!(looser(&tighter, &now).is_empty());
    }

    #[test]
    fn a_day_still_to_come_counts_from_that_day() {
        let t = Table { issued: 1, items: vec![e("ed25519", Status::Retired, 1000)] };
        assert_eq!(t.status_at("ed25519", 999), Some(Status::InUse));
        assert_eq!(t.status_at("ed25519", 1000), Some(Status::Retired));
        assert_eq!(t.status_at("nothing", 1), None);
    }

    #[test]
    fn written_signed_and_read_back() {
        let s = sealer(1, 2, 100);
        let t = Table { issued: 9, items: vec![e("ed25519", Status::InUse, 0), e("test-dup", Status::InUse, 3)] };
        let bytes = write(&s, &t).unwrap();
        let r = read(&bytes, &|_: &str| None).unwrap();
        assert_eq!(r.table, t);
        assert!(matches!(r.signing, Signing::Valid { .. }));
        let mut v: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        v["signed"] = serde_json::json!(v["signed"].as_str().unwrap().replace("inUse", "retired"));
        assert!(read(&serde_json::to_vec(&v).unwrap(), &|_: &str| None).is_err());
        // Unknown kinds are kept as "other"; a bad name is refused.
        let odd: Table = serde_json::from_str(r#"{"issued":1,"items":[{"name":"x","kind":"future","status":"inUse"}]}"#).unwrap();
        assert_eq!(odd.items[0].kind, Kind::Other);
        assert!(write(&s, &Table { issued: 1, items: vec![e("Bad Name", Status::InUse, 0)] }).is_err());
    }
}
