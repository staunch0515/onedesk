//! Stage 2 (第六章, design `docs/blueprint/stages/2-identity.md` §7, §9): the person's identity. It belongs to no
//! workspace, so it is kept beside them in `<data dir>/identity/` (身-28); the private keys are in the keychain under
//! accounts that start with `#` (no plugin's secret name and no workspace's account can be one).
//!
//! Who does what: the main process writes this folder and holds the root key (the functions under “main process”);
//! the worker only reads it and signs with this device's key ([`Store::sealer`]). Nothing here knows a plugin, and
//! nothing here talks to the identity registry (the main process does).
//!
//! Words shown to people (stage 2 §1) are not here: the shell words every reason code.

use std::path::{Path, PathBuf};

use ed25519_dalek::{Signer as _, SigningKey};
use onedesk_formats::card2::{self, Card2, CardBody, Person, RootKey};
use onedesk_formats::doc::Doc;
use onedesk_formats::identity::{self as notes, same, DeviceCert, Membership, PairRequest, Revocation, Rotation};
use onedesk_formats::keys::{self, hex, unhex};
use onedesk_formats::{envelope, recovery, seal, FormatError};
use serde::{Deserialize, Serialize};

use crate::secrets::SecretStoreHandle;

pub const ROOT_ACCOUNT: &str = "#person/root";
pub const SIGN_ACCOUNT: &str = "#device/sign";
pub const BOX_ACCOUNT: &str = "#device/box";

/// 7-5 §9.1 (D661): this device's signing key of a later algorithm.
pub fn later_account(alg: &str) -> String {
    format!("{SIGN_ACCOUNT}/{alg}")
}
/// 8-0 §7.2 (D866): this device's receiving key of the later suite `suite` (the first generation's is [`BOX_ACCOUNT`]).
pub fn box_account(suite: &str) -> String {
    format!("{BOX_ACCOUNT}/{suite}")
}

/// D866 (8-0 §7.5): a receiving key of `suite` this device no longer lists, kept only to open what was sealed to it.
fn retired_box_account(suite: &str, at: i64) -> String {
    format!("{}/{at}", box_account(suite))
}

/// The keychain account of a workspace's identity from before stage 2.
pub const LEGACY_SUFFIX: &str = "/#identity";

pub fn org_account(fingerprint: &str) -> String {
    format!("#org/{}/root", notes::compact(fingerprint))
}

/// The identity folder's name in the data directory.
pub const FOLDER: &str = "identity";
pub const ME: &str = "me.odid";
pub const DEVICE_FILE: &str = "device.json";
pub const REGISTRY_FILE: &str = "registry.json";
pub const UPGRADE_FILE: &str = "upgrade.json";
pub const ORGS: &str = "orgs";
pub const MEMBERSHIPS: &str = "memberships";
/// D740: under `orgs/`, what each organisation whose root is here issued (`issued/<org>/<id>.json`).
const ISSUED: &str = "issued";
/// D740: the file a membership is handed over in.
pub const MEMBER_FILE: &str = "onedesk-member-file/1";

/// Why something about the identity cannot be done (the reason codes the shell words).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IdError {
    /// No person on this device.
    NoPerson,
    /// Waiting for another device to admit this one.
    NotJoined,
    /// This device was revoked.
    DeviceRevoked,
    /// The root key is not on this device.
    NotCustodian,
    /// A person is here already.
    Exists,
    /// A card that is not this person's (or does not hold this device).
    NotMine,
    BadRecovery(Option<usize>),
    RecoveryNotConfirmed,
    /// The check code the user saw is not the request's.
    ChangedSinceInspect,
    NotFound,
    Invalid(&'static str),
    Format(FormatError),
    Keychain(String),
    Io(String),
}

impl IdError {
    pub fn reason(&self) -> &'static str {
        match self {
            IdError::NoPerson => "noIdentity",
            IdError::NotJoined => "notJoined",
            IdError::DeviceRevoked => "deviceRevoked",
            IdError::NotCustodian => "notCustodian",
            IdError::Exists => "exists",
            IdError::NotMine => "notMine",
            IdError::BadRecovery(_) => "badRecovery",
            IdError::RecoveryNotConfirmed => "recoveryNotConfirmed",
            IdError::ChangedSinceInspect => "changedSinceInspect",
            IdError::NotFound => "notFound",
            IdError::Invalid(r) => r,
            IdError::Format(e) => e.reason.code(),
            IdError::Keychain(_) | IdError::Io(_) => "internal",
        }
    }
}

impl From<FormatError> for IdError {
    fn from(e: FormatError) -> Self {
        IdError::Format(e)
    }
}

pub type IdResult<T> = Result<T, IdError>;

/// `device.json`: this device.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceFile {
    pub format: u64,
    pub device: String,
    pub name: String,
    pub sign_key: String,
    pub box_key: String,
    pub created_at: i64,
    /// The person this device belongs to; `None` while waiting to be admitted.
    pub root: Option<String>,
    #[serde(default)]
    pub recovery_confirmed: bool,
}

/// `registry.json`: where the identity is registered.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RegistryFile {
    pub format: u64,
    #[serde(default)]
    pub server: String,
    #[serde(default)]
    pub number: Option<String>,
    #[serde(default)]
    pub registered_at: Option<i64>,
    /// A card not sent yet (sent when the registry can be reached).
    #[serde(default)]
    pub pending_upload: bool,
}

/// `upgrade.json`: what stage 2's upgrade did.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpgradeFile {
    pub at: i64,
    pub root: String,
    /// `(workspace id, fingerprint)` of every key from before.
    pub from: Vec<(String, String)>,
}

/// D805: what [`Store::org_follow_table`] did for one organisation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OrgLaterKey {
    pub name: String,
    pub fingerprint: String,
    pub algs: Vec<String>,
    /// Memberships issued again with `also`.
    pub members: usize,
}

/// A private Ed25519 key in memory (a root, or this device's signing key).
pub struct SeedSigner {
    key: SigningKey,
    name: String,
}

impl SeedSigner {
    pub fn new(seed: [u8; 32], name: impl Into<String>) -> Self {
        SeedSigner { key: SigningKey::from_bytes(&seed), name: name.into() }
    }
    pub fn generate(name: impl Into<String>) -> IdResult<(Self, [u8; 32])> {
        let seed = random_seed()?;
        Ok((Self::new(seed, name), seed))
    }
    pub fn fingerprint(&self) -> String {
        keys::fingerprint(&hex(self.key.verifying_key().as_bytes())).unwrap_or_default()
    }
    /// 7-5 §6 (D-SA12): the root key of the later algorithm `alg` this root (as a recovery card's seed) has.
    pub fn later(&self, alg: &str) -> IdResult<Box<dyn keys::Signer + Send + Sync>> {
        keys::later_root(alg, &self.key.to_bytes(), &self.name).ok_or_else(|| IdError::Format(onedesk_formats::Reason::TooNewAlg(alg.to_string()).into()))
    }
    /// The later root keys a card lists, each derived again here (7-5 §6). A key this root does not derive is refused
    /// (`notMine`); one of an algorithm not known here, `tooNew`: a card is not written again by a program that cannot
    /// sign with every lock it has.
    fn later_all(&self, listed: &[RootKey]) -> IdResult<Vec<Box<dyn keys::Signer + Send + Sync>>> {
        let mut out = Vec::new();
        for k in listed {
            let s = self.later(keys::alg_of(&k.key))?;
            if s.public_key() != k.key {
                return Err(IdError::NotMine);
            }
            out.push(s);
        }
        Ok(out)
    }
}

impl keys::Signer for SeedSigner {
    fn public_key(&self) -> String {
        hex(self.key.verifying_key().as_bytes())
    }
    fn name(&self) -> String {
        self.name.clone()
    }
    fn sign(&self, message: &[u8]) -> Result<String, FormatError> {
        Ok(hex(&self.key.sign(message).to_bytes()))
    }
}

/// This device signing: its key, certificate, the person's card and, in an organisation's name, the membership.
pub struct DeviceSealer {
    key: SigningKey,
    device: Doc,
    card: Card2,
    member: Option<(Doc, Card2)>,
    name: String,
    /// 7-5 §9.1 (D661): this device's keys of later algorithms its certificate lists; `only_later`: the first generation
    /// no longer signs (the second step), the first of them signs instead.
    later: Vec<Box<dyn keys::Signer + Send + Sync>>,
    only_later: bool,
    /// The person's root key and fingerprint (or the organisation's, when signing in its name).
    pub root_key: String,
    pub root: String,
    pub device_id: String,
    pub device_name: String,
    pub person: String,
}

impl std::fmt::Debug for DeviceSealer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "DeviceSealer({} as {})", self.device_id, self.root)
    }
}

impl seal::Sealer for DeviceSealer {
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
        self.name.clone()
    }
    fn now(&self) -> i64 {
        crate::util::now_ms()
    }
    fn sign(&self, message: &[u8]) -> Result<String, FormatError> {
        match self.later.first() {
            Some(l) if self.only_later => l.sign(message),
            _ => Ok(hex(&self.key.sign(message).to_bytes())),
        }
    }
    fn sign_also(&self, message: &[u8]) -> Result<Vec<onedesk_formats::doc::Also>, FormatError> {
        if self.only_later {
            return Ok(vec![]);
        }
        let refs: Vec<&dyn keys::Signer> = self.later.iter().map(|b| b.as_ref() as &dyn keys::Signer).collect();
        onedesk_formats::doc::sign_also(message, &refs)
    }
}

/// This device's receiving keys, opening envelopes (身-25): the first generation's and, from 8-0 (D866), one of each
/// later suite it has, with the ones it replaced (they only open).
pub struct DeviceBox {
    device: String,
    keys: Vec<(&'static str, [u8; 32])>,
}

impl DeviceBox {
    /// The suites this device holds a key of.
    pub fn suites(&self) -> Vec<&'static str> {
        let mut v: Vec<&'static str> = self.keys.iter().map(|(s, _)| *s).collect();
        v.dedup();
        v
    }
}

impl envelope::BoxOpener for DeviceBox {
    fn device(&self) -> String {
        self.device.clone()
    }
    fn open(&self, suite: &str, enc: &[u8], ciphertext: &[u8], info: &[u8], aad: &[u8]) -> Result<Vec<u8>, FormatError> {
        self.keys.iter().filter(|(s, _)| *s == suite).find_map(|(s, k)| envelope::open_with_suite(s, k, enc, ciphertext, info, aad).ok()).ok_or_else(|| onedesk_formats::Reason::BadSignature.into())
    }
}

pub fn random_seed() -> IdResult<[u8; 32]> {
    let mut seed = [0u8; 32];
    getrandom::fill(&mut seed).map_err(|e| IdError::Keychain(e.to_string()))?;
    Ok(seed)
}

fn now() -> i64 {
    crate::util::now_ms()
}

fn clean_name(s: &str, required: bool) -> IdResult<String> {
    let t = s.trim().to_string();
    if required && t.is_empty() {
        return Err(IdError::Invalid("name"));
    }
    if t.chars().count() > notes::MAX_NAME {
        return Err(IdError::Invalid("name"));
    }
    Ok(t)
}

/// The identity folder and the keychain, together.
#[derive(Clone)]
pub struct Store {
    pub dir: PathBuf,
    pub secrets: SecretStoreHandle,
}

impl std::fmt::Debug for Store {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "person::Store({})", self.dir.display())
    }
}

/// What this device knows about its person, read from the folder.
#[derive(Debug, Clone)]
pub struct Current {
    pub device: DeviceFile,
    /// `None` while waiting to be admitted.
    pub person: Option<Person>,
    pub registry: RegistryFile,
}

impl Current {
    /// The person, when this device belongs to one and is not revoked.
    pub fn joined(&self) -> IdResult<&Person> {
        let p = self.person.as_ref().ok_or(IdError::NotJoined)?;
        if !self.device.root.as_deref().is_some_and(|r| same(r, &p.root)) || !p.devices.contains_key(&self.device.device) {
            return Err(IdError::NotJoined);
        }
        if p.revoked_at("device", &self.device.device).is_some() {
            return Err(IdError::DeviceRevoked);
        }
        Ok(p)
    }
}

fn read_json<T: serde::de::DeserializeOwned>(path: &Path) -> Option<T> {
    serde_json::from_slice(&std::fs::read(path).ok()?).ok()
}

impl Store {
    pub fn new(dir: impl Into<PathBuf>, secrets: SecretStoreHandle) -> Self {
        Store { dir: dir.into(), secrets }
    }

    fn secret(&self, account: &str) -> IdResult<Option<String>> {
        self.secrets.0.get(account).map_err(IdError::Keychain)
    }

    fn seed(&self, account: &str) -> IdResult<Option<[u8; 32]>> {
        Ok(self.secret(account)?.and_then(|h| unhex(&h)).and_then(|b| <[u8; 32]>::try_from(b).ok()))
    }

    /* ---------------------------------------------------------------- reading (both processes) */

    pub fn device_file(&self) -> Option<DeviceFile> {
        read_json(&self.dir.join(DEVICE_FILE))
    }

    pub fn registry(&self) -> RegistryFile {
        read_json(&self.dir.join(REGISTRY_FILE)).unwrap_or(RegistryFile { format: 1, ..Default::default() })
    }

    /// The person's card as kept here (with the notes not in it, see [`Person::extra`]).
    pub fn me(&self) -> Option<Person> {
        let bytes = std::fs::read(self.dir.join(ME)).ok()?;
        let stored: Stored = serde_json::from_slice(&bytes).ok()?;
        Person::from_stored(&stored.card(), &stored.extra).ok()
    }

    pub fn current(&self) -> Option<Current> {
        let device = self.device_file()?;
        Some(Current { person: self.me(), registry: self.registry(), device })
    }

    /// The modification time of the files that matter (the worker reads again when it changes).
    pub fn stamp(&self) -> Option<std::time::SystemTime> {
        [ME, DEVICE_FILE].iter().filter_map(|f| std::fs::metadata(self.dir.join(f)).ok()?.modified().ok()).max()
    }

    /// Whether a keychain account is there, by its name (the value not read: macOS asks nothing).
    fn has(&self, account: &str) -> bool {
        self.secrets.0.list(account).is_ok_and(|v| v.iter().any(|a| a == account))
    }

    /// Whether this device holds the root key (by the account's name; signing with it checks the key itself, `root`).
    pub fn custodian(&self) -> bool {
        self.me().is_some() && self.has(ROOT_ACCOUNT)
    }

    /// Organisations whose root is here.
    pub fn orgs(&self) -> Vec<(Person, bool)> {
        let Ok(rd) = std::fs::read_dir(self.dir.join(ORGS)) else { return vec![] };
        let mut out = Vec::new();
        for e in rd.flatten() {
            let n = e.file_name().to_string_lossy().into_owned();
            if n.starts_with('.') || !n.ends_with(".odid") {
                continue;
            }
            if let Some(c) = read_json::<Card2>(&e.path()) {
                if let Ok(p) = Person::open(&c) {
                    let holds = self.has(&org_account(&p.root));
                    out.push((p, holds));
                }
            }
        }
        out.sort_by(|a, b| a.0.name.cmp(&b.0.name));
        out
    }

    /// Memberships held by this person.
    pub fn memberships(&self) -> Vec<(Membership, Doc)> {
        let Ok(rd) = std::fs::read_dir(self.dir.join(MEMBERSHIPS)) else { return vec![] };
        let mut out: Vec<(Membership, Doc)> = rd
            .flatten()
            .filter(|e| !e.file_name().to_string_lossy().starts_with('.'))
            .filter_map(|e| read_json::<Doc>(&e.path()))
            .filter_map(|d| notes::open_membership(&d).ok().map(|m| (m, d)))
            .collect();
        out.sort_by(|a, b| a.0.org_name.cmp(&b.0.org_name));
        out
    }

    fn org_card(&self, fingerprint: &str) -> Option<Card2> {
        read_json(&self.dir.join(ORGS).join(format!("{}.odid", notes::compact(fingerprint))))
    }

    /// This device, signing for its person — or, with `org`, in that organisation's name (a membership held here
    /// must allow `action`).
    pub fn sealer(&self, org: Option<&str>, action: &str) -> IdResult<DeviceSealer> {
        self.sealer_as(org, action, true)
    }

    /// [`Store::sealer`], saying whether the first generation still signs (7-5 §9.1: not from the second step on, when
    /// this device has a later key; one in an organisation's name keeps the first generation, D661).
    pub fn sealer_as(&self, org: Option<&str>, action: &str, first_gen_signs: bool) -> IdResult<DeviceSealer> {
        let cur = self.current().ok_or(IdError::NoPerson)?;
        let p = cur.joined()?.clone();
        let (cert, doc) = p.devices.get(&cur.device.device).cloned().ok_or(IdError::NotJoined)?;
        let seed = self.seed(SIGN_ACCOUNT)?.ok_or(IdError::NotJoined)?;
        let key = SigningKey::from_bytes(&seed);
        if hex(key.verifying_key().as_bytes()) != cert.sign_key {
            return Err(IdError::NotJoined);
        }
        let member = match org {
            None => None,
            Some(o) => {
                let (m, d) = self.memberships().into_iter().find(|(m, _)| same(&m.org, o) && same(&m.member, &p.root)).ok_or(IdError::Invalid("notMember"))?;
                m.allows(action, now()).map_err(|r| IdError::Invalid(r.code()))?;
                let card = self.org_card(o).ok_or(IdError::Invalid("notMember"))?;
                if Person::open(&card).ok().and_then(|c| c.revoked_at("member", &m.id)).is_some() {
                    return Err(IdError::Invalid("memberRevoked"));
                }
                Some((d, card, m))
            }
        };
        let (root, root_key, name) = match &member {
            Some((_, _, m)) => (m.org.clone(), m.org_key.clone(), m.org_name.clone()),
            None => (p.root.clone(), p.root_key.clone(), p.name.clone()),
        };
        let later = if member.is_none() { self.own_later(&cert)? } else { vec![] };
        let only_later = !first_gen_signs && !later.is_empty();
        Ok(DeviceSealer {
            key,
            later,
            only_later,
            device: doc,
            card: p.card.clone(),
            member: member.map(|(d, c, _)| (d, c)),
            name,
            root_key,
            root,
            device_id: cert.device.clone(),
            device_name: cert.name.clone(),
            person: p.root.clone(),
        })
    }

    /// This device's keys of later algorithms its certificate lists, from the keychain (those this program knows).
    fn own_later(&self, cert: &DeviceCert) -> IdResult<Vec<Box<dyn keys::Signer + Send + Sync>>> {
        let mut out = Vec::new();
        for k in cert.sign_keys()? {
            let alg = keys::alg_of(&k).to_string();
            let Some(seed) = self.seed(&later_account(&alg))? else { continue };
            if let Some(s) = keys::later_signer(&alg, &seed, &cert.name) {
                if s.public_key() == k {
                    out.push(s);
                }
            }
        }
        Ok(out)
    }

    /// This device's key of the later algorithm `alg`, made on first use and kept in the keychain.
    fn later_key(&self, alg: &str, name: &str) -> IdResult<Box<dyn keys::Signer + Send + Sync>> {
        let account = later_account(alg);
        let seed = match self.seed(&account)? {
            Some(s) => s,
            None => {
                let s = random_seed()?;
                self.set_seed(&account, &s)?;
                s
            }
        };
        keys::later_signer(alg, &seed, name).ok_or_else(|| IdError::Format(onedesk_formats::Reason::TooNewAlg(alg.to_string()).into()))
    }

    /// 7-5 §9.1 (D661): asks for this device's key of `alg` to go into its certificate (the custodian admits it,
    /// [`Store::admit_later_key`]).
    pub fn later_key_request(&self, alg: &str) -> IdResult<Doc> {
        let cur = self.current().ok_or(IdError::NoPerson)?;
        let p = cur.joined()?;
        let (cert, _) = p.devices.get(&cur.device.device).ok_or(IdError::NotJoined)?;
        let later = self.later_key(alg, &cert.name)?;
        let dev = self.device_signer()?;
        let r = notes::LaterKeyRequest { device: cert.device.clone(), key: later.public_key(), at: now() };
        Ok(Doc::make_also(&r, notes::LATER_KEY, &dev, &[later.as_ref() as &dyn keys::Signer])?)
    }

    /// The custodian lists a device's later key in its certificate (vouched for by every root key). Already there:
    /// nothing changes.
    pub fn admit_later_key(&self, request: &Doc) -> IdResult<Person> {
        let root = self.root()?;
        let p = self.me().ok_or(IdError::NoPerson)?;
        let r: notes::LaterKeyRequest = request.body()?;
        let (cert, _) = p.devices.values().find(|(c, _)| notes::same(&c.device, &r.device)).cloned().ok_or(IdError::NotFound)?;
        if p.revoked_at("device", &cert.device).is_some() {
            return Err(IdError::DeviceRevoked);
        }
        notes::open_later_key(request, &cert)?;
        self.with_later_key(&root, p, &cert, &r.key)
    }

    /// Writes `cert` again with `key` among its later keys (one per algorithm), signed by every root key.
    fn with_later_key(&self, root: &SeedSigner, mut p: Person, cert: &DeviceCert, key: &str) -> IdResult<Person> {
        let mut ks = cert.sign_keys()?;
        if ks.iter().any(|k| k == key) {
            return Ok(p);
        }
        ks.retain(|k| keys::alg_of(k) != keys::alg_of(key));
        ks.push(key.to_string());
        let mut c = cert.clone();
        c.set_sign_keys(&ks);
        c.issued = now();
        let doc = self.sign_cert(root, &p.root_keys, &c)?;
        p.devices.insert(c.device.clone(), (notes::open_device(&doc)?, doc));
        self.resign(root, &p)
    }

    /// 7-5 §9.1 first step (D661), on the custodian: for each later signature algorithm the table has in use and this
    /// program knows, the person gets its root key and this device its own key. Elsewhere: nothing (the custodian does
    /// it; other devices ask with [`Store::later_key_request`]).
    pub fn follow_table(&self, in_use: &[&str]) -> IdResult<Option<Person>> {
        if !self.custodian() {
            return Ok(None);
        }
        let mut out = None;
        for alg in in_use.iter().filter(|a| **a != "ed25519" && keys::is_known(a)) {
            let p = self.add_root_key(alg)?;
            let cur = self.current().ok_or(IdError::NoPerson)?;
            let Some((cert, _)) = p.devices.get(&cur.device.device).cloned() else { continue };
            if cert.sign_keys()?.iter().any(|k| keys::alg_of(k) == *alg) {
                continue;
            }
            let later = self.later_key(alg, &cert.name)?;
            let root = self.root()?;
            out = Some(self.with_later_key(&root, p, &cert, &later.public_key())?);
        }
        Ok(out)
    }

    /// D805 (7-5 item 6): for each organisation whose root is here, a root key of each later signature algorithm in use
    /// that this program knows (derived from its recovery card's seed, as a person's), its card signed again by every
    /// root key, and each current membership it issued that is kept here issued again with the whole `also`: from the
    /// day the card lists the key, a membership without it is refused.
    pub fn org_follow_table(&self, in_use: &[&str]) -> IdResult<Vec<OrgLaterKey>> {
        let mut out = Vec::new();
        for (org, holds) in self.orgs() {
            if !holds {
                continue;
            }
            let Some(seed) = self.seed(&org_account(&org.root))? else { continue };
            let root = SeedSigner::new(seed, org.name.clone());
            if !same(&root.fingerprint(), &org.root) {
                continue;
            }
            let mut p = org.clone();
            let mut algs = vec![];
            for alg in in_use.iter().filter(|a| **a != "ed25519" && keys::is_known(a)) {
                if p.root_keys.iter().any(|k| keys::alg_of(&k.key) == *alg) {
                    continue;
                }
                p.root_keys.push(RootKey { key: root.later(alg)?.public_key(), since: now() });
                algs.push(alg.to_string());
            }
            if algs.is_empty() {
                continue;
            }
            let later = root.later_all(&p.root_keys)?;
            let refs: Vec<&dyn keys::Signer> = later.iter().map(|b| b.as_ref() as &dyn keys::Signer).collect();
            let card = card2::make_also(&root, &refs, &p.body(now()))?;
            let fresh = Person::open(&card)?;
            let mut members = 0;
            for (m, _) in self.memberships() {
                if !same(&m.org, &fresh.root) || m.until.is_some_and(|u| u <= now()) || fresh.revoked_at("member", &m.id).is_some() {
                    continue;
                }
                let mut m = m.clone();
                m.issued = now();
                let doc = Doc::make_also(&m, notes::MEMBER, &root, &refs)?;
                self.write_atomic(&Path::new(MEMBERSHIPS).join(format!("{}.json", m.id)), &serde_json::to_vec_pretty(&doc).map_err(|e| IdError::Io(e.to_string()))?)?;
                members += 1;
            }
            self.write_atomic(&Path::new(ORGS).join(format!("{}.odid", notes::compact(&fresh.root))), &card2::to_bytes(&fresh.card))?;
            out.push(OrgLaterKey { name: fresh.name.clone(), fingerprint: fresh.root.clone(), algs, members });
        }
        Ok(out)
    }

    /// This device's signing key (for the registry's requests; nothing else signs with it this way).
    pub fn device_signer(&self) -> IdResult<SeedSigner> {
        let d = self.device_file().ok_or(IdError::NoPerson)?;
        let seed = self.seed(SIGN_ACCOUNT)?.ok_or(IdError::NotJoined)?;
        let s = SeedSigner::new(seed, d.name.clone());
        if keys::Signer::public_key(&s) != d.sign_key {
            return Err(IdError::NotJoined);
        }
        Ok(s)
    }

    /// This device's receiving keys: the first generation's, and each later suite's kept here (the current one first,
    /// then those it replaced, newest first; D866).
    pub fn device_box(&self) -> IdResult<DeviceBox> {
        let d = self.device_file().ok_or(IdError::NoPerson)?;
        let mut keys = vec![(envelope::SUITE, self.seed(BOX_ACCOUNT)?.ok_or(IdError::NotJoined)?)];
        for suite in envelope::SUITES.iter().filter(|s| **s != envelope::SUITE) {
            if let Some(k) = self.seed(&box_account(suite))? {
                keys.push((suite, k));
            }
            let mut old: Vec<String> = self.secrets.0.list(&format!("{}/", box_account(suite))).map_err(IdError::Keychain)?;
            old.sort_by(|a, b| b.cmp(a));
            for a in old {
                if let Some(k) = self.seed(&a)? {
                    keys.push((suite, k));
                }
            }
        }
        Ok(DeviceBox { device: d.device, keys })
    }

    /// 8-0 §7.2 (D865): the later envelope suites the table in force has in use that this program knows: the ones this
    /// device should have a receiving key of.
    pub fn box_suites_wanted(&self) -> Vec<&'static str> {
        let t = self.alg_state().in_force();
        let in_use = t.in_use(onedesk_formats::algorithms::Kind::Box, now());
        envelope::SUITES.iter().copied().filter(|s| *s != envelope::SUITE && in_use.contains(s)).collect()
    }

    /// This device's receiving key of `suite` (public, as a certificate writes it), made on first use and kept in the
    /// keychain.
    pub fn own_box_key(&self, suite: &str) -> IdResult<String> {
        let account = box_account(suite);
        if let Some(k) = self.seed(&account)? {
            return envelope::box_public_of(suite, &k).ok_or(IdError::Invalid("suite"));
        }
        let (private, public) = envelope::new_box_key_of(suite).ok_or_else(|| IdError::Format(onedesk_formats::Reason::TooNewAlg(suite.to_string()).into()))?;
        self.set_seed(&account, &private)?;
        Ok(public)
    }

    /// D874 (8-0 §7.6): a new receiving key of `suite` for this device; the one it had is kept under another account,
    /// only to open what was sealed to it. No button asks for this; the custodian lists the new key as any other.
    pub fn replace_box_key(&self, suite: &str) -> IdResult<String> {
        let account = box_account(suite);
        if let Some(old) = self.seed(&account)? {
            self.set_seed(&retired_box_account(suite, now()), &old)?;
            self.secrets.0.delete(&account).map_err(IdError::Keychain)?;
        }
        self.own_box_key(suite)
    }

    /// This device's receiving keys of the suites wanted (made now if missing): what a certificate it signs itself, or a
    /// login request, lists in `boxKeys`.
    fn own_box_keys(&self) -> IdResult<Vec<String>> {
        self.box_suites_wanted().into_iter().map(|s| self.own_box_key(s)).collect()
    }

    /// 8-0 §7.2 (D865): asks for this device's receiving key of `suite` to go into its certificate (signed by its
    /// signing key and its later ones; the custodian admits it, [`Store::admit_later_box`]).
    pub fn later_box_request(&self, suite: &str) -> IdResult<Doc> {
        let cur = self.current().ok_or(IdError::NoPerson)?;
        let p = cur.joined()?;
        let (cert, _) = p.devices.get(&cur.device.device).ok_or(IdError::NotJoined)?;
        let key = self.own_box_key(suite)?;
        let dev = self.device_signer()?;
        let later = self.own_later(cert)?;
        let refs: Vec<&dyn keys::Signer> = later.iter().map(|b| b.as_ref() as &dyn keys::Signer).collect();
        let r = notes::LaterBoxRequest { device: cert.device.clone(), key, at: now() };
        Ok(Doc::make_also(&r, notes::LATER_BOX, &dev, &refs)?)
    }

    /// The custodian lists a device's receiving key of a later suite in its certificate (replacing one of the same
    /// suite, D874). Already there: nothing changes.
    pub fn admit_later_box(&self, request: &Doc) -> IdResult<Person> {
        let root = self.root()?;
        let p = self.me().ok_or(IdError::NoPerson)?;
        let r: notes::LaterBoxRequest = request.body()?;
        let (cert, _) = p.devices.values().find(|(c, _)| notes::same(&c.device, &r.device)).cloned().ok_or(IdError::NotFound)?;
        if p.revoked_at("device", &cert.device).is_some() {
            return Err(IdError::DeviceRevoked);
        }
        notes::open_later_box(request, &cert)?;
        self.with_box_key(&root, p, &cert, &r.key)
    }

    /// Writes `cert` again with `key` among its receiving keys of later suites (one per suite), signed by every root key.
    fn with_box_key(&self, root: &SeedSigner, mut p: Person, cert: &DeviceCert, key: &str) -> IdResult<Person> {
        let mut ks = cert.box_keys()?;
        if ks.iter().any(|k| k == key) {
            return Ok(p);
        }
        ks.retain(|k| keys::alg_of(k) != keys::alg_of(key));
        ks.push(key.to_string());
        let mut c = cert.clone();
        c.set_box_keys(&ks);
        c.issued = now();
        let doc = self.sign_cert(root, &p.root_keys, &c)?;
        p.devices.insert(c.device.clone(), (notes::open_device(&doc)?, doc));
        self.resign(root, &p)
    }

    /// 8-0 §7.2 item 4 (D865), on the custodian: this device's own receiving key of each wanted suite goes straight
    /// into its certificate. Elsewhere, or nothing to add: `None`.
    pub fn follow_box(&self) -> IdResult<Option<Person>> {
        if !self.custodian() {
            return Ok(None);
        }
        let mut out = None;
        for suite in self.box_suites_wanted() {
            let p = self.me().ok_or(IdError::NoPerson)?;
            let cur = self.current().ok_or(IdError::NoPerson)?;
            let Some((cert, _)) = p.devices.get(&cur.device.device).cloned() else { continue };
            let key = self.own_box_key(suite)?;
            if cert.box_keys()?.contains(&key) {
                continue;
            }
            let root = self.root()?;
            out = Some(self.with_box_key(&root, p, &cert, &key)?);
        }
        Ok(out)
    }

    /// 8-0 §7.2: the later suites this device should list but its certificate does not (yet) list with the key it
    /// holds — what it asks the custodian for, one at a time.
    pub fn box_keys_missing(&self) -> IdResult<Vec<&'static str>> {
        let cur = self.current().ok_or(IdError::NoPerson)?;
        let p = cur.joined()?;
        let (cert, _) = p.devices.get(&cur.device.device).ok_or(IdError::NotJoined)?;
        let listed = cert.box_keys()?;
        let mut out = vec![];
        for s in self.box_suites_wanted() {
            if !listed.contains(&self.own_box_key(s)?) {
                out.push(s);
            }
        }
        Ok(out)
    }

    /* ---------------------------------------------------------------- writing (main process only) */

    fn write_atomic(&self, name: &Path, bytes: &[u8]) -> IdResult<()> {
        let path = self.dir.join(name);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| IdError::Io(e.to_string()))?;
        }
        static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let tmp = path.with_extension(format!("tmp-{}-{}", std::process::id(), SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)));
        std::fs::write(&tmp, bytes).and_then(|_| std::fs::rename(&tmp, &path)).map_err(|e| {
            let _ = std::fs::remove_file(&tmp);
            IdError::Io(e.to_string())
        })
    }

    /// 7-5 §8.4 (D660): the algorithm status tables kept here (none yet: an empty state).
    pub fn alg_state(&self) -> crate::algorithms::AlgState {
        read_json(&self.dir.join(crate::algorithms::STATE_FILE)).unwrap_or_default()
    }

    pub fn save_alg_state(&self, s: &crate::algorithms::AlgState) -> IdResult<()> {
        self.write_json(crate::algorithms::STATE_FILE, s)
    }

    fn write_json<T: Serialize>(&self, name: &str, v: &T) -> IdResult<()> {
        self.write_atomic(Path::new(name), &serde_json::to_vec_pretty(v).map_err(|e| IdError::Io(e.to_string()))?)
    }

    fn set_seed(&self, account: &str, seed: &[u8; 32]) -> IdResult<()> {
        self.secrets.0.set(account, &hex(seed)).map_err(IdError::Keychain)?;
        // Read back: a key that did not stick would sign nothing (and an upgrade must not delete the old ones).
        if self.seed(account)? != Some(*seed) {
            return Err(IdError::Keychain(format!("{account} did not stick")));
        }
        Ok(())
    }

    /// Stores the person's merged view.
    pub fn save_me(&self, p: &Person) -> IdResult<()> {
        self.write_json(ME, &Stored::of(p))
    }

    pub fn save_device(&self, d: &DeviceFile) -> IdResult<()> {
        self.write_json(DEVICE_FILE, d)
    }

    pub fn save_registry(&self, r: &RegistryFile) -> IdResult<()> {
        self.write_json(REGISTRY_FILE, r)
    }

    /// The root key, when it is here.
    pub fn root(&self) -> IdResult<SeedSigner> {
        let p = self.me().ok_or(IdError::NoPerson)?;
        let seed = self.seed(ROOT_ACCOUNT)?.ok_or(IdError::NotCustodian)?;
        let s = SeedSigner::new(seed, p.name.clone());
        if !same(&s.fingerprint(), &p.root) {
            return Err(IdError::NotCustodian);
        }
        Ok(s)
    }

    /// New keys for this device (kept for good: a device's keys never change), and its `device.json` with no person.
    fn new_device(&self, name: &str) -> IdResult<DeviceFile> {
        let name = clean_name(name, true)?;
        let sign = random_seed()?;
        let (box_private, box_public) = envelope::new_box_key();
        self.set_seed(SIGN_ACCOUNT, &sign)?;
        self.set_seed(BOX_ACCOUNT, &box_private)?;
        let pk = hex(SigningKey::from_bytes(&sign).verifying_key().as_bytes());
        let d = DeviceFile { format: 1, device: keys::fingerprint(&pk).unwrap_or_default(), name, sign_key: pk, box_key: hex(&box_public), created_at: now(), root: None, recovery_confirmed: false };
        self.save_device(&d)?;
        Ok(d)
    }

    /// This device's keys, made now if it has none (a device keeps its keys across joining and leaving).
    fn device_or_new(&self, name: &str) -> IdResult<DeviceFile> {
        if let (Some(d), Ok(Some(_)), Ok(Some(_))) = (self.device_file(), self.seed(SIGN_ACCOUNT), self.seed(BOX_ACCOUNT)) {
            return Ok(d);
        }
        self.new_device(name)
    }

    /// A device certificate signed by the root and, when the person has later root keys (`root_keys`), by each of them
    /// in `also` (D802): it stands on its own then, not only through the card that lists it (spec §28.2, D792).
    fn sign_cert(&self, root: &SeedSigner, root_keys: &[RootKey], c: &DeviceCert) -> IdResult<Doc> {
        let later = root.later_all(root_keys)?;
        if later.is_empty() {
            return Ok(Doc::make(c, notes::DEVICE, root)?);
        }
        let refs: Vec<&dyn keys::Signer> = later.iter().map(|b| b.as_ref() as &dyn keys::Signer).collect();
        Ok(Doc::make_also(c, notes::DEVICE, root, &refs)?)
    }

    #[allow(clippy::too_many_arguments)]
    fn cert_for(&self, root: &SeedSigner, root_fp: &str, root_keys: &[RootKey], name: &str, sign_key: &str, box_key: &str, box_keys: &[String], receives: bool, since: i64) -> IdResult<Doc> {
        let mut c = DeviceCert {
            root: root_fp.to_string(),
            root_key: keys::Signer::public_key(root),
            device: keys::fingerprint(sign_key).ok_or(IdError::Invalid("signKey"))?,
            name: clean_name(name, true)?,
            sign_key: sign_key.to_string(),
            box_key: box_key.to_string(),
            since,
            issued: now(),
            former_ids: vec![], ..Default::default()
        };
        // 8-0 (D865): the receiving keys of later suites this program knows, one per suite.
        let mut later: Vec<String> = vec![];
        for k in box_keys {
            if envelope::is_box_key_known(k) && keys::named_alg(k).is_some() && !later.iter().any(|x| keys::alg_of(x) == keys::alg_of(k)) {
                later.push(k.clone());
            }
        }
        c.set_box_keys(&later);
        // D920: a device that opens nothing (a browser of the web version) is marked so.
        c.set_receives(receives);
        self.sign_cert(root, root_keys, &c)
    }

    /// Signs the merged view again (serial one more) and stores it.
    fn resign(&self, root: &SeedSigner, p: &Person) -> IdResult<Person> {
        let later = root.later_all(&p.root_keys)?;
        let refs: Vec<&dyn keys::Signer> = later.iter().map(|b| b.as_ref() as &dyn keys::Signer).collect();
        let card = card2::make_also(root, &refs, &p.body(now()))?;
        let fresh = Person::open(&card)?;
        self.save_me(&fresh)?;
        Ok(fresh)
    }

    /// 身-1: a new person on this device (it becomes a custodian). `seed`: an existing key to make the root (the
    /// upgrade, 身-10); `merged`: keys from before that sign a key change to it.
    pub fn create(&self, name: &str, org: &str, device_name: &str, seed: Option<[u8; 32]>, merged: &[[u8; 32]]) -> IdResult<Person> {
        if self.me().is_some() {
            return Err(IdError::Exists);
        }
        let name = clean_name(name, true)?;
        let org = clean_name(org, false)?;
        let seed = match seed {
            Some(s) => s,
            None => random_seed()?,
        };
        let root = SeedSigner::new(seed, name.clone());
        let fp = root.fingerprint();
        let mut previous = Vec::new();
        for old in merged {
            let o = SeedSigner::new(*old, name.clone());
            if same(&o.fingerprint(), &fp) {
                continue;
            }
            let r = Rotation { old: o.fingerprint(), old_key: keys::Signer::public_key(&o), new: fp.clone(), new_key: keys::Signer::public_key(&root), at: now(), reason: "merged".into() };
            previous.push(Doc::make(&r, notes::ROTATE, &o)?);
        }
        let mut d = self.device_or_new(device_name)?;
        let cert = self.cert_for(&root, &fp, &[], &d.name, &d.sign_key, &d.box_key, &self.own_box_keys()?, true, now())?;
        self.set_seed(ROOT_ACCOUNT, &seed)?;
        let body = CardBody { kind: "person".into(), name, org, root_key: String::new(), fingerprint: String::new(), serial: 1, updated_at: now(), devices: vec![cert], revoked: vec![], previous, member_of: vec![], ..Default::default() };
        let p = Person::open(&card2::make(&root, &body)?)?;
        self.save_me(&p)?;
        d.root = Some(fp);
        d.recovery_confirmed = false;
        self.save_device(&d)?;
        Ok(p)
    }

    /// The recovery code of the person's root (or an organisation's) — only where that root is.
    pub fn recovery_code(&self, org: Option<&str>) -> IdResult<Vec<String>> {
        let seed = match org {
            None => {
                self.root()?;
                self.seed(ROOT_ACCOUNT)?.ok_or(IdError::NotCustodian)?
            }
            Some(o) => self.seed(&org_account(o))?.ok_or(IdError::NotCustodian)?,
        };
        Ok(recovery::encode(&seed))
    }

    /// The user typed groups `answers` (1-based) of the person's recovery code back.
    pub fn confirm_recovery(&self, answers: &[(usize, String)]) -> IdResult<bool> {
        let groups = self.recovery_code(None)?;
        let ok = answers.len() >= 2 && answers.iter().all(|(i, a)| recovery::group_matches(&groups, *i, a));
        if ok {
            let mut d = self.device_file().ok_or(IdError::NoPerson)?;
            d.recovery_confirmed = true;
            self.save_device(&d)?;
        }
        Ok(ok)
    }

    /// 身-6, the new device's side: its keys and a login request for `number` (signed by its own key).
    pub fn pair_request(&self, number: &str, device_name: &str) -> IdResult<(Doc, String)> {
        if self.current().is_some_and(|c| c.joined().is_ok()) {
            return Err(IdError::Exists);
        }
        let d = self.device_or_new(device_name)?;
        let seed = self.seed(SIGN_ACCOUNT)?.ok_or(IdError::NotJoined)?;
        // 8-0 §7.2 item 5 (D865): its receiving keys of later suites go with the request.
        let box_keys = self.own_box_keys()?.into_iter().map(|key| notes::KeyItem { key }).collect();
        let req = PairRequest { number: number.to_string(), name: d.name.clone(), sign_key: d.sign_key.clone(), box_key: d.box_key.clone(), at: now(), box_keys, receives: None };
        let doc = Doc::make(&req, notes::PAIR, &SeedSigner::new(seed, d.name.clone()))?;
        Ok((doc, notes::check_code(&d.device)))
    }

    /// 身-6, the custodian's side: admits the device of a login request whose check code the user compared.
    pub fn admit(&self, request: &Doc, check: &str) -> IdResult<Person> {
        let req = notes::open_pair(request)?;
        if onedesk_formats::b32::normalize(check) != onedesk_formats::b32::normalize(&notes::check_code(&req.device())) {
            return Err(IdError::ChangedSinceInspect);
        }
        let root = self.root()?;
        let mut p = self.me().ok_or(IdError::NoPerson)?;
        let later: Vec<String> = req.box_keys.iter().map(|k| k.key.clone()).collect();
        let cert = self.cert_for(&root, &p.root, &p.root_keys, &req.name, &req.sign_key, &req.box_key, &later, req.receives != Some(false), now())?;
        let c = notes::open_device(&cert)?;
        p.devices.insert(c.device.clone(), (c, cert));
        self.resign(&root, &p)
    }

    /// The new device's side, once admitted: a card of its person that holds this device.
    pub fn join_with_card(&self, card: &Person) -> IdResult<Person> {
        let mut d = self.device_file().ok_or(IdError::NoPerson)?;
        if !card.devices.contains_key(&d.device) {
            return Err(IdError::NotMine);
        }
        let merged = match self.me().filter(|m| same(&m.root, &card.root)) {
            Some(mut m) => {
                m.merge(card)?;
                m
            }
            None => card.clone(),
        };
        self.save_me(&merged)?;
        d.root = Some(merged.root.clone());
        self.save_device(&d)?;
        Ok(merged)
    }

    /// Another card of this person (from another device, or the registry): merged in; signed again here when this
    /// device holds the root and the merge brought something new.
    pub fn merge_own(&self, card: &Person) -> IdResult<Person> {
        let mut me = self.me().ok_or(IdError::NoPerson)?;
        if !same(&card.root, &me.root) {
            // A key change to a new root (stage 2 §9.7 step 5): taken when the new card says it was ours.
            if card.is_or_was(&me.root) {
                if self.root().is_ok() {
                    let _ = self.secrets.0.delete(ROOT_ACCOUNT);
                }
                self.save_me(card)?;
                if let Some(mut d) = self.device_file() {
                    d.root = Some(card.root.clone());
                    self.save_device(&d)?;
                }
                return Ok(card.clone());
            }
            return Err(IdError::NotMine);
        }
        me.merge(card)?;
        if !me.is_whole() {
            if let Ok(root) = self.root() {
                return self.resign(&root, &me);
            }
        }
        self.save_me(&me)?;
        Ok(me)
    }

    /// 7-5 §9.1 first step (7-0 §5.4): the person gets a root key of the later algorithm `alg`, derived from the
    /// recovery card's seed (D-SA12), so the same card brings it back. Only where the root is (§16 item 2). Already
    /// there: nothing changes.
    pub fn add_root_key(&self, alg: &str) -> IdResult<Person> {
        let root = self.root()?;
        let mut p = self.me().ok_or(IdError::NoPerson)?;
        if p.root_keys.iter().any(|k| keys::alg_of(&k.key) == alg) {
            return Ok(p);
        }
        let key = root.later(alg)?.public_key();
        p.root_keys.push(RootKey { key, since: now() });
        // D792: a certificate listing keys of later algorithms is signed by every root key; since 8-0 most list a
        // receiving key of the new lock, so each such one is signed again with the new root key too.
        let listing: Vec<DeviceCert> = p.devices.values().map(|(c, _)| c.clone()).filter(|c| !c.sign_keys().unwrap_or_default().is_empty() || !c.box_keys().unwrap_or_default().is_empty()).collect();
        for mut c in listing {
            c.issued = now();
            let doc = self.sign_cert(&root, &p.root_keys, &c)?;
            p.devices.insert(c.device.clone(), (notes::open_device(&doc)?, doc));
        }
        self.resign(&root, &p)
    }

    /// 身-6 step 4 / 身-11: joins (or restores) with the recovery code. `card`: the person's latest card if known;
    /// `keep`: this device holds the root from now on.
    pub fn recovery_join(&self, code: &str, card: Option<&Person>, keep: bool, device_name: &str) -> IdResult<Person> {
        let seed = recovery::decode(code).map_err(|e| IdError::BadRecovery(match e {
            recovery::RecoveryError::Group(n) => Some(n),
            recovery::RecoveryError::Length => None,
        }))?;
        let root = SeedSigner::new(seed, "");
        let fp = root.fingerprint();
        let mut base = match (card, self.me()) {
            (Some(c), _) if same(&c.root, &fp) => c.clone(),
            (_, Some(m)) if same(&m.root, &fp) => m,
            (Some(_), _) => return Err(IdError::NotMine),
            _ => {
                // No card: a fresh one (merged with the old ones when they are seen).
                let body = CardBody { kind: "person".into(), name: device_name.into(), org: String::new(), root_key: String::new(), fingerprint: String::new(), serial: 0, updated_at: now(), devices: vec![], revoked: vec![], previous: vec![], member_of: vec![], ..Default::default() };
                Person::open(&card2::make(&root, &body)?)?
            }
        };
        let root = SeedSigner::new(seed, base.name.clone());
        let mut d = self.device_or_new(device_name)?;
        if !base.devices.contains_key(&d.device) {
            let cert = self.cert_for(&root, &fp, &base.root_keys, &d.name, &d.sign_key, &d.box_key, &self.own_box_keys()?, true, now())?;
            let c = notes::open_device(&cert)?;
            base.devices.insert(c.device.clone(), (c, cert));
        }
        let p = self.resign(&root, &base)?;
        if keep {
            self.set_seed(ROOT_ACCOUNT, &seed)?;
        } else {
            let _ = self.secrets.0.delete(ROOT_ACCOUNT);
        }
        d.root = Some(fp);
        d.recovery_confirmed = true;
        self.save_device(&d)?;
        Ok(p)
    }

    /// The root from here, or from a recovery code typed for this one action (not kept).
    fn root_or_code(&self, code: Option<&str>) -> IdResult<SeedSigner> {
        if let Ok(r) = self.root() {
            return Ok(r);
        }
        let code = code.ok_or(IdError::NotCustodian)?;
        let seed = recovery::decode(code).map_err(|_| IdError::BadRecovery(None))?;
        let p = self.me().ok_or(IdError::NoPerson)?;
        let s = SeedSigner::new(seed, p.name.clone());
        if !same(&s.fingerprint(), &p.root) {
            return Err(IdError::NotMine);
        }
        Ok(s)
    }

    /// 身-12: revokes a device (not this one).
    pub fn revoke(&self, device: &str, at: i64, reason: &str, code: Option<&str>) -> IdResult<Person> {
        let d = self.device_file().ok_or(IdError::NoPerson)?;
        if notes::compact(device) == notes::compact(&d.device) {
            return Err(IdError::Invalid("thisDevice"));
        }
        let root = self.root_or_code(code)?;
        let mut p = self.me().ok_or(IdError::NoPerson)?;
        let (cert, _) = p.devices.values().find(|(c, _)| notes::compact(&c.device) == notes::compact(device)).cloned().ok_or(IdError::NotFound)?;
        let r = Revocation { root: p.root.clone(), root_key: p.root_key.clone(), target: "device".into(), id: cert.device.clone(), at, reason: reason.to_string(), issued: now() };
        let doc = Doc::make(&r, notes::REVOKE, &root)?;
        p.revoked.insert(doc.signature.clone(), (r, doc));
        self.resign(&root, &p)
    }

    /// Renames a device (its certificate signed again).
    pub fn rename_device(&self, device: &str, name: &str) -> IdResult<Person> {
        let root = self.root()?;
        let mut p = self.me().ok_or(IdError::NoPerson)?;
        let (cert, _) = p.devices.values().find(|(c, _)| notes::compact(&c.device) == notes::compact(device)).cloned().ok_or(IdError::NotFound)?;
        // Its later keys, and whatever else it holds, stay (D802): only the name and the date it was issued change.
        let mut c = cert.clone();
        c.name = clean_name(name, true)?;
        c.issued = now();
        let doc = self.sign_cert(&root, &p.root_keys, &c)?;
        let c = notes::open_device(&doc)?;
        p.devices.insert(c.device.clone(), (c, doc));
        let out = self.resign(&root, &p)?;
        if let Some(mut d) = self.device_file().filter(|d| notes::compact(&d.device) == notes::compact(device)) {
            d.name = clean_name(name, true)?;
            self.save_device(&d)?;
        }
        Ok(out)
    }

    /// Name and organisation (on a custodian).
    pub fn rename(&self, name: Option<&str>, org: Option<&str>) -> IdResult<Person> {
        let root = self.root()?;
        let mut p = self.me().ok_or(IdError::NoPerson)?;
        if let Some(n) = name {
            p.name = clean_name(n, true)?;
        }
        if let Some(o) = org {
            p.org = clean_name(o, false)?;
        }
        self.resign(&root, &p)
    }

    /// This device stops holding the root (only when the recovery code was copied).
    pub fn leave_custodian(&self) -> IdResult<()> {
        let d = self.device_file().ok_or(IdError::NoPerson)?;
        if !d.recovery_confirmed {
            return Err(IdError::RecoveryNotConfirmed);
        }
        self.secrets.0.delete(ROOT_ACCOUNT).map_err(IdError::Keychain)
    }

    /// This device holds the root from now on (the recovery code typed).
    pub fn join_custodian(&self, code: &str) -> IdResult<()> {
        let s = self.root_or_code(Some(code))?;
        let seed = recovery::decode(code).map_err(|_| IdError::BadRecovery(None))?;
        let _ = s;
        self.set_seed(ROOT_ACCOUNT, &seed)
    }

    /// 身-13: a new root. The old one signs the key change; the new one signs every device not revoked again. Returns
    /// the new person and the new root's seed (its recovery code is shown before this is called for good: `seed`).
    pub fn rotate(&self, reason: &str, code: Option<&str>, new_seed: [u8; 32]) -> IdResult<Person> {
        let old = self.root_or_code(code)?;
        let p = self.me().ok_or(IdError::NoPerson)?;
        let new = SeedSigner::new(new_seed, p.name.clone());
        let nfp = new.fingerprint();
        let r = Rotation { old: p.root.clone(), old_key: p.root_key.clone(), new: nfp.clone(), new_key: keys::Signer::public_key(&new), at: now(), reason: reason.to_string() };
        let mut previous: Vec<Doc> = p.previous.values().map(|(_, d)| d.clone()).collect();
        // D810: the old root's later keys sign the key change too (spec §28.2: a signer with later root keys adds
        // `also`): a contact who pinned them can tell it from one a forger made with the first generation alone.
        let old_later = old.later_all(&p.root_keys)?;
        let old_refs: Vec<&dyn keys::Signer> = old_later.iter().map(|b| b.as_ref() as &dyn keys::Signer).collect();
        previous.push(Doc::make_also(&r, notes::ROTATE, &old, &old_refs)?);
        // The new root has a later root key of each algorithm the old one had, derived from the new recovery card
        // (§28.3), so the person keeps every lock across the change.
        let mut root_keys = Vec::new();
        for k in &p.root_keys {
            root_keys.push(RootKey { key: new.later(keys::alg_of(&k.key))?.public_key(), since: now() });
        }
        let new_later = new.later_all(&root_keys)?;
        let new_refs: Vec<&dyn keys::Signer> = new_later.iter().map(|b| b.as_ref() as &dyn keys::Signer).collect();
        // Each device's certificate as it was (its later keys too, D802), the new root its issuer.
        let mut devices = Vec::new();
        for (c, _) in p.devices.values() {
            if p.revoked_at("device", &c.device).is_some() {
                continue;
            }
            let mut c = c.clone();
            c.root = nfp.clone();
            c.root_key = keys::Signer::public_key(&new);
            c.issued = now();
            devices.push(self.sign_cert(&new, &root_keys, &c)?);
        }
        let mut body = CardBody { kind: p.kind.clone(), name: p.name.clone(), org: p.org.clone(), root_key: String::new(), fingerprint: String::new(), serial: 1, updated_at: now(), devices, revoked: vec![], previous, member_of: vec![], ..Default::default() };
        body.set_root_keys(&root_keys);
        let fresh = Person::open(&card2::make_also(&new, &new_refs, &body)?)?;
        self.set_seed(ROOT_ACCOUNT, &new_seed)?;
        self.save_me(&fresh)?;
        if let Some(mut d) = self.device_file() {
            d.root = Some(nfp);
            d.recovery_confirmed = true;
            self.save_device(&d)?;
        }
        Ok(fresh)
    }

    /// 身-20, 身-21: a new organisation held here, with a membership for this person.
    pub fn create_org(&self, name: &str) -> IdResult<Person> {
        let me = self.current().ok_or(IdError::NoPerson)?;
        let p = me.joined()?.clone();
        let name = clean_name(name, true)?;
        let seed = random_seed()?;
        let root = SeedSigner::new(seed, name.clone());
        let body = CardBody { kind: "org".into(), name: name.clone(), org: String::new(), root_key: String::new(), fingerprint: String::new(), serial: 1, updated_at: now(), devices: vec![], revoked: vec![], previous: vec![], member_of: vec![], ..Default::default() };
        let org = Person::open(&card2::make(&root, &body)?)?;
        self.set_seed(&org_account(&org.root), &seed)?;
        self.write_atomic(&Path::new(ORGS).join(format!("{}.odid", notes::compact(&org.root))), &card2::to_bytes(&org.card))?;
        let mut id = [0u8; 16];
        getrandom::fill(&mut id).map_err(|e| IdError::Keychain(e.to_string()))?;
        let m = Membership {
            id: hex(&id),
            org: org.root.clone(),
            org_key: org.root_key.clone(),
            org_name: name,
            member: p.root.clone(),
            member_key: p.root_key.clone(),
            member_name: p.name.clone(),
            title: String::new(),
            may: notes::MAY.iter().map(|s| s.to_string()).collect(),
            since: now() - 1,
            until: None,
            issued: now(),
        };
        let doc = Doc::make(&m, notes::MEMBER, &root)?;
        self.write_atomic(&Path::new(MEMBERSHIPS).join(format!("{}.json", m.id)), &serde_json::to_vec_pretty(&doc).map_err(|e| IdError::Io(e.to_string()))?)?;
        Ok(org)
    }

    /// D740 (stage 7 §13.2): an organisation whose root is here, with its root key to sign with.
    fn org_root(&self, org: &str) -> IdResult<(Person, SeedSigner)> {
        let (o, _) = self.orgs().into_iter().find(|(o, holds)| *holds && same(&o.root, org)).ok_or(IdError::Invalid("notHolder"))?;
        let seed = self.seed(&org_account(&o.root))?.ok_or(IdError::Invalid("notHolder"))?;
        Ok((o.clone(), SeedSigner::new(seed, o.name.clone())))
    }

    fn issued_dir(&self, org: &str) -> PathBuf {
        Path::new(ORGS).join(ISSUED).join(notes::compact(org))
    }

    /// D740: a membership of `org` (its root is here) given to `member` — signed with the organisation's root, kept here
    /// among what this organisation issued. `may` ⊆ the known rights; `until` (ms) when it ends.
    pub fn issue_membership(&self, org: &str, member: &Person, title: &str, may: &[String], until: Option<i64>) -> IdResult<Doc> {
        let (o, root) = self.org_root(org)?;
        if member.kind == "org" {
            return Err(IdError::Invalid("member"));
        }
        let title = clean_name(title, false)?;
        let mut may: Vec<String> = may.iter().filter(|m| notes::MAY.contains(&m.as_str())).cloned().collect();
        may.sort();
        may.dedup();
        if may.is_empty() || may.len() != may.iter().collect::<std::collections::BTreeSet<_>>().len() {
            return Err(IdError::Invalid("may"));
        }
        if until.is_some_and(|u| u <= now()) {
            return Err(IdError::Invalid("until"));
        }
        let mut id = [0u8; 16];
        getrandom::fill(&mut id).map_err(|e| IdError::Keychain(e.to_string()))?;
        let m = Membership {
            id: hex(&id),
            org: o.root.clone(),
            org_key: o.root_key.clone(),
            org_name: o.name.clone(),
            member: member.root.clone(),
            member_key: member.root_key.clone(),
            member_name: member.name.clone(),
            title,
            may,
            since: now() - 1,
            until,
            issued: now(),
        };
        let doc = Doc::make(&m, notes::MEMBER, &root)?;
        self.write_atomic(&self.issued_dir(org).join(format!("{}.json", m.id)), &serde_json::to_vec_pretty(&doc).map_err(|e| IdError::Io(e.to_string()))?)?;
        Ok(doc)
    }

    /// D740: what `org` issued here, newest first, each with when it was revoked (from the organisation's card).
    pub fn issued_memberships(&self, org: &str) -> Vec<(Membership, Doc, Option<i64>)> {
        let card = self.org_card(org).and_then(|c| Person::open(&c).ok());
        let Ok(rd) = std::fs::read_dir(self.dir.join(self.issued_dir(org))) else { return vec![] };
        let mut out: Vec<(Membership, Doc, Option<i64>)> = rd
            .flatten()
            .filter(|e| !e.file_name().to_string_lossy().starts_with('.'))
            .filter_map(|e| read_json::<Doc>(&e.path()))
            .filter_map(|d| notes::open_membership(&d).ok().map(|m| (m, d)))
            .map(|(m, d)| {
                let at = card.as_ref().and_then(|c| c.revoked_at("member", &m.id));
                (m, d, at)
            })
            .collect();
        out.sort_by_key(|a| std::cmp::Reverse(a.0.issued));
        out
    }

    /// D740: a membership of `org` revoked from `at` (ms): a revocation signed by the organisation's root, put in its
    /// card (shared boxes carry the card to the books it is named in, D849).
    pub fn revoke_membership(&self, org: &str, id: &str, at: i64, reason: &str) -> IdResult<Person> {
        let (mut o, root) = self.org_root(org)?;
        if !self.issued_memberships(org).iter().any(|(m, _, _)| m.id == id) {
            return Err(IdError::NotFound);
        }
        if o.revoked_at("member", id).is_some() {
            return Ok(o);
        }
        let r = Revocation { root: o.root.clone(), root_key: o.root_key.clone(), target: "member".into(), id: id.to_string(), at, reason: reason.chars().take(200).collect(), issued: now() };
        let doc = Doc::make(&r, notes::REVOKE, &root)?;
        o.revoked.insert(doc.signature.clone(), (r, doc));
        let later = root.later_all(&o.root_keys)?;
        let refs: Vec<&dyn keys::Signer> = later.iter().map(|b| b.as_ref() as &dyn keys::Signer).collect();
        let card = card2::make_also(&root, &refs, &o.body(now()))?;
        let fresh = Person::open(&card)?;
        self.write_atomic(&Path::new(ORGS).join(format!("{}.odid", notes::compact(&fresh.root))), &card2::to_bytes(&fresh.card))?;
        Ok(fresh)
    }

    /// D740: the file a membership is handed over in (`onedesk-member-file/1`): the membership and the organisation's
    /// card, so the member can check it without asking anyone.
    pub fn membership_file(&self, org: &str, id: &str) -> IdResult<serde_json::Value> {
        let (_, doc, _) = self.issued_memberships(org).into_iter().find(|(m, _, _)| m.id == id).ok_or(IdError::NotFound)?;
        let card = self.org_card(org).ok_or(IdError::NotFound)?;
        Ok(serde_json::json!({ "format": MEMBER_FILE, "membership": doc, "orgCard": card }))
    }

    /// D740: a membership handed over (`membership_file`) taken by its member: checked (signed by the organisation,
    /// for this person, not revoked, not ended), kept with the organisation's card (a newer card than one here wins).
    pub fn accept_membership(&self, file: &serde_json::Value) -> IdResult<Membership> {
        if file.get("format").and_then(serde_json::Value::as_str) != Some(MEMBER_FILE) {
            return Err(IdError::Invalid("memberFile"));
        }
        let me = self.current().ok_or(IdError::NoPerson)?.joined()?.clone();
        let doc: Doc = serde_json::from_value(file["membership"].clone()).map_err(|_| IdError::Invalid("memberFile"))?;
        let card: Card2 = serde_json::from_value(file["orgCard"].clone()).map_err(|_| IdError::Invalid("memberFile"))?;
        let o = Person::open(&card)?;
        let m = notes::open_membership(&doc).map_err(|_| IdError::Invalid("memberFile"))?;
        if o.kind != "org" || !same(&m.org, &o.root) {
            return Err(IdError::Invalid("memberFile"));
        }
        if !same(&m.member, &me.root) {
            return Err(IdError::Invalid("notForMe"));
        }
        if o.revoked_at("member", &m.id).is_some() {
            return Err(IdError::Invalid("memberRevoked"));
        }
        if m.until.is_some_and(|u| u <= now()) {
            return Err(IdError::Invalid("memberExpired"));
        }
        self.keep_org_card(&o)?;
        self.write_atomic(&Path::new(MEMBERSHIPS).join(format!("{}.json", m.id)), &serde_json::to_vec_pretty(&doc).map_err(|e| IdError::Io(e.to_string()))?)?;
        Ok(m)
    }

    /// An organisation's card kept here when it is newer than the one here (a later serial): how a revocation reaches
    /// this device (D849).
    pub fn keep_org_card(&self, o: &Person) -> IdResult<bool> {
        if o.kind != "org" {
            return Ok(false);
        }
        if let Some(old) = self.org_card(&o.root).and_then(|c| Person::open(&c).ok()) {
            if old.serial >= o.serial {
                return Ok(false);
            }
        }
        self.write_atomic(&Path::new(ORGS).join(format!("{}.odid", notes::compact(&o.root))), &card2::to_bytes(&o.card))?;
        Ok(true)
    }

    /// The card of an organisation known here.
    pub fn org_person(&self, org: &str) -> Option<Person> {
        self.org_card(org).and_then(|c| Person::open(&c).ok())
    }

    /// D849: the memberships this person may keep shared books with (`books`), not revoked by the card here.
    pub fn book_memberships(&self) -> Vec<Membership> {
        let Some(me) = self.me() else { return vec![] };
        self.memberships()
            .into_iter()
            .map(|(m, _)| m)
            .filter(|m| same(&m.member, &me.root) && m.allows("books", now()).is_ok())
            .filter(|m| !self.org_person(&m.org).is_some_and(|o| o.revoked_at("member", &m.id).is_some()))
            .collect()
    }

    /// An organisation's root brought here with its recovery code (its card must be known: `card`).
    pub fn join_org(&self, code: &str, card: &Person) -> IdResult<()> {
        let seed = recovery::decode(code).map_err(|e| IdError::BadRecovery(if let recovery::RecoveryError::Group(n) = e { Some(n) } else { None }))?;
        if !same(&SeedSigner::new(seed, "").fingerprint(), &card.root) || card.kind != "org" {
            return Err(IdError::NotMine);
        }
        self.set_seed(&org_account(&card.root), &seed)?;
        self.write_atomic(&Path::new(ORGS).join(format!("{}.odid", notes::compact(&card.root))), &card2::to_bytes(&card.card))
    }

    /// 身-15 / §9.8: the person removed from this device (folder and keys); the device's own keys too.
    pub fn delete(&self) -> IdResult<()> {
        if let Some(cur) = self.current() {
            if let Some((c, _)) = cur.person.as_ref().and_then(|p| p.devices.get(&cur.device.device)) {
                for k in c.sign_keys().unwrap_or_default() {
                    let _ = self.secrets.0.delete(&later_account(keys::alg_of(&k)));
                }
            }
        }
        for a in [ROOT_ACCOUNT, SIGN_ACCOUNT, BOX_ACCOUNT] {
            self.secrets.0.delete(a).map_err(IdError::Keychain)?;
        }
        // 8-0 (D866): every receiving key of a later suite, current or replaced.
        for a in self.secrets.0.list(&format!("{BOX_ACCOUNT}/")).unwrap_or_default() {
            let _ = self.secrets.0.delete(&a);
        }
        for (o, _) in self.orgs() {
            let _ = self.secrets.0.delete(&org_account(&o.root));
        }
        if self.dir.exists() {
            std::fs::remove_dir_all(&self.dir).map_err(|e| IdError::Io(e.to_string()))?;
        }
        Ok(())
    }

    /// The workspaces that have a key from before (`<workspace id>/#identity`), by the account names alone: the keys
    /// are not read, so macOS asks nothing (only the upgrade itself reads them, once, `legacy_keys`).
    pub fn legacy_workspaces(&self) -> IdResult<Vec<String>> {
        Ok(self
            .secrets
            .0
            .list("")
            .map_err(IdError::Keychain)?
            .into_iter()
            .filter_map(|a| a.strip_suffix(LEGACY_SUFFIX).map(str::to_string))
            .filter(|ws| !ws.contains('/') && !ws.starts_with('#'))
            .collect())
    }

    /// 身-10: the workspaces' keys from before (`<workspace id>/#identity`): (workspace id, seed, fingerprint). Reads
    /// each key: macOS may ask once per key (“Always Allow”) — only when upgrading.
    pub fn legacy_keys(&self) -> IdResult<Vec<(String, [u8; 32], String)>> {
        let mut out = Vec::new();
        for account in self.secrets.0.list("").map_err(IdError::Keychain)? {
            let Some(ws) = account.strip_suffix(LEGACY_SUFFIX) else { continue };
            if ws.contains('/') || ws.starts_with('#') {
                continue;
            }
            if let Some(seed) = self.seed(&account)? {
                out.push((ws.to_string(), seed, SeedSigner::new(seed, "").fingerprint()));
            }
        }
        Ok(out)
    }

    /// After a successful upgrade: the keys from before go (the root's is in `#person/root` now, read back).
    pub fn forget_legacy(&self, workspaces: &[String]) -> IdResult<()> {
        let p = self.me().ok_or(IdError::NoPerson)?;
        if !self.custodian() || !same(&self.root()?.fingerprint(), &p.root) {
            return Err(IdError::NotCustodian);
        }
        for ws in workspaces {
            self.secrets.0.delete(&format!("{ws}{LEGACY_SUFFIX}")).map_err(IdError::Keychain)?;
        }
        Ok(())
    }

    pub fn save_upgrade(&self, u: &UpgradeFile) -> IdResult<()> {
        self.write_json(UPGRADE_FILE, u)
    }
}

/// `me.odid` as kept here: the best card, and the notes of other cards of the same person not in it. It is a valid
/// card file: `format`, `signed`, `signature` are the card's; `extra` is ignored by any other reader (R3).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Stored {
    pub format: u64,
    pub signed: String,
    pub signature: String,
    /// D657: the card's signatures by the root's later keys.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub also: Vec<onedesk_formats::doc::Also>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub extra: Vec<Doc>,
}

impl Stored {
    pub fn of(p: &Person) -> Stored {
        Stored { format: p.card.format, signed: p.card.signed.clone(), signature: p.card.signature.clone(), also: p.card.also.clone(), extra: p.extra() }
    }
    pub fn card(&self) -> Card2 {
        Card2 { format: self.format, signed: self.signed.clone(), signature: self.signature.clone(), also: self.also.clone() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store() -> (tempfile::TempDir, Store) {
        let t = tempfile::tempdir().unwrap();
        let s = Store::new(t.path().join("identity"), SecretStoreHandle::memory().0);
        (t, s)
    }

    #[test]
    fn create_sign_admit_revoke_rotate() {
        let (_t, a) = store();
        let p = a.create("Zhang", "", "Mac A", None, &[]).unwrap();
        assert!(a.custodian());
        assert_eq!(p.devices.len(), 1);
        let s = a.sealer(None, "publish").unwrap();
        let block = seal::make(&s, b"x").unwrap();
        assert!(matches!(onedesk_formats::sigfile::check(&block, b"x"), onedesk_formats::Signing::Valid { .. }));

        // A second device asks to join; the custodian admits it after comparing the code.
        let (_t2, b) = store();
        let (req, check) = b.pair_request("K7Q2M4XH", "Mac B").unwrap();
        assert_eq!(a.admit(&req, "WRONG-CODE-0000").unwrap_err(), IdError::ChangedSinceInspect);
        let after = a.admit(&req, &check.to_lowercase()).unwrap();
        assert_eq!((after.devices.len(), after.serial), (2, 2));
        b.join_with_card(&after).unwrap();
        assert!(!b.custodian());
        assert!(b.sealer(None, "publish").is_ok());
        // Not this device's card.
        let (_t3, c) = store();
        c.pair_request("X", "Mac C").unwrap();
        assert_eq!(c.join_with_card(&after).unwrap_err(), IdError::NotMine);

        // B is revoked; B learns it from the new card.
        let bdev = b.device_file().unwrap().device;
        let revoked = a.revoke(&bdev, now(), "lost", None).unwrap();
        b.merge_own(&revoked).unwrap();
        assert_eq!(b.sealer(None, "publish").unwrap_err(), IdError::DeviceRevoked);
        assert!(b.revoke(&a.device_file().unwrap().device, now(), "lost", None).is_err(), "not a custodian");

        // A new root: devices keep their keys, the key change is on the card, the old root is in `previous`.
        let old_root = revoked.root.clone();
        let fresh = a.rotate("suspected", None, random_seed().unwrap()).unwrap();
        assert_ne!(fresh.root, old_root);
        assert!(fresh.is_or_was(&old_root));
        assert_eq!(fresh.devices.len(), 1, "the revoked device is not signed again");
        assert!(a.custodian());
        assert!(a.sealer(None, "publish").is_ok());
    }

    /// 7-0 §5.8 third item: the same recovery card brings back both root keys, the first generation's and the later one.
    #[test]
    fn a_recovery_card_brings_back_the_later_root_key_too() {
        keys::drill::enable_here();
        let (_t, a) = store();
        a.create("Zhang", "", "Mac A", None, &[]).unwrap();
        let p = a.add_root_key(keys::DRILL_SIGN).unwrap();
        assert_eq!(p.root_keys.len(), 1);
        assert!(p.root_keys[0].key.starts_with("test-dup:"));
        assert_eq!(a.add_root_key(keys::DRILL_SIGN).unwrap().root_keys, p.root_keys, "once");
        let code = a.recovery_code(None).unwrap().join(" ");

        // A new computer, nothing but the recovery card: the same two root keys.
        let (_t2, b) = store();
        let back = b.recovery_join(&code, None, true, "Mac B").unwrap();
        assert_eq!(back.root, p.root);
        let again = b.add_root_key(keys::DRILL_SIGN).unwrap();
        assert_eq!(again.root_keys[0].key, p.root_keys[0].key);
        assert_eq!(keys::fingerprint(&again.root_keys[0].key), keys::fingerprint(&p.root_keys[0].key));
        // With the card from before: written again with both roots.
        let (_t3, c) = store();
        let joined = c.recovery_join(&code, Some(&p), false, "Mac C").unwrap();
        assert_eq!(joined.root_keys, p.root_keys);
        assert!(!joined.also_unknown);

        // A program that does not know the later lock cannot write the card again: it could not sign with that lock.
        keys::drill::disable_here();
        let (_t4, d) = store();
        assert_eq!(d.recovery_join(&code, Some(&p), false, "Mac D").unwrap_err().reason(), "tooNew");
    }

    /// The moment after a device is paired and before its card reaches everyone (todo, D792 → D802). The kernel signs
    /// nothing in it: a device signs only once it holds a card listing it. But a reader may still keep only the card
    /// from before, and a stamp's block carries no card: the new device's certificate is then not covered by the card's
    /// `also`, so it carries the later roots' own signatures and stands alone. Renaming a device keeps its later key.
    #[test]
    fn a_device_paired_after_a_later_root_key_has_a_certificate_that_stands_alone() {
        keys::drill::enable_here();
        let (_t, a) = store();
        a.create("Zhang", "", "Mac A", None, &[]).unwrap();
        let before = a.add_root_key(keys::DRILL_SIGN).unwrap();
        let (_t2, b) = store();
        let (req, check) = b.pair_request("K7Q2M4XH", "Mac B").unwrap();
        assert!(b.sealer(None, "stamp").is_err(), "nothing is signed before the card comes");
        let after = a.admit(&req, &check).unwrap();
        let bdev = b.device_file().unwrap().device;
        let (cert, doc) = after.devices.get(&bdev).cloned().unwrap();
        assert_eq!(doc.also.len(), 1, "signed by the later root too");
        assert!(!notes::check_device_also(&cert, &doc, &[after.root_keys[0].key.clone()]).unwrap());
        b.join_with_card(&after).unwrap();

        // A reader who keeps the card from before, the block carrying no card (as a stamp's): good.
        let kept = |r: &str| same(r, &before.root).then(|| before.clone());
        let block = seal::make_block(&b.sealer(None, "stamp").unwrap(), b"x", false).unwrap();
        assert!(matches!(seal::verify_block(&block, b"x", "stamp", &kept), onedesk_formats::Signing::Valid { .. }));
        // Without the later root's signature on the certificate it would be refused (D792): what this guards.
        let mut bare = block.clone();
        bare.device.also.clear();
        assert!(matches!(seal::verify_block(&bare, b"x", "stamp", &kept), onedesk_formats::Signing::Invalid { why: onedesk_formats::Reason::BadSignature }));

        // B gets a later key of its own; renaming B keeps it, still signed by every root.
        let with = a.admit_later_key(&b.later_key_request(keys::DRILL_SIGN).unwrap()).unwrap();
        let key = with.devices.get(&bdev).unwrap().0.sign_keys().unwrap();
        assert_eq!(key.len(), 1);
        let renamed = a.rename_device(&bdev, "Mac B2").unwrap();
        let (c, d) = renamed.devices.get(&bdev).cloned().unwrap();
        assert_eq!((c.name.as_str(), c.sign_keys().unwrap()), ("Mac B2", key));
        assert!(notes::check_device_also(&c, &d, &[renamed.root_keys[0].key.clone()]).is_ok());
        assert_eq!(d.also.len(), 1);
    }

    /// D810 (todo: 身-13 dropped the later keys): a new root keeps every lock. The card made by the change lists a later
    /// root key of each algorithm the old one had, derived from the NEW recovery card and signing it; each device's
    /// certificate keeps its later keys, signed by every new root key; and the old root's later keys sign the key change.
    #[test]
    fn a_new_root_keeps_the_later_locks() {
        keys::drill::enable_here();
        let (_t, a) = store();
        a.create("Zhang", "", "Mac A", None, &[]).unwrap();
        let before = a.follow_table(&[keys::DRILL_SIGN]).unwrap().unwrap();
        let adev = a.device_file().unwrap().device;
        let dev_later = before.devices.get(&adev).unwrap().0.sign_keys().unwrap();
        assert_eq!(dev_later.len(), 1);
        let old_later = before.root_keys[0].key.clone();

        let seed: [u8; 32] = [42; 32];
        let fresh = a.rotate("suspected", None, seed).unwrap();
        let derived = keys::later_root(keys::DRILL_SIGN, &seed, "").unwrap().public_key();
        assert_eq!(fresh.root_keys.iter().map(|k| k.key.clone()).collect::<Vec<_>>(), vec![derived.clone()], "from the new recovery card");
        assert_ne!(derived, old_later);
        assert_eq!(fresh.card.also.len(), 1, "the card signed by the new later root key");
        assert!(fresh.algs.iter().any(|x| x == keys::DRILL_SIGN));
        let (c, d) = fresh.devices.get(&adev).cloned().unwrap();
        assert_eq!(c.sign_keys().unwrap(), dev_later, "the device keeps its later key");
        assert!(same(&c.root, &fresh.root));
        assert!(notes::check_device_also(&c, &d, &[derived]).is_ok());
        assert_eq!(d.also.len(), 1);
        // The key change: the old first generation signs it, and the old later root key besides.
        let (_, rot) = fresh.previous.values().next().cloned().unwrap();
        assert!(rot.check_also(notes::ROTATE, &[old_later]).is_ok());
        assert_eq!(rot.also.len(), 1);
        // This device signs with both locks still, and the card can be written again here.
        assert!(a.sealer(None, "publish").is_ok());
        assert_eq!(a.rename("Zhang Wei".into(), None).unwrap().root_keys, fresh.root_keys);
    }

    #[test]
    fn recovery_and_upgrade() {
        let (_t, a) = store();
        let legacy: [u8; 32] = [7; 32];
        let other: [u8; 32] = [8; 32];
        a.secrets.0.set("ws1/#identity", &hex(&legacy)).unwrap();
        a.secrets.0.set("ws2/#identity", &hex(&other)).unwrap();
        a.secrets.0.set("ws1/apiKey", "x").unwrap();
        let keys = a.legacy_keys().unwrap();
        assert_eq!(keys.len(), 2);
        let p = a.create("Zhang", "", "Mac", Some(legacy), &[other]).unwrap();
        assert_eq!(p.root, SeedSigner::new(legacy, "").fingerprint(), "the key from before is the root");
        assert!(p.is_or_was(&SeedSigner::new(other, "").fingerprint()));
        a.forget_legacy(&["ws1".into(), "ws2".into()]).unwrap();
        assert!(a.legacy_keys().unwrap().is_empty());
        assert_eq!(a.secrets.0.get("ws1/apiKey").unwrap().as_deref(), Some("x"));

        let code = a.recovery_code(None).unwrap();
        assert!(!a.confirm_recovery(&[(1, code[1].clone()), (2, code[1].clone())]).unwrap());
        assert!(a.confirm_recovery(&[(3, code[2].clone()), (9, code[8].clone())]).unwrap());
        a.leave_custodian().unwrap();
        assert!(!a.custodian());
        assert_eq!(a.revoke("AAAA", now(), "lost", None).unwrap_err(), IdError::NotCustodian);

        // Another device joins with the code, without keeping the root.
        let (_t2, b) = store();
        assert_eq!(b.recovery_join("ABCD", None, false, "Mac B").unwrap_err(), IdError::BadRecovery(None));
        let joined = b.recovery_join(&code.join(" "), Some(&p), false, "Mac B").unwrap();
        assert_eq!((joined.root.clone(), joined.devices.len()), (p.root.clone(), 2));
        assert!(!b.custodian());
        // A's view learns of B by merging B's card.
        a.merge_own(&joined).unwrap();
        assert_eq!(a.me().unwrap().devices.len(), 2);
    }

    /// D805 (7-5 item 6): the organisation gets the later lock too; its memberships are issued again with `also`, and
    /// one issued after that day without `also` (what a forger with only the first generation could make) is refused.
    #[test]
    fn an_organisation_gets_a_later_root_key_and_its_memberships_are_issued_again() {
        keys::drill::enable_here();
        let (_t, a) = store();
        a.create("Zhang", "", "Mac", None, &[]).unwrap();
        let org = a.create_org("OneDesk").unwrap();
        let early = seal::make_block(&a.sealer(Some(&org.root), "publish").unwrap(), b"x", true).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(5));
        let done = a.org_follow_table(&["ed25519", keys::DRILL_SIGN]).unwrap();
        assert_eq!(done.len(), 1);
        assert_eq!((done[0].algs.clone(), done[0].members), (vec![keys::DRILL_SIGN.to_string()], 1));
        assert!(a.org_follow_table(&["ed25519", keys::DRILL_SIGN]).unwrap().is_empty(), "once");
        let now_org = a.orgs().into_iter().next().unwrap().0;
        assert_eq!(now_org.root_keys.len(), 1);
        let known = |r: &str| same(r, &now_org.root).then(|| now_org.clone());
        let member_algs = |b: &seal::SealFile| match seal::verify_block(b, b"x", "publish", &known) {
            onedesk_formats::Signing::Valid { by: Some(by), .. } => Ok(by.member_algs.clone()),
            onedesk_formats::Signing::Invalid { why } => Err(why),
            other => panic!("{other:?}"),
        };
        let fresh = seal::make_block(&a.sealer(Some(&org.root), "publish").unwrap(), b"x", true).unwrap();
        assert_eq!(member_algs(&fresh), Ok(vec!["ed25519".to_string(), keys::DRILL_SIGN.to_string()]));
        // The membership from before still counts, on the first generation alone.
        assert_eq!(member_algs(&early), Ok(vec!["ed25519".to_string()]));
        // The same membership issued now, signed by the first generation only: refused.
        let root = SeedSigner::new(a.seed(&org_account(&org.root)).unwrap().unwrap(), "OneDesk");
        let mut m = notes::open_membership(fresh.member.as_ref().unwrap()).unwrap();
        m.issued = now();
        let mut forged = fresh.clone();
        forged.member = Some(Doc::make(&m, notes::MEMBER, &root).unwrap());
        assert_eq!(member_algs(&forged), Err(onedesk_formats::Reason::BadSignature));
    }

    #[test]
    fn a_membership_given_to_another_taken_used_and_revoked() {
        let (_ta, a) = store();
        let (_tb, b) = store();
        a.create("Zhang", "", "Mac", None, &[]).unwrap();
        let bo = b.create("Bo", "", "Laptop", None, &[]).unwrap();
        let org = a.create_org("Acme").unwrap();
        // only the rights there are; not to an organisation; not ended already
        assert!(a.issue_membership(&org.root, &bo, "会计", &["fly".into()], None).is_err());
        assert!(a.issue_membership(&org.root, &org, "", &["books".into()], None).is_err());
        assert!(b.issue_membership(&org.root, &bo, "", &["books".into()], None).is_err(), "only where the root is");
        let doc = a.issue_membership(&org.root, &bo, "会计", &["books".into(), "stamp".into()], None).unwrap();
        let m = notes::open_membership(&doc).unwrap();
        assert_eq!((m.title.as_str(), m.may.clone(), m.member_name.as_str()), ("会计", vec!["books".to_string(), "stamp".to_string()], "Bo"));
        assert_eq!(a.issued_memberships(&org.root).len(), 1);
        // handed over and taken: Bo signs in Acme's name
        let file = a.membership_file(&org.root, &m.id).unwrap();
        assert!(a.accept_membership(&file).is_err(), "not for Zhang");
        b.accept_membership(&file).unwrap();
        assert_eq!(b.orgs().into_iter().map(|(o, holds)| (o.name, holds)).collect::<Vec<_>>(), vec![("Acme".to_string(), false)]);
        let s = b.sealer(Some(&org.root), "stamp").unwrap();
        assert_eq!(s.root, org.root);
        assert!(b.sealer(Some(&org.root), "publish").is_err(), "not a right of this membership");
        // revoked: in Acme's card, with a later serial; Bo's copy learns it from the newer card
        let fresh = a.revoke_membership(&org.root, &m.id, 5, "left").unwrap();
        assert_eq!(fresh.revoked_at("member", &m.id), Some(5));
        assert!(fresh.serial > org.serial);
        assert_eq!(a.issued_memberships(&org.root)[0].2, Some(5));
        assert!(b.keep_org_card(&fresh).unwrap());
        assert!(!b.keep_org_card(&org).unwrap(), "an older card does not win");
        assert_eq!(b.org_person(&org.root).unwrap().revoked_at("member", &m.id), Some(5));
        assert!(b.accept_membership(&a.membership_file(&org.root, &m.id).unwrap()).is_err(), "a revoked one is not taken again");
    }

    #[test]
    fn an_organisation_and_signing_in_its_name() {
        let (_t, a) = store();
        a.create("Zhang", "", "Mac", None, &[]).unwrap();
        let org = a.create_org("OneDesk").unwrap();
        assert_eq!(a.orgs().len(), 1);
        let s = a.sealer(Some(&org.root), "publish").unwrap();
        assert_eq!(s.root, org.root);
        let block = seal::make(&s, b"x").unwrap();
        let onedesk_formats::Signing::Valid { fingerprint, name, by: Some(by), .. } = onedesk_formats::sigfile::check(&block, b"x") else { panic!() };
        assert_eq!((fingerprint, name, by.person_name), (org.root.clone(), "OneDesk".to_string(), "Zhang".to_string()));
        assert!(a.sealer(Some("NOT AN ORG"), "publish").is_err());
        assert_eq!(a.recovery_code(Some(&org.root)).unwrap().len(), 13);
    }

    fn xwing_of(p: &Person, device: &str) -> Option<String> {
        p.devices.get(device).and_then(|(c, _)| c.box_keys().unwrap().into_iter().find(|k| envelope::suite_of_key(k) == Some(envelope::XWING)))
    }

    /// An old OneDesk's login request: no `boxKeys`.
    fn old_request(b: &Store, name: &str) -> (Doc, String) {
        let (req, check) = b.pair_request("K7Q2M4XH", name).unwrap();
        let mut r: PairRequest = req.body().unwrap();
        r.box_keys.clear();
        let d = b.device_file().unwrap();
        let signer = SeedSigner::new(b.seed(SIGN_ACCOUNT).unwrap().unwrap(), d.name.clone());
        (Doc::make(&r, notes::PAIR, &signer).unwrap(), check)
    }

    /// D920: a browser of the web version asks with `receives: false`; its certificate says so, and no lock is picked
    /// for it — no letters, no book keys, not `weak`, not waited for. A person with only such devices is
    /// `noModernDevice`'s case (`devices_of` is empty while a live device is on the card).
    #[test]
    fn a_browser_that_opens_nothing_is_marked_and_never_sealed_to() {
        let (_t, a) = store();
        let p = a.create("Zhang", "", "Mac A", None, &[]).unwrap();
        let (_t2, b) = store();
        let (req, check) = b.pair_request("K7Q2M4XH", "Chrome").unwrap();
        let mut r: PairRequest = req.body().unwrap();
        r.receives = Some(false);
        let d = b.device_file().unwrap();
        let signer = SeedSigner::new(b.seed(SIGN_ACCOUNT).unwrap().unwrap(), d.name.clone());
        let after = a.admit(&Doc::make(&r, notes::PAIR, &signer).unwrap(), &check).unwrap();
        let (cert, doc) = after.devices.get(&d.device).unwrap();
        assert!(!cert.receives());
        assert!(doc.signed.contains("\"receives\":false"), "written into the certificate");
        assert!(after.devices.get(&a.device_file().unwrap().device).unwrap().0.receives(), "the computer receives");
        let picked: Vec<String> = crate::locks::devices_of(&after, &Default::default()).into_iter().map(|x| x.device).collect();
        assert_eq!(picked, crate::locks::devices_of(&p, &Default::default()).into_iter().map(|x| x.device).collect::<Vec<_>>(), "only the computer, as before");
        #[cfg(feature = "letters")]
        assert!(crate::letters::live_devices(&after).iter().all(|(x, _, _)| x != &d.device));
        // `receives: true` is not a value anyone writes.
        r.receives = Some(true);
        assert!(notes::open_pair(&Doc::make(&r, notes::PAIR, &signer).unwrap()).is_err());
    }

    /// 8-0 §7.7: the custodian lists its own receiving key of the new lock at once; a new device's request brings its
    /// own, listed in its first certificate; a device without it asks (`onedesk-later-box/1`) and the custodian lists it.
    #[test]
    fn the_new_lock_goes_into_every_certificate() {
        let (_t, a) = store();
        let p = a.create("Zhang", "", "Mac A", None, &[]).unwrap();
        let adev = a.device_file().unwrap().device;
        assert_eq!(xwing_of(&p, &adev), Some(a.own_box_key(envelope::XWING).unwrap()), "the custodian's own, from the start");
        assert_eq!(a.follow_box().unwrap(), None, "nothing left to add");
        assert!(a.box_keys_missing().unwrap().is_empty());

        // A new device of this version: its first certificate lists it.
        let (_t2, b) = store();
        let (req, check) = b.pair_request("K7Q2M4XH", "Mac B").unwrap();
        let after = a.admit(&req, &check).unwrap();
        let bdev = b.device_file().unwrap().device;
        assert_eq!(xwing_of(&after, &bdev), Some(b.own_box_key(envelope::XWING).unwrap()));
        b.join_with_card(&after).unwrap();
        assert!(b.box_keys_missing().unwrap().is_empty());

        // An old one: none; once updated it asks, and the custodian lists it (one more serial).
        let (_t3, c) = store();
        let (req, check) = old_request(&c, "Old laptop");
        let after = a.admit(&req, &check).unwrap();
        let cdev = c.device_file().unwrap().device;
        assert_eq!(xwing_of(&after, &cdev), None);
        c.join_with_card(&after).unwrap();
        assert_eq!(c.box_keys_missing().unwrap(), vec![envelope::XWING]);
        let ask = c.later_box_request(envelope::XWING).unwrap();
        let listed = a.admit_later_box(&ask).unwrap();
        assert_eq!(listed.serial, after.serial + 1);
        assert_eq!(xwing_of(&listed, &cdev), Some(c.own_box_key(envelope::XWING).unwrap()));
        assert_eq!(a.admit_later_box(&ask).unwrap().serial, listed.serial, "already there: nothing changes");
        c.merge_own(&listed).unwrap();
        assert!(c.box_keys_missing().unwrap().is_empty());
    }

    /// 8-0 §7.7: requests not as they must be are refused, nothing written.
    #[test]
    fn a_forged_later_box_request_is_refused() {
        let (_t, a) = store();
        a.create("Zhang", "", "Mac A", None, &[]).unwrap();
        let (_t2, b) = store();
        let (req, check) = old_request(&b, "Mac B");
        let p = a.admit(&req, &check).unwrap();
        b.join_with_card(&p).unwrap();
        let bdev = b.device_file().unwrap().device;
        let good = b.later_box_request(envelope::XWING).unwrap();
        let body: notes::LaterBoxRequest = good.body().unwrap();
        // Signed by another device.
        let (_t3, x) = store();
        x.pair_request("X", "Stranger").unwrap();
        let other = SeedSigner::new(x.seed(SIGN_ACCOUNT).unwrap().unwrap(), "Stranger");
        let forged = Doc::make(&body, notes::LATER_BOX, &other).unwrap();
        assert!(a.admit_later_box(&forged).is_err());
        // A key of the wrong length; a suite not known here.
        let signer = b.device_signer().unwrap();
        let short = notes::LaterBoxRequest { key: format!("{}:AAAA", envelope::XWING), ..body.clone() };
        assert!(a.admit_later_box(&Doc::make(&short, notes::LATER_BOX, &signer).unwrap()).is_err());
        let unknown = notes::LaterBoxRequest { key: "test-kem:AAAA".into(), ..body.clone() };
        assert!(a.admit_later_box(&Doc::make(&unknown, notes::LATER_BOX, &signer).unwrap()).is_err());
        assert_eq!(xwing_of(&a.me().unwrap(), &bdev), None, "nothing written");
        // A revoked device.
        a.revoke(&bdev, now(), "lost", None).unwrap();
        assert_eq!(a.admit_later_box(&good).unwrap_err(), IdError::DeviceRevoked);
    }

    /// 8-0 §7.6 (D874): a replaced key still opens what was sealed to it; new envelopes go to the new one only.
    #[test]
    fn a_replaced_receiving_key_still_opens_the_old_envelopes() {
        let (_t, a) = store();
        let p = a.create("Zhang", "", "Mac A", None, &[]).unwrap();
        let adev = a.device_file().unwrap().device;
        let old_key = xwing_of(&p, &adev).unwrap();
        let root_fp = p.root.clone();
        let seal_to = |k: &str, pt: &[u8]| envelope::seal(&[envelope::Recipient { device: &adev, root: &root_fp, suite: envelope::XWING, box_key: k }], pt).unwrap();
        let old = seal_to(&old_key, b"before");
        let new_key = a.replace_box_key(envelope::XWING).unwrap();
        assert_ne!(new_key, old_key);
        let root = a.root().unwrap();
        let (cert, _) = a.me().unwrap().devices.get(&adev).cloned().unwrap();
        let p = a.with_box_key(&root, a.me().unwrap(), &cert, &new_key).unwrap();
        assert_eq!(xwing_of(&p, &adev), Some(new_key.clone()));
        let opener = a.device_box().unwrap();
        assert_eq!(envelope::open(&old, &opener).unwrap(), b"before");
        let new = seal_to(&new_key, b"after");
        assert_eq!(envelope::open(&new, &opener).unwrap(), b"after");
        // The old private key only opens: the device's newest is the new one.
        assert_eq!(a.own_box_key(envelope::XWING).unwrap(), new_key);
    }
}
