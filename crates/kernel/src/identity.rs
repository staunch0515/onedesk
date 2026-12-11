//! D487 §33 (K18), stage 2 (第六章): who signs, and the contacts.
//!
//! Since stage 2 a workspace has no key of its own (身-8). The person is kept outside every workspace, in the identity
//! folder the main process writes ([`crate::person`]); this module reads it, signs with this device's key
//! ([`Inner::sealer`]), records the workspace's owner, and says who a signature is (`signed_by`: by root fingerprint).
//! The `identity` table keeps the workspace's identity from before stage 2, only to know that what it signed is ours.
//!
//! Contacts (`core:contact`, the kernel's tree `contacts`): one per root fingerprint, checked by comparing fingerprints
//! the way one compares a signature with the specimen kept at the bank. A contact keeps the person's merged card (stage 2:
//! revocations and new devices come in with every card and every signed thing). The kernel knows no book, no document.

use onedesk_formats::card2::{self, AnyCard, Person, Relation};
use onedesk_protocol::*;
use rusqlite::{params, Connection, OptionalExtension};
use serde::Serialize;
use serde_json::{json, Value};

use crate::kernel::Inner;
use crate::person::{DeviceSealer, IdError, Store, Stored};
use crate::pipeline::{Actor, Changes, Command, NewResource};
use crate::store::{self, Row};
use crate::util::*;

/// Longest name and organisation (characters).
pub use onedesk_formats::card::MAX_NAME;
/// An identity card of format 1 (the format library's).
pub use onedesk_formats::card::Card;
/// Keys, fingerprints and signatures are the format library's (stage 1 §3.3).
pub use onedesk_formats::keys::{fingerprint, hex, sha256_hex, unhex, verify};
/// D642, D781: fingerprints are compared with spaces left out and case ignored (one may be from someone else's
/// document, or stored before cards were read the canonical way).
pub use onedesk_formats::identity::same;

/// D781: whether `fp` is among `list` (compared as [`same`] does).
pub fn among<'a>(list: impl IntoIterator<Item = &'a String>, fp: &str) -> bool {
    list.into_iter().any(|x| same(x, fp))
}

pub const METHODS: &[&str] = &[method5::IDENTITY_GET, method5::CONTACT_IMPORT_CARD, method5::CONTACT_SET_CHECKED, method5::CONTACT_EXPORT_CARD, method5::CONTACT_CONFIRM_ROTATION, method5::CONTACT_ADD_CARD, method5::CONTACT_CLEAR_ROOT_KEYS, method5::CONTACT_ACCEPT_ROOT_KEYS, method5::CONTACT_BLOCK];

/// The reason an identity error is shown with.
pub fn id_error(e: IdError) -> ProtocolError {
    match e {
        IdError::Keychain(d) | IdError::Io(d) => err_d(ErrorCode::Internal, d),
        IdError::Format(f) => format_error(f),
        IdError::BadRecovery(Some(n)) => err_p(ErrorCode::Invalid, &[("reason", "badRecovery"), ("group", &n.to_string())]),
        other => invalid(other.reason()),
    }
}

/* ------------------------------------------------------------------ the pipeline's checks */

impl Inner {
    /// Stage 3: the name a contact has here, by fingerprint.
    pub(crate) fn contact_name(&self, fp: &str) -> Option<String> {
        let id = self.read(|c| contact_with(c, fp)).ok().flatten()?;
        self.read(|c| store::get(c, &id)).ok().flatten().map(|r| r.name)
    }
}

pub(crate) fn contact_with(conn: &Connection, fp: &str) -> rusqlite::Result<Option<String>> {
    conn.query_row(
        "SELECT id FROM resources WHERE kind = ?1 AND deleted_at IS NULL AND json_extract(body, '$.fingerprint') = ?2",
        // Kept the canonical way (checked when the contact was made); asked for however it came (D781).
        params![store::KIND_CONTACT, onedesk_formats::identity::canonical(fp)],
        |r| r.get(0),
    )
    .optional()
}

/// A contact is made with a public key and its own fingerprint, one per fingerprint; neither ever changes.
pub fn guard(conn: &Connection, cmd: &crate::pipeline::Command) -> KResult<()> {
    use crate::pipeline::Command as C;
    let bad = || Err(err_p(ErrorCode::Invalid, &[("reason", "badContact")]));
    match cmd {
        C::Create(n) if n.kind == store::KIND_CONTACT => {
            let pk = n.body.get("publicKey").and_then(Value::as_str).unwrap_or_default();
            let fp = n.body.get("fingerprint").and_then(Value::as_str).unwrap_or_default();
            if !onedesk_formats::keys::is_public_key(pk) || fingerprint(pk).as_deref() != Some(fp) {
                return bad();
            }
            if contact_with(conn, fp).map_err(crate::pipeline::db_err)?.is_some() {
                return Err(err_p(ErrorCode::Conflict, &[("reason", "exists")]));
            }
            Ok(())
        }
        C::Update { id, changes, .. } if changes.body.contains_key("publicKey") || changes.body.contains_key("fingerprint") => {
            let kind: Option<String> = conn.query_row("SELECT kind FROM resources WHERE id = ?1", [id], |r| r.get(0)).optional().map_err(crate::pipeline::db_err)?;
            if kind.as_deref() == Some(store::KIND_CONTACT) {
                return bad();
            }
            Ok(())
        }
        _ => Ok(()),
    }
}

/// The workspace's identity from before stage 2 (never written again).
pub fn read_identity(conn: &Connection) -> rusqlite::Result<Option<IdentityInfo>> {
    conn.query_row("SELECT name, org, public_key, created_at FROM identity WHERE id = 1", [], |r| {
        let pk: String = r.get(2)?;
        Ok(IdentityInfo { name: r.get(0)?, org: r.get(1)?, fingerprint: fingerprint(&pk).unwrap_or_default(), public_key: pk, created_at: r.get(3)? })
    })
    .optional()
}

/// The workspace's owner (身-8): `(root fingerprint, root key)`.
pub fn read_owner(conn: &Connection) -> rusqlite::Result<Option<(String, String)>> {
    conn.query_row("SELECT root, root_key FROM owner WHERE id = 1", [], |r| Ok((r.get(0)?, r.get(1)?))).optional()
}

pub fn write_owner(conn: &Connection, root: &str, root_key: &str, at: i64) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT INTO owner (id, root, root_key, since) VALUES (1, ?1, ?2, ?3) ON CONFLICT(id) DO UPDATE SET root = excluded.root, root_key = excluded.root_key",
        params![root, root_key, at],
    )?;
    Ok(())
}

/// A person for the protocol.
pub fn person_info(p: &Person, store: Option<&Store>, this_device: Option<&str>) -> PersonInfo {
    let reg = store.map(|s| s.registry()).unwrap_or_default();
    let device = store.and_then(|s| s.device_file());
    PersonInfo {
        name: p.name.clone(),
        org: p.org.clone(),
        fingerprint: p.root.clone(),
        public_key: p.root_key.clone(),
        number: reg.number.clone(),
        pending_upload: reg.pending_upload || (store.is_some() && reg.number.is_none()),
        custodian: store.is_some_and(|s| s.custodian()),
        recovery_confirmed: device.is_some_and(|d| d.recovery_confirmed),
        devices: p
            .devices
            .values()
            .map(|(c, _)| DeviceInfo {
                id: c.device.clone(),
                name: c.name.clone(),
                since: c.since,
                revoked_at: p.revoked_at("device", &c.device),
                this_one: this_device.is_some_and(|d| onedesk_formats::identity::compact(d) == onedesk_formats::identity::compact(&c.device)),
            })
            .collect(),
        previous: p.previous.values().map(|(r, _)| PreviousRoot { fingerprint: r.old.clone(), at: r.at, reason: r.reason.clone() }).collect(),
    }
}

impl Inner {
    /// The identity folder, when this kernel was given one.
    pub(crate) fn person_store(&self) -> Option<Store> {
        self.cfg.identity_dir.as_ref().map(|d| Store::new(d.clone(), self.cfg.secrets.clone()))
    }

    /// The person this device belongs to (none: no person here, or still waiting to be admitted, or revoked).
    /// Stage 7 (attachment B §4.4, D742): `ctx.actor` — the person doing this on this computer, `{ person, name }`
    /// (null without an identity).
    pub(crate) fn actor_ctx(&self) -> Value {
        self.person().map(|p| json!({ "person": p.root, "name": p.name })).unwrap_or(Value::Null)
    }

    pub(crate) fn person(&self) -> Option<Person> {
        let cur = self.person_store()?.current()?;
        cur.joined().ok().cloned()
    }

    /// The person as an `IdentityInfo` (what letters and packages name themselves with).
    pub(crate) fn me(&self) -> KResult<Option<IdentityInfo>> {
        Ok(self.person().map(|p| IdentityInfo { name: p.name, org: p.org, fingerprint: p.root, public_key: p.root_key, created_at: p.updated_at }))
    }

    /// `<root>/<device>` (compact fingerprints) of the person and this device, for the operator of a write (核-12).
    pub(crate) fn who(&self) -> Option<String> {
        let s = self.person_store()?;
        let cur = s.current()?;
        let p = cur.joined().ok()?;
        Some(format!("{}/{}", onedesk_formats::identity::compact(&p.root), onedesk_formats::identity::compact(&cur.device.device)))
    }

    pub(crate) fn identity(&self) -> KResult<Option<IdentityInfo>> {
        self.read(read_identity)
    }

    /// This device signing (stage 2: every new signature). No person: `noIdentity`, or `notUpgraded` when this workspace
    /// has an identity from before that is not upgraded yet.
    pub(crate) fn sealer(&self, org: Option<&str>, action: &str) -> KResult<DeviceSealer> {
        let Some(store) = self.person_store() else { return Err(self.no_person()) };
        // 7-5 §9.1 (D661): from the second step the first generation no longer signs.
        let first = self.algorithms().status_at("ed25519", now_ms()).is_none_or(|s| s == onedesk_formats::algorithms::Status::InUse);
        match store.sealer_as(org, action, first) {
            Ok(s) => {
                self.note_owner(&s);
                Ok(s)
            }
            Err(IdError::NoPerson) => Err(self.no_person()),
            Err(e) => Err(id_error(e)),
        }
    }

    fn no_person(&self) -> ProtocolError {
        // The account's name only (reading the key would make macOS ask).
        let account = format!("{}{}", self.ws.id, crate::person::LEGACY_SUFFIX);
        let legacy = self.identity().ok().flatten().is_some() && self.cfg.secrets.0.list(&account).ok().is_some_and(|v| v.contains(&account));
        invalid(if legacy { "notUpgraded" } else { "noIdentity" })
    }

    /// The workspace's owner, recorded the first time this device signs or the identity is read here (身-8).
    fn note_owner(&self, s: &DeviceSealer) {
        let Ok(None) = self.read(read_owner) else { return };
        let Some(me) = self.me.upgrade() else { return };
        let (root, key) = match self.person() {
            Some(p) => (p.root, p.root_key),
            None => (s.person.clone(), String::new()),
        };
        if key.is_empty() {
            return;
        }
        tokio::spawn(async move {
            let _ = me.execute(Actor::Core, Command::Owner { root, root_key: key }).await;
        });
    }

    /// Every root that is ours: the person's, the ones it was before, and this workspace's key from before stage 2.
    pub(crate) fn my_roots(&self) -> Vec<String> {
        let mut v = Vec::new();
        if let Some(p) = self.person() {
            v.push(p.root.clone());
            v.extend(p.previous_roots());
        }
        if let Some(i) = self.identity().ok().flatten() {
            v.push(i.fingerprint);
        }
        v
    }

    /// Whether a public key (a root) is ours.
    pub(crate) fn is_mine(&self, public_key: &str) -> bool {
        fingerprint(public_key).is_some_and(|fp| among(&self.my_roots(), &fp))
    }

    /// What is known of a root here: the person (ours), or a contact's merged card.
    pub(crate) fn known_person(&self, root: &str) -> Option<Person> {
        if let Some(p) = self.person().filter(|p| same(&p.root, root)) {
            return Some(p);
        }
        // D849: an organisation's card kept with the identity (its seal or a membership is here) — newer than a
        // contact's often (a revocation), so the two are merged.
        let org = self.person_store().and_then(|s| s.org_person(root));
        let contact = self.read(|c| contact_with(c, root)).ok().flatten().and_then(|id| self.read(|c| store::get(c, &id)).ok().flatten()).and_then(|row| stored_person(&row));
        match (contact, org) {
            (Some(mut c), Some(o)) => {
                let _ = c.merge(&o);
                Some(c)
            }
            (c, o) => c.or(o),
        }
    }

    /// Who a public key (a root) is, as this workspace knows it.
    pub(crate) fn signed_by(&self, public_key: &str, name: &str) -> SignedBy {
        let fp = fingerprint(public_key).unwrap_or_default();
        let known = if among(&self.my_roots(), &fp) {
            "self".to_string()
        } else if self.cfg.official.as_deref().is_some_and(|o| same(o, &fp)) {
            // The official publisher: its card comes with OneDesk, so it counts as checked (身-24).
            "checked".to_string()
        } else {
            match self.read(|c| contact_with(c, &fp)).ok().flatten().and_then(|id| self.read(|c| store::get(c, &id)).ok().flatten()) {
                Some(r) if r.body.get("checked").and_then(Value::as_bool) == Some(true) => "checked".into(),
                Some(_) => "unchecked".into(),
                None => "unknown".into(),
            }
        };
        SignedBy { name: name.to_string(), fingerprint: fp, known, device_name: None, via: None, mark: None }
    }

    /// `signed_by` with what a signature block says (the device, who did it in an organisation's name, a note).
    pub(crate) fn signed_by_signing(&self, s: &onedesk_formats::Signing, fallback_name: &str) -> Option<SignedBy> {
        let onedesk_formats::Signing::Valid { public_key, name, by, .. } = s else { return None };
        let shown = if by.is_some() && !name.is_empty() { name.as_str() } else { fallback_name };
        let mut out = self.signed_by(public_key, shown);
        match by {
            Some(b) => {
                out.device_name = Some(b.device_name.clone());
                if b.org.is_some() {
                    out.via = Some(b.person_name.clone());
                }
                if b.revoked_later {
                    out.mark = Some("revokedLater".into());
                }
            }
            None => out.mark = Some("direct".into()),
        }
        Some(out)
    }

    /// A signing checked again against the cards kept here (stage 2 §10.2 V6, V7).
    pub(crate) fn recheck(&self, s: &onedesk_formats::Signing) -> onedesk_formats::Signing {
        onedesk_formats::seal::recheck(s, &|root: &str| self.known_person(root))
    }

    /// Stage 1 (D-5): a plugin package's signature as the confirmation and the plugin page show it: who the key is here
    /// and, when it is in the contacts, the name kept there.
    pub(crate) fn plugin_signing(&self, s: &onedesk_formats::Signing) -> PluginSigning {
        let mut out = match s {
            onedesk_formats::Signing::Unsigned => PluginSigning { status: "unsigned".into(), ..Default::default() },
            onedesk_formats::Signing::Invalid { why } => PluginSigning { status: "invalid".into(), problem: Some(why.code().into()), ..Default::default() },
            onedesk_formats::Signing::Valid { public_key, fingerprint, name, by } => {
                let who = self.signed_by(public_key, name);
                let contact_name = self.read(|c| contact_with(c, fingerprint)).ok().flatten().and_then(|id| self.read(|c| store::get(c, &id)).ok().flatten()).map(|r| r.name);
                PluginSigning {
                    status: "valid".into(),
                    public_key: Some(public_key.clone()),
                    fingerprint: Some(fingerprint.clone()),
                    name: Some(name.clone()),
                    known: Some(who.known),
                    contact_name,
                    problem: None,
                    device_name: by.as_ref().map(|b| b.device_name.clone()),
                    via: by.as_ref().filter(|b| b.org.is_some()).map(|b| b.person_name.clone()),
                    mark: by.as_ref().filter(|b| b.revoked_later).map(|_| "revokedLater".to_string()),
                    proof: None,
                    algs: by.as_ref().filter(|b| !b.algs.is_empty()).map(|b| b.algs.clone()),
                    also_unknown: by.as_ref().filter(|b| b.also_unknown).map(|_| true),
                    retired: None,
                }
            }
        };
        self.retire(&mut out, s);
        out
    }

    /// 7-5 §9.2 (D661): a valid signing every lock of which is retired by now is `unproven`, unless its proof (set
    /// already) shows it was there before that day.
    pub(crate) fn retire(&self, out: &mut PluginSigning, s: &onedesk_formats::Signing) {
        let onedesk_formats::Signing::Valid { by, .. } = s else { return };
        let algs: Vec<String> = by.as_ref().map(|b| b.algs.clone()).filter(|a| !a.is_empty()).unwrap_or_else(|| vec!["ed25519".to_string()]);
        let member_algs: Vec<String> = by.as_ref().map(|b| b.member_algs.clone()).unwrap_or_default();
        let table = self.algorithms();
        let now = now_ms();
        // The day every lock of a set is retired by (the one retired last), if all are.
        let all_retired = |set: &[String]| -> Option<i64> {
            let mut from: Option<i64> = None;
            for a in set {
                let t = table.retired_from(a).filter(|t| *t <= now)?;
                from = Some(from.map_or(t, |f| f.max(t)));
            }
            from
        };
        // D805: the block's locks, and in an organisation's name the membership's: whichever gives way first.
        let Some(from) = [all_retired(&algs), all_retired(&member_algs)].into_iter().flatten().min() else { return };
        out.retired = Some(from);
        let proven = out.proof.as_ref().is_some_and(|p| p.not_after < from);
        out.status = if proven { "valid" } else { "unproven" }.into();
    }

    /* ------------------------------------------------------------------ RPCs */

    pub(crate) async fn handle_identity(&self, m: &str, params: Value) -> KResult<Value> {
        fn to<T: Serialize>(v: T) -> KResult<Value> {
            serde_json::to_value(v).map_err(internal)
        }
        match m {
            method5::IDENTITY_GET => {
                let store = self.person_store();
                let person = self.person();
                if let (Some(p), Ok(None)) = (&person, self.read(read_owner)) {
                    self.execute(Actor::Core, Command::Owner { root: p.root.clone(), root_key: p.root_key.clone() }).await?;
                }
                let owner = self.read(read_owner)?.map(|(r, _)| r);
                let this = store.as_ref().and_then(|s| s.device_file()).map(|d| d.device);
                let owner_is_me = owner.as_ref().is_some_and(|o| among(&self.my_roots(), o));
                to(WorkspaceIdentity { person: person.as_ref().map(|p| person_info(p, store.as_ref(), this.as_deref())), owner, legacy: self.identity()?, owner_is_me })
            }
            method5::CONTACT_IMPORT_CARD => {
                let p: CardPathParams = crate::kernel::parse(params)?;
                let meta = std::fs::metadata(&p.path).map_err(|_| not_found("file"))?;
                if !meta.is_file() || meta.len() > card2::MAX_CARD2_BYTES {
                    return Err(invalid("badCard"));
                }
                let bytes = std::fs::read(&p.path).map_err(|_| not_found("file"))?;
                to(self.contact_import(&bytes, None).await?)
            }
            method5::CONTACT_ADD_CARD => {
                let p: CardJsonParams = crate::kernel::parse(params)?;
                to(self.contact_import(p.card.as_bytes(), p.number.as_deref()).await?)
            }
            method5::CONTACT_CONFIRM_ROTATION => {
                let p: ContactRotationParams = crate::kernel::parse(params)?;
                let old = self.contact_row(&p.old)?;
                let new = self.contact_row(&p.new)?;
                let checked = old.body.get("checked").cloned().unwrap_or(json!(false));
                let mut nb = JsonMap::new();
                nb.insert("checked".into(), checked);
                nb.insert("replaces".into(), old.body.get("fingerprint").cloned().unwrap_or(Value::Null));
                self.execute(Actor::User, Command::Update { id: new.id.clone(), changes: Changes { body: nb, ..Default::default() }, basis: None, overwrite: vec![] }).await?;
                let mut ob = JsonMap::new();
                ob.insert("replacedBy".into(), new.body.get("fingerprint").cloned().unwrap_or(Value::Null));
                self.execute(Actor::User, Command::Update { id: old.id, changes: Changes { body: ob, ..Default::default() }, basis: None, overwrite: vec![] }).await?;
                to(ContactImportResult { id: new.id, created: false, rotated: None })
            }
            method5::CONTACT_SET_CHECKED => {
                let p: ContactCheckedParams = crate::kernel::parse(params)?;
                let row = self.contact_row(&p.id)?;
                let changes = Changes { body: [("checked".to_string(), json!(p.checked))].into_iter().collect(), ..Default::default() };
                self.execute(Actor::User, Command::Update { id: row.id, changes, basis: None, overwrite: vec![] }).await?;
                Ok(Value::Null)
            }
            method5::CONTACT_BLOCK => {
                // Stage 6.5 §8.3 (D700): only the user blocks; a stranger's letters waiting are forgotten at the next round.
                let p: ContactBlockParams = crate::kernel::parse(params)?;
                let row = self.contact_row(&p.id)?;
                let changes = Changes { body: [("blocked".to_string(), if p.blocked { json!(true) } else { Value::Null })].into_iter().collect(), ..Default::default() };
                self.execute(Actor::User, Command::Update { id: row.id, changes, basis: None, overwrite: vec![] }).await?;
                Ok(Value::Null)
            }
            method5::CONTACT_CLEAR_ROOT_KEYS => {
                // 7-5 §7: only the user forgets a contact's later root keys (plugins and AI cannot write contacts).
                let p: ContactIdParams = crate::kernel::parse(params)?;
                let row = self.contact_row(&p.id)?;
                let changes = Changes { body: [("rootKeys".to_string(), Value::Null)].into_iter().collect(), ..Default::default() };
                self.execute(Actor::User, Command::Update { id: row.id, changes, basis: None, overwrite: vec![] }).await?;
                Ok(Value::Null)
            }
            method5::CONTACT_ACCEPT_ROOT_KEYS => {
                // D808 (7-5 §7): only the user, having checked them with the contact, accepts later root keys.
                let p: ContactIdParams = crate::kernel::parse(params)?;
                let row = self.contact_row(&p.id)?;
                let waiting = pending_root_keys(&row);
                if waiting.is_empty() {
                    return Ok(Value::Null);
                }
                let mut pins = pinned_root_keys(&row);
                for w in waiting {
                    if !pins.contains(&w.key) {
                        pins.push(w.key);
                    }
                }
                let body = [("rootKeys".to_string(), json!(pins)), ("rootKeysPending".to_string(), Value::Null)].into_iter().collect();
                self.execute(Actor::User, Command::Update { id: row.id, changes: Changes { body, ..Default::default() }, basis: None, overwrite: vec![] }).await?;
                Ok(Value::Null)
            }
            method5::CONTACT_EXPORT_CARD => {
                let p: ContactCardParams = crate::kernel::parse(params)?;
                let row = self.contact_row(&p.id)?;
                let card = row.body.get("card").cloned().ok_or_else(|| invalid("noCard"))?;
                let bytes = if card.get("format").and_then(Value::as_u64) == Some(1) {
                    let c: Card = serde_json::from_value(card).map_err(|_| invalid("noCard"))?;
                    onedesk_formats::card::to_bytes(&c)
                } else {
                    let s: Stored = serde_json::from_value(card).map_err(|_| invalid("noCard"))?;
                    card2::to_bytes(&s.card())
                };
                write_file(&p.path, &bytes)?;
                Ok(Value::Null)
            }
            _ => Err(err_p(ErrorCode::UnknownMethod, &[("method", m)])),
        }
    }

    fn contact_row(&self, id: &str) -> KResult<Row> {
        self.read(|c| store::get(c, id))?.filter(|r| r.kind == store::KIND_CONTACT).ok_or_else(|| not_found("contact"))
    }

    /// An identity card into the contacts (stage 2: format 1 or 2). One contact per root; a newer card of the same root
    /// is merged in (its devices, revocations; the name by serial); a card of someone who changed keys is a new contact
    /// the user is asked about (身-14).
    async fn contact_import(&self, bytes: &[u8], number: Option<&str>) -> KResult<ContactImportResult> {
        let card = card2::read_any(bytes).map_err(format_error)?;
        let root_key = card.root_key().to_string();
        if self.is_mine(&root_key) {
            return Err(invalid("ownCard"));
        }
        match card {
            AnyCard::V1(c) => {
                let out = self.contact_put(&c.public_key, &c.name.clone(), &c.org.clone(), "card", Some(serde_json::to_value(&c).map_err(internal)?), None, number).await?;
                // D830 (7-0 §6.2): the card as it came, an original.
                #[cfg(feature = "letters")]
                self.keep_card(&out.id, &onedesk_formats::card::to_bytes(&c)).await?;
                Ok(out)
            }
            AnyCard::V2(p) => self.contact_person(&p, "card", number).await,
        }
    }

    /// A person's card into the contacts (`source`: `card`, `package`, `registry`).
    pub(crate) async fn contact_person(&self, p: &Person, source: &str, number: Option<&str>) -> KResult<ContactImportResult> {
        let existing = self.read(|c| contact_with(c, &p.root))?;
        let row = existing.as_ref().and_then(|id| self.read(|c| store::get(c, id)).ok().flatten());
        // 7-5 §7 (7-0 §5.5): the later root keys seen before are pinned. A card without one of them is refused, however
        // well its first-generation signature checks out: once that lock is broken, a forger has only it.
        let pinned = row.as_ref().map(pinned_root_keys).unwrap_or_default();
        if pinned.iter().any(|k| !p.root_keys.iter().any(|r| &r.key == k)) {
            return Err(invalid("rootKeyMissing"));
        }
        // D811 (spec §28.2): a key change from a root whose later keys were pinned here must be signed by each of them
        // too; one made with the old first generation alone may be a forger's.
        if p.previous_roots().iter().any(|old| self.chain_from(p, old) == Chain::Missing) {
            return Err(invalid("rootKeyMissing"));
        }
        let merged = match row.as_ref().and_then(stored_person) {
            Some(mut old) => {
                old.merge(p).map_err(format_error)?;
                old
            }
            None => p.clone(),
        };
        let card = serde_json::to_value(Stored::of(&merged)).map_err(internal)?;
        let mut out = self.contact_put(&merged.root_key, &merged.name, &merged.org, source, Some(card), Some(merged.serial), number).await?;
        // Pinned without asking: the later root keys of algorithms known here (their signatures on the card checked out
        // when it was opened) — while the first generation is still in use or only verified. Once it is retired, a key
        // seen for the first time proves nothing by the first generation's signature: the person checks it (7-5 §7).
        let first_retired = self.algorithms().status_at("ed25519", now_ms()) == Some(onedesk_formats::algorithms::Status::Retired);
        let mut pins = pinned.clone();
        // D808: one seen first after that waits on the contact for the user to accept, its fingerprint shown.
        let waiting = row.as_ref().map(pending_root_keys).unwrap_or_default();
        let mut pending = waiting.clone();
        for k in &p.root_keys {
            if !onedesk_formats::keys::is_known(onedesk_formats::keys::alg_of(&k.key)) || pins.contains(&k.key) {
                continue;
            }
            if !first_retired {
                pins.push(k.key.clone());
            } else if !pending.iter().any(|w| w.key == k.key) {
                pending.push(PendingRootKey { key: k.key.clone(), fingerprint: fingerprint(&k.key).unwrap_or_default() });
            }
        }
        pending.retain(|w| !pins.contains(&w.key));
        let mut body = JsonMap::new();
        if pins != pinned {
            body.insert("rootKeys".to_string(), json!(pins));
        }
        // 8-0 §7.4 (D864): the receiving keys of later suites seen for each device are pinned: a card that comes later
        // without one is taken, but sealing to that device keeps using the one seen.
        let mut box_pins = row.as_ref().map(crate::locks::pins_of).unwrap_or_default();
        if crate::locks::pin(&mut box_pins, p, p.serial >= merged.serial) {
            body.insert("boxSuites".to_string(), json!(box_pins));
        }
        if pending != waiting {
            body.insert("rootKeysPending".to_string(), if pending.is_empty() { Value::Null } else { json!(pending) });
        }
        if !body.is_empty() {
            let changes = Changes { body, ..Default::default() };
            self.execute(Actor::Core, Command::Update { id: out.id.clone(), changes, basis: None, overwrite: vec![] }).await?;
        }
        #[cfg(feature = "letters")]
        {
            // D830 (7-0 §6.2): the card as it came (not the merged view), an original; each version once.
            self.keep_card(&out.id, &card2::to_bytes(&p.card)).await?;
            self.keep_revocations(Some(&out.id), &merged).await?;
        }
        if out.created {
            // Someone already here who changed keys to this one (身-14 second row): ask once.
            for old_root in merged.previous_roots() {
                if merged.relation(&old_root) != Relation::Rotated {
                    continue;
                }
                if let Some(old_id) = self.read(|c| contact_with(c, &old_root))? {
                    let old = self.contact_row(&old_id)?;
                    if old.body.contains_key("replacedBy") {
                        continue;
                    }
                    match self.chain_from(&merged, &old_root) {
                        Chain::Counts => {
                            out.rotated = Some(RotationAsk { old: old_id, name: merged.name.clone(), old_fingerprint: old_root, new_fingerprint: merged.root.clone() });
                            break;
                        }
                        // D811: signed only with retired locks, it proves nothing: no question, and the contact says why.
                        Chain::Retired => {
                            let body = [("rotationUnproven".to_string(), json!(old_root))].into_iter().collect();
                            self.execute(Actor::Core, Command::Update { id: out.id.clone(), changes: Changes { body, ..Default::default() }, basis: None, overwrite: vec![] }).await?;
                        }
                        Chain::Missing | Chain::None => {}
                    }
                }
            }
        }
        Ok(out)
    }

    /// Adds (or updates) the contact of a public key; `source`: `card`, `package`, `registry`.
    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn contact_put(&self, public_key: &str, name: &str, org: &str, source: &str, card: Option<Value>, serial: Option<u64>, number: Option<&str>) -> KResult<ContactImportResult> {
        let fp = fingerprint(public_key).ok_or_else(|| invalid("badCard"))?;
        if let Some(id) = self.read(|c| contact_with(c, &fp))? {
            // Only a card brings a new name (a package says only who published it), and only one not older.
            if let Some(card) = card {
                let row = self.contact_row(&id)?;
                let seen = row.body.get("serial").and_then(Value::as_u64).unwrap_or(0);
                let mut body: JsonMap = Default::default();
                body.insert("card".into(), card);
                let newer = serial.is_none_or(|s| s >= seen);
                if newer {
                    body.insert("org".into(), json!(org));
                }
                if let Some(s) = serial {
                    body.insert("serial".into(), json!(s.max(seen)));
                }
                if let Some(n) = number {
                    body.insert("number".into(), json!(n));
                }
                let changes = Changes { name: newer.then(|| name.trim().chars().take(MAX_NAME).collect()), body, ..Default::default() };
                self.execute(Actor::User, Command::Update { id: id.clone(), changes, basis: None, overwrite: vec![] }).await?;
            }
            return Ok(ContactImportResult { id, created: false, rotated: None });
        }
        let mut body = JsonMap::new();
        body.insert("publicKey".into(), json!(public_key));
        body.insert("fingerprint".into(), json!(fp));
        body.insert("org".into(), json!(org));
        body.insert("checked".into(), json!(false));
        body.insert("source".into(), json!(source));
        if let Some(c) = card {
            body.insert("card".into(), c);
        }
        if let Some(s) = serial {
            body.insert("serial".into(), json!(s));
        }
        if let Some(n) = number {
            body.insert("number".into(), json!(n));
        }
        let n = NewResource { kind: store::KIND_CONTACT.into(), tree: None, parent: None, name: name.trim().chars().take(MAX_NAME).collect(), description: String::new(), tags: vec![], body, plugin_version: None };
        let out = self.execute(Actor::User, Command::Create(n)).await?;
        Ok(ContactImportResult { id: out.id.ok_or_else(|| internal("no id"))?, created: true, rotated: None })
    }

    /// What a signed thing that came in tells about its signer: their carried card merged into the contact (身-14
    /// first row: new devices and revocations are taken without asking). Nothing for our own, or format 1.
    pub(crate) async fn learn_from(&self, s: &onedesk_formats::Signing) {
        let onedesk_formats::Signing::Valid { by: Some(b), .. } = s else { return };
        for c in [b.card.as_ref(), b.org_card.as_ref()].into_iter().flatten() {
            let Ok(p) = Person::open(c) else { continue };
            if among(&self.my_roots(), &p.root) {
                continue;
            }
            let _ = self.contact_person(&p, "package", None).await;
        }
    }
}

/// D811: how a card's key change from an old root stands with the reader.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Chain {
    /// The card has no key change from that root.
    None,
    /// Signed by every later root key pinned for the old root, and by a lock not retired: it counts.
    Counts,
    /// A later root key pinned for the old root did not sign it: it does not count; a card carrying it is refused.
    Missing,
    /// Signed by every pinned key, but only with locks retired by now (§28.5): it proves nothing by itself.
    Retired,
}

impl Inner {
    /// D811 (spec §28.2): whether `p`'s key change from `old` counts here — signed by each later root key pinned on the
    /// old root's contact, and not with retired locks alone (the reader's table and clock).
    pub(crate) fn chain_from(&self, p: &Person, old: &str) -> Chain {
        let rotations = p.rotations_from(old);
        if rotations.is_empty() {
            return Chain::None;
        }
        let pins = self.read(|c| contact_with(c, old)).ok().flatten().and_then(|id| self.read(|c| store::get(c, &id)).ok().flatten()).map(|r| pinned_root_keys(&r)).unwrap_or_default();
        let table = self.algorithms();
        let now = now_ms();
        let mut out = Chain::Missing;
        for (_, signed) in rotations {
            if !pins.iter().all(|k| signed.contains(k)) {
                continue;
            }
            let retired = signed.iter().all(|k| table.status_at(onedesk_formats::keys::alg_of(k), now) == Some(onedesk_formats::algorithms::Status::Retired));
            if !retired {
                return Chain::Counts;
            }
            out = Chain::Retired;
        }
        out
    }
}

/// 7-5 §7: the later root keys a contact has pinned (`rootKeys` in its body).
pub fn pinned_root_keys(row: &Row) -> Vec<String> {
    row.body.get("rootKeys").and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect()).unwrap_or_default()
}

/// D808: the later root keys waiting on a contact for the user to accept (`rootKeysPending` in its body).
pub fn pending_root_keys(row: &Row) -> Vec<PendingRootKey> {
    row.body.get("rootKeysPending").and_then(|v| serde_json::from_value(v.clone()).ok()).unwrap_or_default()
}

/// A contact's kept card, as a person (format 2 only).
pub fn stored_person(row: &Row) -> Option<Person> {
    let card = row.body.get("card")?;
    if card.get("format").and_then(Value::as_u64) != Some(card2::CARD_FORMAT_2) {
        return None;
    }
    let s: Stored = serde_json::from_value(card.clone()).ok()?;
    Person::from_stored(&s.card(), &s.extra).ok()
}

fn write_file(path: &str, bytes: &[u8]) -> KResult<()> {
    let p = std::path::Path::new(path);
    if !p.is_absolute() {
        return Err(invalid_params("path"));
    }
    std::fs::write(p, bytes).map_err(|e| err_d(ErrorCode::Internal, e.to_string()))
}
