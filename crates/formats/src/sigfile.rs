//! `signature.json`: the signature of a set of files, kept beside them (packages of format 2, plugin packages). What it
//! signs lists every other file with the SHA-256 of its bytes as they are (rule R4): a key added later to any file is in
//! the bytes, so an older reader that does not know the key still checks the signature (R3), and a change anywhere
//! breaks it.

use serde::{Deserialize, Serialize};

use crate::error::{FormatError, Reason};
use crate::keys::{self, Signer};

pub const SIGFILE: &str = "signature.json";
pub const SIGFILE_FORMAT: u64 = 1;

/// The content of `signature.json` format 1 (read only since stage 2, R7: a key signs directly). Format 2 is
/// [`crate::seal::SealFile`].
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SigFile {
    pub format: u64,
    /// The signer's name: shown only, NOT covered by the signature.
    pub publisher: String,
    pub public_key: String,
    /// Must equal `keys::fingerprint(public_key)`.
    pub fingerprint: String,
    pub signature: String,
}

/// The result of checking a signed set of files.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Signing {
    Unsigned,
    /// `public_key`, `fingerprint`, `name`: whose it is (format 2: the person or organisation signed in the name of —
    /// their root). `by`: format 2's device, person and organisation; `None` for format 1 (the root signed directly).
    Valid { public_key: String, fingerprint: String, name: String, by: Option<Box<crate::seal::By>> },
    /// `BadSignature`, `TooNew`, `BadJson`, `Schema`.
    Invalid { why: Reason },
}

impl Signing {
    /// The signer's key when the signature is valid.
    pub fn public_key(&self) -> Option<&str> {
        match self {
            Signing::Valid { public_key, .. } => Some(public_key),
            _ => None,
        }
    }

    /// `valid`, `unsigned`, `invalid`.
    pub fn status(&self) -> &'static str {
        match self {
            Signing::Unsigned => "unsigned",
            Signing::Valid { .. } => "valid",
            Signing::Invalid { .. } => "invalid",
        }
    }
}

/// `<domain>\n<header lines…>\n<path> <sha256>\n…`: paths sorted by byte order, `signature.json` left out, no newline
/// at the end (spec §1.3).
pub fn entries_message(domain: &str, header: &[&str], files: &[(&str, &[u8])]) -> String {
    let mut list: Vec<&(&str, &[u8])> = files.iter().filter(|(p, _)| *p != SIGFILE).collect();
    list.sort_by(|a, b| a.0.as_bytes().cmp(b.0.as_bytes()));
    let mut s = domain.to_string();
    for h in header {
        s.push('\n');
        s.push_str(h);
    }
    for (p, data) in list {
        s.push('\n');
        s.push_str(p);
        s.push(' ');
        s.push_str(&keys::sha256_hex(data));
    }
    s
}

/// Reads a `signature.json` and checks it against `message`, for publishing (`action` of [`check_for`]).
pub fn check(sigfile: &[u8], message: &[u8]) -> Signing {
    check_for(sigfile, message, "publish")
}

/// Reads a `signature.json` of either format and checks it against `message`; `action` is what an organisation's
/// membership must allow (format 2: `publish`, `stamp`, `letters`).
pub fn check_for(sigfile: &[u8], message: &[u8], action: &str) -> Signing {
    let invalid = |why| Signing::Invalid { why };
    let Ok(v) = serde_json::from_slice::<serde_json::Value>(sigfile) else { return invalid(Reason::BadJson) };
    match v.get("format").and_then(serde_json::Value::as_u64) {
        Some(f) if f > crate::seal::SEAL_FORMAT => return invalid(Reason::TooNew { what: "signature", format: f, known: crate::seal::SEAL_FORMAT }),
        Some(crate::seal::SEAL_FORMAT) => return crate::seal::verify(&v, message, action),
        Some(SIGFILE_FORMAT) => {}
        _ => return invalid(Reason::Schema("format")),
    }
    let Ok(s) = serde_json::from_value::<SigFile>(v) else { return invalid(Reason::Schema("signature")) };
    if let Err(e) = keys::known_algs(&[&s.public_key, &s.signature]) {
        return invalid(e.reason);
    }
    if !keys::fingerprint(&s.public_key).is_some_and(|f| crate::identity::same(&f, &s.fingerprint)) || !keys::verify(&s.public_key, message, &s.signature) {
        return invalid(Reason::BadSignature);
    }
    Signing::Valid { public_key: s.public_key, fingerprint: s.fingerprint, name: s.publisher, by: None }
}

/// A `signature.json` of format 1 for `message`, signed by `signer` directly. Since stage 2 OneDesk writes format 2
/// ([`crate::seal::make`]); this stays for tests and for making samples of the old format.
pub fn make(signer: &dyn Signer, message: &[u8]) -> Result<Vec<u8>, FormatError> {
    let public_key = signer.public_key();
    let fingerprint = keys::fingerprint(&public_key).ok_or_else(|| FormatError::with(Reason::Schema("publicKey"), "not a public key"))?;
    let s = SigFile { format: SIGFILE_FORMAT, publisher: signer.name(), public_key, fingerprint, signature: signer.sign(message)? };
    serde_json::to_vec_pretty(&s).map_err(|e| FormatError::with(Reason::BadJson, e.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keys::test_key::TestSigner;

    #[test]
    fn valid_wrong_too_new_and_unknown_keys() {
        let k = TestSigner::new(3);
        let msg = entries_message("test/1", &["h"], &[("b", b"2"), ("a", b"1"), (SIGFILE, b"ignored")]);
        assert_eq!(msg, format!("test/1\nh\na {}\nb {}", keys::sha256_hex(b"1"), keys::sha256_hex(b"2")));
        let sig = make(&k, msg.as_bytes()).unwrap();
        assert!(matches!(check(&sig, msg.as_bytes()), Signing::Valid { ref name, .. } if name == "Tester"));
        assert_eq!(check(&sig, b"other"), Signing::Invalid { why: Reason::BadSignature });
        let mut v: serde_json::Value = serde_json::from_slice(&sig).unwrap();
        // Unknown keys: still valid (R3).
        v["deviceCertificate"] = serde_json::json!({ "x": 1 });
        assert!(matches!(check(&serde_json::to_vec(&v).unwrap(), msg.as_bytes()), Signing::Valid { .. }));
        // The fingerprint of another key.
        let mut w = v.clone();
        w["fingerprint"] = serde_json::json!(keys::fingerprint(&TestSigner::new(4).public_key()).unwrap());
        assert_eq!(check(&serde_json::to_vec(&w).unwrap(), msg.as_bytes()), Signing::Invalid { why: Reason::BadSignature });
        // A newer format.
        let mut w = v.clone();
        w["format"] = serde_json::json!(3);
        assert_eq!(check(&serde_json::to_vec(&w).unwrap(), msg.as_bytes()), Signing::Invalid { why: Reason::TooNew { what: "signature", format: 3, known: 2 } });
        assert_eq!(check(b"{", msg.as_bytes()), Signing::Invalid { why: Reason::BadJson });
        assert!(matches!(check(br#"{"format":1}"#, msg.as_bytes()), Signing::Invalid { why: Reason::Schema(_) }));
        // The name is not covered: changing it keeps the signature valid.
        let mut w = v.clone();
        w["publisher"] = serde_json::json!("Someone else");
        assert!(matches!(check(&serde_json::to_vec(&w).unwrap(), msg.as_bytes()), Signing::Valid { ref name, .. } if name == "Someone else"));
        // 7-0 §4.5 (D599): a plugin package signed with a key of an algorithm not known here says "update", not "bad".
        let mut w = v.clone();
        w["publicKey"] = serde_json::json!("test-dup:AAECAwQF");
        w["signature"] = serde_json::json!("test-dup:BgcICQoL");
        assert_eq!(check(&serde_json::to_vec(&w).unwrap(), msg.as_bytes()), Signing::Invalid { why: Reason::TooNewAlg("test-dup".into()) });
        // Ed25519 with its name in front: one way of being written only.
        let mut w = v.clone();
        w["signature"] = serde_json::json!(format!("ed25519:{}", v["signature"].as_str().unwrap()));
        assert_eq!(check(&serde_json::to_vec(&w).unwrap(), msg.as_bytes()), Signing::Invalid { why: Reason::BadSignature });
    }

    #[test]
    fn a_fingerprint_in_lower_case_or_with_more_spaces_is_still_the_keys() {
        // D642.
        let k = TestSigner::new(3);
        let mut v: serde_json::Value = serde_json::from_slice(&make(&k, b"m").unwrap()).unwrap();
        v["fingerprint"] = serde_json::json!(crate::card2::tests::loose(v["fingerprint"].as_str().unwrap()));
        assert!(matches!(check(&serde_json::to_vec(&v).unwrap(), b"m"), Signing::Valid { .. }));
    }
}
