//! Stage 6.5 §6.3 (D695, spec §28): a call's public part, `letter.call` — whom it is for, who may answer, how, by when,
//! where the answers go — and the two other things a letter of 6.5 carries: an anonymous reply's one-time key
//! (`letter.anonymous`, D702) and a ballot (`letter.ballot`, D703).
//!
//! The letter keeps them as JSON (`LetterMeta.call`, `.anonymous`, `.ballot`) so that keys a later OneDesk adds pass
//! through untouched (R3); [`read_call`] reads what this version understands and [`check_call`] holds it to the rules.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::{FormatError, Reason};

/// Most characters of one text; most items of one list (§6.3).
pub const MAX_TEXT: usize = 4000;
pub const MAX_LIST: usize = 50;

/// `for`: whom it is for. Every part may be missing; all missing: everyone.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct For {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub text: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    /// From large to small, `/` between: `日本/东京`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub places: Vec<String>,
    /// Root fingerprints of organisations: their members.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub orgs: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub facts: Vec<Fact>,
}

/// One condition: the question and the answers that fit.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Fact {
    pub key: String,
    #[serde(default)]
    pub any: Vec<String>,
}

/// `who`: who may answer — `anyone`, `contacts` (the caller's contacts), `org` (members of `org`), `list` (these roots;
/// only in a letter with recipients).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Who {
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub org: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub list: Vec<String>,
}

/// `answer`: signed answers allowed; anonymous ones `no`, `open` (as many as one likes) or `ballot` (one each).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Answer {
    pub signed: bool,
    pub anonymous: String,
}

/// The part of `letter.call` this version reads.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Call {
    #[serde(default, rename = "for")]
    pub for_: For,
    pub who: Who,
    pub answer: Answer,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub due: Option<String>,
    /// `[{ post: "<the mailbox, for people>" } | { file: "<where to send a file>" }]`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub return_to: Vec<Value>,
    /// `rsabssa-sha384:<public key>` when `answer.anonymous` is `ballot`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ballot_key: Option<String>,
}

/// `letter.call` as this version reads it (unknown keys skipped).
pub fn read_call(v: &Value) -> Result<Call, FormatError> {
    serde_json::from_value(v.clone()).map_err(|e| FormatError::with(Reason::Schema("call"), e.to_string()))
}

/// Whether the anonymous way fits who may answer: anyone → `no` or `open`; a range → `no` or `ballot` (§6.3).
pub fn anonymous_fits(who: &str, anonymous: &str) -> bool {
    match who {
        "anyone" => matches!(anonymous, "no" | "open"),
        "contacts" | "org" | "list" => matches!(anonymous, "no" | "ballot"),
        _ => false,
    }
}

/// The rules of §6.3 for a call in a letter: `to_anyone` — the letter has no recipients (it may go into a release
/// place, so it must not name a list). The reason refused: `callWho`, `callAnonymous`, `callList`, `callBallotKey`,
/// `callTooLarge`, `callNoAnswer`.
pub fn check_call(c: &Call, to_anyone: bool) -> Result<(), &'static str> {
    let f = &c.for_;
    let long = |s: &str| s.chars().count() > MAX_TEXT;
    if long(&f.text)
        || [&f.tags, &f.places, &f.orgs].iter().any(|l| l.len() > MAX_LIST || l.iter().any(|s| long(s)))
        || f.facts.len() > MAX_LIST
        || f.facts.iter().any(|x| long(&x.key) || x.any.len() > MAX_LIST || x.any.iter().any(|s| long(s)))
        || c.return_to.len() > MAX_LIST
        || c.return_to.iter().any(|r| r.to_string().chars().count() > MAX_TEXT)
        || c.who.list.len() > 1000
    {
        return Err("callTooLarge");
    }
    if !matches!(c.who.kind.as_str(), "anyone" | "contacts" | "org" | "list") {
        return Err("callWho");
    }
    if c.who.kind == "org" && c.who.org.as_deref().is_none_or(|o| o.trim().is_empty()) {
        return Err("callWho");
    }
    if c.who.kind == "list" && (to_anyone || c.who.list.is_empty()) {
        return Err("callList");
    }
    if c.who.kind != "list" && !c.who.list.is_empty() {
        return Err("callList");
    }
    if !anonymous_fits(&c.who.kind, &c.answer.anonymous) {
        return Err("callAnonymous");
    }
    if !c.answer.signed && c.answer.anonymous == "no" {
        return Err("callNoAnswer");
    }
    match (&c.answer.anonymous[..], &c.ballot_key) {
        ("ballot", Some(k)) if crate::ballot::is_key(k) => {}
        ("ballot", _) => return Err("callBallotKey"),
        (_, Some(_)) => return Err("callBallotKey"),
        _ => {}
    }
    Ok(())
}

/// `letter.anonymous`: `{ key }`, the one-time Ed25519 key (hex) an anonymous reply is signed with.
pub fn anonymous_key(v: &Value) -> Option<String> {
    v.get("key").and_then(Value::as_str).filter(|k| crate::keys::is_public_key(k) && !k.contains(':')).map(str::to_string)
}

/// `letter.ballot`, by what it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ballot {
    /// A request for a ballot (a signed reply to the call): the blinded message.
    Ask(String),
    /// The caller's stamp (a reply of the kernel's): the blind signature.
    Issued(String),
    /// A refusal: `notInRange`, `alreadyIssued`, `closed`.
    Refused(String),
    /// An answer's ballot: the one-time key it was made for, and the ballot.
    Use { key: String, sig: String },
}

/// `letter.ballot` read; `None` when it is none of these.
pub fn read_ballot(v: &Value) -> Option<Ballot> {
    let s = |k: &str| v.get(k).and_then(Value::as_str).filter(|s| !s.is_empty() && s.len() <= 4096).map(str::to_string);
    match (s("ask"), s("issued"), s("refused"), s("key"), s("sig")) {
        (Some(a), None, None, None, None) => Some(Ballot::Ask(a)),
        (None, Some(i), None, None, None) => Some(Ballot::Issued(i)),
        (None, None, Some(r), None, None) => Some(Ballot::Refused(r)),
        (None, None, None, Some(key), Some(sig)) => Some(Ballot::Use { key, sig }),
        _ => None,
    }
}

impl Ballot {
    pub fn json(&self) -> Value {
        match self {
            Ballot::Ask(a) => serde_json::json!({ "ask": a }),
            Ballot::Issued(i) => serde_json::json!({ "issued": i }),
            Ballot::Refused(r) => serde_json::json!({ "refused": r }),
            Ballot::Use { key, sig } => serde_json::json!({ "key": key, "sig": sig }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn call(who: Value, anonymous: &str) -> Call {
        read_call(&json!({ "for": { "tags": ["中文教育"], "later": 1 }, "who": who, "answer": { "signed": true, "anonymous": anonymous }, "unknown": [1] })).unwrap()
    }

    #[test]
    fn each_rule_has_a_case_that_fails() {
        assert_eq!(check_call(&call(json!({ "kind": "anyone" }), "open"), true), Ok(()));
        assert_eq!(check_call(&call(json!({ "kind": "anyone" }), "ballot"), true), Err("callAnonymous"));
        assert_eq!(check_call(&call(json!({ "kind": "contacts" }), "open"), true), Err("callAnonymous"));
        assert_eq!(check_call(&call(json!({ "kind": "list", "list": ["A"] }), "no"), true), Err("callList"));
        assert_eq!(check_call(&call(json!({ "kind": "list", "list": ["A"] }), "no"), false), Ok(()));
        assert_eq!(check_call(&call(json!({ "kind": "anyone", "list": ["A"] }), "no"), false), Err("callList"));
        assert_eq!(check_call(&call(json!({ "kind": "org" }), "no"), true), Err("callWho"));
        assert_eq!(check_call(&call(json!({ "kind": "everyone" }), "no"), true), Err("callWho"));
        assert_eq!(check_call(&call(json!({ "kind": "contacts" }), "ballot"), true), Err("callBallotKey"));
        let mut c = call(json!({ "kind": "anyone" }), "no");
        c.answer.signed = false;
        assert_eq!(check_call(&c, true), Err("callNoAnswer"));
        let mut c = call(json!({ "kind": "anyone" }), "open");
        c.for_.tags = vec!["x".into(); MAX_LIST + 1];
        assert_eq!(check_call(&c, true), Err("callTooLarge"));
        c.for_.tags = vec![];
        c.for_.text = "字".repeat(MAX_TEXT + 1);
        assert_eq!(check_call(&c, true), Err("callTooLarge"));
        let mut c = call(json!({ "kind": "anyone" }), "open");
        c.ballot_key = Some("rsabssa-sha384:AAAA".into());
        assert_eq!(check_call(&c, true), Err("callBallotKey"));
    }

    #[test]
    fn ballots_read_by_what_they_are() {
        assert_eq!(read_ballot(&json!({ "ask": "x" })), Some(Ballot::Ask("x".into())));
        assert_eq!(read_ballot(&json!({ "key": "k", "sig": "s", "later": 1 })), Some(Ballot::Use { key: "k".into(), sig: "s".into() }));
        assert_eq!(read_ballot(&json!({ "ask": "x", "issued": "y" })), None);
        assert_eq!(read_ballot(&json!({})), None);
        assert!(anonymous_key(&json!({ "key": "ab" })).is_none());
    }
}
