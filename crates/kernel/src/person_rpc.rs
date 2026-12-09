//! Stage 2 (design §13.1): the identity methods (`method_id::*`). The shell calls them through the main process, which
//! adds what goes to and from the identity registry (it alone talks to the network, 服-5) and forwards the rest here.
//!
//! Why here and not in the main process (design §21, a difference found while developing): every key is made and read
//! by the worker, the program that signs. A key one program put in the keychain makes macOS ask “allow?” when another
//! program reads it; with one program for all of them, nobody is asked. The identity folder is still one for every
//! workspace (身-28); several workers take turns through a lock file in it.

use onedesk_formats::card2::{self, AnyCard, Person};
use onedesk_formats::doc::Doc;
use onedesk_formats::recovery;
use onedesk_protocol::*;
use serde_json::{json, Value};

use crate::identity::{id_error, person_info};
use crate::kernel::Inner;
use crate::person::{random_seed, IdError, SeedSigner, Store, UpgradeFile};
use crate::util::*;

/// The worker's part of the identity methods; `app.identityPairRequest`, `app.identityAdmit`, `app.identityJoinCard`,
/// `app.identityMergeCard`, `app.identitySignRegistry` are the main process's helpers (around a registry call).
pub const METHODS: &[&str] = &[
    method_id::IDENTITY,
    method_id::CREATE,
    method_id::UPGRADE_PLAN,
    "app.identityUpgradePrepare",
    method_id::UPGRADE,
    method_id::RECOVERY_CODE,
    method_id::RECOVERY_CONFIRM,
    method_id::RECOVERY_EXPORT,
    method_id::RENAME,
    method_id::EXPORT_CARD,
    method_id::RECOVERY_JOIN,
    method_id::DEVICE_REVOKE,
    method_id::DEVICE_RENAME,
    method_id::CUSTODIAN_JOIN,
    method_id::CUSTODIAN_LEAVE,
    method_id::ROTATE_PREPARE,
    method_id::ROTATE,
    method_id::DELETE,
    method_id::ORG_CREATE,
    method_id::ORG_JOIN,
    method_id::ORG_MEMBERS,
    method_id::ORG_MEMBER_ISSUE,
    method_id::ORG_MEMBER_REVOKE,
    method_id::ORG_MEMBER_EXPORT,
    method_id::MEMBERSHIP_ACCEPT,
    method_id::ALGORITHMS,
    method_id::ALGORITHMS_TIGHTEN,
    method_id::ALGORITHMS_ACCEPT,
    method_id::ALGORITHMS_OFFER,
    "app.identityPairRequest",
    "app.identityAdmit",
    "app.identityJoinCard",
    "app.identityMergeCard",
    "app.identitySignRegistry",
    "app.identityCard",
];

/// What the registry's requests are signed as (a device's key signs nothing else through this method).
pub const REGISTRY_DOMAIN: &str = "onedesk-registry/1\n";

/// A seed waiting for the user to copy its recovery code (an upgrade's chosen key, or a new root).
#[derive(Default)]
pub struct Pending {
    pub upgrade: Option<[u8; 32]>,
    pub rotate: Option<[u8; 32]>,
}

/// One writer of the identity folder at a time, across every worker (a lock file in it).
pub(crate) struct Lock(#[allow(dead_code)] std::fs::File);

pub(crate) fn lock(store: &Store) -> KResult<Lock> {
    std::fs::create_dir_all(&store.dir).map_err(internal)?;
    let f = std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(store.dir.join(".lock")).map_err(internal)?;
    f.lock().map_err(internal)?;
    Ok(Lock(f))
}

fn op(v: Value) -> KResult<IdentityOpParams> {
    crate::kernel::parse(v)
}

fn need<T: Clone>(v: &Option<T>, what: &str) -> KResult<T> {
    v.clone().ok_or_else(|| invalid_params(what))
}

fn card_of(v: &Value) -> KResult<Person> {
    let text = v.get("card").and_then(Value::as_str).ok_or_else(|| invalid_params("card"))?;
    match card2::read_any(text.as_bytes()).map_err(format_error)? {
        AnyCard::V2(p) => Ok(p),
        AnyCard::V1(_) => Err(invalid("badCard")),
    }
}

fn groups_ok(groups: &[String], answers: &Option<Vec<(u32, String)>>) -> bool {
    let a = answers.clone().unwrap_or_default();
    a.len() >= 2 && a.iter().all(|(i, t)| recovery::group_matches(groups, *i as usize, t))
}

/// A file the user named (an absolute path), at most `max` bytes.
fn read_small(path: &str, max: usize) -> KResult<Vec<u8>> {
    let p = std::path::Path::new(path);
    if !p.is_absolute() {
        return Err(invalid_params("path"));
    }
    let meta = std::fs::metadata(p).map_err(|_| not_found("file"))?;
    if !meta.is_file() || meta.len() > max as u64 {
        return Err(invalid("tooBig"));
    }
    std::fs::read(p).map_err(|_| not_found("file"))
}

fn write_text(path: &str, bytes: &[u8]) -> KResult<()> {
    let p = std::path::Path::new(path);
    if !p.is_absolute() {
        return Err(invalid_params("path"));
    }
    std::fs::write(p, bytes).map_err(|e| err_d(ErrorCode::Internal, e.to_string()))
}

impl Inner {
    fn store(&self) -> KResult<Store> {
        self.person_store().ok_or_else(|| invalid("noIdentity"))
    }

    /// This device's identity as the shell shows it.
    pub(crate) fn app_identity(&self) -> KResult<AppIdentity> {
        let Some(store) = self.person_store() else { return Ok(AppIdentity::default()) };
        let cur = store.current();
        let device = cur.as_ref().map(|c| c.device.clone());
        let person = cur.as_ref().and_then(|c| c.person.clone());
        let joined = cur.as_ref().map(|c| c.joined().map(|_| ()));
        let this = device.as_ref().map(|d| d.device.clone());
        let orgs = store
            .orgs()
            .into_iter()
            .map(|(o, holds)| {
                let may = store.memberships().into_iter().find(|(m, _)| crate::identity::same(&m.org, &o.root)).map(|(m, _)| m.may).unwrap_or_default();
                OrgInfo { name: o.name.clone(), fingerprint: o.root.clone(), number: None, custodian: holds, may }
            })
            .collect();
        let this_device = device.as_ref().map(|d| DeviceInfo { id: d.device.clone(), name: d.name.clone(), since: d.created_at, revoked_at: person.as_ref().and_then(|p| p.revoked_at("device", &d.device)), this_one: true });
        Ok(AppIdentity {
            person: person.as_ref().filter(|_| matches!(joined, Some(Ok(())) | Some(Err(IdError::DeviceRevoked)))).map(|p| person_info(p, Some(&store), this.as_deref())),
            this_device,
            waiting: matches!(joined, Some(Err(IdError::NotJoined))),
            upgrade: person.is_none() && !store.legacy_workspaces().map_err(id_error)?.is_empty(),
            revoked: matches!(joined, Some(Err(IdError::DeviceRevoked))),
            orgs,
            registry: store.registry().server,
        })
    }

    /// The workspaces' names by id (to say where keys from before are).
    fn workspace_names(&self, store: &Store) -> std::collections::HashMap<String, String> {
        let mut out = std::collections::HashMap::new();
        let Some(data) = store.dir.parent() else { return out };
        for e in std::fs::read_dir(data.join("workspaces")).into_iter().flatten().flatten() {
            if let Ok(b) = std::fs::read(e.path().join(".workspace.json")) {
                if let Ok(w) = serde_json::from_slice::<crate::workspace::WorkspaceFile>(&b) {
                    out.insert(w.id, w.name);
                }
            }
        }
        out
    }

    fn recovery_card(&self, store: &Store, groups: Vec<String>, root: &str, name: &str) -> RecoveryCard {
        RecoveryCard { name: name.to_string(), number: store.registry().number, fingerprint: root.to_string(), groups, made_at: now_ms() }
    }

    pub(crate) async fn handle_person(&self, m: &str, params: Value) -> KResult<Value> {
        let store = self.store()?;
        let changed = |me: &Inner| -> KResult<Value> {
            let a = me.app_identity()?;
            me.emit_identity_changed(&a);
            to_value(a)
        };
        match m {
            method_id::IDENTITY => to_value(self.app_identity()?),
            method_id::CREATE => {
                let p = op(params)?;
                {
                    let _l = lock(&store)?;
                    store.create(&need(&p.name, "name")?, p.org.as_deref().unwrap_or(""), p.device_name.as_deref().unwrap_or("Mac"), None, &[]).map_err(id_error)?;
                }
                changed(self)
            }
            method_id::UPGRADE_PLAN => {
                let names = self.workspace_names(&store);
                let mut keys: Vec<LegacyKey> = Vec::new();
                for (ws, _, fp) in store.legacy_keys().map_err(id_error)? {
                    let name = names.get(&ws).cloned();
                    let Some(name) = name else { continue };
                    match keys.iter_mut().find(|k| crate::identity::same(&k.fingerprint, &fp)) {
                        Some(k) => k.workspaces.push(name),
                        None => keys.push(LegacyKey { fingerprint: fp, workspaces: vec![name] }),
                    }
                }
                to_value(UpgradePlan { keys })
            }
            "app.identityUpgradePrepare" => {
                let p = op(params)?;
                let root = need(&p.root, "root")?;
                let seed = store.legacy_keys().map_err(id_error)?.into_iter().find(|(_, _, fp)| crate::identity::same(fp, &root)).map(|(_, s, _)| s).ok_or_else(|| not_found("key"))?;
                self.pending.lock().unwrap().upgrade = Some(seed);
                to_value(self.recovery_card(&store, recovery::encode(&seed), &root, p.name.as_deref().unwrap_or("")))
            }
            method_id::UPGRADE => {
                let p = op(params)?;
                let root = need(&p.root, "root")?;
                let seed = self.pending.lock().unwrap().upgrade.filter(|s| crate::identity::same(&SeedSigner::new(*s, "").fingerprint(), &root)).ok_or_else(|| invalid("recoveryNotConfirmed"))?;
                if !groups_ok(&recovery::encode(&seed), &p.answers) {
                    return Err(invalid("recoveryNotConfirmed"));
                }
                let legacy = store.legacy_keys().map_err(id_error)?;
                let others: Vec<[u8; 32]> = legacy.iter().map(|(_, s, _)| *s).filter(|s| *s != seed).collect();
                {
                    let _l = lock(&store)?;
                    store.create(&need(&p.name, "name")?, p.org.as_deref().unwrap_or(""), p.device_name.as_deref().unwrap_or("Mac"), Some(seed), &others).map_err(id_error)?;
                    let mut d = store.device_file().ok_or_else(|| invalid("noIdentity"))?;
                    d.recovery_confirmed = true;
                    store.save_device(&d).map_err(id_error)?;
                    store.save_upgrade(&UpgradeFile { at: now_ms(), root: root.clone(), from: legacy.iter().map(|(w, _, f)| (w.clone(), f.clone())).collect() }).map_err(id_error)?;
                    // Only now, with the root read back from the keychain, do the keys from before go.
                    store.forget_legacy(&legacy.iter().map(|(w, _, _)| w.clone()).collect::<Vec<_>>()).map_err(id_error)?;
                }
                self.pending.lock().unwrap().upgrade = None;
                changed(self)
            }
            method_id::RECOVERY_CODE => {
                let p = op(params)?;
                let me = store.me();
                // The card on the screen: a new root still waiting to be confirmed (换身份证, 升级), the person's, or an
                // organisation's.
                let waiting = {
                    let w = self.pending.lock().unwrap();
                    [w.rotate, w.upgrade].into_iter().flatten().find(|s| p.root.as_deref().is_some_and(|r| crate::identity::same(r, &SeedSigner::new(*s, "").fingerprint())))
                };
                let (groups, root, name) = match (waiting, p.root.as_deref()) {
                    (Some(seed), Some(r)) => (recovery::encode(&seed), r.to_string(), me.map(|x| x.name).unwrap_or_default()),
                    (None, Some(o)) if me.as_ref().is_none_or(|x| !crate::identity::same(&x.root, o)) => {
                        (store.recovery_code(Some(o)).map_err(id_error)?, o.to_string(), store.orgs().into_iter().find(|(x, _)| crate::identity::same(&x.root, o)).map(|(x, _)| x.name).unwrap_or_default())
                    }
                    _ => {
                        let m = me.ok_or_else(|| invalid("noIdentity"))?;
                        (store.recovery_code(None).map_err(id_error)?, m.root, m.name)
                    }
                };
                to_value(self.recovery_card(&store, groups, &root, &name))
            }
            method_id::RECOVERY_CONFIRM => {
                let p = op(params)?;
                let answers: Vec<(usize, String)> = p.answers.unwrap_or_default().into_iter().map(|(i, t)| (i as usize, t)).collect();
                let ok = {
                    let _l = lock(&store)?;
                    store.confirm_recovery(&answers).map_err(id_error)?
                };
                if ok {
                    self.emit_identity_changed(&self.app_identity()?);
                }
                Ok(json!({ "ok": ok }))
            }
            method_id::RECOVERY_EXPORT => {
                let p = op(params)?;
                let me = store.me();
                // The card on the screen: a new root still waiting to be confirmed (换身份证, 升级), the person's, or an
                // organisation's.
                let waiting = {
                    let w = self.pending.lock().unwrap();
                    [w.rotate, w.upgrade].into_iter().flatten().find(|s| p.root.as_deref().is_some_and(|r| crate::identity::same(r, &SeedSigner::new(*s, "").fingerprint())))
                };
                let (groups, root, name) = match (waiting, p.root.as_deref()) {
                    (Some(seed), Some(r)) => (recovery::encode(&seed), r.to_string(), me.map(|x| x.name).unwrap_or_default()),
                    (None, Some(o)) if me.as_ref().is_none_or(|x| !crate::identity::same(&x.root, o)) => {
                        (store.recovery_code(Some(o)).map_err(id_error)?, o.to_string(), store.orgs().into_iter().find(|(x, _)| crate::identity::same(&x.root, o)).map(|(x, _)| x.name).unwrap_or_default())
                    }
                    _ => {
                        let m = me.ok_or_else(|| invalid("noIdentity"))?;
                        (store.recovery_code(None).map_err(id_error)?, m.root, m.name)
                    }
                };
                // The words of the file are the shell's (it passes them as `reason`); without them, the bare facts.
                let head = p.reason.unwrap_or_else(|| "OneDesk".into());
                let number = store.registry().number.unwrap_or_default();
                let lines: Vec<String> = groups.chunks(4).map(|c| c.join("  ")).collect();
                let text = format!("{head}\n\n{name}\n{number}\n{root}\n\n{}\n", lines.join("\n"));
                write_text(&need(&p.path, "path")?, text.as_bytes())?;
                Ok(Value::Null)
            }
            method_id::RENAME => {
                let p = op(params)?;
                {
                    let _l = lock(&store)?;
                    store.rename(p.name.as_deref(), p.org.as_deref()).map_err(id_error)?;
                }
                changed(self)
            }
            method_id::EXPORT_CARD => {
                let p = op(params)?;
                let card = match p.root.as_deref() {
                    None => store.me().ok_or_else(|| invalid("noIdentity"))?.card,
                    Some(o) => store.orgs().into_iter().find(|(x, _)| crate::identity::same(&x.root, o)).map(|(x, _)| x.card).ok_or_else(|| not_found("org"))?,
                };
                write_text(&need(&p.path, "path")?, &card2::to_bytes(&card))?;
                Ok(Value::Null)
            }
            "app.identityCard" => {
                // The person's card as text (what the main process sends to the registry).
                let me = store.me().ok_or_else(|| invalid("noIdentity"))?;
                Ok(json!({ "card": String::from_utf8_lossy(&card2::to_bytes(&me.card)), "root": me.root }))
            }
            method_id::RECOVERY_JOIN => {
                let p = op(params)?;
                let card = match params_card(&p) {
                    Some(c) => Some(c?),
                    None => None,
                };
                {
                    let _l = lock(&store)?;
                    store.recovery_join(&need(&p.code, "code")?, card.as_ref(), p.custodian.unwrap_or(false), p.device_name.as_deref().unwrap_or("Mac")).map_err(id_error)?;
                }
                changed(self)
            }
            method_id::DEVICE_REVOKE => {
                let p = op(params)?;
                let me = {
                    let _l = lock(&store)?;
                    store.revoke(&need(&p.device, "device")?, p.at.unwrap_or_else(now_ms), p.reason.as_deref().unwrap_or("lost"), p.code.as_deref()).map_err(id_error)?
                };
                // D804: the revocation is kept, so that a volume proves when it was made.
                #[cfg(feature = "letters")]
                self.keep_revocations(None, &me).await?;
                #[cfg(not(feature = "letters"))]
                let _ = me;
                changed(self)
            }
            method_id::DEVICE_RENAME => {
                let p = op(params)?;
                {
                    let _l = lock(&store)?;
                    store.rename_device(&need(&p.device, "device")?, &need(&p.name, "name")?).map_err(id_error)?;
                }
                changed(self)
            }
            method_id::CUSTODIAN_JOIN => {
                let p = op(params)?;
                {
                    let _l = lock(&store)?;
                    store.join_custodian(&need(&p.code, "code")?).map_err(id_error)?;
                }
                changed(self)
            }
            method_id::CUSTODIAN_LEAVE => {
                {
                    let _l = lock(&store)?;
                    store.leave_custodian().map_err(id_error)?;
                }
                changed(self)
            }
            method_id::ROTATE_PREPARE => {
                let me = store.me().ok_or_else(|| invalid("noIdentity"))?;
                let seed = random_seed().map_err(id_error)?;
                self.pending.lock().unwrap().rotate = Some(seed);
                to_value(self.recovery_card(&store, recovery::encode(&seed), &SeedSigner::new(seed, "").fingerprint(), &me.name))
            }
            method_id::ROTATE => {
                let p = op(params)?;
                let seed = self.pending.lock().unwrap().rotate.ok_or_else(|| invalid("recoveryNotConfirmed"))?;
                if !groups_ok(&recovery::encode(&seed), &p.answers) {
                    return Err(invalid("recoveryNotConfirmed"));
                }
                {
                    let _l = lock(&store)?;
                    store.rotate(p.reason.as_deref().unwrap_or("suspected"), p.code.as_deref(), seed).map_err(id_error)?;
                }
                self.pending.lock().unwrap().rotate = None;
                changed(self)
            }
            method_id::DELETE => {
                {
                    let _l = lock(&store)?;
                    store.delete().map_err(id_error)?;
                }
                changed(self)
            }
            method_id::ORG_CREATE => {
                let p = op(params)?;
                {
                    let _l = lock(&store)?;
                    store.create_org(&need(&p.name, "name")?).map_err(id_error)?;
                }
                changed(self)
            }
            // Stage 7 §13 (D740, D849): memberships given to others, revoked, handed over, taken.
            method_id::ORG_MEMBERS => {
                let org = params.get("org").and_then(Value::as_str).ok_or_else(|| invalid_params("org"))?;
                Ok(org_members(&store, org))
            }
            method_id::ORG_MEMBER_ISSUE => {
                let s = |k: &str| params.get(k).and_then(Value::as_str).map(str::to_string);
                let org = s("org").ok_or_else(|| invalid_params("org"))?;
                let contact = s("contact").ok_or_else(|| invalid_params("contact"))?;
                let row = self.read(|c| crate::store::get(c, &contact))?.filter(|r| r.kind == crate::store::KIND_CONTACT).ok_or_else(|| not_found("contact"))?;
                let member = crate::identity::stored_person(&row).ok_or_else(|| invalid("noCard"))?;
                let may: Vec<String> = serde_json::from_value(params.get("may").cloned().unwrap_or(json!([]))).map_err(|_| invalid_params("may"))?;
                let until = params.get("until").and_then(Value::as_i64);
                let doc = {
                    let _l = lock(&store)?;
                    store.issue_membership(&org, &member, &s("title").unwrap_or_default(), &may, until).map_err(id_error)?
                };
                let m = onedesk_formats::identity::open_membership(&doc).map_err(format_error)?;
                Ok(json!({ "id": m.id }))
            }
            method_id::ORG_MEMBER_REVOKE => {
                let org = params.get("org").and_then(Value::as_str).ok_or_else(|| invalid_params("org"))?;
                let id = params.get("id").and_then(Value::as_str).ok_or_else(|| invalid_params("id"))?;
                let at = params.get("at").and_then(Value::as_i64).unwrap_or_else(now_ms);
                {
                    let _l = lock(&store)?;
                    store.revoke_membership(org, id, at, params.get("reason").and_then(Value::as_str).unwrap_or_default()).map_err(id_error)?;
                }
                Ok(org_members(&store, org))
            }
            method_id::ORG_MEMBER_EXPORT => {
                let s = |k: &str| params.get(k).and_then(Value::as_str).ok_or_else(|| invalid_params(k));
                let file = store.membership_file(s("org")?, s("id")?).map_err(id_error)?;
                write_text(s("path")?, &serde_json::to_vec_pretty(&file).map_err(internal)?)?;
                Ok(Value::Null)
            }
            method_id::MEMBERSHIP_ACCEPT => {
                let path = params.get("path").and_then(Value::as_str).ok_or_else(|| invalid_params("path"))?;
                let file: Value = serde_json::from_slice(&read_small(path, 1 << 20)?).map_err(|_| invalid("memberFile"))?;
                {
                    let _l = lock(&store)?;
                    store.accept_membership(&file).map_err(id_error)?;
                }
                changed(self)
            }
            method_id::ORG_JOIN => {
                let card = card_of(&params)?;
                let p = op(params)?;
                {
                    let _l = lock(&store)?;
                    store.join_org(&need(&p.code, "code")?, &card).map_err(id_error)?;
                }
                changed(self)
            }
            method_id::ALGORITHMS => to_value(self.algorithms_view(&store)),
            method_id::ALGORITHMS_TIGHTEN => {
                let p: AlgorithmsTightenParams = crate::kernel::parse(params)?;
                let status: onedesk_formats::algorithms::Status = serde_json::from_value(json!(p.status)).map_err(|_| invalid_params("status"))?;
                if status == onedesk_formats::algorithms::Status::InUse {
                    return Err(invalid("notStricter"));
                }
                {
                    let _l = lock(&store)?;
                    let mut s = store.alg_state();
                    if !s.tighten(&p.name, status, p.since.unwrap_or_else(now_ms)) {
                        return Err(invalid("notStricter"));
                    }
                    store.save_alg_state(&s).map_err(id_error)?;
                }
                self.algorithms_changed(&store).await
            }
            method_id::ALGORITHMS_ACCEPT => {
                {
                    let _l = lock(&store)?;
                    let mut s = store.alg_state();
                    if s.accept(now_ms()) {
                        store.save_alg_state(&s).map_err(id_error)?;
                    }
                }
                self.algorithms_changed(&store).await
            }
            method_id::ALGORITHMS_OFFER => {
                let p: AlgorithmsOfferParams = crate::kernel::parse(params)?;
                let bytes = read_small(&p.path, onedesk_formats::algorithms::MAX_BYTES)?;
                {
                    let _l = lock(&store)?;
                    self.algorithms_offer(&store, &bytes)?;
                }
                self.algorithms_changed(&store).await
            }
            "app.identityPairRequest" => {
                let p = op(params)?;
                let (doc, check) = {
                    let _l = lock(&store)?;
                    store.pair_request(&need(&p.number, "number")?, p.device_name.as_deref().unwrap_or("Mac")).map_err(id_error)?
                };
                Ok(json!({ "request": doc, "check": check, "device": store.device_file().map(|d| d.device) }))
            }
            "app.identityAdmit" => {
                let doc: Doc = serde_json::from_value(params.get("request").cloned().unwrap_or(Value::Null)).map_err(|_| invalid_params("request"))?;
                let check = params.get("check").and_then(Value::as_str).unwrap_or_default().to_string();
                {
                    let _l = lock(&store)?;
                    store.admit(&doc, &check).map_err(id_error)?;
                }
                changed(self)
            }
            "app.identityJoinCard" => {
                let card = card_of(&params)?;
                {
                    let _l = lock(&store)?;
                    store.join_with_card(&card).map_err(id_error)?;
                }
                changed(self)
            }
            "app.identityMergeCard" => {
                let card = card_of(&params)?;
                {
                    let _l = lock(&store)?;
                    store.merge_own(&card).map_err(id_error)?;
                }
                changed(self)
            }
            "app.identitySignRegistry" => {
                // Only messages of the registry's domain: this signs nothing else.
                let msg = params.get("message").and_then(Value::as_str).ok_or_else(|| invalid_params("message"))?;
                if !msg.starts_with(REGISTRY_DOMAIN) {
                    return Err(invalid_params("message"));
                }
                let d = store.device_file().ok_or_else(|| invalid("noIdentity"))?;
                let s = store.device_signer().map_err(id_error)?;
                let sig = onedesk_formats::keys::Signer::sign(&s, msg.as_bytes()).map_err(format_error)?;
                Ok(json!({ "device": d.device, "signature": sig }))
            }
            _ => Err(err_p(ErrorCode::UnknownMethod, &[("method", m)])),
        }
    }

    pub(crate) fn emit_identity_changed(&self, a: &AppIdentity) {
        let _ = self.events.send(EventMessage { topic: method_id::CHANGED.into(), payload: serde_json::to_value(a).ok(), client: None });
    }
}

fn params_card(p: &IdentityOpParams) -> Option<KResult<Person>> {
    // The card of a recovery join comes as `path` (a file the user chose) when given.
    let path = p.path.as_ref()?;
    Some((|| {
        let bytes = std::fs::read(path).map_err(|_| not_found("file"))?;
        match card2::read_any(&bytes).map_err(format_error)? {
            AnyCard::V2(c) => Ok(c),
            AnyCard::V1(_) => Err(invalid("badCard")),
        }
    })())
}

/// D740: what an organisation issued, as the shell lists it.
fn org_members(store: &Store, org: &str) -> Value {
    Value::Array(
        store
            .issued_memberships(org)
            .into_iter()
            .map(|(m, _, revoked)| {
                json!({ "id": m.id, "member": m.member, "memberName": m.member_name, "title": m.title, "may": m.may, "since": m.since,
                        "until": m.until, "issued": m.issued, "revokedAt": revoked })
            })
            .collect(),
    )
}
