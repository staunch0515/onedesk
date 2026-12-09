//! Stage 7 (共-18 to 共-34, D722–D733, spec §29): shared books. What several people's copies write about one unit
//! they share, and what goes through the unit's shared box.
//!
//! - **A version of the members table** ([`Members`]): a journal entry `op: "unit"`, `what: "members"` in the unit's
//!   own journal. Who may make which kind of change to which kind of resource; which device keeps the table
//!   (`keeper`); which device alone writes the unit (`writer`, the host of a master copy); and, for a narrowing, up to
//!   which number each writer of the narrowed person's devices still counts (`cutoffs`). Versions are numbered from 1
//!   and chained by `prev` → [`members_hash`] (attachment A §2).
//! - **`mv`** on every entry of a shared unit: `"<version>:<first 16 of its hash>"`, the members version its writer had
//!   taken when it wrote it ([`mv`], [`parse_mv`]).
//! - **Whether an entry counts** ([`may`]): by the version it names; the custodian may do everything.
//! - **`share.json`** ([`ShareInfo`]): which unit a shared box is for (ids only in the clear).
//! - **A submitted item** ([`Submit`], `onedesk-submit/1`) and **the host's receipt** ([`Back`], `onedesk-back/1`):
//!   what a member hands the host of a master copy, and what became of it (attachment B §2).
//! - **An invitation** ([`Invite`], `onedesk-invite/1`): what a letter of variant `invite` carries.
//!
//! Pure data: no keys, no box. The box files themselves are sealed and encrypted like any box file (`boxfile`).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};

use crate::journal::canonical;

/// The `op` of a journal entry about the unit itself (stage 4 §9.2), and its `what` for a members version.
pub const UNIT_OP: &str = "unit";
pub const MEMBERS: &str = "members";

/// The journal entry format a shared unit's entries are written in (D746): format 2's hashing, plus `mv`. A copy that
/// knows only format 2 waits on them and says to update (同-36) instead of taking a members version as a side record.
pub const SHARED_FORMAT: u64 = 3;

pub const SHARE_FORMAT: &str = "onedesk-share/1";
pub const SUBMIT_FORMAT: &str = "onedesk-submit/1";
pub const BACK_FORMAT: &str = "onedesk-back/1";
pub const INVITE_FORMAT: &str = "onedesk-invite/1";

/// `share.json`: in a shared box in place of `box.json`.
pub const SHARE_INFO: &str = "share.json";

/// The general kinds of change (attachment A §2.1); a role's own acts are `act:<name>`.
pub const CHANGES: &[&str] = &["create", "edit", "move", "delete", "stamp", "propose", "submit"];

/// A resource kind standing for every kind of the unit, in a row's `kinds`.
pub const ANY_KIND: &str = "*";

/// The longest act name, and the most rows and kinds a version may have (a version is one journal entry).
pub const MAX_ACT: usize = 64;
pub const MAX_ROWS: usize = 10_000;

/// Who a row (or the custodian) is: a person by the fingerprint of their root, or whoever holds an organisation's
/// membership with a title.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Who {
    Org {
        org: String,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        title: String,
    },
    Person {
        person: String,
    },
}

/// One row of a members version.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemberRow {
    pub who: Who,
    /// Resource kind (or `*`) → kinds of change.
    pub kinds: BTreeMap<String, Vec<String>>,
}

/// Cutoffs one version records for one device: each of its writers counts up to that number under older versions.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Cutoff {
    pub device: String,
    pub writers: BTreeMap<String, i64>,
}

/// A members version (attachment A §2.1).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Members {
    pub v: i64,
    /// The hash of the version before (`after` in the entry, since `prev` is the journal chain's own key).
    #[serde(default, rename = "after")]
    pub prev: Option<String>,
    pub custodian: Who,
    pub keeper: String,
    #[serde(default)]
    pub writer: Option<String>,
    #[serde(default)]
    pub rows: Vec<MemberRow>,
    #[serde(default)]
    pub cutoffs: Vec<Cutoff>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remark: Option<String>,
}

/// The keys of an `op: "unit"` members entry that the version's hash covers (everything but `remark`).
const HASHED: &[&str] = &["v", "after", "custodian", "keeper", "writer", "rows", "cutoffs"];

/// The hash of a members version: SHA-256 (hex) of the canonical text of its covered keys.
pub fn members_hash(m: &Members) -> String {
    let v = serde_json::to_value(m).unwrap_or(Value::Null);
    let mut o = Map::new();
    for k in HASHED {
        o.insert((*k).into(), v.get(*k).cloned().unwrap_or(Value::Null));
    }
    let d = Sha256::digest(canonical(&Value::Object(o)).as_bytes());
    d.iter().map(|b| format!("{b:02x}")).collect()
}

/// What an entry names as the version it was written under: `"<v>:<16 hex>"`.
pub fn mv(m: &Members) -> String {
    format!("{}:{}", m.v, &members_hash(m)[..16])
}

/// `(version, 16 hex)` of an `mv`.
pub fn parse_mv(s: &str) -> Option<(i64, String)> {
    let (v, h) = s.split_once(':')?;
    let v: i64 = v.parse().ok().filter(|v| *v >= 1)?;
    (h.len() == 16 && h.bytes().all(|b| b.is_ascii_hexdigit())).then(|| (v, h.to_ascii_lowercase()))
}

/// Whether `change` is a kind of change a row may name.
pub fn is_change(change: &str) -> bool {
    CHANGES.contains(&change) || change.strip_prefix("act:").is_some_and(|a| !a.is_empty() && a.len() <= MAX_ACT)
}

/// Reads a members version out of an `op: "unit"` entry's content (the entry's own keys are ignored). `Err` with the
/// code it fails on: `schema` (not a members version), `badVersion`, `badChange`.
pub fn read_members(body: &Map<String, Value>) -> Result<Members, &'static str> {
    if body.get("what").and_then(Value::as_str) != Some(MEMBERS) {
        return Err("schema");
    }
    let mut o = Map::new();
    for k in HASHED.iter().chain(["remark"].iter()) {
        if let Some(v) = body.get(*k) {
            o.insert((*k).into(), v.clone());
        }
    }
    let m: Members = serde_json::from_value(Value::Object(o)).map_err(|_| "schema")?;
    if m.v < 1 || (m.v == 1) != m.prev.is_none() || m.keeper.is_empty() || m.rows.len() > MAX_ROWS {
        return Err("badVersion");
    }
    if m.rows.iter().any(|r| r.kinds.values().flatten().any(|c| !is_change(c))) {
        return Err("badChange");
    }
    Ok(m)
}

/// The content of the `op: "unit"` entry for `m` (the journal adds its own keys).
pub fn members_entry(m: &Members) -> Map<String, Value> {
    let mut o = match serde_json::to_value(m) {
        Ok(Value::Object(o)) => o,
        _ => Map::new(),
    };
    o.insert("what".into(), Value::String(MEMBERS.into()));
    o
}

/// Who wrote something, as a check sees them: the person whose device signed, and the organisation and title of the
/// membership it was signed with (when it was).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Actor {
    pub person: String,
    pub org: Option<(String, String)>,
}

/// Whether `who` stands for `actor` (`same`: whether two fingerprints are the same root, the caller's notion, which
/// knows roots changed by a rotation, attachment A §2.5).
pub fn is(who: &Who, actor: &Actor, same: &dyn Fn(&str, &str) -> bool) -> bool {
    match who {
        Who::Person { person } => same(person, &actor.person),
        Who::Org { org, title } => actor.org.as_ref().is_some_and(|(o, t)| same(org, o) && (title.is_empty() || title == t)),
    }
}

/// Whether, by version `m`, `actor` may make `change` to a resource of `kind`. The custodian may do everything.
pub fn may(m: &Members, actor: &Actor, kind: &str, change: &str, same: &dyn Fn(&str, &str) -> bool) -> bool {
    if is(&m.custodian, actor, same) {
        return true;
    }
    m.rows.iter().filter(|r| is(&r.who, actor, same)).any(|r| {
        [kind, ANY_KIND].iter().any(|k| r.kinds.get(*k).is_some_and(|cs| cs.iter().any(|c| c == change)))
    })
}

/// Whether `actor` is named in `m` at all (a row or the custodian).
pub fn named(m: &Members, actor: &Actor, same: &dyn Fn(&str, &str) -> bool) -> bool {
    is(&m.custodian, actor, same) || m.rows.iter().any(|r| is(&r.who, actor, same))
}

/* ------------------------------------------------------------------ the shared box */

/// `share.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShareInfo {
    pub format: String,
    pub unit: String,
    /// The custodian's root fingerprint (or the organisation's).
    pub custodian: String,
}

/// Where a member's device puts its `n`-th submitted item.
pub fn submit_path(unit: &str, writer: &str, n: i64) -> String {
    format!("{unit}/submit/{writer}/{n:010}")
}

/// `(writer, n)` of a submitted item's file name.
pub fn submit_parts(name: &str) -> Option<(String, i64)> {
    let mut it = name.rsplit('/');
    let n = it.next()?.parse().ok()?;
    let w = it.next()?;
    (it.next()? == "submit").then(|| (w.to_string(), n))
}

/// Where the host puts its receipt for the items it handled in one go (`from`–`to`: its receipt numbers).
pub fn back_path(unit: &str, host: &str, from: i64, to: i64) -> String {
    format!("{unit}/back/{host}/{from:010}-{to:010}")
}

/// One thing a member asks the host to do (attachment B §2.2).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum SubmitOp {
    /// A page save: `target` (a new one with `create`), the versions of the registers it saw, the values.
    Save {
        target: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        create: Option<Value>,
        #[serde(default)]
        base: Value,
        values: Map<String, Value>,
    },
    /// A page event (`page.event`).
    Event {
        target: String,
        event: String,
        #[serde(default)]
        context: Value,
    },
    /// Running an action (`run.start`).
    Run {
        target: String,
        action: String,
        #[serde(default)]
        input: Value,
        #[serde(default)]
        params: Value,
    },
    /// Moving a page (D765): `parent` (`null`: the top of the unit) and the page it goes `before` (`null`: last).
    Move {
        target: String,
        #[serde(default)]
        parent: Option<String>,
        #[serde(default)]
        before: Option<String>,
    },
    /// Deleting a page (D765): into the waste basket, as on the page; for good is the host's own business.
    Delete { target: String },
}

impl SubmitOp {
    pub fn target(&self) -> &str {
        match self {
            SubmitOp::Save { target, .. }
            | SubmitOp::Event { target, .. }
            | SubmitOp::Run { target, .. }
            | SubmitOp::Move { target, .. }
            | SubmitOp::Delete { target } => target,
        }
    }
}

/// A submitted item (`onedesk-submit/1`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Submit {
    pub format: String,
    pub unit: String,
    pub w: String,
    pub n: i64,
    pub mv: String,
    /// How far the submitter had the host's entries.
    #[serde(default)]
    pub seen: i64,
    /// The earlier item of the same piece of work (filled in → audited → posted): returned with it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chain: Option<i64>,
    pub op: SubmitOp,
    /// The submitter's time, for people only.
    #[serde(default)]
    pub at: i64,
}

/// What became of one item.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BackItem {
    pub w: String,
    pub n: i64,
    /// `posted` or `returned`.
    pub result: String,
    /// Posted: the host's entries it made (its writer's numbers).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub entries: Vec<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub params: Value,
    /// Returned: why, in a sentence in the submitter's language — read without the plugin (原-33).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub text: String,
}

pub const POSTED: &str = "posted";
pub const RETURNED: &str = "returned";

/// The host's receipt (`onedesk-back/1`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Back {
    pub format: String,
    pub unit: String,
    /// The host's writer.
    pub host: String,
    pub items: Vec<BackItem>,
}

/// Where the shared box is, as an invitation tells it (attachment A §7): the kind of store and how to reach it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct BoxPlace {
    /// A store plugin's kind (`onedesk.store/1`), or empty.
    #[serde(default)]
    pub kind: String,
    /// For people: "the folder 库房账本-共用箱 in 坚果云", a URL, a host's address.
    #[serde(default)]
    pub label: String,
    /// The host's certificate fingerprint (a host on a LAN signs its own, §9.3).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub fingerprint: String,
}

/// An invitation (`onedesk-invite/1`): what a letter of variant `invite` carries.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Invite {
    pub format: String,
    pub unit: String,
    /// The book's name, for people.
    pub title: String,
    pub custodian: Who,
    /// The duty's name as the members page calls it, for people.
    #[serde(default)]
    pub duty: String,
    #[serde(rename = "box")]
    pub place: BoxPlace,
    /// The members version current when it was sent.
    pub mv: String,
    /// The book keys, each a key file (`boxfile::key_file`) for one of the invitee's devices, hex.
    #[serde(default)]
    pub keys: Vec<String>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn same(a: &str, b: &str) -> bool {
        a == b
    }

    fn v1() -> Members {
        Members {
            v: 1,
            prev: None,
            custodian: Who::Person { person: "A".into() },
            keeper: "dev-a".into(),
            writer: None,
            rows: vec![
                MemberRow { who: Who::Person { person: "B".into() }, kinds: [("t.page".to_string(), vec!["create".into(), "edit".into()])].into() },
                MemberRow { who: Who::Person { person: "C".into() }, kinds: [("*".to_string(), vec!["propose".into()])].into() },
                MemberRow { who: Who::Org { org: "O".into(), title: "会计".into() }, kinds: [("t.voucher".to_string(), vec!["act:post".into()])].into() },
            ],
            cutoffs: vec![],
            remark: Some("first".into()),
        }
    }

    #[test]
    fn rights_by_row_kind_and_custodian() {
        let m = v1();
        let a = Actor { person: "A".into(), org: None };
        let b = Actor { person: "B".into(), org: None };
        let c = Actor { person: "C".into(), org: None };
        assert!(may(&m, &a, "anything", "delete", &same));
        assert!(may(&m, &b, "t.page", "edit", &same) && !may(&m, &b, "t.page", "delete", &same) && !may(&m, &b, "t.book", "edit", &same));
        assert!(may(&m, &c, "t.page", "propose", &same) && !may(&m, &c, "t.page", "edit", &same));
        let acct = Actor { person: "D".into(), org: Some(("O".into(), "会计".into())) };
        let clerk = Actor { person: "D".into(), org: Some(("O".into(), "出纳".into())) };
        assert!(may(&m, &acct, "t.voucher", "act:post", &same) && !may(&m, &clerk, "t.voucher", "act:post", &same));
        assert!(!named(&m, &Actor { person: "X".into(), org: None }, &same));
    }

    #[test]
    fn the_hash_leaves_out_the_remark_and_mv_names_it() {
        let m = v1();
        let mut n = m.clone();
        n.remark = Some("another remark".into());
        assert_eq!(members_hash(&m), members_hash(&n));
        n.keeper = "dev-b".into();
        assert_ne!(members_hash(&m), members_hash(&n));
        let s = mv(&m);
        assert_eq!(parse_mv(&s), Some((1, members_hash(&m)[..16].to_string())));
        assert_eq!(parse_mv("0:0123456789abcdef"), None);
        assert_eq!(parse_mv("2:0123"), None);
    }

    #[test]
    fn a_members_entry_reads_back_and_bad_ones_do_not() {
        let m = v1();
        let mut e = members_entry(&m);
        e.insert("op".into(), json!("unit"));
        e.insert("n".into(), json!(4));
        assert_eq!(read_members(&e), Ok(m.clone()));
        let mut bad = e.clone();
        bad.insert("v".into(), json!(2));
        assert_eq!(read_members(&bad), Err("badVersion"), "a second version needs its prev");
        let mut bad = e.clone();
        bad["rows"][0]["kinds"]["t.page"] = json!(["fly"]);
        assert_eq!(read_members(&bad), Err("badChange"));
        let mut other = e.clone();
        other.insert("what".into(), json!("writer"));
        assert_eq!(read_members(&other), Err("schema"));
    }

    #[test]
    fn submit_and_back_paths_read_back() {
        assert_eq!(submit_path("u1", "w9", 12), "u1/submit/w9/0000000012");
        assert_eq!(submit_parts("u1/submit/w9/0000000012"), Some(("w9".into(), 12)));
        assert_eq!(submit_parts("u1/back/w9/0000000012"), None);
        assert_eq!(back_path("u1", "h", 3, 7), "u1/back/h/0000000003-0000000007");
        let s = Submit {
            format: SUBMIT_FORMAT.into(),
            unit: "u1".into(),
            w: "w9".into(),
            n: 12,
            mv: "7:0123456789abcdef".into(),
            seen: 40,
            chain: Some(11),
            op: SubmitOp::Run { target: "r1".into(), action: "post".into(), input: Value::Null, params: json!({}) },
            at: 5,
        };
        let text = serde_json::to_value(&s).unwrap();
        assert_eq!(text["op"]["type"], "run");
        assert_eq!(serde_json::from_value::<Submit>(text).unwrap(), s);
    }
}
