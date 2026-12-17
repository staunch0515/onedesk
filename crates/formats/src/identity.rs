//! The notes of a person's (or an organisation's) identity (stage 2 §6.2–§6.7): device certificates, revocations, key
//! changes, memberships and login requests. Each is a [`Doc`] signed by the key the table of §6.1 names; opening one
//! checks that signature and the note's own consistency (fingerprints that match their keys, and so on).
//!
//! Words for people (stage 2 §1, §5) are not here: these names are for the code and the specification only.

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::b32;
use crate::doc::Doc;
use crate::error::{FormatError, Reason};
use crate::envelope;
use crate::keys;

pub const DEVICE: &str = "onedesk-device/1";
pub const REVOKE: &str = "onedesk-revoke/1";
pub const ROTATE: &str = "onedesk-rotate/1";
pub const MEMBER: &str = "onedesk-member/1";
pub const PAIR: &str = "onedesk-pair/1";
/// 7-5 §9.1 (D661, spec §28.2): a device asks for its key of a later algorithm to go into its certificate.
pub const LATER_KEY: &str = "onedesk-later-key/1";
/// 8-0 §7.2 (D865, spec §32.3): a device asks for its receiving key of a later suite to go into its certificate.
pub const LATER_BOX: &str = "onedesk-later-box/1";

/// Longest device name (characters).
pub const MAX_NAME: usize = 100;

/// What a member may do in an organisation's name.
/// 7-0 §7.8 (D621): `attest` — witnessing a volume of proofs in the organisation's name.
/// Stage 7 §13 (D740): `books` — keeping the organisation's books (its members pages take effect by it).
pub const MAY: &[&str] = &["publish", "stamp", "letters", "attest", "books"];

fn schema(what: &'static str) -> FormatError {
    Reason::Schema(what).into()
}

/// A fingerprint with its spaces taken out and in lower case: how actors and file names write it.
pub fn compact(fingerprint: &str) -> String {
    fingerprint.chars().filter(|c| !c.is_whitespace()).collect::<String>().to_lowercase()
}

/// D781: a fingerprint written the canonical way (8 groups of 4 upper-case hex digits, one space between), however
/// it was spaced or cased; what is not a fingerprint (not 32 hex digits once spaces are out) is given back as it was.
pub fn canonical(fingerprint: &str) -> String {
    let c = compact(fingerprint).to_uppercase();
    if c.len() != 32 || !c.bytes().all(|b| b.is_ascii_hexdigit()) {
        return fingerprint.to_string();
    }
    c.as_bytes().chunks(4).map(|g| String::from_utf8_lossy(g).into_owned()).collect::<Vec<_>>().join(" ")
}

/// D642: whether two fingerprints are the same: compared as [`compact`] writes them (spaces out, case ignored).
pub fn same(a: &str, b: &str) -> bool {
    compact(a) == compact(b)
}

/// Whether `key` (hex) is an X25519 public key: 32 bytes.
pub fn is_box_key(key: &str) -> bool {
    keys::unhex(key).is_some_and(|b| b.len() == 32)
}

fn key_matches(fp: &str, key: &str) -> bool {
    keys::is_public_key(key) && keys::fingerprint(key).is_some_and(|f| same(&f, fp))
}

/// D781: a fingerprint read from someone else's document, once [`key_matches`] said it is its key's, written the
/// canonical way (as worked out from the key): whatever is compared with it later need not normalise it again.
fn canonical_of(fp: &mut String, key: &str) {
    if let Some(f) = keys::fingerprint(key) {
        *fp = f;
    }
}

fn name_ok(n: &str) -> bool {
    !n.trim().is_empty() && n.chars().count() <= MAX_NAME
}

/* ------------------------------------------------------------------ device certificate */

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct DeviceCert {
    pub root: String,
    pub root_key: String,
    pub device: String,
    pub name: String,
    pub sign_key: String,
    pub box_key: String,
    pub since: i64,
    pub issued: i64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub former_ids: Vec<String>,
    /// Every other key, kept as it was (D658) — `signKeys` and `boxKeys` (spec §28.1) among them.
    #[serde(flatten)]
    pub rest: serde_json::Map<String, serde_json::Value>,
}

/// One key of a later algorithm a device certificate lists (`signKeys`, `boxKeys`; spec §28.1).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeyItem {
    pub key: String,
}

impl DeviceCert {
    fn listed(&self, name: &str) -> Result<Vec<String>, FormatError> {
        match self.rest.get(name) {
            None => Ok(vec![]),
            Some(v) => {
                let items: Vec<KeyItem> = serde_json::from_value(v.clone()).map_err(|_| schema("device"))?;
                // Only later algorithms here: the first generation's keys are `signKey` and `boxKey`.
                if items.iter().any(|k| keys::named_alg(&k.key).is_none()) || !crate::doc::one_per_algorithm(items.iter().map(|k| k.key.as_str())) {
                    return Err(schema("device"));
                }
                Ok(items.into_iter().map(|k| k.key).collect())
            }
        }
    }
    /// `signKeys`: the device's signing keys of later algorithms (D657).
    pub fn sign_keys(&self) -> Result<Vec<String>, FormatError> {
        self.listed("signKeys")
    }
    /// `boxKeys`: the device's receiving keys of later suites (8-0 §7.1, D864), one per suite. Those of suites not
    /// known here are kept as they are.
    pub fn box_keys(&self) -> Result<Vec<String>, FormatError> {
        self.listed("boxKeys")
    }
    /// Every receiving key of a suite known here: `(suite, key)`, the first generation's (`boxKey`) first.
    pub fn receiving_keys(&self) -> Vec<(&'static str, String)> {
        let mut out = vec![(envelope::SUITE, self.box_key.clone())];
        for k in self.box_keys().unwrap_or_default() {
            if let Some(s) = envelope::SUITES.iter().find(|s| envelope::suite_of_key(&k) == Some(**s)) {
                out.push((s, k));
            }
        }
        out
    }
    /// D920 (spec §12.5, §32.3): `false` when the device opens nothing (a browser of the web version, whose host
    /// device opens and signs for it): nothing is sealed to it, it gets no book keys, and it counts neither for `weak`
    /// nor for rekeying. Absent: it receives. The only value written is `false`.
    pub fn receives(&self) -> bool {
        self.rest.get("receives") != Some(&serde_json::Value::Bool(false))
    }
    /// D920: marks the device as opening nothing (`receives: false`), or takes the mark away.
    pub fn set_receives(&mut self, receives: bool) {
        if receives {
            self.rest.remove("receives");
        } else {
            self.rest.insert("receives".into(), serde_json::Value::Bool(false));
        }
    }
    pub fn set_sign_keys(&mut self, keys: &[String]) {
        let items: Vec<KeyItem> = keys.iter().map(|k| KeyItem { key: k.clone() }).collect();
        self.rest.insert("signKeys".into(), serde_json::to_value(items).unwrap_or_default());
    }
    /// D865: `boxKeys` written as `keys` (none: the key taken out).
    pub fn set_box_keys(&mut self, keys: &[String]) {
        if keys.is_empty() {
            self.rest.remove("boxKeys");
            return;
        }
        let items: Vec<KeyItem> = keys.iter().map(|k| KeyItem { key: k.clone() }).collect();
        self.rest.insert("boxKeys".into(), serde_json::to_value(items).unwrap_or_default());
    }

    fn check(self) -> Result<Self, FormatError> {
        self.sign_keys()?;
        // D920: `receives`, when there, is `false`.
        if self.rest.get("receives").is_some_and(|v| v != &serde_json::Value::Bool(false)) {
            return Err(schema("device"));
        }
        // 8-0 §7.1 (D864): a receiving key of a suite known here must be one of it.
        if self.box_keys()?.iter().any(|k| envelope::suite_of_key(k).is_some_and(envelope::is_known_suite) && !envelope::is_box_key_known(k)) {
            return Err(schema("device"));
        }
        keys::known_algs(&[&self.root_key, &self.sign_key, &self.box_key])?;
        if !key_matches(&self.root, &self.root_key) || !key_matches(&self.device, &self.sign_key) || !is_box_key(&self.box_key) || !name_ok(&self.name) {
            return Err(schema("device"));
        }
        Ok(self)
    }
}

/// D657, D792 (spec §28.2): a device certificate that lists keys of later algorithms is signed besides by each of its
/// root's later keys `root_keys` (from the card). One that lists none needs none here (a signature block may still ask
/// for it, see `seal::verify_block`), but an `also` it carries must be whole: every known root key, none else. Whether
/// some key was of an algorithm not known here.
pub fn check_device_also(cert: &DeviceCert, d: &Doc, root_keys: &[String]) -> Result<bool, FormatError> {
    // 8-0 (D876): receiving keys (`boxKeys`) alone ask for nothing here — they sign nothing, and the card's own `also`
    // vouches for the certificates it lists. Otherwise every signature made before the person got a later root key would
    // stop counting once the device lists the new lock.
    if cert.sign_keys()?.is_empty() && (d.also.is_empty() || !cert.box_keys()?.is_empty()) {
        return Ok(false);
    }
    let seen = d.check_also(DEVICE, root_keys)?;
    let unknown_own = cert.sign_keys()?.iter().any(|k| !keys::is_known(keys::alg_of(k)));
    Ok(seen.unknown || unknown_own)
}

/// A device certificate, checked against the root key it names.
pub fn open_device(d: &Doc) -> Result<DeviceCert, FormatError> {
    let c: DeviceCert = d.body()?;
    let mut c = c.check()?;
    d.open::<DeviceCert>(DEVICE, &c.root_key)?;
    canonical_of(&mut c.root, &c.root_key);
    canonical_of(&mut c.device, &c.sign_key);
    Ok(c)
}

/* ------------------------------------------------------------------ revocation */

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Revocation {
    pub root: String,
    pub root_key: String,
    /// `device` or `member`.
    pub target: String,
    /// A device id, or a membership's id.
    pub id: String,
    /// From when (may be before `issued`: “from the day it was lost”).
    pub at: i64,
    #[serde(default)]
    pub reason: String,
    pub issued: i64,
}

pub fn open_revocation(d: &Doc) -> Result<Revocation, FormatError> {
    let mut r: Revocation = d.body()?;
    keys::known_algs(&[&r.root_key])?;
    if !key_matches(&r.root, &r.root_key) || !matches!(r.target.as_str(), "device" | "member") || r.id.is_empty() {
        return Err(schema("revocation"));
    }
    d.open::<Revocation>(REVOKE, &r.root_key)?;
    canonical_of(&mut r.root, &r.root_key);
    Ok(r)
}

/* ------------------------------------------------------------------ key change */

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Rotation {
    pub old: String,
    pub old_key: String,
    pub new: String,
    pub new_key: String,
    pub at: i64,
    /// `suspected`, `lostCustodian`, `merged`, `routine`.
    pub reason: String,
}

/// A key change, checked against the OLD key (which signs it).
pub fn open_rotation(d: &Doc) -> Result<Rotation, FormatError> {
    let mut r: Rotation = d.body()?;
    keys::known_algs(&[&r.old_key, &r.new_key])?;
    if !key_matches(&r.old, &r.old_key) || !key_matches(&r.new, &r.new_key) || same(&r.old, &r.new) {
        return Err(schema("rotation"));
    }
    d.open::<Rotation>(ROTATE, &r.old_key)?;
    canonical_of(&mut r.old, &r.old_key);
    canonical_of(&mut r.new, &r.new_key);
    Ok(r)
}

/* ------------------------------------------------------------------ membership */

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Membership {
    pub id: String,
    pub org: String,
    pub org_key: String,
    pub org_name: String,
    pub member: String,
    pub member_key: String,
    pub member_name: String,
    #[serde(default)]
    pub title: String,
    pub may: Vec<String>,
    pub since: i64,
    pub until: Option<i64>,
    pub issued: i64,
}

impl Membership {
    /// Whether it lets its member do `action` at `at`.
    pub fn allows(&self, action: &str, at: i64) -> Result<(), Reason> {
        // D849: a shared box's files (`sync`) are signed in an organisation's name with its `books` right.
        let need = if action == "sync" { "books" } else { action };
        if !self.may.iter().any(|m| m == need) {
            return Err(Reason::NotMember);
        }
        if at < self.since || self.until.is_some_and(|u| at > u) {
            return Err(Reason::MemberExpired);
        }
        Ok(())
    }
}

/// A membership, checked against the organisation's key.
pub fn open_membership(d: &Doc) -> Result<Membership, FormatError> {
    let mut m: Membership = d.body()?;
    keys::known_algs(&[&m.org_key, &m.member_key])?;
    if !key_matches(&m.org, &m.org_key) || !key_matches(&m.member, &m.member_key) || m.may.is_empty() || m.may.iter().any(|x| !MAY.contains(&x.as_str())) || m.id.is_empty() {
        return Err(schema("membership"));
    }
    d.open::<Membership>(MEMBER, &m.org_key)?;
    canonical_of(&mut m.org, &m.org_key);
    canonical_of(&mut m.member, &m.member_key);
    Ok(m)
}

/* ------------------------------------------------------------------ login request */

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PairRequest {
    /// The identity number to join.
    pub number: String,
    /// The new device's name.
    pub name: String,
    pub sign_key: String,
    pub box_key: String,
    pub at: i64,
    /// 8-0 §7.2 item 5 (D865): the new device's receiving keys of later suites, written as a certificate's `boxKeys`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub box_keys: Vec<KeyItem>,
    /// D920: `Some(false)` from a device that opens nothing (a browser of the web version); the custodian writes it
    /// into the certificate ([`DeviceCert::receives`]). The only value written is `false`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub receives: Option<bool>,
}

impl PairRequest {
    /// The new device's id.
    pub fn device(&self) -> String {
        keys::fingerprint(&self.sign_key).unwrap_or_default()
    }
}

/// A login request, checked against the new device's own key (it proves the key is in its hands).
pub fn open_pair(d: &Doc) -> Result<PairRequest, FormatError> {
    let p: PairRequest = d.body()?;
    if !keys::is_public_key(&p.sign_key) || !is_box_key(&p.box_key) || !name_ok(&p.name) || p.number.is_empty() || p.receives == Some(true) {
        return Err(schema("pair"));
    }
    let later = p.box_keys.iter().map(|k| k.key.as_str());
    if p.box_keys.iter().any(|k| keys::named_alg(&k.key).is_none() || (envelope::suite_of_key(&k.key).is_some_and(envelope::is_known_suite) && !envelope::is_box_key_known(&k.key))) || !crate::doc::one_per_algorithm(later) {
        return Err(schema("pair"));
    }
    d.open::<PairRequest>(PAIR, &p.sign_key)?;
    Ok(p)
}

/// 7-5 §9.1 (D661): a device's request to have `key` (a later algorithm's) listed in its certificate: signed by the
/// device's first-generation key, and by `key` itself in `also` (it holds it).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LaterKeyRequest {
    pub device: String,
    pub key: String,
    pub at: i64,
}

/// Opens a later-key request against the device's certificate: signed by its key, and by the key asked for.
pub fn open_later_key(d: &Doc, cert: &DeviceCert) -> Result<LaterKeyRequest, FormatError> {
    let r: LaterKeyRequest = d.open(LATER_KEY, &cert.sign_key)?;
    // D794 (spec §28.1, §18.1 R2): a key of an algorithm this reader does not know is too new, not wrong.
    if let Some(alg) = keys::named_alg(&r.key).filter(|a| *a != "ed25519" && !keys::is_known(a)) {
        return Err(Reason::TooNewAlg(alg.to_string()).into());
    }
    if !same(&r.device, &cert.device) || keys::named_alg(&r.key).is_none() || !keys::is_public_key(&r.key) {
        return Err(schema("laterKey"));
    }
    let seen = d.check_also(LATER_KEY, std::slice::from_ref(&r.key))?;
    if seen.unknown || d.also.len() != 1 {
        return Err(schema("laterKey"));
    }
    Ok(r)
}

/// 8-0 §7.2 (D865): a device's request to have its receiving key `key` of a later suite listed in its certificate.
/// Signed by the device's signing key and, in `also`, by each of its later signing keys (V4a); a receiving key cannot
/// sign, so it does not sign itself.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LaterBoxRequest {
    pub device: String,
    pub key: String,
    pub at: i64,
}

/// Opens a later-box request against the device's certificate. A suite not known here: `tooNew` (`alg`).
pub fn open_later_box(d: &Doc, cert: &DeviceCert) -> Result<LaterBoxRequest, FormatError> {
    let r: LaterBoxRequest = d.open(LATER_BOX, &cert.sign_key)?;
    let suite = keys::named_alg(&r.key).ok_or_else(|| schema("laterBox"))?;
    if !envelope::is_known_suite(suite) {
        return Err(Reason::TooNewAlg(suite.to_string()).into());
    }
    if !same(&r.device, &cert.device) || suite == envelope::SUITE || !envelope::is_box_key_known(&r.key) {
        return Err(schema("laterBox"));
    }
    d.check_also(LATER_BOX, &cert.sign_keys()?)?;
    Ok(r)
}

/// The check code both screens show (§6.7): the first 60 bits of SHA-256 of the device id, 12 characters in 3 groups.
pub fn check_code(device_id: &str) -> String {
    b32::grouped(&b32::encode_bits(&Sha256::digest(compact(device_id).as_bytes()), 12), 4)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keys::test_key::TestSigner;
    use crate::keys::Signer;

    pub(crate) fn cert(root: &TestSigner, dev: &TestSigner, since: i64) -> Doc {
        let c = DeviceCert {
            root: keys::fingerprint(&root.public_key()).unwrap(),
            root_key: root.public_key(),
            device: keys::fingerprint(&dev.public_key()).unwrap(),
            name: "Mac".into(),
            sign_key: dev.public_key(),
            box_key: "11".repeat(32),
            since,
            issued: since,
            former_ids: vec![], ..Default::default()
        };
        Doc::make(&c, DEVICE, root).unwrap()
    }

    #[test]
    fn notes_open_only_when_signed_by_their_key() {
        let (root, dev, other) = (TestSigner::new(1), TestSigner::new(2), TestSigner::new(3));
        let d = cert(&root, &dev, 5);
        assert_eq!(open_device(&d).unwrap().since, 5);
        // Signed by another key than the root it names.
        let mut c: DeviceCert = d.body().unwrap();
        c.since = 6;
        assert_eq!(open_device(&Doc::make(&c, DEVICE, &other).unwrap()).unwrap_err().reason, Reason::BadSignature);
        // The device id is not its key's fingerprint.
        c.device = keys::fingerprint(&other.public_key()).unwrap();
        assert_eq!(open_device(&Doc::make(&c, DEVICE, &root).unwrap()).unwrap_err().reason, Reason::Schema("device"));
        // A required key missing.
        let mut v: serde_json::Value = serde_json::from_str(&d.signed).unwrap();
        v.as_object_mut().unwrap().remove("boxKey");
        assert!(matches!(open_device(&Doc::make(&v, DEVICE, &root).unwrap()).unwrap_err().reason, Reason::Schema(_)));

        let rot = Rotation {
            old: keys::fingerprint(&root.public_key()).unwrap(),
            old_key: root.public_key(),
            new: keys::fingerprint(&other.public_key()).unwrap(),
            new_key: other.public_key(),
            at: 1,
            reason: "routine".into(),
        };
        assert!(open_rotation(&Doc::make(&rot, ROTATE, &root).unwrap()).is_ok());
        assert_eq!(open_rotation(&Doc::make(&rot, ROTATE, &other).unwrap()).unwrap_err().reason, Reason::BadSignature);

        let p = PairRequest { number: "K7Q2M4XH".into(), name: "New".into(), sign_key: dev.public_key(), box_key: "22".repeat(32), at: 1, box_keys: vec![], receives: None };
        assert!(open_pair(&Doc::make(&p, PAIR, &dev).unwrap()).is_ok());
        assert!(open_pair(&Doc::make(&p, PAIR, &other).unwrap()).is_err());
        let code = check_code(&p.device());
        assert_eq!(code.len(), 14);
        assert_eq!(code, check_code(&p.device().to_lowercase()));
    }

    #[test]
    fn membership_rules() {
        let (org, me) = (TestSigner::new(4), TestSigner::new(5));
        let m = Membership {
            id: "a".repeat(32),
            org: keys::fingerprint(&org.public_key()).unwrap(),
            org_key: org.public_key(),
            org_name: "OneDesk".into(),
            member: keys::fingerprint(&me.public_key()).unwrap(),
            member_key: me.public_key(),
            member_name: "Me".into(),
            title: String::new(),
            may: vec!["publish".into()],
            since: 10,
            until: Some(20),
            issued: 10,
        };
        let opened = open_membership(&Doc::make(&m, MEMBER, &org).unwrap()).unwrap();
        assert_eq!(opened.allows("publish", 15), Ok(()));
        assert_eq!(opened.allows("stamp", 15), Err(Reason::NotMember));
        assert_eq!(opened.allows("publish", 21), Err(Reason::MemberExpired));
        assert_eq!(opened.allows("publish", 9), Err(Reason::MemberExpired));
        let mut bad = m.clone();
        bad.may = vec!["anything".into()];
        assert!(open_membership(&Doc::make(&bad, MEMBER, &org).unwrap()).is_err());
    }

    #[test]
    fn fingerprints_are_compared_spaces_out_and_case_ignored() {
        // D642: a writer may put a fingerprint in lower case or with other spaces; the reader still knows it.
        let loose = crate::card2::tests::loose;
        let (root, dev) = (TestSigner::new(1), TestSigner::new(2));
        let mut c: DeviceCert = cert(&root, &dev, 5).body().unwrap();
        c.root = loose(&c.root);
        c.device = loose(&c.device);
        assert!(open_device(&Doc::make(&c, DEVICE, &root).unwrap()).is_ok());
        // A key change to the same root, only written otherwise, is no change.
        let (fp, other) = (keys::fingerprint(&root.public_key()).unwrap(), TestSigner::new(3));
        let rot = |new: String, new_key: String| Rotation { old: fp.clone(), old_key: root.public_key(), new, new_key, at: 1, reason: "routine".into() };
        assert!(open_rotation(&Doc::make(&rot(loose(&keys::fingerprint(&other.public_key()).unwrap()), other.public_key()), ROTATE, &root).unwrap()).is_ok());
        assert_eq!(open_rotation(&Doc::make(&rot(loose(&fp), root.public_key()), ROTATE, &root).unwrap()).unwrap_err().reason, Reason::Schema("rotation"));
        assert!(same("ABCD 1234", " abcd1234\t") && !same("ABCD 1234", "ABCD 1235"));
    }

    fn xwing(seed: u8) -> String {
        envelope::box_public_of(envelope::XWING, &[seed; 32]).unwrap()
    }

    #[test]
    fn box_keys_one_per_suite_and_of_the_right_shape() {
        let (root, dev) = (TestSigner::new(1), TestSigner::new(2));
        let mut c: DeviceCert = cert(&root, &dev, 5).body().unwrap();
        c.set_box_keys(&[xwing(7)]);
        let opened = open_device(&Doc::make(&c, DEVICE, &root).unwrap()).unwrap();
        assert_eq!(opened.box_keys().unwrap(), vec![xwing(7)]);
        assert_eq!(opened.receiving_keys(), vec![(envelope::SUITE, "11".repeat(32)), (envelope::XWING, xwing(7))]);
        // Two of one suite.
        c.set_box_keys(&[xwing(7), xwing(8)]);
        assert_eq!(open_device(&Doc::make(&c, DEVICE, &root).unwrap()).unwrap_err().reason, Reason::Schema("device"));
        // A known suite's key cut short.
        c.set_box_keys(&[format!("{}:AAAA", envelope::XWING)]);
        assert_eq!(open_device(&Doc::make(&c, DEVICE, &root).unwrap()).unwrap_err().reason, Reason::Schema("device"));
        // A suite not known here: kept, not used.
        c.set_box_keys(&["test-kem:AAAA".into()]);
        let o = open_device(&Doc::make(&c, DEVICE, &root).unwrap()).unwrap();
        assert_eq!((o.box_keys().unwrap().len(), o.receiving_keys().len()), (1, 1));
        c.set_box_keys(&[]);
        assert!(!c.rest.contains_key("boxKeys"));
        // A login request may carry them.
        let mut p = PairRequest { number: "K".into(), name: "New".into(), sign_key: dev.public_key(), box_key: "22".repeat(32), at: 1, box_keys: vec![KeyItem { key: xwing(3) }], receives: None };
        assert_eq!(open_pair(&Doc::make(&p, PAIR, &dev).unwrap()).unwrap().box_keys[0].key, xwing(3));
        p.box_keys.push(KeyItem { key: xwing(4) });
        assert!(open_pair(&Doc::make(&p, PAIR, &dev).unwrap()).is_err(), "two of one suite");
        p.box_keys = vec![KeyItem { key: "22".repeat(32) }];
        assert!(open_pair(&Doc::make(&p, PAIR, &dev).unwrap()).is_err(), "the first generation is boxKey");
    }

    /// D920: `receives` is `false` or absent, on a certificate and on a login request.
    #[test]
    fn a_device_that_opens_nothing_says_so_with_false_only() {
        let (root, dev) = (TestSigner::new(1), TestSigner::new(2));
        let mut c: DeviceCert = cert(&root, &dev, 5).body().unwrap();
        assert!(c.receives());
        c.set_receives(false);
        let o = open_device(&Doc::make(&c, DEVICE, &root).unwrap()).unwrap();
        assert!(!o.receives());
        for bad in [serde_json::json!(true), serde_json::json!("no"), serde_json::json!(0)] {
            c.rest.insert("receives".into(), bad.clone());
            assert_eq!(open_device(&Doc::make(&c, DEVICE, &root).unwrap()).unwrap_err().reason, Reason::Schema("device"), "{bad}");
        }
        c.set_receives(true);
        assert!(!c.rest.contains_key("receives"));
        let mut p = PairRequest { number: "K".into(), name: "New".into(), sign_key: dev.public_key(), box_key: "22".repeat(32), at: 1, box_keys: vec![], receives: Some(false) };
        assert_eq!(open_pair(&Doc::make(&p, PAIR, &dev).unwrap()).unwrap().receives, Some(false));
        p.receives = Some(true);
        assert!(open_pair(&Doc::make(&p, PAIR, &dev).unwrap()).is_err());
    }

    #[test]
    fn a_later_box_request_opens_only_as_written() {
        let (root, dev, other) = (TestSigner::new(1), TestSigner::new(2), TestSigner::new(3));
        let c = open_device(&cert(&root, &dev, 5)).unwrap();
        let req = |key: String| LaterBoxRequest { device: c.device.clone(), key, at: 9 };
        assert_eq!(open_later_box(&Doc::make(&req(xwing(5)), LATER_BOX, &dev).unwrap(), &c).unwrap().key, xwing(5));
        // Signed by another device, or as another note.
        assert_eq!(open_later_box(&Doc::make(&req(xwing(5)), LATER_BOX, &other).unwrap(), &c).unwrap_err().reason, Reason::BadSignature);
        assert_eq!(open_later_box(&Doc::make(&req(xwing(5)), LATER_KEY, &dev).unwrap(), &c).unwrap_err().reason, Reason::BadSignature);
        // For another device; a key of the wrong length; the first generation's; a suite not known here.
        let mut r = req(xwing(5));
        r.device = keys::fingerprint(&other.public_key()).unwrap();
        assert_eq!(open_later_box(&Doc::make(&r, LATER_BOX, &dev).unwrap(), &c).unwrap_err().reason, Reason::Schema("laterBox"));
        assert_eq!(open_later_box(&Doc::make(&req(format!("{}:AAAA", envelope::XWING)), LATER_BOX, &dev).unwrap(), &c).unwrap_err().reason, Reason::Schema("laterBox"));
        assert_eq!(open_later_box(&Doc::make(&req("22".repeat(32)), LATER_BOX, &dev).unwrap(), &c).unwrap_err().reason, Reason::Schema("laterBox"));
        assert_eq!(open_later_box(&Doc::make(&req("test-kem:AAAA".into()), LATER_BOX, &dev).unwrap(), &c).unwrap_err().reason, Reason::TooNewAlg("test-kem".into()));
        // `also` by a key the device does not list.
        let d = Doc::make_also(&req(xwing(5)), LATER_BOX, &dev, &[&other]).unwrap();
        assert_eq!(open_later_box(&d, &c).unwrap_err().reason, Reason::BadSignature);
    }
}
