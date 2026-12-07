//! Logging in with a browser (stage 4.5 §8.2, 网-7, 网-8): the browser is one more device of the person. Its keys are
//! made in the browser and cannot be taken out of it; the host program only sees public keys, signatures and the
//! browser's unlock code for the key file.
//!
//! - first time in a browser, by another device: the browser makes a login request (the same note as a new computer,
//!   `onedesk-pair/1`), the host program hands it to the registry, the person agrees on their computer, and the card
//!   at the registry then holds the browser (`/api/login/pair`, `/api/login/admitted`);
//! - first time, with the recovery card: the browser turns the card into the root key on its own, signs the browser's
//!   device certificate and a new card, and sends the card here (`/api/login/card`, `/api/login/recovered`); the root
//!   key never leaves the browser and is dropped at once;
//! - every time: a random challenge, signed by the browser's device key (`onedesk-login/1`, the host's address, the
//!   challenge), checked against the person's latest card; then the unlock code opens the key file.

use std::path::Path;
use std::time::{Duration, Instant};

use onedesk_formats::card2::{self, AnyCard, Person};
use onedesk_formats::identity::compact;
use serde_json::{json, Value};

use super::config::canonical_number;

/// What a login signature starts with: it can never be another OneDesk signature.
pub const LOGIN_DOMAIN: &str = "onedesk-login/1";
pub const CHALLENGE_TTL: Duration = Duration::from_secs(120);
/// How old a card may be before a login fetches it again (revocations reach a host within this, §8.2 step 5).
pub const CARD_TTL: Duration = Duration::from_secs(60);
/// The card the host program last saw, kept so a login works while the registry cannot be reached.
pub const CARD_FILE: &str = "card.odid";

pub fn login_message(origin: &str, challenge: &str) -> String {
    format!("{LOGIN_DOMAIN}\n{origin}\n{challenge}")
}

/// Whether `device` is on `card` and not revoked by `now`; its signing key.
pub fn active_key(card: &Person, device: &str, now: i64) -> Option<String> {
    let (cert, _) = card.devices.values().find(|(c, _)| compact(&c.device) == compact(device))?;
    if card.revoked_at("device", &cert.device).is_some_and(|r| r <= now) {
        return None;
    }
    Some(cert.sign_key.clone())
}

/// Checks a login answer: the device is active on the card and signed the challenge for this host.
pub fn check_answer(card: &Person, origin: &str, device: &str, challenge: &str, signature: &str, now: i64) -> Result<(), &'static str> {
    let key = active_key(card, device, now).ok_or("deviceNotOnCard")?;
    if !onedesk_formats::keys::verify(&key, login_message(origin, challenge).as_bytes(), signature) {
        return Err("badSignature");
    }
    Ok(())
}

pub fn read_card(text: &str) -> Option<Person> {
    match card2::read_any(text.as_bytes()) {
        Ok(AnyCard::V2(p)) => Some(p),
        _ => None,
    }
}

/// The registry, as the host program uses it.
pub struct Registry {
    pub base: String,
    client: reqwest::Client,
}

impl Registry {
    pub fn new(base: &str) -> Registry {
        let base = if base.is_empty() { crate::identity::DEFAULT_REGISTRY.to_string() } else { base.trim_end_matches('/').to_string() };
        let client = onedesk_kernel::tls::http_client().timeout(Duration::from_secs(8)).build().expect("http client");
        Registry { base, client }
    }

    /// The card of `number` (`Ok(None)`: unknown number).
    pub async fn card(&self, number: &str) -> Result<Option<String>, String> {
        let n = canonical_number(number).ok_or("unknownNumber")?;
        if !crate::identity::usable_address(&self.base) {
            return Err("registryUnreachable".into());
        }
        let r = self.client.get(format!("{}/v1/card/{n}", self.base)).send().await.map_err(|_| "registryUnreachable".to_string())?;
        if r.status().as_u16() == 404 {
            return Ok(None);
        }
        let v: Value = r.json().await.map_err(|_| "registryUnreachable".to_string())?;
        Ok(v["card"].as_str().map(str::to_string))
    }

    /// Hands a browser's login request on (`onedesk-pair/1`).
    pub async fn pair(&self, number: &str, request: &Value) -> Result<(), String> {
        let n = canonical_number(number).ok_or("unknownNumber")?;
        let r = self.client.post(format!("{}/v1/pair/{n}", self.base)).json(request).send().await.map_err(|_| "registryUnreachable".to_string())?;
        if r.status().is_success() {
            return Ok(());
        }
        let v: Value = r.json().await.unwrap_or(Value::Null);
        Err(v["error"].as_str().unwrap_or("registry").to_string())
    }

    /// Brings a card the browser made with the recovery card to the registry, signed by the browser (`header` is the
    /// registry's `onedesk-sig`: device, time, signature).
    pub async fn put_card(&self, number: &str, card: &str, header: &str) -> Result<(), String> {
        let n = canonical_number(number).ok_or("unknownNumber")?;
        let r = self
            .client
            .put(format!("{}/v1/card/{n}", self.base))
            .header("content-type", "application/json")
            .header("onedesk-sig", header)
            .body(card.to_string())
            .send()
            .await
            .map_err(|_| "registryUnreachable".to_string())?;
        if r.status().is_success() {
            return Ok(());
        }
        let v: Value = r.json().await.unwrap_or(Value::Null);
        Err(v["error"].as_str().unwrap_or("registry").to_string())
    }
}

/// The card cache of one person: fetched at most every [`CARD_TTL`], the last one kept in their folder.
pub struct CardCache {
    pub fetched: Option<Instant>,
    pub card: Option<Person>,
}

/// The latest card of `number`: from the registry when the kept one is older than `ttl`, else the kept one.
pub async fn latest_card(registry: &Registry, dir: &Path, cache: &mut CardCache, number: &str, ttl: Duration) -> Result<Person, String> {
    let fresh = cache.fetched.is_some_and(|t| t.elapsed() < ttl);
    if !fresh {
        match registry.card(number).await {
            Ok(Some(text)) => {
                let fetched = read_card(&text).ok_or("badCard")?;
                // Merge with what was kept: an older card at the registry never takes a revocation back.
                let merged = match cache.card.take().or_else(|| kept(dir)) {
                    Some(mut k) if onedesk_formats::identity::same(&k.root, &fetched.root) => {
                        k.merge(&fetched).map_err(|_| "badCard".to_string())?;
                        k
                    }
                    _ => fetched,
                };
                if std::fs::create_dir_all(dir).is_ok() {
                    let _ = super::write_private(&dir.join(CARD_FILE), &card2::to_bytes(&merged.card));
                }
                cache.card = Some(merged);
                cache.fetched = Some(Instant::now());
            }
            Ok(None) => return Err("unknownNumber".into()),
            Err(e) => {
                if cache.card.is_none() {
                    cache.card = kept(dir);
                }
                if cache.card.is_none() {
                    return Err(e);
                }
            }
        }
    }
    cache.card.clone().ok_or_else(|| "unknownNumber".to_string())
}

fn kept(dir: &Path) -> Option<Person> {
    std::fs::read_to_string(dir.join(CARD_FILE)).ok().and_then(|t| read_card(&t))
}

/// A card a browser made with the recovery card: the same person as `current` (same root), keeps everything on it,
/// and holds `device`.
pub fn check_recovered(current: Option<&Person>, text: &str, device: &str, now: i64) -> Result<Person, &'static str> {
    let new = read_card(text).ok_or("badCard")?;
    if let Some(cur) = current {
        if !new.is_or_was(&cur.root) {
            return Err("otherPerson");
        }
        let keeps = cur.devices.keys().all(|k| new.devices.contains_key(k)) && cur.revoked.keys().all(|k| new.revoked.contains_key(k));
        if onedesk_formats::identity::same(&new.root, &cur.root) && !keeps {
            return Err("staleCard");
        }
    }
    active_key(&new, device, now).ok_or("deviceNotOnCard")?;
    Ok(new)
}

pub fn info(cfg: &super::config::ServerConfig) -> Value {
    json!({ "name": cfg.name, "admin": cfg.admin, "origin": cfg.origin(), "registry": Registry::new(&cfg.registry).base })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use onedesk_formats::card2::CardBody;
    use onedesk_formats::doc::Doc;
    use onedesk_formats::identity::{DeviceCert, Revocation, DEVICE, REVOKE};
    use onedesk_formats::keys::{self, Signer};

    /// A key made from a fixed seed, in memory only.
    pub struct TestSigner(ed25519_dalek::SigningKey);

    impl TestSigner {
        pub fn new(seed: u8) -> Self {
            TestSigner(ed25519_dalek::SigningKey::from_bytes(&[seed; 32]))
        }
    }

    impl Signer for TestSigner {
        fn public_key(&self) -> String {
            keys::hex(self.0.verifying_key().as_bytes())
        }
        fn name(&self) -> String {
            "Tester".into()
        }
        fn sign(&self, message: &[u8]) -> Result<String, onedesk_formats::error::FormatError> {
            use ed25519_dalek::Signer as _;
            Ok(keys::hex(&self.0.sign(message).to_bytes()))
        }
    }

    pub fn cert(root: &TestSigner, dev: &TestSigner, name: &str) -> Doc {
        let c = DeviceCert {
            root: keys::fingerprint(&root.public_key()).unwrap(),
            root_key: root.public_key(),
            device: keys::fingerprint(&dev.public_key()).unwrap(),
            name: name.into(),
            sign_key: dev.public_key(),
            box_key: "11".repeat(32),
            since: 1,
            issued: 1,
            former_ids: vec![], ..Default::default()
        };
        Doc::make(&c, DEVICE, root).unwrap()
    }

    pub fn card(root: &TestSigner, serial: u64, devices: Vec<Doc>, revoked: Vec<Doc>) -> Person {
        let body = CardBody { kind: "person".into(), name: "Ann".into(), org: String::new(), root_key: String::new(), fingerprint: String::new(), serial, updated_at: 1, devices, revoked, previous: vec![], member_of: vec![], ..Default::default() };
        Person::open(&card2::make(root, &body).unwrap()).unwrap()
    }

    fn revoke(root: &TestSigner, dev: &TestSigner, at: i64) -> Doc {
        let r = Revocation { root: keys::fingerprint(&root.public_key()).unwrap(), root_key: root.public_key(), target: "device".into(), id: keys::fingerprint(&dev.public_key()).unwrap(), at, reason: String::new(), issued: at };
        Doc::make(&r, REVOKE, root).unwrap()
    }

    #[test]
    fn a_login_needs_an_active_device_and_its_signature_for_this_host() {
        let (root, browser, other) = (TestSigner::new(1), TestSigner::new(2), TestSigner::new(3));
        let dev = keys::fingerprint(&browser.public_key()).unwrap();
        let c = card(&root, 1, vec![cert(&root, &browser, "Chrome")], vec![]);
        let sig = browser.sign(login_message("https://desk.example.com", "abc").as_bytes()).unwrap();
        assert_eq!(check_answer(&c, "https://desk.example.com", &dev, "abc", &sig, 10), Ok(()));
        assert_eq!(check_answer(&c, "https://desk.example.com", &compact(&dev), "abc", &sig, 10), Ok(()), "compact id");
        assert_eq!(check_answer(&c, "https://other.example.com", &dev, "abc", &sig, 10), Err("badSignature"), "another host");
        assert_eq!(check_answer(&c, "https://desk.example.com", &dev, "abd", &sig, 10), Err("badSignature"));
        let forged = other.sign(login_message("https://desk.example.com", "abc").as_bytes()).unwrap();
        assert_eq!(check_answer(&c, "https://desk.example.com", &dev, "abc", &forged, 10), Err("badSignature"));
        let revoked = card(&root, 2, vec![cert(&root, &browser, "Chrome")], vec![revoke(&root, &browser, 5)]);
        assert_eq!(check_answer(&revoked, "https://desk.example.com", &dev, "abc", &sig, 10), Err("deviceNotOnCard"));
        let other_dev = keys::fingerprint(&other.public_key()).unwrap();
        assert_eq!(check_answer(&c, "https://desk.example.com", &other_dev, "abc", &forged, 10), Err("deviceNotOnCard"));
    }

    #[test]
    fn a_recovered_card_must_be_the_same_person_and_keep_everything() {
        let (root, mac, browser, stranger) = (TestSigner::new(1), TestSigner::new(2), TestSigner::new(3), TestSigner::new(4));
        let dev = keys::fingerprint(&browser.public_key()).unwrap();
        let current = card(&root, 3, vec![cert(&root, &mac, "Mac")], vec![]);
        let good = card(&root, 4, vec![cert(&root, &mac, "Mac"), cert(&root, &browser, "Chrome")], vec![]);
        let text = |p: &Person| String::from_utf8(card2::to_bytes(&p.card)).unwrap();
        assert!(check_recovered(Some(&current), &text(&good), &dev, 10).is_ok());
        let dropped = card(&root, 4, vec![cert(&root, &browser, "Chrome")], vec![]);
        assert_eq!(check_recovered(Some(&current), &text(&dropped), &dev, 10).unwrap_err(), "staleCard");
        let theirs = card(&stranger, 1, vec![cert(&stranger, &browser, "Chrome")], vec![]);
        assert_eq!(check_recovered(Some(&current), &text(&theirs), &dev, 10).unwrap_err(), "otherPerson");
        assert_eq!(check_recovered(Some(&current), &text(&current), &dev, 10).unwrap_err(), "deviceNotOnCard");
        assert_eq!(check_recovered(None, "{}", &dev, 10).unwrap_err(), "badCard");
    }
}
