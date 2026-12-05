//! A signed note (stage 2 §6.1): rule R4's “single file” form. `signed` is a JSON text kept exactly as it was signed;
//! the signature covers `<domain>\n<signed>`. Readers never rewrite `signed`, so keys added later are covered by the
//! signature and ignored by readers that do not know them (R3).

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use crate::error::{FormatError, Reason};
use crate::keys::{self, Signer};

/// Longest `signed` text read.
pub const MAX_DOC_BYTES: usize = 64 * 1024;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Doc {
    pub signed: String,
    pub signature: String,
}

fn message(domain: &str, signed: &str) -> Vec<u8> {
    format!("{domain}\n{signed}").into_bytes()
}

impl Doc {
    /// `body` as a signed note of `domain`, signed by `signer`.
    pub fn make<T: Serialize>(body: &T, domain: &str, signer: &dyn Signer) -> Result<Doc, FormatError> {
        let signed = serde_json::to_string(body).map_err(|e| FormatError::with(Reason::BadJson, e.to_string()))?;
        let signature = signer.sign(&message(domain, &signed))?;
        Ok(Doc { signed, signature })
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
