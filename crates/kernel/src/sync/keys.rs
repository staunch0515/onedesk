//! Stage 5 §6.2 (同-27): book keys. Each unit has a book key per epoch, given to every device of the workspace's owner
//! as a key file in the box. Here they are kept sealed with the workspace's keyring key; only that key is in the
//! keychain (§2 item 8, 原-24).

use std::collections::BTreeSet;

use onedesk_formats::boxfile::{self, UnitKey};
use onedesk_formats::card2::Person;
use onedesk_formats::envelope::Recipient;
use onedesk_formats::identity::compact;
use rusqlite::OptionalExtension;

use super::BoxStore;
use crate::kernel::Inner;
use crate::util::*;

/// The keychain account of a workspace's keyring key.
fn keyring_account(ws: &str) -> String {
    format!("sync-keyring/{ws}")
}

/// What the keyring key seals a book key as (its path tells units and epochs apart).
fn seal_path(unit: &str, epoch: u32, issuer: &str) -> String {
    format!("keyring/{unit}/{epoch}/{issuer}")
}

/// The file of a unit's key of `epoch`, issued by `issuer` (a writer) for `device`.
pub fn key_path(unit: &str, epoch: u32, issuer: &str, device: &str) -> String {
    format!("{unit}/keys/{epoch:06}-{issuer}-{}", compact(device))
}

/// `(epoch, issuer, device)` of a key file's name.
pub fn key_name_parts(name: &str) -> Option<(u32, String, String)> {
    let last = name.rsplit('/').next()?;
    let mut it = last.splitn(3, '-');
    let epoch = it.next()?.parse().ok()?;
    Some((epoch, it.next()?.to_string(), it.next()?.to_string()))
}

impl Inner {
    /// This workspace's keyring key (made the first time).
    fn keyring(&self) -> KResult<UnitKey> {
        let account = keyring_account(&self.ws.id);
        let stored = self.cfg.secrets.0.get(&account).map_err(internal)?;
        let key: [u8; 32] = match stored.and_then(|h| crate::identity::unhex(&h)).and_then(|v| v.try_into().ok()) {
            Some(k) => k,
            None => {
                let mut k = [0u8; 32];
                getrandom::fill(&mut k).map_err(internal)?;
                self.cfg.secrets.0.set(&account, &crate::identity::hex(&k)).map_err(internal)?;
                k
            }
        };
        Ok(UnitKey { epoch: 0, key, names: [0; 32] })
    }

    /// Keeps a unit's key, sealed.
    pub(crate) async fn keep_unit_key(&self, unit: &str, issuer: &str, key: &UnitKey) -> KResult<()> {
        use rusqlite::types::Value as V;
        let sealed = boxfile::encrypt(&self.keyring()?, &seal_path(unit, key.epoch, issuer), &key.to_bytes());
        self.sync_local(vec![(
            "INSERT OR IGNORE INTO unit_keys (unit, epoch, issuer, sealed, since) VALUES (?1, ?2, ?3, ?4, ?5)".into(),
            vec![V::Text(unit.into()), V::Integer(key.epoch as i64), V::Text(issuer.into()), V::Blob(sealed), V::Integer(now_ms())],
        )])
        .await
    }

    /// Runs statements on the sync module's local tables (through the pipeline, never journaled).
    pub(crate) async fn sync_local(&self, statements: Vec<(String, Vec<rusqlite::types::Value>)>) -> KResult<()> {
        if statements.is_empty() {
            return Ok(());
        }
        self.execute(crate::pipeline::Actor::Core, crate::pipeline::Command::SyncLocal(statements)).await.map(|_| ())
    }

    /// Every key of a unit kept here: (epoch, issuer, key), newest epoch first.
    pub(crate) fn unit_keys(&self, unit: &str) -> KResult<Vec<(u32, String, UnitKey)>> {
        let rows: Vec<(u32, String, Vec<u8>)> = self.read(|c| {
            c.prepare("SELECT epoch, issuer, sealed FROM unit_keys WHERE unit = ?1 ORDER BY epoch DESC, issuer DESC")?
                .query_map([unit], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
                .collect()
        })?;
        if rows.is_empty() {
            return Ok(vec![]);
        }
        let ring = self.keyring()?;
        let mut out = Vec::new();
        for (epoch, issuer, sealed) in rows {
            let plain = boxfile::decrypt(&ring, &seal_path(unit, epoch, &issuer), &sealed).map_err(|e| internal(format!("{e:?}")))?;
            out.push((epoch, issuer, UnitKey::from_bytes(&plain).ok_or_else(|| internal("unit key"))?));
        }
        Ok(out)
    }

    /// The key new files of a unit are written with: the newest epoch (of two issuers of it, the larger issuer).
    pub(crate) fn current_key(&self, unit: &str) -> KResult<Option<(String, UnitKey)>> {
        Ok(self.unit_keys(unit)?.into_iter().next().map(|(_, i, k)| (i, k)))
    }

    /// The devices of the workspace's owner that are not revoked: (device id, root, receiving key).
    pub(crate) fn owner_devices(&self) -> Vec<(String, String, String)> {
        let Some(p) = self.person() else { return vec![] };
        live_devices(&p)
    }

    /// Takes the key files for this device in `unit` that are not kept yet. Returns how many it took.
    pub(crate) async fn fetch_keys(&self, store: &dyn BoxStore, unit: &str) -> KResult<usize> {
        let Some(s) = self.person_store() else { return Err(invalid("noIdentity")) };
        let me = s.device_box().map_err(|_| invalid("noIdentity"))?;
        let mine = compact(&onedesk_formats::envelope::BoxOpener::device(&me));
        let kept: BTreeSet<(u32, String)> = self.unit_keys(unit)?.into_iter().map(|(e, i, _)| (e, i)).collect();
        let mut n = 0;
        for name in store.list(&format!("{unit}/keys/")).await? {
            let Some((epoch, issuer, device)) = key_name_parts(&name) else { continue };
            if device != mine || kept.contains(&(epoch, issuer.clone())) {
                continue;
            }
            let Some(bytes) = store.read(&name).await? else { continue };
            let known = |root: &str| self.known_person(root);
            let Ok((key, _, signing)) = boxfile::open_key_file(&bytes, unit, &me, &known) else { continue };
            if key.epoch != epoch || !self.signed_by_my_device(&signing) {
                continue;
            }
            self.keep_unit_key(unit, &issuer, &key).await?;
            n += 1;
        }
        Ok(n)
    }

    /// Whether a checked signature is one of this person's own devices.
    pub(crate) fn signed_by_my_device(&self, s: &onedesk_formats::Signing) -> bool {
        let onedesk_formats::Signing::Valid { by: Some(b), .. } = s else { return false };
        b.org.is_none() && crate::identity::among(&self.my_roots(), &b.person)
    }

    /// Writes the key files of `key` for every device of the owner that has none of that epoch yet. Returns how many.
    pub(crate) async fn issue_keys(&self, store: &dyn BoxStore, unit: &str, issuer: &str, key: &UnitKey) -> KResult<usize> {
        let sealer = self.sealer(None, "sync")?;
        let have: BTreeSet<String> = store
            .list(&format!("{unit}/keys/"))
            .await?
            .iter()
            .filter_map(|n| key_name_parts(n))
            // Another device may have issued a key of the same epoch (stage 5 §10.2): only this issuer's count.
            .filter(|(e, i, _)| *e == key.epoch && i == issuer)
            .map(|(_, _, d)| d)
            .collect();
        let mut n = 0;
        for (device, root, box_key) in self.owner_devices() {
            if have.contains(&compact(&device)) {
                continue;
            }
            let bytes = boxfile::key_file(&sealer, unit, key, &Recipient { device: &device, root: &root, suite: onedesk_formats::envelope::SUITE, box_key: &box_key }).map_err(|e| internal(format!("{e:?}")))?;
            if store.write(&key_path(unit, key.epoch, issuer, &device), bytes).await? {
                n += 1;
            }
        }
        Ok(n)
    }

    /// The key to write a unit with: kept, or taken from the box, or — a unit nobody has a key for yet — made here.
    /// `None`: others have keys for it but none for this device yet (waiting for another copy to issue one).
    pub(crate) async fn key_for_writing(&self, store: &dyn BoxStore, unit: &str, writer: &str) -> KResult<Option<UnitKey>> {
        if let Some((_, k)) = self.current_key(unit)? {
            return Ok(Some(k));
        }
        self.fetch_keys(store, unit).await?;
        if let Some((_, k)) = self.current_key(unit)? {
            return Ok(Some(k));
        }
        if !store.list(&format!("{unit}/keys/")).await?.iter().any(|n| key_name_parts(n).is_some()) {
            let key = UnitKey::new();
            self.keep_unit_key(unit, writer, &key).await?;
            self.issue_keys(store, unit, writer, &key).await?;
            return Ok(Some(key));
        }
        Ok(None)
    }

    /// Every kept key of `unit` with the epoch a file was written with.
    pub(crate) fn keys_of_epoch(&self, unit: &str, epoch: u32) -> KResult<Vec<UnitKey>> {
        Ok(self.unit_keys(unit)?.into_iter().filter(|(e, _, _)| *e == epoch).map(|(_, _, k)| k).collect())
    }

    /// Whether this copy holds any key of `unit`.
    pub(crate) fn has_unit_key(&self, unit: &str) -> KResult<bool> {
        self.read(|c| c.query_row("SELECT 1 FROM unit_keys WHERE unit = ?1 LIMIT 1", [unit], |_| Ok(())).optional().map(|x| x.is_some()))
    }
}

/// The devices of a person that are not revoked: (device id, root, receiving key).
pub fn live_devices(p: &Person) -> Vec<(String, String, String)> {
    p.devices
        .values()
        .filter(|(d, _)| p.revoked_at("device", &d.device).is_none())
        .map(|(d, _)| (d.device.clone(), d.root.clone(), d.box_key.clone()))
        .collect()
}
