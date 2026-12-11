//! Stage 5 §16 (同-22): a secret handed to another device of the same person. Its value goes, signed by this device,
//! in an envelope only that device opens, as `inbox/<device>/<writer>-<random>` in the box; the other device takes it
//! into its keychain at its next round (when it has no value of that name yet; a different value waits for its user),
//! says so in its tips (`acks`), and this device removes the file. Nothing of the value is in the database.

use onedesk_formats::envelope::{self, BoxOpener};
use onedesk_formats::identity::compact;
use onedesk_formats::seal;
use rusqlite::types::Value as V;
use rusqlite::OptionalExtension;
use serde_json::{json, Value};

use super::round::Round;
use super::BoxStore;
use crate::kernel::Inner;
use crate::util::*;

/// Files nobody took within this time are removed (and the sender told).
const UNCLAIMED_MS: i64 = 7 * 24 * 3600 * 1000;

impl Inner {
    /// Hands secret `name` to device `to` (one of the owner's other devices) through the box.
    pub(crate) async fn hand_off(&self, store: &dyn BoxStore, name: &str, to: &str) -> KResult<String> {
        let value = self.secret_value(name)?.ok_or_else(|| not_found("secret"))?;
        let d = self.own_lock_devices().into_iter().find(|d| compact(&d.device) == compact(to)).ok_or_else(|| not_found("device"))?;
        let device = d.device.clone();
        let sealer = self.sealer(None, "sync")?;
        if compact(&device) == compact(&sealer.device_id) {
            return Err(invalid("thisDevice"));
        }
        let me = self.my_writer()?;
        let doc = json!({ "format": 1, "workspace": self.ws.id, "name": name, "value": value, "from": sealer.device_id, "at": now_ms() }).to_string();
        let block = seal::make_block(&sealer, &message(doc.as_bytes()), true).map_err(|e| internal(format!("{e:?}")))?;
        let plain = json!({ "doc": doc, "seal": block }).to_string();
        // 8-0 §8.3: one device, its newest lock; only the old one and that out of use: refused, said why.
        let bytes = crate::locks::seal(&[self.pick_device(&d)?], plain.as_bytes()).map_err(|e| internal(format!("{e:?}")))?;
        let file = format!("inbox/{}/{me}-{}", compact(&device), new_id());
        store.write(&file, bytes).await?;
        self.sync_local(vec![(
            "INSERT INTO handoffs (file, dir, secret, device, at, done) VALUES (?1, 'out', ?2, ?3, ?4, NULL)".into(),
            vec![V::Text(file.clone()), V::Text(name.into()), V::Text(device.clone()), V::Integer(now_ms())],
        )])
        .await?;
        self.execute(crate::pipeline::Actor::User, crate::pipeline::Command::Audit { op: "secrets.handOff".into(), object: name.into(), summary: json!({ "device": device }) }).await?;
        Ok(file)
    }

    /// What a round does with the inbox (stage 5 §16): takes what came for this device, and removes what this
    /// device sent once the other took it (or after a week). Returns the files this copy took (for its tips).
    pub(crate) async fn handle_inbox(&self, store: &dyn BoxStore, me: &str, tips_acks: &[(String, Vec<String>)], r: &mut Round) -> KResult<Vec<String>> {
        let Some(s) = self.person_store() else { return Ok(vec![]) };
        let Ok(opener) = s.device_box() else { return Ok(vec![]) };
        let mine = compact(&opener.device());
        let mut acks = Vec::new();
        for file in store.list(&format!("inbox/{mine}/")).await? {
            let done: Option<Option<i64>> = self.read(|c| c.query_row("SELECT done FROM handoffs WHERE file = ?1", [&file], |x| x.get(0)).optional())?;
            if let Some(Some(_)) = done {
                acks.push(file);
                continue;
            }
            let Some(bytes) = store.read(&file).await? else { continue };
            let Some((name, value, from)) = self.open_handoff(&bytes, &opener) else {
                // Signed or sealed in a way this OneDesk does not know yet: "update", not "could not be read" (D599).
                match self.handoff_too_new(&bytes, &opener) {
                    Some(alg) => r.notice("tooNew", json!({ "file": file, "name": alg })),
                    None => r.notice("badBoxFile", json!({ "file": file })),
                }
                continue;
            };
            let here = self.secret_value(&name)?;
            let st = |done: Option<i64>| -> (String, Vec<V>) {
                (
                    "INSERT INTO handoffs (file, dir, secret, device, at, done) VALUES (?1, 'in', ?2, ?3, ?4, ?5) ON CONFLICT(file) DO UPDATE SET done = excluded.done".into(),
                    vec![V::Text(file.clone()), V::Text(name.clone()), V::Text(from.clone()), V::Integer(now_ms()), done.map(V::Integer).unwrap_or(V::Null)],
                )
            };
            match here {
                Some(v) if v != value => {
                    // A different value is here: the user chooses (`take_handoff`).
                    if done.is_none() {
                        self.sync_local(vec![st(None)]).await?;
                        r.notice("secretDiffers", json!({ "name": name, "file": file }));
                    }
                }
                _ => {
                    self.secret_set(&name, &value, true).await?;
                    self.sync_local(vec![st(Some(now_ms()))]).await?;
                    r.notice("secretReceived", json!({ "name": name, "from": from }));
                    acks.push(file);
                }
            }
        }
        // What this copy sent: gone once acknowledged, or after a week.
        let sent: Vec<(String, String, i64)> =
            self.read(|c| c.prepare("SELECT file, secret, at FROM handoffs WHERE dir = 'out' AND done IS NULL")?.query_map([], |x| Ok((x.get(0)?, x.get(1)?, x.get(2)?)))?.collect())?;
        let mut st = Vec::new();
        for (file, name, at) in sent {
            let taken = tips_acks.iter().any(|(_, a)| a.contains(&file));
            let old = now_ms() - at > UNCLAIMED_MS;
            if taken || old {
                store.remove(&file).await?;
                st.push(("UPDATE handoffs SET done = ?2 WHERE file = ?1".to_string(), vec![V::Text(file.clone()), V::Integer(now_ms())]));
                if old && !taken {
                    r.notice("secretUnclaimed", json!({ "name": name }));
                }
            }
        }
        self.sync_local(st).await?;
        let _ = me;
        Ok(acks)
    }

    /// The user's answer to a handed secret whose value differs from the one here: take it, or keep this one.
    pub(crate) async fn take_handoff(&self, store: &dyn BoxStore, file: &str, accept: bool) -> KResult<()> {
        let Some(s) = self.person_store() else { return Err(invalid("noIdentity")) };
        let opener = s.device_box().map_err(|_| invalid("noIdentity"))?;
        if accept {
            let bytes = store.read(file).await?.ok_or_else(|| not_found("file"))?;
            let (name, value, _) = self.open_handoff(&bytes, &opener).ok_or_else(|| invalid("badBoxFile"))?;
            self.secret_set(&name, &value, true).await?;
        }
        self.sync_local(vec![("UPDATE handoffs SET done = ?2 WHERE file = ?1".into(), vec![V::Text(file.into()), V::Integer(now_ms())])]).await
    }

    /// `(name, value, from device)` of a hand-over file, when it opens and one of this person's devices signed it
    /// for this workspace.
    fn open_handoff(&self, bytes: &[u8], opener: &dyn BoxOpener) -> Option<(String, String, String)> {
        let plain = envelope::open(bytes, opener).ok()?;
        let v: Value = serde_json::from_slice(&plain).ok()?;
        let doc = v["doc"].as_str()?;
        let block: seal::SealFile = serde_json::from_value(v["seal"].clone()).ok()?;
        let known = |root: &str| self.known_person(root);
        let signing = seal::verify_block(&block, &message(doc.as_bytes()), onedesk_formats::boxfile::ACTION, &known);
        if !self.signed_by_my_device(&signing) {
            return None;
        }
        let d: Value = serde_json::from_str(doc).ok()?;
        if d["workspace"] != self.ws.id.as_str() {
            return None;
        }
        Some((d["name"].as_str()?.to_string(), d["value"].as_str()?.to_string(), d["from"].as_str()?.to_string()))
    }
}

impl Inner {
    /// The algorithm's name when a hand-over file does not open because it is signed or sealed in a way this OneDesk
    /// does not know yet (7-0 §4.5, D599).
    fn handoff_too_new(&self, bytes: &[u8], opener: &dyn BoxOpener) -> Option<String> {
        let plain = match envelope::open(bytes, opener) {
            Ok(p) => p,
            Err(e) if e.reason.is_too_new() => return Some(super::round::alg_name(&e.reason)),
            Err(_) => return None,
        };
        let v: Value = serde_json::from_slice(&plain).ok()?;
        let block: seal::SealFile = serde_json::from_value(v["seal"].clone()).ok()?;
        let known = |root: &str| self.known_person(root);
        match seal::verify_block(&block, &message(v["doc"].as_str()?.as_bytes()), onedesk_formats::boxfile::ACTION, &known) {
            onedesk_formats::Signing::Invalid { why } if why.is_too_new() => Some(super::round::alg_name(&why)),
            _ => None,
        }
    }
}

fn message(doc: &[u8]) -> Vec<u8> {
    format!("onedesk-box/1\nhandoff\nsha256 {}\n", onedesk_formats::keys::sha256_hex(doc)).into_bytes()
}
