//! The signature block (stage 2 §10.1): `signature.json` format 2, and the signature a stamp keeps. A device signs; the
//! block carries the device's certificate, the signer's latest card (so news of revoked devices and key changes travels
//! with everything signed) and, in an organisation's name, the membership and the organisation's card.
//!
//! What is signed: `onedesk-sig/2`, then `as`, `at`, `device`, `member` lines, then the content's own message unchanged
//! (`onedesk-package/2…`, `onedesk-plugin/1…`, `onedesk-stamp/1…`).

use serde::{Deserialize, Serialize};

use crate::card2::{self, Card2, Person};
use crate::doc::{self, Also, Doc};
use crate::error::{FormatError, Reason};
use crate::identity::{self, DeviceCert, Membership};
use crate::sigfile::Signing;

pub const SEAL_FORMAT: u64 = 2;
pub const DOMAIN: &str = "onedesk-sig/2";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SealFile {
    pub format: u64,
    #[serde(rename = "as")]
    pub as_root: String,
    pub at: i64,
    pub device: Doc,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub member: Option<Doc>,
    /// A stamp's block (kept in the workspace) leaves the card out: it is checked against the cards kept there.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub card: Option<Card2>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub org_card: Option<Card2>,
    /// Shown only, not covered by the signature.
    #[serde(default)]
    pub publisher: String,
    pub signature: String,
    /// D657 (spec §28.1, V4a): the same message signed by the device's other keys (`signKeys`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub also: Vec<Also>,
}

/// Who signed, beyond the publisher (`Signing::Valid`'s key, fingerprint and name are those of `as`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct By {
    /// The person whose device signed (the root of the device certificate).
    pub person: String,
    pub person_key: String,
    pub person_name: String,
    pub device: String,
    pub device_name: String,
    /// `Some(org root)` when signed in an organisation's name, and the membership's id.
    pub org: Option<String>,
    pub member_id: Option<String>,
    pub at: i64,
    /// The device (or membership) was revoked after `at` (§10.2 V7): valid, but said so.
    pub revoked_later: bool,
    /// The cards carried, to be merged into what the reader keeps.
    pub card: Option<Card2>,
    pub org_card: Option<Card2>,
    /// D657: the algorithms that signed (the first signature's, then the `also` ones checked).
    pub algs: Vec<String>,
    /// Some key the device certificate or the card lists is of an algorithm not known here (passed over, 7-0 §4.5).
    pub also_unknown: bool,
    /// D805: in an organisation's name, the locks the membership stands on (the organisation's first generation, then
    /// its later root keys that signed in the membership's `also`). Empty otherwise. When all of them are retired the
    /// signing is unproven without an earlier proof, whatever signed the block itself.
    pub member_algs: Vec<String>,
}

/// What a device needs to sign: its key, its certificate, its person's latest card and, to sign in an organisation's
/// name, the membership and that organisation's card. The private key stays with whoever implements it.
pub trait Sealer {
    fn device(&self) -> &Doc;
    fn card(&self) -> &Card2;
    fn member(&self) -> Option<(&Doc, &Card2)>;
    /// Shown as `publisher`.
    fn name(&self) -> String;
    fn now(&self) -> i64;
    /// The signature that goes in `signature`: the first generation's, or — once it only checks (7-5 §9.1, second
    /// step) — a later algorithm's.
    fn sign(&self, message: &[u8]) -> Result<String, FormatError>;
    /// D657: the signatures of the device's other keys, for `also` (none by default).
    fn sign_also(&self, _message: &[u8]) -> Result<Vec<Also>, FormatError> {
        Ok(vec![])
    }
}

/// The bytes signed.
pub fn message(as_root: &str, at: i64, device: &str, member: Option<&str>, content: &[u8]) -> Vec<u8> {
    let mut s = format!("{DOMAIN}\nas {as_root}\nat {at}\ndevice {device}\n");
    if let Some(m) = member {
        s.push_str(&format!("member {m}\n"));
    }
    let mut out = s.into_bytes();
    out.extend_from_slice(content);
    out
}

/// A signature block over `content`. `with_cards: false` for a stamp (kept where the cards are).
pub fn make_block(sealer: &dyn Sealer, content: &[u8], with_cards: bool) -> Result<SealFile, FormatError> {
    let cert = identity::open_device(sealer.device())?;
    let member = sealer.member();
    let (as_root, member_id) = match member {
        Some((m, _)) => {
            let m = identity::open_membership(m)?;
            (m.org.clone(), Some(m.id))
        }
        None => (cert.root.clone(), None),
    };
    let at = sealer.now();
    let m = message(&as_root, at, &cert.device, member_id.as_deref(), content);
    let signature = sealer.sign(&m)?;
    let also = sealer.sign_also(&m)?;
    Ok(SealFile {
        format: SEAL_FORMAT,
        as_root,
        at,
        device: sealer.device().clone(),
        member: member.map(|(m, _)| m.clone()),
        card: with_cards.then(|| sealer.card().clone()),
        org_card: if with_cards { member.map(|(_, c)| c.clone()) } else { None },
        publisher: sealer.name(),
        signature,
        also,
    })
}

/// `signature.json` (format 2) for `content`.
pub fn make(sealer: &dyn Sealer, content: &[u8]) -> Result<Vec<u8>, FormatError> {
    serde_json::to_vec_pretty(&make_block(sealer, content, true)?).map_err(|e| FormatError::with(Reason::BadJson, e.to_string()))
}

/// The cards a reader already keeps, by root.
pub type Known<'a> = &'a dyn Fn(&str) -> Option<Person>;

fn no_cards(_: &str) -> Option<Person> {
    None
}

/// Checks a block (V1–V7) for `action` (`publish`, `stamp`, `letters`). `known` gives the reader's merged view of a
/// root, if any; the block's own cards are merged into it for the revocation check.
pub fn verify_block(s: &SealFile, content: &[u8], action: &str, known: Known) -> Signing {
    let invalid = |why| Signing::Invalid { why };
    // V2: the device certificate, and the card of its root.
    let cert = match identity::open_device(&s.device) {
        Ok(c) => c,
        // D599: a device of an algorithm not known here: made by a newer OneDesk.
        Err(e) if e.reason.is_too_new() => return invalid(e.reason),
        Err(_) => return invalid(Reason::BadSignature),
    };
    let person = match person_of(&cert.root, s.card.as_ref(), known) {
        Ok(p) => p,
        Err(why) => return invalid(why),
    };
    // V3: whose name it is signed in.
    let (as_key, as_name, member, org_view) = match &s.member {
        None => {
            if !identity::same(&s.as_root, &cert.root) {
                return invalid(Reason::BadSignature);
            }
            (cert.root_key.clone(), person.as_ref().map(|p| p.name.clone()).unwrap_or_else(|| s.publisher.clone()), None, None)
        }
        Some(m) => {
            let m = match identity::open_membership(m) {
                Ok(m) => m,
                Err(e) if e.reason.is_too_new() => return invalid(e.reason),
                Err(_) => return invalid(Reason::NotMember),
            };
            if !identity::same(&m.org, &s.as_root) || !identity::same(&m.member, &cert.root) {
                return invalid(Reason::NotMember);
            }
            let org = match person_of(&m.org, s.org_card.as_ref(), known) {
                Ok(p) => p,
                Err(why) => return invalid(why),
            };
            (m.org_key.clone(), org.as_ref().map(|p| p.name.clone()).unwrap_or_else(|| m.org_name.clone()), Some(m), org)
        }
    };
    // V4: the device's signature — by its first generation's key, or by its key of the signature's algorithm (D657).
    let msg = message(&s.as_root, s.at, &cert.device, member.as_ref().map(|m| m.id.as_str()), content);
    let Ok(sign_keys) = cert.sign_keys() else { return invalid(Reason::BadSignature) };
    let alg = crate::keys::alg_of(&s.signature).to_string();
    let signer = if alg == "ed25519" { Some(cert.sign_key.clone()) } else { sign_keys.iter().find(|k| crate::keys::alg_of(k) == alg).cloned() };
    let signer = match signer {
        Some(k) => k,
        // A later algorithm the certificate has no key of: unknown here, or simply not this device's.
        None if crate::keys::is_known(&alg) => return invalid(Reason::BadSignature),
        None => return invalid(Reason::TooNewAlg(alg)),
    };
    if let Err(e) = crate::keys::check(&signer, &msg, &s.signature) {
        return invalid(e.reason);
    }
    // V4a: every key of a later algorithm the certificate lists and this reader knows signed too, so such a signature
    // cannot be stripped off unseen; keys not known here are passed over and said so. The first generation's key is
    // never asked for in `also`: past the first step (7-5 §9.1) only the later key signs.
    let seen = match doc::check_also(&msg, &sign_keys, &s.also, Some(&signer)) {
        Ok(x) => x,
        Err(e) => return invalid(e.reason),
    };
    // The certificate's own later keys are vouched for by the root's later keys the reader knows of (D657).
    let root_keys: Vec<String> = person.as_ref().map(|p| p.root_keys.iter().map(|k| k.key.clone()).collect()).unwrap_or_default();
    // D792 (spec §28.2): a certificate carried in the block for a device the card does not list (by its id and its first
    // generation's key) is not covered by the card's `also`: the root's later keys this reader knows must have signed it
    // themselves. Otherwise whoever broke the first generation could make a device with no later keys and sign with it.
    // An earlier certificate of a listed device still counts: what it signed before it was reissued with a later key
    // stays good.
    let in_card = person.as_ref().is_some_and(|p| {
        p.devices.get(&cert.device).is_some_and(|(c, d)| d.signed == s.device.signed || c.sign_key == cert.sign_key)
    });
    if !in_card && s.device.also.is_empty() && root_keys.iter().any(|k| crate::keys::is_known(crate::keys::alg_of(k))) {
        return invalid(Reason::BadSignature);
    }
    // D792: a membership's `also`, when there, must be whole: every later root key of the organisation known here.
    // D805: once the organisation's card lists a later root key this reader knows, a membership issued on or after the
    // day it got the first of them must carry `also`; one issued before still counts without, standing on the first
    // generation alone (`member_algs`), so when that lock retires it needs an earlier proof. A forger who broke the first
    // generation and dates a membership back is caught by that retirement, not by the date.
    let mut member_algs = vec![];
    let mut member_unknown = false;
    if let (Some(m), Some(mm)) = (&s.member, &member) {
        member_algs.push("ed25519".to_string());
        member_unknown = org_view.as_ref().is_some_and(|o| o.also_unknown);
        let org_keys: Vec<&card2::RootKey> = org_view.as_ref().map(|o| o.root_keys.iter().collect()).unwrap_or_default();
        if !m.also.is_empty() {
            let keys: Vec<String> = org_keys.iter().map(|k| k.key.clone()).collect();
            match doc::check_also(&doc::message_of(identity::MEMBER, &m.signed), &keys, &m.also, None) {
                Ok(seen) => {
                    member_unknown |= seen.unknown;
                    member_algs.extend(seen.algs.into_iter().filter(|a| a != "ed25519"));
                }
                Err(_) => return invalid(Reason::BadSignature),
            }
        } else if let Some(since) = org_keys.iter().filter(|k| crate::keys::is_known(crate::keys::alg_of(&k.key))).map(|k| k.since).min() {
            if mm.issued >= since {
                return invalid(Reason::BadSignature);
            }
        }
    }
    let cert_unknown = match identity::check_device_also(&cert, &s.device, &root_keys) {
        Ok(u) => u,
        Err(_) => return invalid(Reason::BadSignature),
    };
    let mut algs = vec![alg.clone()];
    algs.extend(seen.algs.iter().filter(|a| **a != alg).cloned());
    // V5: when, and what the membership allows.
    if s.at < cert.since {
        return invalid(Reason::BadSignature);
    }
    if let Some(m) = &member {
        if let Err(why) = m.allows(action, s.at) {
            return invalid(why);
        }
    }
    // V6 / V7: revoked by then, or later.
    let mut revoked_later = false;
    let mut revs = vec![];
    if let Some(p) = &person {
        revs.extend(p.revoked_at("device", &cert.device));
    }
    if let (Some(o), Some(m)) = (&org_view, &member) {
        revs.extend(o.revoked_at("member", &m.id));
    }
    for at in revs {
        if at <= s.at {
            return invalid(Reason::RevokedDevice);
        }
        revoked_later = true;
    }
    Signing::Valid {
        public_key: as_key,
        fingerprint: s.as_root.clone(),
        name: as_name,
        by: Some(Box::new(By {
            person: cert.root.clone(),
            person_key: cert.root_key.clone(),
            person_name: person.as_ref().map(|p| p.name.clone()).unwrap_or_default(),
            device: cert.device.clone(),
            device_name: cert.name.clone(),
            org: member.as_ref().map(|m| m.org.clone()),
            member_id: member.as_ref().map(|m| m.id.clone()),
            at: s.at,
            revoked_later,
            card: s.card.clone(),
            org_card: s.org_card.clone(),
            algs,
            also_unknown: seen.unknown || cert_unknown || member_unknown || person.as_ref().is_some_and(|p| p.also_unknown),
            member_algs,
        })),
    }
}

/// A root's merged view: the reader's, with the carried card put in. A carried card that is not whole or of another
/// root makes the block invalid.
fn person_of(root: &str, carried: Option<&Card2>, known: Known) -> Result<Option<Person>, Reason> {
    let mut view = known(root);
    if let Some(c) = carried {
        let p = Person::open(c).map_err(|e| if e.reason.is_too_new() { e.reason } else { Reason::BadSignature })?;
        if !identity::same(&p.root, root) {
            return Err(Reason::BadSignature);
        }
        match &mut view {
            Some(v) => v.merge(&p).map_err(|_| Reason::BadSignature)?,
            None => view = Some(p),
        }
    }
    Ok(view)
}

/// `signature.json` of format 2 checked against `content` (no cards known beyond those it carries).
pub fn verify(sigfile: &serde_json::Value, content: &[u8], action: &str) -> Signing {
    verify_with(sigfile, content, action, &no_cards)
}

pub fn verify_with(sigfile: &serde_json::Value, content: &[u8], action: &str, known: Known) -> Signing {
    match serde_json::from_value::<SealFile>(sigfile.clone()) {
        Ok(s) => verify_block(&s, content, action, known),
        Err(_) => Signing::Invalid { why: Reason::Schema("signature") },
    }
}

/// Applies the cards a reader keeps to a signing already checked against the cards it carried (V6, V7 again).
pub fn recheck(signing: &Signing, known: Known) -> Signing {
    let Signing::Valid { by: Some(b), .. } = signing else { return signing.clone() };
    let mut out = signing.clone();
    let mut revs: Vec<i64> = known(&b.person).and_then(|p| p.revoked_at("device", &b.device)).into_iter().collect();
    if let (Some(org), Some(id)) = (&b.org, &b.member_id) {
        revs.extend(known(org).and_then(|p| p.revoked_at("member", id)));
    }
    for at in revs {
        if at <= b.at {
            return Signing::Invalid { why: Reason::RevokedDevice };
        }
        if let Signing::Valid { by: Some(bb), .. } = &mut out {
            bb.revoked_later = true;
        }
    }
    out
}

/// 7-0 §7.6 (D-SA10, D624; spec §12.7 V7): a signing whose device (or membership) was revoked after it signed, with a
/// proof that what it signed was there by `not_after`. When that is before every such revocation's `at` (the time the
/// revoker says it was not to be trusted from), it was signed while the device was still trusted: the mark goes. The
/// revocations counted are those the reader keeps (`known`) and those the block carried.
pub fn proven_before(signing: &Signing, not_after: i64, known: Known) -> Signing {
    proven_before_with(signing, not_after, known, &|_| None)
}

/// D804: as `proven_before`, a revocation counting from the earlier of its own `at` and the time a proof gives its
/// signed text (`proven`, by that text) — a revocation dated later than it was made cannot clear what came between.
pub fn proven_before_with(signing: &Signing, not_after: i64, known: Known, proven: &dyn Fn(&str) -> Option<i64>) -> Signing {
    let Signing::Valid { by: Some(b), .. } = signing else { return signing.clone() };
    if !b.revoked_later {
        return signing.clone();
    }
    let view = |root: &str, carried: Option<&Card2>| person_of(root, carried, known).ok().flatten();
    let when = |p: Option<Person>, target: &str, id: &str| -> Vec<i64> {
        p.map(|p| p.revocations(target, id).into_iter().map(|(r, d)| proven(&d.signed).map_or(r.at, |t| t.min(r.at))).collect()).unwrap_or_default()
    };
    let mut revs = when(view(&b.person, b.card.as_ref()), "device", &b.device);
    if let (Some(org), Some(id)) = (&b.org, &b.member_id) {
        revs.extend(when(view(org, b.org_card.as_ref()), "member", id));
    }
    let mut out = signing.clone();
    if revs.iter().all(|at| not_after < *at) {
        if let Signing::Valid { by: Some(bb), .. } = &mut out {
            bb.revoked_later = false;
        }
    }
    out
}

/// The device certificate and membership of a block, opened (for whoever needs to show them).
pub fn parts(s: &SealFile) -> Result<(DeviceCert, Option<Membership>), FormatError> {
    Ok((identity::open_device(&s.device)?, s.member.as_ref().map(identity::open_membership).transpose()?))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::card2::{self, tests as ct};
    use crate::identity::MEMBER;
    use crate::keys::test_key::TestSigner;
    use crate::keys::Signer;

    pub struct TestSealer {
        pub key: TestSigner,
        pub device: Doc,
        pub card: Card2,
        pub member: Option<(Doc, Card2)>,
        pub at: i64,
    }

    impl Sealer for TestSealer {
        fn device(&self) -> &Doc {
            &self.device
        }
        fn card(&self) -> &Card2 {
            &self.card
        }
        fn member(&self) -> Option<(&Doc, &Card2)> {
            self.member.as_ref().map(|(a, b)| (a, b))
        }
        fn name(&self) -> String {
            "Shown".into()
        }
        fn now(&self) -> i64 {
            self.at
        }
        fn sign(&self, m: &[u8]) -> Result<String, FormatError> {
            self.key.sign(m)
        }
    }

    /// A person (root seed `r`) with one device (seed `d`), signing at `at`.
    pub fn sealer(r: u8, d: u8, at: i64) -> TestSealer {
        let (root, dev) = (TestSigner::new(r), TestSigner::new(d));
        let device = ct::cert(&root, &dev, 10);
        let card = card2::make(&root, &ct::body("Zhang", 1, vec![device.clone()], vec![], vec![])).unwrap();
        TestSealer { key: dev, device, card, member: None, at }
    }

    fn json(b: &[u8]) -> serde_json::Value {
        serde_json::from_slice(b).unwrap()
    }

    #[test]
    fn a_block_checks_v1_to_v4() {
        let s = sealer(1, 2, 100);
        let b = make(&s, b"content").unwrap();
        let v = verify(&json(&b), b"content", "publish");
        let Signing::Valid { fingerprint, name, by: Some(by), .. } = &v else { panic!("{v:?}") };
        assert_eq!((fingerprint.as_str(), name.as_str()), (ct::fp(&TestSigner::new(1)).as_str(), "Zhang"));
        assert_eq!((by.device_name.as_str(), by.org.clone(), by.revoked_later), ("Mac", None, false));
        assert_eq!(verify(&json(&b), b"other", "publish"), Signing::Invalid { why: Reason::BadSignature });
        // `as` changed to someone else.
        let mut x = json(&b);
        x["as"] = serde_json::json!(ct::fp(&TestSigner::new(9)));
        assert_eq!(verify(&x, b"content", "publish"), Signing::Invalid { why: Reason::BadSignature });
        // A certificate of another root, with that root's card.
        let mut y = json(&b);
        let other = sealer(3, 2, 100);
        y["device"] = serde_json::to_value(&other.device).unwrap();
        assert_eq!(verify(&y, b"content", "publish"), Signing::Invalid { why: Reason::BadSignature });
        // Signed before the certificate's `since`.
        let early = sealer(1, 2, 5);
        assert_eq!(verify(&json(&make(&early, b"c").unwrap()), b"c", "publish"), Signing::Invalid { why: Reason::BadSignature });
        // The shown name is not covered.
        let mut z = json(&b);
        z["publisher"] = serde_json::json!("Anyone");
        assert!(matches!(verify(&z, b"content", "publish"), Signing::Valid { .. }));
    }

    #[test]
    fn revoked_before_or_after() {
        let (root, dev) = (TestSigner::new(1), TestSigner::new(2));
        let s = sealer(1, 2, 100);
        let b = json(&make(&s, b"c").unwrap());
        let revoked_at = |at: i64| {
            let c = card2::make(&root, &ct::body("Zhang", 2, vec![s.device.clone()], vec![ct::revoke(&root, &dev, at)], vec![])).unwrap();
            Person::open(&c).unwrap()
        };
        let before = revoked_at(50);
        assert_eq!(verify_with(&b, b"c", "publish", &|_| Some(before.clone())), Signing::Invalid { why: Reason::RevokedDevice });
        let after = revoked_at(200);
        let Signing::Valid { by: Some(by), .. } = verify_with(&b, b"c", "publish", &|_| Some(after.clone())) else { panic!() };
        assert!(by.revoked_later);
        // Checked first with the carried card only, then again with what the reader keeps.
        let first = verify(&b, b"c", "publish");
        assert!(matches!(first, Signing::Valid { .. }));
        assert_eq!(recheck(&first, &|_| Some(before.clone())), Signing::Invalid { why: Reason::RevokedDevice });
    }

    #[test]
    fn in_an_organisations_name() {
        let org = TestSigner::new(7);
        let mut s = sealer(1, 2, 100);
        let me = TestSigner::new(1);
        let m = Membership {
            id: "b".repeat(32),
            org: ct::fp(&org),
            org_key: org.public_key(),
            org_name: "OneDesk".into(),
            member: ct::fp(&me),
            member_key: me.public_key(),
            member_name: "Zhang".into(),
            title: String::new(),
            may: vec!["publish".into()],
            since: 0,
            until: Some(1000),
            issued: 0,
        };
        let org_card = card2::make(&org, &CardBodyOrg::body()).unwrap();
        s.member = Some((Doc::make(&m, MEMBER, &org).unwrap(), org_card.clone()));
        let b = json(&make(&s, b"c").unwrap());
        let Signing::Valid { fingerprint, name, by: Some(by), .. } = verify(&b, b"c", "publish") else { panic!() };
        assert_eq!((fingerprint, name, by.org.is_some(), by.person_name), (ct::fp(&org), "OneDesk".to_string(), true, "Zhang".to_string()));
        assert_eq!(verify(&b, b"c", "stamp"), Signing::Invalid { why: Reason::NotMember });
        // The membership taken out, `as` still the organisation.
        let mut x = b.clone();
        x.as_object_mut().unwrap().remove("member");
        assert_eq!(verify(&x, b"c", "publish"), Signing::Invalid { why: Reason::BadSignature });
        // A personal block given a membership and `as` changed: what was signed changed.
        let plain = json(&make(&sealer(1, 2, 100), b"c").unwrap());
        let mut y = plain.clone();
        y["member"] = b["member"].clone();
        y["orgCard"] = b["orgCard"].clone();
        y["as"] = b["as"].clone();
        assert_eq!(verify(&y, b"c", "publish"), Signing::Invalid { why: Reason::BadSignature });
        // Expired.
        s.at = 2000;
        assert_eq!(verify(&json(&make(&s, b"c").unwrap()), b"c", "publish"), Signing::Invalid { why: Reason::MemberExpired });
    }

    struct CardBodyOrg;
    impl CardBodyOrg {
        fn body() -> crate::card2::CardBody {
            let mut b = ct::body("OneDesk", 1, vec![], vec![], vec![]);
            b.kind = "org".into();
            b
        }
    }

    #[test]
    fn roots_written_loosely_are_still_known() {
        // D642: `as`, the carried card's fingerprint and the membership's roots in lower case, with more spaces.
        let mut s = sealer(1, 2, 100);
        let me = TestSigner::new(1);
        s.card = ct::loose_card(&me, &ct::body("Zhang", 1, vec![s.device.clone()], vec![], vec![]));
        let cert = identity::open_device(&s.device).unwrap();
        let mut b = make_block(&s, b"c", true).unwrap();
        b.as_root = ct::loose(&b.as_root);
        b.signature = s.key.sign(&message(&b.as_root, b.at, &cert.device, None, b"c")).unwrap();
        assert!(matches!(verify_block(&b, b"c", "publish", &no_cards), Signing::Valid { ref name, .. } if name == "Zhang"));
        // In an organisation's name.
        let org = TestSigner::new(7);
        let m = Membership {
            id: "b".repeat(32),
            org: ct::loose(&ct::fp(&org)),
            org_key: org.public_key(),
            org_name: "OneDesk".into(),
            member: ct::loose(&ct::fp(&me)),
            member_key: me.public_key(),
            member_name: "Zhang".into(),
            title: String::new(),
            may: vec!["publish".into()],
            since: 0,
            until: Some(1000),
            issued: 0,
        };
        let org_card = ct::loose_card(&org, &CardBodyOrg::body());
        s.member = Some((Doc::make(&m, MEMBER, &org).unwrap(), org_card));
        let mut b = make_block(&s, b"c", true).unwrap();
        b.as_root = ct::fp(&org);
        b.signature = s.key.sign(&message(&b.as_root, b.at, &cert.device, Some(m.id.as_str()), b"c")).unwrap();
        assert!(matches!(verify_block(&b, b"c", "publish", &no_cards), Signing::Valid { ref name, .. } if name == "OneDesk"));
    }
}
