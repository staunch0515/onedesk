//! Stage 5 §27 (身-6 step 3, D560): logging another device in through the sync box, without the identity registry.
//!
//! ```text
//! pair/<device>          the new device's login request (stage 2's pairing request, `number` = `box:<workspace>`),
//!                        in the clear: public keys and a name
//! pair/<device>-answer   the agreeing device's answer: an envelope only the new device opens, holding the person's
//!                        card with the new device's certificate in it
//! pair/<device>-card     a device logged in with the recovery code: the person's card (signed by the root), in the
//!                        clear like any card; the person's other devices merge it
//! ```
//!
//! The registry stays usable (the same request, compared by the same check code); whichever way comes first counts.
//! Requests and answers older than ten minutes are left alone, and removed by whoever wrote them.

use onedesk_formats::card2::{self, AnyCard, Person};
use onedesk_formats::doc::Doc;
use onedesk_formats::envelope::{self, Recipient};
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
        let bytes = envelope::seal(&[Recipient { device: &req.device(), root: &p.root, box_key: &req.box_key }], plain.as_bytes()).map_err(|e| internal(format!("{e:?}")))?;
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
        let names = store.list(DIR).await?;
        if names.is_empty() {
            return Ok(());
        }
        for name in names.iter().filter(|n| n.ends_with("-card") && onedesk_formats::boxfile::is_ours(n)) {
            let Some(bytes) = store.read(name).await? else { continue };
            let Some(card) = read_card(&bytes) else {
                r.notice("badBoxFile", json!({ "file": name }));
                continue;
            };
            if !crate::identity::same(&card.root, &me.root) || card.devices.keys().all(|d| me.devices.contains_key(d)) {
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
}
