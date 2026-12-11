//! Stage 5 §27 (身-6 step 3, D560): logging another device in through the sync box, without the identity registry.
//!
//! ```text
//! pair/<device>          the new device's login request (stage 2's pairing request, `number` = `box:<workspace>`),
//!                        in the clear: public keys and a name
//! pair/<device>-answer   the agreeing device's answer: an envelope only the new device opens, holding the person's
//!                        card with the new device's certificate in it
//! pair/<device>-card     a device logged in with the recovery code: the person's card (signed by the root), in the
//!                        clear like any card; the person's other devices merge it
//! pair/<device>-later    D806 (7-5 §9.1, item 1): a device of the person asks for its key of a later lock to go into
//!                        its certificate (`onedesk-later-key/1`, signed by its key and by the key asked for); written
//!                        by the device itself when the table has the lock in use and its certificate lacks it
//! pair/<device>-later-answer
//!                        the device holding the root admitted it: the person's card, in the clear; the asking device
//!                        merges it and removes both
//! pair/<device>-algorithms
//!                        D807 (7-5 §8.4, item 2): this person's own tightening of the algorithms table (`mine`),
//!                        signed by the device that wrote it (`onedesk-own-algorithms/1`) and sealed to the person's
//!                        devices not revoked; each takes the stricter of its own and this, lock by lock
//! pair/<device>-later-aside
//!                        a request the device holding the root would not admit (not a current device of this person,
//!                        not signed right, a lock it does not know): kept, not removed, and said in a notice
//! ```
//!
//! The registry stays usable (the same request, compared by the same check code); whichever way comes first counts.
//! Requests and answers older than ten minutes are left alone, and removed by whoever wrote them.

use onedesk_formats::card2::{self, AnyCard, Person};
use onedesk_formats::doc::Doc;
use onedesk_formats::envelope;
use onedesk_formats::identity::{check_code, compact, open_pair};
use onedesk_protocol::{method_id, EventMessage, LoginRequest};
use rusqlite::types::Value as V;
use rusqlite::OptionalExtension;
use serde_json::{json, Value};

use super::round::Round;
use super::BoxStore;
use crate::kernel::Inner;
use crate::util::*;

pub const DIR: &str = "pair/";
/// How long a request or an answer counts (as at the registry).
pub const EXPIRE_MS: i64 = 10 * 60 * 1000;

fn request_path(device: &str) -> String {
    format!("{DIR}{}", compact(device))
}

fn answer_path(device: &str) -> String {
    format!("{DIR}{}-answer", compact(device))
}

fn card_path(device: &str) -> String {
    format!("{DIR}{}-card", compact(device))
}

/// 8-0 (D881): the card as the device holding the root has it now, for this person's other devices: a certificate
/// it signed again (a new receiving key, D865) reaches them all, not only the device that asked.
fn own_card_path(device: &str) -> String {
    format!("{DIR}{}-own-card", compact(device))
}

const LATER: &str = "-later";
const OWN_TABLE_FILE: &str = "-algorithms";
/// D807: what a device signs its copy of the person's own tightening with.
const OWN_TABLE: &str = "onedesk-own-algorithms/1";

/// D807: the person's own tightening as one device wrote it.
#[derive(serde::Serialize, serde::Deserialize)]
struct OwnTable {
    device: String,
    at: i64,
    mine: onedesk_formats::algorithms::Table,
}
const LATER_ANSWER: &str = "-later-answer";
const LATER_ASIDE: &str = "-later-aside";

fn later_path(device: &str, suffix: &str) -> String {
    format!("{DIR}{}{suffix}", compact(device))
}

fn id_err(e: crate::person::IdError) -> onedesk_protocol::ProtocolError {
    crate::identity::id_error(e)
}

fn card_text(p: &Person) -> KResult<String> {
    serde_json::to_string(&p.card).map_err(internal)
}

fn read_card(bytes: &[u8]) -> Option<Person> {
    match card2::read_any(bytes).ok()? {
        AnyCard::V2(p) => Some(p),
        AnyCard::V1(_) => None,
    }
}

impl Inner {
    fn store_or_err(&self) -> KResult<crate::person::Store> {
        self.person_store().ok_or_else(|| invalid("noIdentity"))
    }

    fn identity_changed(&self) {
        if let Ok(a) = self.app_identity() {
            let _ = self.events.send(EventMessage { topic: method_id::CHANGED.into(), payload: serde_json::to_value(a).ok(), client: None });
        }
    }

    /// The new device: puts a login request for the box's workspace into the box. Returns `(check code, device)`.
    pub(crate) async fn pair_start(&self, store: &dyn BoxStore, device_name: &str) -> KResult<(String, String)> {
        let info = self.box_info(store).await?.ok_or_else(|| invalid("noBox"))?;
        let s = self.store_or_err()?;
        let (doc, check) = s.pair_request(&format!("box:{}", info.workspace), device_name).map_err(id_err)?;
        let device = s.device_file().map(|d| d.device).ok_or_else(|| internal("no device"))?;
        store.replace(&request_path(&device), serde_json::to_vec(&doc).map_err(internal)?).await?;
        Ok((check, device))
    }

    /// The new device: whether the other device agreed. When it did, this device is logged in (its person's card,
    /// with this device in it, is kept) and its request leaves the box.
    pub(crate) async fn pair_poll(&self, store: &dyn BoxStore) -> KResult<bool> {
        let s = self.store_or_err()?;
        let Some(cur) = s.current() else { return Ok(false) };
        if cur.joined().is_ok() {
            return Ok(true);
        }
        let device = cur.device.device.clone();
        let Some(bytes) = store.read(&answer_path(&device)).await? else { return Ok(false) };
        let opener = s.device_box().map_err(id_err)?;
        let plain = envelope::open(&bytes, &opener).map_err(|_| invalid("badBoxFile"))?;
        let v: Value = serde_json::from_slice(&plain).map_err(|_| invalid("badBoxFile"))?;
        let card = v["card"].as_str().and_then(|t| read_card(t.as_bytes())).ok_or_else(|| invalid("badBoxFile"))?;
        s.join_with_card(&card).map_err(id_err)?;
        store.remove(&request_path(&device)).await?;
        self.identity_changed();
        Ok(true)
    }

    /// The new device, with the recovery code (身-6 step 4): logs itself in and puts the person's card into the box,
    /// where the person's other devices take it in.
    pub(crate) async fn pair_recover(&self, store: &dyn BoxStore, code: &str, device_name: &str) -> KResult<()> {
        self.box_info(store).await?.ok_or_else(|| invalid("noBox"))?;
        let s = self.store_or_err()?;
        let p = s.recovery_join(code, None, false, device_name).map_err(id_err)?;
        let device = s.device_file().map(|d| d.device).ok_or_else(|| internal("no device"))?;
        store.replace(&card_path(&device), card_text(&p)?.into_bytes()).await?;
        self.identity_changed();
        Ok(())
    }

    /// The login requests in the box for this workspace, on a device that can agree (it holds the root): those not
    /// expired, of devices not in the card yet.
    pub(crate) async fn pair_requests(&self, store: &dyn BoxStore) -> KResult<Vec<(LoginRequest, Doc)>> {
        let Some(s) = self.person_store() else { return Ok(vec![]) };
        let Some(me) = s.current().and_then(|c| c.joined().ok().cloned()) else { return Ok(vec![]) };
        if !s.custodian() {
            return Ok(vec![]);
        }
        let want = format!("box:{}", self.ws.id);
        let now = now_ms();
        let mut out = Vec::new();
        for name in store.list(DIR).await? {
            let last = name.rsplit('/').next().unwrap_or_default();
            if last.contains('-') || !onedesk_formats::boxfile::is_ours(&name) {
                continue;
            }
            let Some(bytes) = store.read(&name).await? else { continue };
            let Ok(doc) = serde_json::from_slice::<Doc>(&bytes) else { continue };
            let Ok(req) = open_pair(&doc) else { continue };
            let device = req.device();
            if req.number != want || now - req.at > EXPIRE_MS || me.devices.contains_key(&device) || compact(&device) != last {
                continue;
            }
            out.push((LoginRequest { check: check_code(&device), device, name: req.name.clone(), at: req.at }, doc));
        }
        Ok(out)
    }

    /// The device that can agree: admits a request whose check code the user compared, and puts the answer for the
    /// new device into the box. Its keys follow in the next round (it is in the card now).
    pub(crate) async fn pair_approve(&self, store: &dyn BoxStore, device: &str, check: &str) -> KResult<()> {
        let s = self.store_or_err()?;
        let (_, doc) = self.pair_requests(store).await?.into_iter().find(|(r, _)| compact(&r.device) == compact(device)).ok_or_else(|| not_found("request"))?;
        let req = open_pair(&doc).map_err(|_| invalid("badBoxFile"))?;
        let p = s.admit(&doc, check).map_err(id_err)?;
        let plain = json!({ "format": 1, "card": card_text(&p)? }).to_string();
        // 8-0 §7.2 item 5: sealed with the newest lock the new device brought (its certificate lists it now).
        let d = crate::locks::devices_of(&p, &Default::default()).into_iter().find(|d| d.device == req.device()).ok_or_else(|| internal("admitted device"))?;
        let bytes = crate::locks::seal(&[self.pick_device(&d)?], plain.as_bytes()).map_err(|e| internal(format!("{e:?}")))?;
        let path = answer_path(&req.device());
        store.replace(&path, bytes).await?;
        self.sync_local(vec![(
            "INSERT INTO meta (key, value) VALUES ('sync.pairAnswer:' || ?1, ?2) ON CONFLICT(key) DO UPDATE SET value = excluded.value".into(),
            vec![V::Text(path), V::Text(now_ms().to_string())],
        )])
        .await?;
        self.identity_changed();
        Ok(())
    }

    /// What a round does with `pair/`: the person's cards put there by devices that logged in with the recovery code
    /// are taken in; new requests are announced once (`app.loginRequested`); this device's own old answers and
    /// requests go.
    pub(crate) async fn pair_round(&self, store: &dyn BoxStore, r: &mut Round) -> KResult<()> {
        let Some(s) = self.person_store() else { return Ok(()) };
        let Some(me) = s.current().and_then(|c| c.joined().ok().cloned()) else { return Ok(()) };
        let mut names = store.list(DIR).await?;
        if s.custodian() {
            self.follow_box_here();
        }
        if !s.custodian() && self.later_ask(store, &s, &me, &names).await? {
            names = store.list(DIR).await?;
        }
        if !s.alg_state().mine.items.is_empty() || names.iter().any(|n| n.ends_with(OWN_TABLE_FILE)) {
            self.own_table_round(store, &s, &me, &names, r).await?;
        }
        if s.custodian() {
            self.own_card_out(store, &s, &names).await?;
        }
        if names.is_empty() {
            return Ok(());
        }
        if s.custodian() {
            self.later_admit(store, &s, &me, &names, r).await?;
        }
        for name in names.iter().filter(|n| n.ends_with("-card") && onedesk_formats::boxfile::is_ours(n)) {
            let Some(bytes) = store.read(name).await? else { continue };
            let Some(card) = read_card(&bytes) else {
                r.notice("badBoxFile", json!({ "file": name }));
                continue;
            };
            // A new device, or (D881) a newer card of this person's.
            let mine = s.me();
            // (One revoking this very device is not taken from the box: stage 5 §10.2, it hears of it the usual way.)
            let here = s.device_file().map(|d| d.device).unwrap_or_default();
            let newer = mine.as_ref().is_some_and(|m| card.serial > m.serial) && card.revoked_at("device", &here).is_none();
            if !crate::identity::same(&card.root, &me.root) || (!newer && card.devices.keys().all(|d| me.devices.contains_key(d))) {
                continue;
            }
            if s.merge_own(&card).is_ok() {
                self.identity_changed();
            }
        }
        // Requests: announced once each (the interface shows "a new computer wants to log in").
        for (req, _) in self.pair_requests(store).await? {
            let device = compact(&req.device);
            let shown: bool = self.read(|c| c.query_row("SELECT 1 FROM meta WHERE key = 'sync.pairShown:' || ?1", [&device], |_| Ok(())).optional().map(|x| x.is_some()))?;
            if !shown {
                self.sync_local(vec![("INSERT INTO meta (key, value) VALUES ('sync.pairShown:' || ?1, ?2)".into(), vec![V::Text(device), V::Text(now_ms().to_string())])]).await?;
                let _ = self.events.send(EventMessage { topic: method_id::LOGIN_REQUESTED.into(), payload: serde_json::to_value(&req).ok(), client: None });
            }
        }
        // This device's own answers, once they are old.
        let written: Vec<(String, String)> =
            self.read(|c| c.prepare("SELECT key, value FROM meta WHERE key LIKE 'sync.pairAnswer:%'")?.query_map([], |x| Ok((x.get(0)?, x.get(1)?)))?.collect())?;
        for (key, at) in written {
            if now_ms() - at.parse::<i64>().unwrap_or(0) > EXPIRE_MS {
                let path = key.trim_start_matches("sync.pairAnswer:").to_string();
                store.remove(&path).await?;
                self.sync_local(vec![("DELETE FROM meta WHERE key = 'sync.pairAnswer:' || ?1".into(), vec![V::Text(path)])]).await?;
            }
        }
        // This device's own card, once another device has given it its keys (it took the card in, then).
        let mine = card_path(&s.device_file().map(|d| d.device).unwrap_or_default());
        if names.contains(&mine) && self.has_unit_key(&self.ws.id)? {
            store.remove(&mine).await?;
        }
        Ok(())
    }

    /// D881, on the device holding the root: its card in the box (written again when its number changes).
    async fn own_card_out(&self, store: &dyn BoxStore, s: &crate::person::Store, names: &[String]) -> KResult<()> {
        let (Some(me), Some(device)) = (s.me(), s.device_file().map(|d| d.device)) else { return Ok(()) };
        let path = own_card_path(&device);
        let stamp = me.serial.to_string();
        let written: Option<String> = self.read(|c| c.query_row("SELECT value FROM meta WHERE key = 'sync.ownCard'", [], |r| r.get(0)).optional())?;
        if written.as_deref() == Some(stamp.as_str()) && names.contains(&path) {
            return Ok(());
        }
        store.replace(&path, card_text(&me)?.into_bytes()).await?;
        self.sync_local(vec![("INSERT OR REPLACE INTO meta (key, value) VALUES ('sync.ownCard', ?1)".into(), vec![V::Text(stamp)])]).await?;
        Ok(())
    }

    /// D806 (7-5 §9.1, item 1), on a device that does not hold the root: asks, through the box, for its keys of the
    /// later signature locks the table has in use (those this program knows) that its certificate lacks; takes in the
    /// card the device holding the root answers with. Whether it wrote or removed something.
    async fn later_ask(&self, store: &dyn BoxStore, s: &crate::person::Store, me: &Person, names: &[String]) -> KResult<bool> {
        let Some(device) = s.device_file().map(|d| d.device) else { return Ok(false) };
        let (ask, answer, aside) = (later_path(&device, LATER), later_path(&device, LATER_ANSWER), later_path(&device, LATER_ASIDE));
        let mut changed = false;
        if names.contains(&answer) {
            if let Some(card) = store.read(&answer).await?.and_then(|b| read_card(&b)) {
                if crate::identity::same(&card.root, &me.root) && s.merge_own(&card).is_ok() {
                    self.identity_changed();
                }
            }
            store.remove(&answer).await?;
            store.remove(&ask).await?;
            changed = true;
        }
        // The certificate as it stands now (after the answer, if any).
        let Some(now) = s.current().and_then(|c| c.joined().ok().cloned()) else { return Ok(changed) };
        let Some((cert, _)) = now.devices.get(&device).cloned() else { return Ok(changed) };
        let have: Vec<String> = cert.sign_keys().unwrap_or_default().iter().map(|k| onedesk_formats::keys::alg_of(k).to_string()).collect();
        let table = self.algorithms();
        let want: Vec<String> = table.in_use(onedesk_formats::algorithms::Kind::Sign, now_ms()).into_iter().filter(|a| *a != "ed25519" && onedesk_formats::keys::is_known(a) && !have.iter().any(|h| h == a)).map(str::to_string).collect();
        // One request at a time; one set aside waits for the person to look (the notice said so). Signature locks
        // first: 8-0 §7.2 item 3, a receiving key's request is signed by the device's later keys too.
        if !changed && !names.contains(&ask) && !names.contains(&aside) {
            let doc = if let Some(alg) = want.first() {
                Some(s.later_key_request(alg).map_err(id_err)?)
            } else if let Some(suite) = s.box_keys_missing().unwrap_or_default().first() {
                Some(s.later_box_request(suite).map_err(id_err)?)
            } else {
                None
            };
            if let Some(doc) = doc {
                store.replace(&ask, serde_json::to_vec(&doc).map_err(internal)?).await?;
                changed = true;
            }
        }
        Ok(changed)
    }

    /// D806, on the device holding the root: each later-key request in the box is admitted when it is signed by a
    /// current device of this person (not revoked), by its key and by the key asked for, of a lock this program knows
    /// (the drill's only with the drill on); the card goes back as the answer, and a line in the activity and a notice
    /// say so. Anything else is set aside (`-later-aside`) with a notice, never dropped.
    async fn later_admit(&self, store: &dyn BoxStore, s: &crate::person::Store, me: &Person, names: &[String], r: &mut Round) -> KResult<()> {
        for name in names.iter().filter(|n| n.ends_with(LATER) && onedesk_formats::boxfile::is_ours(n)) {
            let last = name.rsplit('/').next().unwrap_or_default().trim_end_matches(LATER).to_string();
            let Some(bytes) = store.read(name).await? else { continue };
            let found = me.devices.values().find(|(c, _)| compact(&c.device) == last).map(|(c, _)| c.clone());
            // 8-0 §7.2 item 3: the same path carries a receiving key of a later suite; told apart by the note's domain
            // string (each is signed as its own kind, so only one of the two opens).
            let mut is_box = false;
            let checked = match (&found, serde_json::from_slice::<Doc>(&bytes)) {
                (None, _) => Err("notMine"),
                (Some(c), _) if me.revoked_at("device", &c.device).is_some() => Err("deviceRevoked"),
                (Some(_), Err(_)) => Err("badRequest"),
                (Some(c), Ok(doc)) => match onedesk_formats::identity::open_later_key(&doc, c) {
                    Ok(_) => Ok(doc),
                    Err(ek) => match onedesk_formats::identity::open_later_box(&doc, c) {
                        Ok(_) => {
                            is_box = true;
                            Ok(doc)
                        }
                        Err(eb) if ek.reason.is_too_new() || eb.reason.is_too_new() => Err("unknownLock"),
                        Err(_) => Err("badRequest"),
                    },
                },
            };
            let doc = match checked {
                Ok(d) => d,
                Err(why) => {
                    let aside = format!("{DIR}{last}{LATER_ASIDE}");
                    store.replace(&aside, bytes).await?;
                    store.remove(name).await?;
                    r.notice("laterKeyAside", json!({ "file": aside, "why": why }));
                    continue;
                }
            };
            let cert = found.expect("found");
            let keys_of = |c: &onedesk_formats::identity::DeviceCert| -> Vec<String> {
                if is_box {
                    c.box_keys().unwrap_or_default()
                } else {
                    c.sign_keys().unwrap_or_default()
                }
            };
            let before = keys_of(&cert);
            let p = {
                let _l = crate::person_rpc::lock(s)?;
                if is_box { s.admit_later_box(&doc) } else { s.admit_later_key(&doc) }.map_err(id_err)?
            };
            store.replace(&format!("{DIR}{last}{LATER_ANSWER}"), card_text(&p)?.into_bytes()).await?;
            store.remove(name).await?;
            let after = p.devices.get(&cert.device).map(|(c, _)| keys_of(c)).unwrap_or_default();
            if after != before {
                let (op, notice, algs) = if is_box {
                    ("identity.laterBoxAdmitted", "laterBoxAdmitted", after.iter().filter_map(|k| envelope::suite_of_key(k)).map(str::to_string).collect::<Vec<_>>())
                } else {
                    ("identity.laterKeyAdmitted", "laterKeyAdmitted", after.iter().map(|k| onedesk_formats::keys::alg_of(k).to_string()).collect::<Vec<_>>())
                };
                let summary = json!({ "device": cert.device, "algs": algs });
                let _ = self.execute(crate::pipeline::Actor::Core, crate::pipeline::Command::Audit { op: op.into(), object: cert.name.clone(), summary }).await;
                r.notice(notice, json!({ "device": cert.name }));
                self.identity_changed();
            }
        }
        Ok(())
    }


    /// D807 (7-5 §8.4, item 2): the person's own tightening of the algorithms table goes to their other computers
    /// through the box, readable only by them (sealed to their devices not revoked) and signed by the device that wrote
    /// it; each takes the stricter of its own and every such copy. One not signed by a current device of this person is
    /// not taken, and said once in a notice. Written again when the tightening or the person's devices change.
    async fn own_table_round(&self, store: &dyn BoxStore, s: &crate::person::Store, me: &Person, names: &[String], r: &mut Round) -> KResult<()> {
        let Some(device) = s.device_file().map(|d| d.device) else { return Ok(()) };
        let mine_path = format!("{DIR}{}{OWN_TABLE_FILE}", compact(&device));
        let opener = s.device_box().map_err(id_err)?;
        let mut changed = false;
        for name in names.iter().filter(|n| n.ends_with(OWN_TABLE_FILE) && **n != mine_path && onedesk_formats::boxfile::is_ours(n)) {
            let Some(bytes) = store.read(name).await? else { continue };
            // Not sealed to this device (written before it came): nothing to say; the writer writes it again.
            let Ok(plain) = envelope::open(&bytes, &opener) else { continue };
            let last = name.rsplit('/').next().unwrap_or_default().trim_end_matches(OWN_TABLE_FILE).to_string();
            let taken = serde_json::from_slice::<Doc>(&plain).ok().and_then(|doc| {
                let (cert, _) = me.devices.values().find(|(c, _)| compact(&c.device) == last)?;
                if me.revoked_at("device", &cert.device).is_some() {
                    return None;
                }
                let t: OwnTable = doc.open(OWN_TABLE, &cert.sign_key).ok()?;
                crate::identity::same(&t.device, &cert.device).then_some(t)
            });
            match taken {
                Some(t) => {
                    let mut st = s.alg_state();
                    if st.take_own(&t.mine, now_ms()) {
                        let _l = crate::person_rpc::lock(s)?;
                        s.save_alg_state(&st).map_err(id_err)?;
                        changed = true;
                    }
                }
                None => {
                    let seen = crate::blobs::hash(&bytes);
                    let before: Option<String> = self.read(|c| c.query_row("SELECT value FROM meta WHERE key = 'sync.ownTableIgnored:' || ?1", [name], |x| x.get(0)).optional())?;
                    if before.as_deref() != Some(seen.as_str()) {
                        r.notice("ownTableIgnored", json!({ "file": name }));
                        self.sync_local(vec![(
                            "INSERT INTO meta (key, value) VALUES ('sync.ownTableIgnored:' || ?1, ?2) ON CONFLICT(key) DO UPDATE SET value = excluded.value".into(),
                            vec![V::Text(name.clone()), V::Text(seen)],
                        )])
                        .await?;
                    }
                }
            }
        }
        if changed {
            r.notice("ownTableTaken", json!({}));
            self.algorithms_changed(s).await?;
        }
        // This device's copy: when there is a tightening, and it or the person's devices changed since it was written.
        let mine = s.alg_state().mine;
        if mine.items.is_empty() {
            return Ok(());
        }
        let now = s.current().and_then(|c| c.joined().ok().cloned()).unwrap_or_else(|| me.clone());
        let live = self.lock_devices(&now);
        // 8-0: written again when a device's locks change too (it gets the new one).
        let stamp = crate::blobs::hash(serde_json::to_string(&(&mine, live.iter().map(|d| (&d.device, &d.keys)).collect::<Vec<_>>())).map_err(internal)?.as_bytes());
        let written: Option<String> = self.read(|c| c.query_row("SELECT value FROM meta WHERE key = 'sync.ownTable'", [], |x| x.get(0)).optional())?;
        if written.as_deref() == Some(stamp.as_str()) && names.contains(&mine_path) {
            return Ok(());
        }
        let signer = s.device_signer().map_err(id_err)?;
        let doc = Doc::make(&OwnTable { device: device.clone(), at: now_ms(), mine }, OWN_TABLE, &signer).map_err(|e| internal(format!("{e:?}")))?;
        let to: Vec<crate::locks::Target> = live.iter().filter_map(|d| self.pick_device(d).ok()).collect();
        if to.is_empty() {
            return Ok(());
        }
        let bytes = crate::locks::seal(&to, &serde_json::to_vec(&doc).map_err(internal)?).map_err(|e| internal(format!("{e:?}")))?;
        store.replace(&mine_path, bytes).await?;
        self.sync_local(vec![("INSERT INTO meta (key, value) VALUES ('sync.ownTable', ?1) ON CONFLICT(key) DO UPDATE SET value = excluded.value".into(), vec![V::Text(stamp)])]).await?;
        Ok(())
    }

}
