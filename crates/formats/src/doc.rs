//! A signed note (stage 2 §6.1): rule R4's “single file” form. `signed` is a JSON text kept exactly as it was signed;
//! the signature covers `<domain>\n<signed>`. Readers never rewrite `signed`, so keys added later are covered by the
//! signature and ignored by readers that do not know them (R3).

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use crate::error::{FormatError, Reason};
use crate::keys::{self, Signer};

/// Longest `signed` text read.
pub const MAX_DOC_BYTES: usize = 64 * 1024;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct Doc {
    pub signed: String,
    pub signature: String,
    /// 7-0 §5 (D-SA3, D657): the same text signed by the signer's other keys (a root's keys of later algorithms).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub also: Vec<Also>,
}

/// One more signature of the same text, by `key` (spec §28.1).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct Also {
    pub key: String,
    pub signature: String,
}

/// What [`check_also`] saw: the algorithms checked besides the first signature, and whether some key was of an
/// algorithm not known here (passed over, and said so).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AlsoSeen {
    pub algs: Vec<String>,
    pub unknown: bool,
}

/// D657 (spec §28.1, V4a): every key of `keys` this reader knows has signed `message` in `also`, and `also` holds no
/// key that is not in `keys`. A known key missing or not checking out: `badSignature`. Keys of algorithms not known
/// here are passed over (`unknown`). `except`: the key that made the first signature (needs no `also`). D791 (spec
/// §28.1): one entry per algorithm; two of one algorithm are refused.
pub fn check_also(message: &[u8], keys: &[String], also: &[Also], except: Option<&str>) -> Result<AlsoSeen, FormatError> {
    let mut seen = AlsoSeen::default();
    if also.iter().any(|a| !keys.contains(&a.key) || Some(a.key.as_str()) == except) {
        return Err(Reason::BadSignature.into());
    }
    if !one_per_algorithm(also.iter().map(|a| a.key.as_str())) {
        return Err(Reason::BadSignature.into());
    }
    for k in keys {
        if Some(k.as_str()) == except {
            continue;
        }
        let alg = keys::alg_of(k);
        if alg != "ed25519" && !keys::is_known(alg) {
            seen.unknown = true;
            continue;
        }
        let ok = also.iter().filter(|a| &a.key == k).any(|a| keys::verify(k, message, &a.signature));
        if !ok {
            return Err(Reason::BadSignature.into());
        }
        seen.algs.push(alg.to_string());
    }
    Ok(seen)
}

/// D791 (spec §28.1): no two keys of the same algorithm.
pub fn one_per_algorithm<'a>(keys: impl Iterator<Item = &'a str>) -> bool {
    let mut seen = std::collections::HashSet::new();
    keys.map(keys::alg_of).all(|a| seen.insert(a))
}

/// The `also` signatures of `message` by `signers`.
pub fn sign_also(message: &[u8], signers: &[&dyn Signer]) -> Result<Vec<Also>, FormatError> {
    signers.iter().map(|s| Ok(Also { key: s.public_key(), signature: s.sign(message)? })).collect()
}

/// The bytes a note of `domain` signs: `<domain>\n<signed>` (spec §12.5).
pub fn message_of(domain: &str, signed: &str) -> Vec<u8> {
    message(domain, signed)
}

fn message(domain: &str, signed: &str) -> Vec<u8> {
    format!("{domain}\n{signed}").into_bytes()
}

impl Doc {
    pub fn new(signed: String, signature: String) -> Doc {
        Doc { signed, signature, also: vec![] }
    }

    /// `body` as a signed note of `domain`, signed by `signer`.
    pub fn make<T: Serialize>(body: &T, domain: &str, signer: &dyn Signer) -> Result<Doc, FormatError> {
        Self::make_also(body, domain, signer, &[])
    }

    /// The same, signed besides by `also` (the root's keys of later algorithms, D657).
    pub fn make_also<T: Serialize>(body: &T, domain: &str, signer: &dyn Signer, also: &[&dyn Signer]) -> Result<Doc, FormatError> {
        let signed = serde_json::to_string(body).map_err(|e| FormatError::with(Reason::BadJson, e.to_string()))?;
        let m = message(domain, &signed);
        let signature = signer.sign(&m)?;
        Ok(Doc { signed, signature, also: sign_also(&m, also)? })
    }

    /// [`check_also`] of this note's `also` against `keys` (the signer's other keys).
    pub fn check_also(&self, domain: &str, keys: &[String]) -> Result<AlsoSeen, FormatError> {
        check_also(&message(domain, &self.signed), keys, &self.also, None)
    }

    /// Whether `public_key` signed this note as `domain`.
    pub fn verify(&self, domain: &str, public_key: &str) -> bool {
        self.signed.len() <= MAX_DOC_BYTES && keys::verify(public_key, &message(domain, &self.signed), &self.signature)
    }

    /// What it says, NOT checked.
    pub fn body<T: DeserializeOwned>(&self) -> Result<T, FormatError> {
        if self.signed.len() > MAX_DOC_BYTES {
            return Err(Reason::TooBig.into());
        }
        serde_json::from_str(&self.signed).map_err(|e| FormatError::with(Reason::Schema("signed"), e.to_string()))
    }

    /// What it says, when `public_key` signed it as `domain`.
    pub fn open<T: DeserializeOwned>(&self, domain: &str, public_key: &str) -> Result<T, FormatError> {
        // D599: signed with an algorithm not known here: made by a newer OneDesk.
        keys::known_algs(&[public_key, &self.signature])?;
        if !self.verify(domain, public_key) {
            return Err(Reason::BadSignature.into());
        }
        self.body()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keys::test_key::TestSigner;

    #[test]
    fn signed_opened_and_refused() {
        let k = TestSigner::new(1);
        let d = Doc::make(&serde_json::json!({ "a": 1 }), "test/1", &k).unwrap();
        let v: serde_json::Value = d.open("test/1", &k.public_key()).unwrap();
        assert_eq!(v["a"], 1);
        assert_eq!(d.open::<serde_json::Value>("test/2", &k.public_key()).unwrap_err().reason, Reason::BadSignature);
        assert_eq!(d.open::<serde_json::Value>("test/1", &TestSigner::new(2).public_key()).unwrap_err().reason, Reason::BadSignature);
        let mut changed = d.clone();
        changed.signed = changed.signed.replace('1', "2");
        assert!(!changed.verify("test/1", &k.public_key()));
        // A key the reader does not know is still covered and still opens (R3).
        let more = Doc::make(&serde_json::json!({ "a": 1, "later": true }), "test/1", &k).unwrap();
        #[derive(serde::Deserialize)]
        struct OnlyA {
            a: i64,
        }
        assert_eq!(more.open::<OnlyA>("test/1", &k.public_key()).unwrap().a, 1);
    }
}
