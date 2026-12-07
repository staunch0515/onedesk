//! Identity cards, format 2 (stage 2 §6.6): a person's or an organisation's card, signed by its root key, in rule R4's
//! single-file form. A card is a bag of notes the root signed — device certificates, revocations, key changes — so two
//! cards of the same person merge by putting both bags together ([`Person`]). Revocations only ever grow, so an older
//! card can never bring a revoked device back (身-16); the serial only decides the name.
//!
//! Format 1 (`card`) is read only and frozen (R7).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::card::{self, Card};
use crate::doc::{Also, AlsoSeen, Doc};
use crate::error::{FormatError, Reason};
use crate::identity::{self, DeviceCert, Revocation, Rotation};
use crate::keys::{self, Signer};

pub const CARD_FORMAT_2: u64 = 2;
pub const DOMAIN: &str = "onedesk-card/2";
/// Largest card read (format 2).
pub const MAX_CARD2_BYTES: u64 = 256 * 1024;
/// Most devices on one card.
pub const MAX_DEVICES: usize = 50;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Card2 {
    pub format: u64,
    pub signed: String,
    pub signature: String,
    /// D657 (spec §28.1): the card signed besides by each of `rootKeys`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub also: Vec<Also>,
}

/// One of a root's keys of a later algorithm (spec §28.1): the first generation's stays in `rootKey`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RootKey {
    pub key: String,
    pub since: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct CardBody {
    /// `person` or `org`.
    pub kind: String,
    pub name: String,
    #[serde(default)]
    pub org: String,
    pub root_key: String,
    pub fingerprint: String,
    pub serial: u64,
    pub updated_at: i64,
    #[serde(default)]
    pub devices: Vec<Doc>,
    #[serde(default)]
    pub revoked: Vec<Doc>,
    #[serde(default)]
    pub previous: Vec<Doc>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub member_of: Vec<Doc>,
    /// Every other key, kept as it was (D658, spec §28.6): a card written again keeps what a newer OneDesk put in —
    /// `rootKeys` among them.
    #[serde(flatten)]
    pub rest: serde_json::Map<String, serde_json::Value>,
}

impl CardBody {
    /// `rootKeys` (spec §28.1); none when absent. One that is not written as `{key, since}` makes the card bad.
    pub fn root_keys(&self) -> Result<Vec<RootKey>, FormatError> {
        match self.rest.get("rootKeys") {
            None => Ok(vec![]),
            Some(v) => serde_json::from_value(v.clone()).map_err(|_| Reason::BadCard.into()),
        }
    }

    pub fn set_root_keys(&mut self, keys: &[RootKey]) {
        if keys.is_empty() {
            self.rest.remove("rootKeys");
        } else {
            self.rest.insert("rootKeys".into(), serde_json::to_value(keys).unwrap_or_default());
        }
    }
}

impl Card2 {
    fn doc(&self) -> Doc {
        Doc { signed: self.signed.clone(), signature: self.signature.clone(), also: self.also.clone() }
    }
}

/// A card, signed by `root` (its `root_key` and `fingerprint` are set from the signer).
pub fn make(root: &dyn Signer, body: &CardBody) -> Result<Card2, FormatError> {
    make_also(root, &[], body)
}

/// A card signed by the first generation's `root` and besides by `also` (D657): every key of the body's `rootKeys`
/// must be among `also`, and nothing else — a card that would not check is not written.
pub fn make_also(root: &dyn Signer, also: &[&dyn Signer], body: &CardBody) -> Result<Card2, FormatError> {
    let mut b = body.clone();
    b.root_key = root.public_key();
    b.fingerprint = keys::fingerprint(&b.root_key).ok_or(Reason::BadCard)?;
    let listed: Vec<String> = b.root_keys()?.into_iter().map(|k| k.key).collect();
    let signing: Vec<String> = also.iter().map(|s| s.public_key()).collect();
    if listed.len() != signing.len() || listed.iter().any(|k| !signing.contains(k)) {
        return Err(Reason::BadCard.into());
    }
    let d = Doc::make_also(&b, DOMAIN, root, also)?;
    Ok(Card2 { format: CARD_FORMAT_2, signed: d.signed, signature: d.signature, also: d.also })
}

pub fn to_bytes(c: &Card2) -> Vec<u8> {
    serde_json::to_vec_pretty(c).unwrap_or_default()
}

/// A card as it was read: format 1, or format 2 opened.
#[derive(Debug, Clone)]
// A card is read a few times per import; boxing the merged view would change every reader for nothing (D657 made it
// larger).
#[allow(clippy::large_enum_variant)]
pub enum AnyCard {
    V1(Card),
    V2(Person),
}

impl AnyCard {
    pub fn root_key(&self) -> &str {
        match self {
            AnyCard::V1(c) => &c.public_key,
            AnyCard::V2(p) => &p.root_key,
        }
    }
    pub fn name(&self) -> &str {
        match self {
            AnyCard::V1(c) => &c.name,
            AnyCard::V2(p) => &p.name,
        }
    }
    pub fn org(&self) -> &str {
        match self {
            AnyCard::V1(c) => &c.org,
            AnyCard::V2(p) => &p.org,
        }
    }
}

/// A card file of either format, checked.
pub fn read_any(bytes: &[u8]) -> Result<AnyCard, FormatError> {
    if bytes.len() as u64 > MAX_CARD2_BYTES {
        return Err(Reason::BadCard.into());
    }
    let v: serde_json::Value = serde_json::from_slice(bytes).map_err(|_| Reason::BadCard)?;
    match v.get("format").and_then(serde_json::Value::as_u64) {
        Some(1) => card::read(bytes).map(AnyCard::V1),
        Some(CARD_FORMAT_2) => {
            let c: Card2 = serde_json::from_value(v).map_err(|_| Reason::BadCard)?;
            Person::open(&c).map(AnyCard::V2)
        }
        Some(f) if f > CARD_FORMAT_2 => Err(Reason::TooNew { what: "card", format: f, known: CARD_FORMAT_2 }.into()),
        _ => Err(Reason::BadCard.into()),
    }
}

/// What a person (or an organisation) is known to be: the notes of every card of theirs seen, merged. Every note in it
/// was checked against the root (or, for key changes, against the old root of a chain ending at this root).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Person {
    pub kind: String,
    pub name: String,
    pub org: String,
    pub root: String,
    pub root_key: String,
    pub serial: u64,
    pub updated_at: i64,
    /// The card with the highest serial seen (what is exported and passed on).
    pub card: Card2,
    /// By device id.
    pub devices: BTreeMap<String, (DeviceCert, Doc)>,
    /// By signature (a note seen twice is one).
    pub revoked: BTreeMap<String, (Revocation, Doc)>,
    pub previous: BTreeMap<String, (Rotation, Doc)>,
    /// D657: the root's keys of later algorithms, from every card seen (a key once seen stays).
    pub root_keys: Vec<RootKey>,
    /// Some key of the cards seen (a root key, or a device's) is of an algorithm not known here (shown, 7-0 §4.5).
    pub also_unknown: bool,
    /// The algorithms the card was checked with, besides the first generation.
    pub algs: Vec<String>,
}

/// How a card relates to a root one knew before (身-14).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Relation {
    /// The same root.
    Same,
    /// Another root, with a chain of key changes from the old one to it.
    Rotated,
    /// Another root, no chain.
    Other,
}

impl Person {
    /// A card of format 2, checked: its own signature, then every note in it. One bad note and the card is refused.
    pub fn open(c: &Card2) -> Result<Person, FormatError> {
        if c.format != CARD_FORMAT_2 {
            return Err(Reason::BadCard.into());
        }
        let body: CardBody = c.doc().body().map_err(|_| Reason::BadCard)?;
        let bad = |_| FormatError::new(Reason::BadCard);
        // D599: a root of an algorithm not known here: a newer OneDesk's card.
        keys::known_algs(&[&body.root_key, &c.doc().signature])?;
        if !keys::fingerprint(&body.root_key).is_some_and(|f| identity::same(&f, &body.fingerprint)) || !c.doc().verify(DOMAIN, &body.root_key) {
            return Err(Reason::BadCard.into());
        }
        // D657 (spec §28.1): every root key of a later algorithm known here signed the card too; none else did.
        let root_keys = body.root_keys()?;
        let listed: Vec<String> = root_keys.iter().map(|k| k.key.clone()).collect();
        if listed.iter().any(|k| keys::named_alg(k).is_none()) || !crate::doc::one_per_algorithm(listed.iter().map(String::as_str)) {
            return Err(Reason::BadCard.into());
        }
        let AlsoSeen { algs: also_algs, mut unknown } = c.doc().check_also(DOMAIN, &listed).map_err(|_| FormatError::new(Reason::BadCard))?;
        // D791 (spec §28.2): the locks that signed, `signature`'s (the first generation's root key) first.
        let mut algs = vec![keys::alg_of(&body.root_key).to_string()];
        algs.extend(also_algs);
        if !matches!(body.kind.as_str(), "person" | "org") || body.name.trim().is_empty() || body.name.chars().count() > card::MAX_NAME || body.org.chars().count() > card::MAX_NAME {
            return Err(Reason::BadCard.into());
        }
        if body.devices.len() > MAX_DEVICES {
            return Err(Reason::BadCard.into());
        }
        let mut devices = BTreeMap::new();
        for d in &body.devices {
            // D599 (7-0 §4.5): a device of an algorithm not known here is passed over; the others are used.
            let cert = match identity::open_device(d) {
                Err(e) if e.reason.is_too_new() => continue,
                other => other.map_err(bad)?,
            };
            if !identity::same(&cert.root, &body.fingerprint) {
                return Err(Reason::BadCard.into());
            }
            unknown |= identity::check_device_also(&cert, d, &listed).map_err(bad)?;
            devices.insert(cert.device.clone(), (cert, d.clone()));
        }
        let mut revoked = BTreeMap::new();
        for d in &body.revoked {
            let r = identity::open_revocation(d).map_err(bad)?;
            if !identity::same(&r.root, &body.fingerprint) {
                return Err(Reason::BadCard.into());
            }
            // D792 (spec §28.2): the card's `also` covers it; an `also` of its own, when there, must be whole.
            if !d.also.is_empty() {
                unknown |= d.check_also(identity::REVOKE, &listed).map_err(bad)?.unknown;
            }
            revoked.insert(d.signature.clone(), (r, d.clone()));
        }
        let mut previous = BTreeMap::new();
        for d in &body.previous {
            let r = identity::open_rotation(d).map_err(bad)?;
            previous.insert(d.signature.clone(), (r, d.clone()));
        }
        // Every key change leads, through the others, to this root.
        let olds: std::collections::HashSet<String> = previous.values().map(|(r, _)| identity::compact(&r.old)).collect();
        if previous.values().any(|(r, _)| !identity::same(&r.new, &body.fingerprint) && !olds.contains(&identity::compact(&r.new))) {
            return Err(Reason::BadCard.into());
        }
        Ok(Person {
            kind: body.kind,
            name: body.name,
            org: body.org,
            // D781: as worked out from the key (checked above to be the same), not as the card wrote it.
            root: keys::fingerprint(&body.root_key).unwrap_or(body.fingerprint),
            root_key: body.root_key,
            serial: body.serial,
            updated_at: body.updated_at,
            card: c.clone(),
            devices,
            revoked,
            previous,
            root_keys,
            also_unknown: unknown,
            algs,
        })
    }

    /// Every root this one was before (from its key changes).
    pub fn previous_roots(&self) -> Vec<String> {
        self.previous.values().map(|(r, _)| r.old.clone()).collect()
    }

    /// Whether `root` is this root or one it was before.
    pub fn is_or_was(&self, root: &str) -> bool {
        identity::same(&self.root, root) || self.previous.values().any(|(r, _)| identity::same(&r.old, root))
    }

    /// How this card relates to a root known before.
    pub fn relation(&self, old_root: &str) -> Relation {
        if identity::same(&self.root, old_root) {
            Relation::Same
        } else if self.previous.values().any(|(r, _)| identity::same(&r.old, old_root)) {
            Relation::Rotated
        } else {
            Relation::Other
        }
    }

    /// D811 (spec §28.2): each key change on this card from `old_root`, with the locks that signed it — the old first
    /// generation's key, then every key of its `also` whose signature on the same text checks out (an `also` that does
    /// not check is left out, not trusted). The reader compares them with the later root keys it pinned for `old_root`.
    pub fn rotations_from(&self, old_root: &str) -> Vec<(Rotation, Vec<String>)> {
        self.previous
            .values()
            .filter(|(r, _)| identity::same(&r.old, old_root))
            .map(|(r, d)| {
                let m = crate::doc::message_of(identity::ROTATE, &d.signed);
                let mut signed = vec![r.old_key.clone()];
                for a in &d.also {
                    if !signed.contains(&a.key) && keys::verify(&a.key, &m, &a.signature) {
                        signed.push(a.key.clone());
                    }
                }
                (r.clone(), signed)
            })
            .collect()
    }

    /// Puts another card of the same root in: notes are put together; name and organisation follow the higher serial.
    /// Another root: refused (`BadCard`) — that is a key change, decided by whoever holds this view.
    pub fn merge(&mut self, other: &Person) -> Result<(), FormatError> {
        if !identity::same(&other.root, &self.root) {
            return Err(Reason::BadCard.into());
        }
        for (k, v) in &other.devices {
            self.devices.entry(k.clone()).or_insert_with(|| v.clone());
        }
        for (k, v) in &other.revoked {
            self.revoked.entry(k.clone()).or_insert_with(|| v.clone());
        }
        for (k, v) in &other.previous {
            self.previous.entry(k.clone()).or_insert_with(|| v.clone());
        }
        for k in &other.root_keys {
            if !self.root_keys.iter().any(|x| x.key == k.key) {
                self.root_keys.push(k.clone());
            }
        }
        self.also_unknown |= other.also_unknown;
        for a in &other.algs {
            if !self.algs.contains(a) {
                self.algs.push(a.clone());
            }
        }
        if other.serial > self.serial {
            self.serial = other.serial;
            self.name = other.name.clone();
            self.org = other.org.clone();
            self.updated_at = other.updated_at;
            self.card = other.card.clone();
        }
        Ok(())
    }

    /// When a device (`target: device`) or a membership (`member`) was revoked from; the earliest if several.
    pub fn revoked_at(&self, target: &str, id: &str) -> Option<i64> {
        self.revoked.values().filter(|(r, _)| r.target == target && identity::compact(&r.id) == identity::compact(id)).map(|(r, _)| r.at).min()
    }

    /// The revocations of `id` (as `target`), with their notes (D804: a revocation is kept as an original by its signed text).
    pub fn revocations(&self, target: &str, id: &str) -> Vec<&(Revocation, Doc)> {
        self.revoked.values().filter(|(r, _)| r.target == target && identity::compact(&r.id) == identity::compact(id)).collect()
    }

    /// Whether the merged notes are all in `card` (nothing to sign again).
    pub fn is_whole(&self) -> bool {
        match Person::open(&self.card) {
            Ok(p) => p.devices.len() == self.devices.len() && p.revoked.len() == self.revoked.len() && p.previous.len() == self.previous.len() && p.root_keys.len() == self.root_keys.len(),
            Err(_) => false,
        }
    }

    /// The body of a new card holding every merged note (serial: one more than any seen).
    pub fn body(&self, now: i64) -> CardBody {
        // D658: what the latest card holds beyond what this version writes is kept.
        let rest = self.card.doc().body::<CardBody>().map(|b| b.rest).unwrap_or_default();
        let mut b = CardBody {
            kind: self.kind.clone(),
            name: self.name.clone(),
            org: self.org.clone(),
            root_key: self.root_key.clone(),
            fingerprint: self.root.clone(),
            serial: self.serial + 1,
            updated_at: now,
            devices: self.devices.values().map(|(_, d)| d.clone()).collect(),
            revoked: self.revoked.values().map(|(_, d)| d.clone()).collect(),
            previous: self.previous.values().map(|(_, d)| d.clone()).collect(),
            member_of: vec![],
            rest,
        };
        b.set_root_keys(&self.root_keys);
        b
    }

    /// The notes not in `card` (kept beside it so the merged view survives being stored: `{card, extra}`).
    pub fn extra(&self) -> Vec<Doc> {
        let Ok(p) = Person::open(&self.card) else { return vec![] };
        let mut out = Vec::new();
        out.extend(self.devices.iter().filter(|(k, _)| !p.devices.contains_key(*k)).map(|(_, (_, d))| d.clone()));
        out.extend(self.revoked.iter().filter(|(k, _)| !p.revoked.contains_key(*k)).map(|(_, (_, d))| d.clone()));
        out.extend(self.previous.iter().filter(|(k, _)| !p.previous.contains_key(*k)).map(|(_, (_, d))| d.clone()));
        out
    }

    /// A stored view back: the card, then each extra note checked and put in (notes of another root are dropped).
    pub fn from_stored(card: &Card2, extra: &[Doc]) -> Result<Person, FormatError> {
        let mut p = Person::open(card)?;
        for d in extra {
            if let Ok(c) = identity::open_device(d) {
                if identity::same(&c.root, &p.root) {
                    p.devices.entry(c.device.clone()).or_insert((c, d.clone()));
                }
            } else if let Ok(r) = identity::open_revocation(d) {
                if identity::same(&r.root, &p.root) {
                    p.revoked.entry(d.signature.clone()).or_insert((r, d.clone()));
                }
            } else if let Ok(r) = identity::open_rotation(d) {
                if identity::same(&r.new, &p.root) || p.previous.values().any(|(x, _)| identity::same(&x.old, &r.new)) {
                    p.previous.entry(d.signature.clone()).or_insert((r, d.clone()));
                }
            }
        }
        Ok(p)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::identity::{DEVICE, REVOKE, ROTATE};
    use crate::keys::test_key::TestSigner;

    pub fn fp(k: &TestSigner) -> String {
        keys::fingerprint(&k.public_key()).unwrap()
    }

    pub fn cert(root: &TestSigner, dev: &TestSigner, since: i64) -> Doc {
        let c = DeviceCert {
            root: fp(root),
            root_key: root.public_key(),
            device: fp(dev),
            name: "Mac".into(),
            sign_key: dev.public_key(),
            box_key: "11".repeat(32),
            since,
            issued: since,
            former_ids: vec![], ..Default::default()
        };
        Doc::make(&c, DEVICE, root).unwrap()
    }

    pub fn revoke(root: &TestSigner, dev: &TestSigner, at: i64) -> Doc {
        let r = Revocation { root: fp(root), root_key: root.public_key(), target: "device".into(), id: fp(dev), at, reason: "lost".into(), issued: at };
        Doc::make(&r, REVOKE, root).unwrap()
    }

    /// D642: a fingerprint as another writer may put it: lower case, spaces doubled, a tab, spaces around.
    pub fn loose(fp: &str) -> String {
        format!(" {} \t", fp.to_lowercase().replace(' ', "  "))
    }

    /// A card whose own fingerprint is written [`loose`]ly (`make` writes the canonical form).
    pub fn loose_card(root: &TestSigner, body: &CardBody) -> Card2 {
        let mut b = body.clone();
        b.root_key = root.public_key();
        b.fingerprint = loose(&fp(root));
        let d = Doc::make(&b, DOMAIN, root).unwrap();
        Card2 { format: CARD_FORMAT_2, signed: d.signed, signature: d.signature, also: d.also }
    }

    pub fn body(name: &str, serial: u64, devices: Vec<Doc>, revoked: Vec<Doc>, previous: Vec<Doc>) -> CardBody {
        CardBody { kind: "person".into(), name: name.into(), org: String::new(), root_key: String::new(), fingerprint: String::new(), serial, updated_at: 1, devices, revoked, previous, member_of: vec![], ..Default::default() }
    }

    #[test]
    fn a_card_is_checked_note_by_note() {
        let (root, d1, other) = (TestSigner::new(1), TestSigner::new(2), TestSigner::new(3));
        let c = make(&root, &body("Zhang", 1, vec![cert(&root, &d1, 5)], vec![], vec![])).unwrap();
        let AnyCard::V2(p) = read_any(&to_bytes(&c)).unwrap() else { panic!() };
        assert_eq!((p.name.as_str(), p.devices.len()), ("Zhang", 1));
        // A device certificate of another root inside.
        let bad = make(&root, &body("Zhang", 1, vec![cert(&other, &d1, 5)], vec![], vec![])).unwrap();
        assert_eq!(read_any(&to_bytes(&bad)).unwrap_err().reason, Reason::BadCard);
        // The card's own signature broken.
        let mut broken = c.clone();
        broken.signed = broken.signed.replace("Zhang", "Li");
        assert_eq!(read_any(&to_bytes(&broken)).unwrap_err().reason, Reason::BadCard);
        // Too new; format 1 still read.
        let mut v: serde_json::Value = serde_json::from_slice(&to_bytes(&c)).unwrap();
        v["format"] = serde_json::json!(3);
        assert_eq!(read_any(&serde_json::to_vec(&v).unwrap()).unwrap_err().reason, Reason::TooNew { what: "card", format: 3, known: 2 });
        let v1 = card::write(&root, "Zhang", "", 1).unwrap();
        assert!(matches!(read_any(&v1).unwrap(), AnyCard::V1(_)));
    }

    #[test]
    fn key_changes_must_lead_to_the_root() {
        let (old, new, stray, d) = (TestSigner::new(1), TestSigner::new(2), TestSigner::new(3), TestSigner::new(4));
        let rot = |a: &TestSigner, b: &TestSigner| Doc::make(&Rotation { old: fp(a), old_key: a.public_key(), new: fp(b), new_key: b.public_key(), at: 1, reason: "routine".into() }, ROTATE, a).unwrap();
        let ok = make(&new, &body("Z", 1, vec![cert(&new, &d, 1)], vec![], vec![rot(&old, &new), rot(&stray, &old)])).unwrap();
        let p = Person::open(&ok).unwrap();
        assert_eq!(p.relation(&fp(&old)), Relation::Rotated);
        assert_eq!(p.relation(&fp(&stray)), Relation::Rotated);
        assert_eq!(p.relation(&fp(&new)), Relation::Same);
        assert_eq!(p.relation(&fp(&d)), Relation::Other);
        // A key change to some other root.
        let bad = make(&new, &body("Z", 1, vec![], vec![], vec![rot(&old, &stray)])).unwrap();
        assert!(Person::open(&bad).is_err());
    }

    #[test]
    fn cards_merge_and_revocations_never_go_away() {
        let (root, a, b) = (TestSigner::new(1), TestSigner::new(2), TestSigner::new(3));
        // Two machines each added a device (both serial 2).
        let ca = make(&root, &body("Zhang", 2, vec![cert(&root, &a, 1)], vec![], vec![])).unwrap();
        let cb = make(&root, &body("Zhang B", 2, vec![cert(&root, &b, 1)], vec![revoke(&root, &a, 9)], vec![])).unwrap();
        let mut p = Person::open(&ca).unwrap();
        p.merge(&Person::open(&cb).unwrap()).unwrap();
        assert_eq!(p.devices.len(), 2);
        assert_eq!(p.revoked_at("device", &fp(&a)), Some(9));
        assert_eq!(p.name, "Zhang", "same serial: the name stays");
        assert!(!p.is_whole());
        // An older card brings nothing back and does not take the name.
        let older = make(&root, &body("Old name", 1, vec![cert(&root, &a, 1)], vec![], vec![])).unwrap();
        p.merge(&Person::open(&older).unwrap()).unwrap();
        assert_eq!((p.revoked_at("device", &fp(&a)), p.name.as_str()), (Some(9), "Zhang"));
        // Stored as card + extra and read back: the same view.
        let back = Person::from_stored(&p.card, &p.extra()).unwrap();
        assert_eq!((back.devices.len(), back.revoked.len()), (2, 1));
        // Signed again: one card holds it all, serial one more.
        let whole = make(&root, &p.body(5)).unwrap();
        let w = Person::open(&whole).unwrap();
        assert_eq!((w.serial, w.devices.len(), w.revoked.len()), (3, 2, 1));
        // Another root does not merge.
        let stranger = make(&a, &body("X", 1, vec![], vec![], vec![])).unwrap();
        assert!(p.merge(&Person::open(&stranger).unwrap()).is_err());
    }

    #[test]
    fn roots_are_compared_spaces_out_and_case_ignored() {
        // D642: the card's own fingerprint and a key change written in lower case, with more spaces.
        let (old, new, d) = (TestSigner::new(1), TestSigner::new(2), TestSigner::new(4));
        let rot = Doc::make(&Rotation { old: loose(&fp(&old)), old_key: old.public_key(), new: loose(&fp(&new)), new_key: new.public_key(), at: 1, reason: "routine".into() }, ROTATE, &old).unwrap();
        let c = loose_card(&new, &body("Z", 1, vec![cert(&new, &d, 1)], vec![revoke(&new, &d, 9)], vec![rot]));
        let mut p = Person::open(&c).unwrap();
        assert_eq!((p.devices.len(), p.revoked.len(), p.previous.len()), (1, 1, 1));
        assert_eq!(p.relation(&fp(&new)), Relation::Same);
        assert_eq!(p.relation(&fp(&old)), Relation::Rotated);
        assert!(p.is_or_was(&fp(&old)) && p.is_or_was(&loose(&fp(&new))));
        // Merged with a card written the canonical way, and stored as that card + extra notes.
        p.merge(&Person::open(&make(&new, &body("Z", 2, vec![], vec![], vec![])).unwrap()).unwrap()).unwrap();
        let back = Person::from_stored(&p.card, &p.extra()).unwrap();
        assert_eq!((back.devices.len(), back.revoked.len(), back.previous.len()), (1, 1, 1));
    }

    #[test]
    fn what_is_read_from_a_card_holds_its_fingerprints_the_canonical_way() {
        // D781: whatever compares them later (the kernel, the main process) need not normalise them again.
        let (old, new, d) = (TestSigner::new(1), TestSigner::new(2), TestSigner::new(4));
        let rot = Doc::make(&Rotation { old: loose(&fp(&old)), old_key: old.public_key(), new: loose(&fp(&new)), new_key: new.public_key(), at: 1, reason: "routine".into() }, ROTATE, &old).unwrap();
        let mut c = identity::open_device(&cert(&new, &d, 1)).unwrap();
        c.root = loose(&c.root);
        c.device = loose(&c.device);
        let loose_cert = Doc::make(&c, identity::DEVICE, &new).unwrap();
        let rev = Doc::make(&Revocation { root: loose(&fp(&new)), root_key: new.public_key(), target: "device".into(), id: fp(&d), at: 9, reason: String::new(), issued: 9 }, identity::REVOKE, &new).unwrap();
        let p = Person::open(&loose_card(&new, &body("Z", 1, vec![loose_cert], vec![rev], vec![rot]))).unwrap();
        assert_eq!(p.root, fp(&new));
        assert_eq!(p.previous_roots(), vec![fp(&old)]);
        let (dc, _) = p.devices.values().next().unwrap();
        assert_eq!((dc.root.as_str(), dc.device.as_str()), (fp(&new).as_str(), fp(&d).as_str()));
        assert!(p.devices.contains_key(&fp(&d)));
        assert_eq!(p.revoked.values().next().unwrap().0.root, fp(&new));
        let (r, _) = p.previous.values().next().unwrap();
        assert_eq!((r.old.as_str(), r.new.as_str()), (fp(&old).as_str(), fp(&new).as_str()));
        // A card of format 1 too.
        let mut v1 = card::make(&old, "Old", "", 1).unwrap();
        v1.fingerprint = loose(&v1.fingerprint);
        assert_eq!(card::read(&card::to_bytes(&v1)).unwrap().fingerprint, fp(&old));
        // And a fingerprint written any way, by itself.
        assert_eq!(identity::canonical(&loose(&fp(&old))), fp(&old));
        assert_eq!(identity::canonical("not one"), "not one");
    }
}
