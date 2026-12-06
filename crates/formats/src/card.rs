//! Identity cards (`.odid`), format 1 (spec §12.3): who, their public key, signed by itself so it was not changed on the
//! way. Its signature covers the fields listed one by one, so by rule R3 format 1 takes no new key: one is format 2
//! (stage 2). Whose card is one's own is the kernel's business.

use serde::{Deserialize, Serialize};

use crate::error::{FormatError, Reason};
use crate::keys::{self, Signer};

/// The format of an identity card.
pub const CARD_FORMAT: u64 = 1;
/// Longest name and organisation (characters).
pub const MAX_NAME: usize = 100;
/// Largest identity card file read.
pub const MAX_CARD_BYTES: u64 = 64 * 1024;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Card {
    pub format: u64,
    pub name: String,
    #[serde(default)]
    pub org: String,
    pub public_key: String,
    pub fingerprint: String,
    pub created_at: i64,
    pub signature: String,
}

/// What a card's signature covers.
pub fn message(name: &str, org: &str, public_key: &str, created_at: i64) -> String {
    format!("onedesk-card/1\n{name}\n{org}\n{public_key}\n{created_at}")
}

/// Whether a card (as kept, e.g. in a contact) is whole: its own fingerprint and signature, a name.
pub fn is_valid(card: &Card) -> bool {
    card.format == CARD_FORMAT
        && keys::fingerprint(&card.public_key).is_some_and(|f| crate::identity::same(&f, &card.fingerprint))
        && keys::verify(&card.public_key, message(&card.name, &card.org, &card.public_key, card.created_at).as_bytes(), &card.signature)
        && !card.name.trim().is_empty()
        && card.name.chars().count() <= MAX_NAME
        && card.org.chars().count() <= MAX_NAME
}

/// A card file, checked.
pub fn read(bytes: &[u8]) -> Result<Card, FormatError> {
    if bytes.len() as u64 > MAX_CARD_BYTES {
        return Err(Reason::BadCard.into());
    }
    let v: serde_json::Value = serde_json::from_slice(bytes).map_err(|_| Reason::BadCard)?;
    if let Some(f) = v.get("format").and_then(serde_json::Value::as_u64).filter(|f| *f > CARD_FORMAT) {
        return Err(Reason::TooNew { what: "card", format: f, known: CARD_FORMAT }.into());
    }
    let mut card: Card = serde_json::from_value(v).map_err(|_| Reason::BadCard)?;
    if !is_valid(&card) {
        return Err(Reason::BadCard.into());
    }
    // D781: the fingerprint as worked out from the key (checked above to be the same; the signature does not cover it).
    if let Some(f) = keys::fingerprint(&card.public_key) {
        card.fingerprint = f;
    }
    Ok(card)
}

/// A card for `signer`.
pub fn make(signer: &dyn Signer, name: &str, org: &str, created_at: i64) -> Result<Card, FormatError> {
    let public_key = signer.public_key();
    let fingerprint = keys::fingerprint(&public_key).ok_or(Reason::BadCard)?;
    let signature = signer.sign(message(name, org, &public_key, created_at).as_bytes())?;
    Ok(Card { format: CARD_FORMAT, name: name.to_string(), org: org.to_string(), public_key, fingerprint, created_at, signature })
}

/// A card as a file: indented JSON.
pub fn to_bytes(card: &Card) -> Vec<u8> {
    serde_json::to_vec_pretty(card).unwrap_or_default()
}

/// A card file for `signer`.
pub fn write(signer: &dyn Signer, name: &str, org: &str, created_at: i64) -> Result<Vec<u8>, FormatError> {
    Ok(to_bytes(&make(signer, name, org, created_at)?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keys::test_key::TestSigner;

    #[test]
    fn a_card_reads_back_and_what_is_refused() {
        let k = TestSigner::new(9);
        let bytes = write(&k, "Zhang", "School", 7).unwrap();
        let c = read(&bytes).unwrap();
        assert_eq!((c.name.as_str(), c.org.as_str(), c.public_key.clone()), ("Zhang", "School", k.public_key()));
        let mut v: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        v["name"] = serde_json::json!("Li");
        assert_eq!(read(&serde_json::to_vec(&v).unwrap()).unwrap_err().reason, Reason::BadCard);
        v["format"] = serde_json::json!(2);
        assert_eq!(read(&serde_json::to_vec(&v).unwrap()).unwrap_err().reason, Reason::TooNew { what: "card", format: 2, known: 1 });
        assert_eq!(read(b"{").unwrap_err().reason, Reason::BadCard);
        let long = write(&k, &"x".repeat(101), "", 1).unwrap();
        assert_eq!(read(&long).unwrap_err().reason, Reason::BadCard);
        assert_eq!(read(&write(&k, "  ", "", 1).unwrap()).unwrap_err().reason, Reason::BadCard);
    }

    #[test]
    fn a_fingerprint_in_lower_case_or_with_more_spaces_is_still_its_own() {
        // D642.
        let k = TestSigner::new(9);
        let mut c = make(&k, "Zhang", "", 1).unwrap();
        c.fingerprint = crate::card2::tests::loose(&c.fingerprint);
        assert!(read(&to_bytes(&c)).is_ok());
        c.fingerprint = crate::card2::tests::loose(&keys::fingerprint(&TestSigner::new(8).public_key()).unwrap());
        assert_eq!(read(&to_bytes(&c)).unwrap_err().reason, Reason::BadCard);
    }
}
