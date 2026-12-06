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
    // D791 (spec §28.2): `signature`'s lock first, then `also`'s.
    assert_eq!(p.algs, vec!["ed25519".to_string(), "test-dup".to_string()]);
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
    assert!(old.also_unknown && old.algs == vec!["ed25519".to_string()]);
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

/// D792 (spec §28.2): a device certificate carried in a block, for a device the card does not list (by its id and its
/// first generation's key), must be signed by the root's later keys even when it lists none itself: otherwise whoever
/// broke the first generation could make such a device and sign with it beside the person's genuine card.
#[test]
fn a_device_not_on_the_card_needs_the_later_root_too() {
    drill::enable_here();
    let t = them();
    let c = card(&t, cert2(&t, true));
    // A device the card does not list: another key, another id, signed by the (broken) first-generation root.
    let f = Them { dev: TestSigner::new(7), ..them() };
    let plain = DeviceCert { root: ct::fp(&f.root), root_key: f.root.public_key(), device: ct::fp(&f.dev), name: "Mac".into(), sign_key: f.dev.public_key(), box_key: "11".repeat(32), since: 10, issued: 20, ..Default::default() };
    let forged = Doc::make(&plain, DEVICE, &f.root).unwrap();
    let dev = |cert: Doc| Dev { t: &f, cert, card: c.clone(), only_new: false };
    let block = |cert: Doc| {
        let mut b = seal::make_block(&dev(cert), b"x", true).unwrap();
        b.also.clear(); // the certificate lists no later key, so nothing is asked of the block itself
        b
    };
    assert_eq!(seal::verify_block(&block(forged.clone()), b"x", "publish", &|_: &str| None), Signing::Invalid { why: Reason::BadSignature });
    // The same certificate signed by the later root too: it may be used.
    let vouched = Doc::make_also(&plain, DEVICE, &t.root, &[&t.root2]).unwrap();
    assert!(matches!(seal::verify_block(&block(vouched.clone()), b"x", "publish", &|_: &str| None), Signing::Valid { .. }));
    // A certificate without later keys may carry `also`, but only a whole one (D792).
    let mut partial = vouched.clone();
    let mut sig: Vec<char> = partial.also[0].signature.chars().collect();
    sig[20] = if sig[20] == 'A' { 'B' } else { 'A' };
    partial.also[0].signature = sig.into_iter().collect();
    assert_eq!(seal::verify_block(&block(partial), b"x", "publish", &|_: &str| None), Signing::Invalid { why: Reason::BadSignature });
    // A card that lists the plain certificate covers it: the card's own `also` vouches for its devices.
    let mut b = ct::body("Ann", 1, vec![forged.clone()], vec![], vec![]);
    b.set_root_keys(&[RootKey { key: t.root2.public_key(), since: 5 }]);
    let c2 = card2::make_also(&t.root, &[&t.root2], &b).unwrap();
    let mut on_card = seal::make_block(&Dev { t: &f, cert: forged, card: c2, only_new: false }, b"x", true).unwrap();
    on_card.also.clear();
    assert!(matches!(seal::verify_block(&on_card, b"x", "publish", &|_: &str| None), Signing::Valid { .. }));
    // An earlier certificate of a device the card lists (same id, same first-generation key), from before it was
    // reissued with a later key: what it signed then stays good.
    let earlier = DeviceCert { root: ct::fp(&t.root), root_key: t.root.public_key(), device: ct::fp(&t.dev), name: "Mac".into(), sign_key: t.dev.public_key(), box_key: "11".repeat(32), since: 10, issued: 5, ..Default::default() };
    let mut before = seal::make_block(&Dev { t: &t, cert: Doc::make(&earlier, DEVICE, &t.root).unwrap(), card: c.clone(), only_new: false }, b"x", true).unwrap();
    before.also.clear();
    let read = seal::verify_block(&before, b"x", "publish", &|_: &str| None);
    assert!(matches!(read, Signing::Valid { .. }));
    // Such a block is signed by the first generation alone: once that lock is retired, someone who broke it could have
    // forged it with the real device's own key, so it must not stay `valid`. That is retirement's work (spec §28.5): the
    // kernel's `retire` makes a valid signing `unproven` when every lock in its `algs` is retired and no proof is earlier
    // (tested end to end in the kernel's `evidence.rs`). What the format library owes it: `algs` is the first generation
    // only, nothing of a later lock that would keep it counting.
    let Signing::Valid { by: Some(by), .. } = read else { panic!("{read:?}") };
    assert_eq!(by.algs, vec!["ed25519".to_string()]);
    assert!(!by.also_unknown);
    let retired = crate::algorithms::Table { issued: 1, items: vec![crate::algorithms::Entry { name: "ed25519".into(), kind: crate::algorithms::Kind::Sign, status: crate::algorithms::Status::Retired, since: 5 }] };
    assert!(by.algs.iter().all(|a| retired.retired_from(a).is_some_and(|t| t <= 10)), "every lock that signed is retired");
    // A reader that does not know the later lock cannot ask for it.
    drill::disable_here();
    assert!(matches!(seal::verify_block(&block(Doc::make(&plain, DEVICE, &t.root).unwrap()), b"x", "publish", &|_: &str| None), Signing::Valid { .. }));
}

/// D791 (spec §28.1): one key per algorithm, in `also` and in the lists of later keys.
#[test]
fn two_keys_of_one_algorithm_are_refused() {
    drill::enable_here();
    let t = them();
    let c = card(&t, cert2(&t, true));
    let mut twice = seal::make_block(&Dev { t: &t, cert: cert2(&t, true), card: c.clone(), only_new: false }, b"x", true).unwrap();
    twice.also.push(twice.also[0].clone());
    assert_eq!(seal::verify_block(&twice, b"x", "publish", &|_: &str| None), Signing::Invalid { why: Reason::BadSignature });
    let mut b = ct::body("Ann", 1, vec![cert2(&t, true)], vec![], vec![]);
    let other = DrillSigner::root_from(&[9; 32], "r");
    b.set_root_keys(&[RootKey { key: t.root2.public_key(), since: 5 }, RootKey { key: other.public_key(), since: 5 }]);
    let card = card2::make_also(&t.root, &[&t.root2, &other], &b).unwrap();
    assert_eq!(Person::open(&card).unwrap_err().reason, Reason::BadCard);
    drill::disable_here();
}

/// D794 (spec §28.1): a request for a device's later key, checked against that device's certificate. A key of an
/// algorithm the reader does not know is too new, not wrong.
#[test]
fn a_later_key_request_is_checked_against_the_device() {
    drill::enable_here();
    let t = them();
    let plain = DeviceCert { root: ct::fp(&t.root), root_key: t.root.public_key(), device: ct::fp(&t.dev), name: "Mac".into(), sign_key: t.dev.public_key(), box_key: "11".repeat(32), since: 10, issued: 10, ..Default::default() };
    let r = identity::LaterKeyRequest { device: plain.device.clone(), key: t.dev2.public_key(), at: 20 };
    let d = Doc::make_also(&r, identity::LATER_KEY, &t.dev, &[&t.dev2]).unwrap();
    assert_eq!(identity::open_later_key(&d, &plain).unwrap(), r);
    let mut none = d.clone();
    none.also.clear();
    assert!(identity::open_later_key(&none, &plain).is_err());
    drill::disable_here();
    assert_eq!(identity::open_later_key(&d, &plain).unwrap_err().reason, Reason::TooNewAlg("test-dup".into()));
}
