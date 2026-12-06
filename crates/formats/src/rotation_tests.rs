//! 7-0 §5 (D657, D658; spec §28): two keys side by side, checked with the drill algorithm `test-dup`. Each test turns
//! the drill on for its own thread only, beside tests that expect it off.

use crate::card2::{self, tests as ct, Card2, Person, RootKey};
use crate::doc::{Also, Doc};
use crate::error::{FormatError, Reason};
use crate::identity::{self, DeviceCert, DEVICE};
use crate::keys::test_key::TestSigner;
use crate::keys::{drill, DrillSigner, Signer};
use crate::seal::{self, Sealer};
use crate::sigfile::Signing;

const SEED: [u8; 32] = [5; 32];

struct Them {
    root: TestSigner,
    root2: DrillSigner,
    dev: TestSigner,
    dev2: DrillSigner,
}

fn them() -> Them {
    Them { root: TestSigner::new(5), root2: DrillSigner::root_from(&SEED, "r"), dev: TestSigner::new(6), dev2: DrillSigner::new(&[6; 32], "d") }
}

/// A device certificate listing `dev2` as a later key, signed by both roots (`also_by_root2: false` leaves the later
/// root's signature out).
fn cert2(t: &Them, also_by_root2: bool) -> Doc {
    let mut c = DeviceCert { root: ct::fp(&t.root), root_key: t.root.public_key(), device: ct::fp(&t.dev), name: "Mac".into(), sign_key: t.dev.public_key(), box_key: "11".repeat(32), since: 10, issued: 10, ..Default::default() };
    c.set_sign_keys(&[t.dev2.public_key()]);
    if also_by_root2 {
        Doc::make_also(&c, DEVICE, &t.root, &[&t.root2]).unwrap()
    } else {
        Doc::make(&c, DEVICE, &t.root).unwrap()
    }
}

fn card(t: &Them, cert: Doc) -> Card2 {
    let mut b = ct::body("Ann", 1, vec![cert], vec![], vec![]);
    b.set_root_keys(&[RootKey { key: t.root2.public_key(), since: 5 }]);
    card2::make_also(&t.root, &[&t.root2], &b).unwrap()
}

struct Dev<'a> {
    t: &'a Them,
    cert: Doc,
    card: Card2,
    /// Second step: only the later key signs.
    only_new: bool,
}

impl Sealer for Dev<'_> {
    fn device(&self) -> &Doc {
        &self.cert
    }
    fn card(&self) -> &Card2 {
        &self.card
    }
    fn member(&self) -> Option<(&Doc, &Card2)> {
        None
    }
    fn name(&self) -> String {
        "Ann".into()
    }
    fn now(&self) -> i64 {
        100
    }
    fn sign(&self, m: &[u8]) -> Result<String, FormatError> {
        if self.only_new {
            self.t.dev2.sign(m)
        } else {
            self.t.dev.sign(m)
        }
    }
    fn sign_also(&self, m: &[u8]) -> Result<Vec<Also>, FormatError> {
        if self.only_new {
            Ok(vec![])
        } else {
            crate::doc::sign_also(m, &[&self.t.dev2])
        }
    }
}

fn algs(s: &Signing) -> (Vec<String>, bool) {
    match s {
        Signing::Valid { by: Some(b), .. } => (b.algs.clone(), b.also_unknown),
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_card_with_a_later_root_key_checks_both_and_an_older_reader_passes_it_over() {
    drill::enable_here();
    let t = them();
    let c = card(&t, cert2(&t, true));
    let p = Person::open(&c).unwrap();
    assert_eq!(p.algs, vec!["test-dup".to_string()]);
    assert!(!p.also_unknown);
    assert_eq!(p.root_keys[0].key, t.root2.public_key());
    // The later root's signature stripped off: refused by a reader that knows the algorithm.
    let mut stripped = c.clone();
    stripped.also.clear();
    assert_eq!(Person::open(&stripped).unwrap_err().reason, Reason::BadCard);
    // A device certificate listing a later key without the later root's signature: refused.
    let c2 = card(&t, cert2(&t, false));
    assert_eq!(Person::open(&c2).unwrap_err().reason, Reason::BadCard);
    // A reader that does not know the algorithm: the card is fine, said to carry something unknown.
    drill::disable_here();
    let old = Person::open(&c).unwrap();
    assert!(old.also_unknown && old.algs.is_empty());
    assert!(Person::open(&stripped).is_ok(), "an older reader cannot see a stripped signature: why to update early");
}

#[test]
fn nothing_may_ride_in_also_that_the_card_does_not_list() {
    drill::enable_here();
    let t = them();
    let mut c = card(&t, ct::cert(&t.root, &t.dev, 10));
    let other = DrillSigner::new(&[8; 32], "x");
    c.also.push(Also { key: other.public_key(), signature: other.sign(b"x").unwrap() });
    assert_eq!(Person::open(&c).unwrap_err().reason, Reason::BadCard);
    // And a card is not written with `rootKeys` some signer is missing for.
    let mut b = ct::body("Ann", 1, vec![], vec![], vec![]);
    b.set_root_keys(&[RootKey { key: t.root2.public_key(), since: 5 }]);
    assert_eq!(card2::make(&t.root, &b).unwrap_err().reason, Reason::BadCard);
    drill::disable_here();
}

#[test]
fn a_card_written_again_keeps_what_it_does_not_know() {
    drill::enable_here();
    let t = them();
    let mut b = ct::body("Ann", 1, vec![cert2(&t, true)], vec![], vec![]);
    b.set_root_keys(&[RootKey { key: t.root2.public_key(), since: 5 }]);
    b.rest.insert("fromTheFuture".into(), serde_json::json!({ "x": [1, 2] }));
    let c = card2::make_also(&t.root, &[&t.root2], &b).unwrap();
    let p = Person::open(&c).unwrap();
    let again = p.body(200);
    assert_eq!(again.rest.get("fromTheFuture"), Some(&serde_json::json!({ "x": [1, 2] })));
    assert_eq!(again.root_keys().unwrap(), p.root_keys);
    let c2 = card2::make_also(&t.root, &[&t.root2], &again).unwrap();
    let p2 = Person::open(&c2).unwrap();
    assert_eq!(p2.serial, 2);
    // The device certificate inside keeps its later key and the later root's signature.
    let (cert, doc) = p2.devices.values().next().unwrap();
    assert_eq!(cert.sign_keys().unwrap(), vec![t.dev2.public_key()]);
    assert_eq!(doc.also.len(), 1);
    // A reader that does not know the algorithm, merging and writing again (with the first root only) keeps it too.
    drill::disable_here();
    let old = Person::open(&c2).unwrap();
    let kept = old.body(300);
    assert_eq!(kept.root_keys().unwrap(), p.root_keys);
    assert!(kept.rest.contains_key("fromTheFuture"));
    drill::disable_here();
}

#[test]
fn merged_cards_put_their_later_root_keys_together() {
    drill::enable_here();
    let t = them();
    let plain = card2::make(&t.root, &ct::body("Ann", 1, vec![], vec![], vec![])).unwrap();
    let mut a = Person::open(&plain).unwrap();
    let b = Person::open(&card(&t, cert2(&t, true))).unwrap();
    a.merge(&b).unwrap();
    assert_eq!(a.root_keys.len(), 1);
    a.merge(&b).unwrap();
    assert_eq!(a.root_keys.len(), 1, "a key seen twice is one");
    drill::disable_here();
}

#[test]
fn first_step_both_sign_second_step_only_the_new() {
    drill::enable_here();
    let t = them();
    let c = card(&t, cert2(&t, true));
    let content = b"onedesk-package/2\nthe content";
    // First step: both sign.
    let both = seal::make_block(&Dev { t: &t, cert: cert2(&t, true), card: c.clone(), only_new: false }, content, true).unwrap();
    assert_eq!(both.also.len(), 1);
    let v = seal::verify_block(&both, content, "publish", &|_: &str| None);
    assert_eq!(algs(&v), (vec!["ed25519".to_string(), "test-dup".to_string()], false));
    // The later signature stripped off: refused (V4a).
    let mut stripped = both.clone();
    stripped.also.clear();
    assert_eq!(seal::verify_block(&stripped, content, "publish", &|_: &str| None), Signing::Invalid { why: Reason::BadSignature });
    // Second step: only the later key.
    let new = seal::make_block(&Dev { t: &t, cert: cert2(&t, true), card: c.clone(), only_new: true }, content, true).unwrap();
    assert!(new.signature.starts_with("test-dup:") && new.also.is_empty());
    let v = seal::verify_block(&new, content, "publish", &|_: &str| None);
    assert_eq!(algs(&v).0, vec!["test-dup".to_string()]);
    // A changed byte breaks either.
    assert!(matches!(seal::verify_block(&new, b"onedesk-package/2\nthe contenT", "publish", &|_: &str| None), Signing::Invalid { .. }));

    // A reader that knows only the first generation.
    drill::disable_here();
    let v = seal::verify_block(&both, content, "publish", &|_: &str| None);
    assert_eq!(algs(&v), (vec!["ed25519".to_string()], true), "valid, and said to carry an unknown signature");
    assert_eq!(seal::verify_block(&new, content, "publish", &|_: &str| None), Signing::Invalid { why: Reason::TooNewAlg("test-dup".into()) });
}

#[test]
fn a_device_without_later_keys_cannot_add_also() {
    drill::enable_here();
    let t = them();
    let cert = ct::cert(&t.root, &t.dev, 10);
    let c = card2::make(&t.root, &ct::body("Ann", 1, vec![cert.clone()], vec![], vec![])).unwrap();
    let both = seal::make_block(&Dev { t: &t, cert, card: c, only_new: false }, b"x", true).unwrap();
    assert_eq!(seal::verify_block(&both, b"x", "publish", &|_: &str| None), Signing::Invalid { why: Reason::BadSignature });
    // Nor sign with a later key it does not have.
    let t2 = them();
    let cert = ct::cert(&t2.root, &t2.dev, 10);
    let c = card2::make(&t2.root, &ct::body("Ann", 1, vec![cert.clone()], vec![], vec![])).unwrap();
    let new = seal::make_block(&Dev { t: &t2, cert, card: c, only_new: true }, b"x", true).unwrap();
    assert_eq!(seal::verify_block(&new, b"x", "publish", &|_: &str| None), Signing::Invalid { why: Reason::BadSignature });
    drill::disable_here();
}

#[test]
fn the_device_certificate_s_later_keys_are_vouched_for_by_the_later_root() {
    drill::enable_here();
    let t = them();
    // The seal's own certificate lists a later key but the later root did not sign it, while the card shows the person
    // has a later root key: refused.
    let c = card(&t, cert2(&t, true));
    let bad = seal::make_block(&Dev { t: &t, cert: cert2(&t, false), card: c, only_new: false }, b"x", true).unwrap();
    assert_eq!(seal::verify_block(&bad, b"x", "publish", &|_: &str| None), Signing::Invalid { why: Reason::BadSignature });
    // A Doc with `also` survives being read and written as JSON.
    let d = cert2(&t, true);
    let back: Doc = serde_json::from_str(&serde_json::to_string(&d).unwrap()).unwrap();
    assert_eq!(back, d);
    assert!(identity::open_device(&back).is_ok());
    drill::disable_here();
}
