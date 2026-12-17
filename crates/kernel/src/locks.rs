//! Stage 8-0 §8 (D862, D863, D864, D867): which lock each device an envelope goes to gets. Every envelope the kernel
//! seals — letters, replies, proposals, ballots, key files of sync and shared boxes, hand-overs, pairing answers, the
//! person's own tightening — goes through here; it is the only place a [`Recipient`] is made (`pnpm lint`).
//!
//! For one device: the newest suite this program knows that the table in force has in use and the device has a key of
//! (its certificate's, or one pinned for it, D864). None: it gets nothing (`skipped`) — only when the first generation
//! was put out of use (D863: "only verified" means it no longer seals). A device sealed to with the first generation is
//! `weak`: the sender is told, not stopped.

use std::collections::BTreeMap;

use onedesk_formats::algorithms::{Status, Table};
use onedesk_formats::boxfile::{self, UnitKey};
use onedesk_formats::card2::Person;
use onedesk_formats::envelope::{self, Recipient, SUITE, SUITES};
use onedesk_formats::identity::compact;
use onedesk_formats::seal::Sealer;
use onedesk_formats::FormatError;
use serde::Serialize;
use crate::kernel::Inner;

/// The receiving keys of later suites pinned for each device of a contact (D864): device (compact) → suite → key.
pub type Pins = BTreeMap<String, BTreeMap<String, String>>;

/// A device an envelope may go to: who it is, and every receiving key of a suite known here (first generation first).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Device {
    pub device: String,
    pub root: String,
    pub device_name: String,
    pub person_name: String,
    pub keys: Vec<(&'static str, String)>,
}

impl Device {
    /// The first generation's receiving key.
    pub fn box_key(&self) -> &str {
        self.keys.iter().find(|(s, _)| *s == SUITE).map(|(_, k)| k.as_str()).unwrap_or_default()
    }
    pub fn has_suite(&self, suite: &str) -> bool {
        self.keys.iter().any(|(s, _)| *s == suite)
    }
}

/// A device told about in a sending's result (`weak`, `skipped`): the shell words it by these names.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Told {
    pub person: String,
    pub person_name: String,
    pub device: String,
    pub device_name: String,
}

impl Told {
    fn protocol(&self) -> onedesk_protocol::SealedDevice {
        onedesk_protocol::SealedDevice { person: self.person.clone(), person_name: self.person_name.clone(), device: self.device.clone(), device_name: self.device_name.clone() }
    }
    fn of(d: &Device) -> Told {
        Told { person: d.root.clone(), person_name: d.person_name.clone(), device: d.device.clone(), device_name: d.device_name.clone() }
    }
}

/// One device and the lock picked for it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
    pub device: String,
    pub root: String,
    pub suite: &'static str,
    pub key: String,
}

/// What [`pick`] decided.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Picked {
    pub to: Vec<Target>,
    pub weak: Vec<Told>,
    pub skipped: Vec<Told>,
}

impl Picked {
    pub fn weak_devices(&self) -> Vec<onedesk_protocol::SealedDevice> {
        self.weak.iter().map(Told::protocol).collect()
    }
    pub fn skipped_devices(&self) -> Vec<onedesk_protocol::SealedDevice> {
        self.skipped.iter().map(Told::protocol).collect()
    }
    /// The two lists as a sending's result carries them (absent when empty).
    pub fn notes_into(&self, out: &mut serde_json::Value) {
        if !self.weak.is_empty() {
            out["weak"] = serde_json::to_value(&self.weak).unwrap_or_default();
        }
        if !self.skipped.is_empty() {
            out["skipped"] = serde_json::to_value(&self.skipped).unwrap_or_default();
        }
    }
}

/// The live devices of `p` (not revoked), each with its receiving keys of suites known here: its certificate's, and
/// for a suite the certificate does not list (any more) the one pinned for it (D864: a lock seen is never lost).
/// D920: a device that opens nothing (`receives: false`, a browser of the web version) is not one of them: nothing is
/// sealed to it, it gets no book key, and it is neither `weak` nor `skipped` nor waited for when rekeying.
pub fn devices_of(p: &Person, pins: &Pins) -> Vec<Device> {
    let mut out: Vec<Device> = p
        .devices
        .values()
        .filter(|(d, _)| p.revoked_at("device", &d.device).is_none() && d.receives())
        .map(|(c, _)| {
            let mut keys = c.receiving_keys();
            if let Some(pinned) = pins.get(&compact(&c.device)) {
                for (suite, key) in pinned {
                    if let Some(s) = SUITES.iter().find(|s| **s == suite.as_str()) {
                        if !keys.iter().any(|(x, _)| x == s) && envelope::is_box_key_known(key) {
                            keys.push((s, key.clone()));
                        }
                    }
                }
            }
            keys.sort_by_key(|(s, _)| envelope::suite_rank(s));
            Device { device: c.device.clone(), root: c.root.clone(), device_name: c.name.clone(), person_name: p.name.clone(), keys }
        })
        .collect();
    out.sort_by(|a, b| a.device.cmp(&b.device));
    out
}

/// D864: the pins after seeing `p`'s card: every device's receiving keys of later suites known here are remembered.
/// `newest`: the card is the newest one of this person seen (by serial): its key of a suite replaces the one
/// remembered (the device changed it, D874); an older card's only adds. Whether anything changed.
pub fn pin(pins: &mut Pins, p: &Person, newest: bool) -> bool {
    let mut changed = false;
    for (c, _) in p.devices.values() {
        for (suite, key) in c.receiving_keys() {
            if suite == SUITE {
                continue;
            }
            let slot = pins.entry(compact(&c.device)).or_default();
            if slot.get(suite) != Some(&key) && (newest || !slot.contains_key(suite)) {
                slot.insert(suite.to_string(), key);
                changed = true;
            }
        }
    }
    changed
}

/// Whether the table in force lets `suite` seal at `at` (D863: in use only; a suite it does not name, as in use).
fn seals(t: &Table, suite: &str, at: i64) -> bool {
    t.status_at(suite, at).is_none_or(|s| s == Status::InUse)
}

/// D862: the lock for one device, if any.
pub fn pick_one(d: &Device, t: &Table, at: i64) -> Option<Target> {
    d.keys.iter().rev().find(|(s, _)| seals(t, s, at)).map(|(s, k)| Target { device: d.device.clone(), root: d.root.clone(), suite: s, key: k.clone() })
}

/// The locks for `groups` (each a person's name and devices). D867: a person none of whose devices can be sealed to
/// (all skipped) is the error, with their name (`noModernDevice`).
pub fn pick(groups: &[(String, Vec<Device>)], t: &Table, at: i64) -> Result<Picked, String> {
    let mut out = Picked::default();
    let mut seen = std::collections::HashSet::new();
    for (name, devices) in groups {
        let mut any = false;
        for d in devices {
            if !seen.insert(compact(&d.device)) {
                any = true;
                continue;
            }
            match pick_one(d, t, at) {
                Some(target) => {
                    if target.suite == SUITE {
                        out.weak.push(Told::of(d));
                    }
                    out.to.push(target);
                    any = true;
                }
                None => out.skipped.push(Told::of(d)),
            }
        }
        if !any && !devices.is_empty() {
            return Err(name.clone());
        }
    }
    Ok(out)
}

fn recipients(to: &[Target]) -> Vec<Recipient<'_>> {
    to.iter().map(|t| Recipient { device: &t.device, root: &t.root, suite: t.suite, box_key: &t.key }).collect()
}

/// `plaintext` sealed to every device picked.
pub fn seal(to: &[Target], plaintext: &[u8]) -> Result<Vec<u8>, FormatError> {
    envelope::seal(&recipients(to), plaintext)
}

/// A sync or shared box's key file of `key` for one device picked.
pub fn key_file(sealer: &dyn Sealer, unit: &str, key: &UnitKey, to: &Target) -> Result<Vec<u8>, FormatError> {
    boxfile::key_file(sealer, unit, key, &recipients(std::slice::from_ref(to))[0])
}

/// The error when someone has no device that can be sealed to (8-0 §8.3): their name.
pub fn no_modern(name: &str) -> onedesk_protocol::ProtocolError {
    crate::util::err_p(onedesk_protocol::ErrorCode::Invalid, &[("reason", "noModernDevice"), ("name", name)])
}

impl Inner {
    /// 8-0 §7.2 item 2: on the device holding the root, each later suite the table has in use gets this device's
    /// receiving key, listed in its certificate (vouched for by every root key). At opening, when the table changes,
    /// and each sync round; other devices ask through the box (D806's path). Whether the certificate changed.
    pub(crate) fn follow_box_here(&self) -> bool {
        let Some(s) = self.person_store() else { return false };
        if !s.custodian() {
            return false;
        }
        let Ok(_l) = crate::person_rpc::lock(&s) else { return false };
        match s.follow_box() {
            Ok(Some(_)) => {
                if let Ok(a) = self.app_identity() {
                    self.emit_identity_changed(&a);
                }
                true
            }
            Ok(None) => false,
            Err(e) => {
                eprintln!("onedesk: the new lock could not be added to this device: {e:?}");
                false
            }
        }
    }

    /// D864: the receiving keys pinned for the devices of the contact with root `root` (`boxSuites` in its body).
    pub(crate) fn box_pins(&self, root: &str) -> Pins {
        let Ok(Some(id)) = self.read(|c| crate::identity::contact_with(c, root)) else { return Pins::new() };
        let Ok(Some(row)) = self.read(|c| crate::store::get(c, &id)) else { return Pins::new() };
        pins_of(&row)
    }

    /// The live devices of `p` with their receiving keys (and those pinned for a contact).
    pub(crate) fn lock_devices(&self, p: &Person) -> Vec<Device> {
        let mine = self.person().is_some_and(|m| onedesk_formats::identity::same(&m.root, &p.root));
        devices_of(p, &if mine { Pins::new() } else { self.box_pins(&p.root) })
    }

    /// This person's live devices (the owner's of the workspace).
    pub(crate) fn own_lock_devices(&self) -> Vec<Device> {
        self.person().map(|p| self.lock_devices(&p)).unwrap_or_default()
    }

    /// The locks for whole groups of devices, by the table in force now.
    pub(crate) fn pick_groups(&self, groups: &[(String, Vec<Device>)]) -> crate::util::KResult<Picked> {
        pick(groups, &self.algorithms(), crate::util::now_ms()).map_err(|n| no_modern(&n))
    }

    /// The lock for one device (a key file, a hand-over, a pairing answer): `noModernDevice` when it has none in use.
    pub(crate) fn pick_device(&self, d: &Device) -> crate::util::KResult<Target> {
        pick_one(d, &self.algorithms(), crate::util::now_ms()).ok_or_else(|| no_modern(&d.device_name))
    }
}

/// D864: the pins kept in a contact's body.
pub fn pins_of(row: &crate::store::Row) -> Pins {
    row.body.get("boxSuites").and_then(|v| serde_json::from_value(v.clone()).ok()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use onedesk_formats::algorithms::{builtin, Entry, Kind};
    use onedesk_formats::envelope::XWING;

    fn dev(id: &str, person: &str, new: bool) -> Device {
        let mut keys = vec![(SUITE, "11".repeat(32))];
        if new {
            keys.push((XWING, envelope::box_public_of(XWING, &[id.len() as u8; 32]).unwrap()));
        }
        Device { device: id.into(), root: person.into(), device_name: format!("{id} name"), person_name: person.into(), keys }
    }

    fn first_only_verified() -> Table {
        let mut t = builtin();
        t.items.retain(|e| e.name != SUITE);
        t.items.push(Entry { name: SUITE.into(), kind: Kind::Box, status: Status::VerifyOnly, since: 0 });
        t
    }

    #[test]
    fn the_newest_lock_each_device_has_and_who_is_weak_or_skipped() {
        let groups = vec![("乙".to_string(), vec![dev("B1", "乙", true)]), ("丙".to_string(), vec![dev("C1", "丙", true), dev("C22", "丙", false)])];
        let p = pick(&groups, &builtin(), 1).unwrap();
        assert_eq!(p.to.iter().map(|t| (t.device.as_str(), t.suite)).collect::<Vec<_>>(), vec![("B1", XWING), ("C1", XWING), ("C22", SUITE)]);
        assert_eq!(p.weak.iter().map(|n| n.device.as_str()).collect::<Vec<_>>(), vec!["C22"]);
        assert!(p.skipped.is_empty());
        // The first generation only verified: the old device gets nothing; someone with only old ones is the error.
        let p = pick(&groups, &first_only_verified(), 1).unwrap();
        assert_eq!(p.to.len(), 2);
        assert_eq!(p.skipped.iter().map(|n| n.device_name.as_str()).collect::<Vec<_>>(), vec!["C22 name"]);
        let only_old = vec![("丁".to_string(), vec![dev("D1", "丁", false)])];
        assert_eq!(pick(&only_old, &first_only_verified(), 1).unwrap_err(), "丁");
        assert_eq!(pick(&only_old, &builtin(), 1).unwrap().weak.len(), 1);
    }

    #[test]
    fn a_lock_seen_is_kept_when_a_card_comes_without_it() {
        let mut pins = Pins::new();
        let k = envelope::box_public_of(XWING, &[9; 32]).unwrap();
        pins.entry("b1".into()).or_default().insert(XWING.into(), k.clone());
        let mut d = dev("B1", "乙", false);
        // What devices_of does for a certificate without boxKeys.
        if let Some(p) = pins.get(&compact(&d.device)) {
            for (s, key) in p {
                if s == XWING {
                    d.keys.push((XWING, key.clone()));
                }
            }
        }
        let t = pick_one(&d, &builtin(), 1).unwrap();
        assert_eq!((t.suite, t.key), (XWING, k));
    }
}
