//! 7-5 §8 (D660): the algorithm status table in force on this computer. Kept in the identity folder beside the person
//! (not in a workspace: no migration), one per computer: the official table taken from the release place, one waiting for
//! the user to accept because it loosens something, and the user's own tightening. In force: the strictest of those and
//! the table that comes with the program, item by item.

use onedesk_formats::algorithms::{self as alg, Entry, Status, Table};
use onedesk_formats::Signing;
use onedesk_protocol::{AlgorithmLogLine, AlgorithmRow, AlgorithmsView};
use serde::{Deserialize, Serialize};

use crate::kernel::Inner;
use crate::person::Store;
use crate::util::*;

/// The file in the identity folder.
pub const STATE_FILE: &str = "algorithms.json";

/// A line of what changed by itself (shown on the "signature methods" page).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LogLine {
    pub at: i64,
    pub name: String,
    pub status: Status,
    pub since: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AlgState {
    /// The release place's table taken here (its stricter parts at once, the rest once accepted).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub official: Option<Table>,
    /// A newer official table that loosens something: waits for the user (7-5 §8.3).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pending: Option<Table>,
    /// The user's own tightening (7-5 §8.5): only ever stricter than the rest.
    #[serde(default)]
    pub mine: Table,
    #[serde(default)]
    pub log: Vec<LogLine>,
}

/// Lines kept in the log.
const MAX_LOG: usize = 100;

/// What offering a table did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Offered {
    /// Older than the one taken, or the same: nothing.
    Stale,
    /// Taken.
    Taken,
    /// Its stricter parts taken; the rest waits for the user (the locks it loosens).
    Waiting(Vec<String>),
}

impl AlgState {
    /// The table in force.
    pub fn in_force(&self) -> Table {
        let b = alg::builtin();
        let mut all = vec![&b];
        if let Some(o) = &self.official {
            all.push(o);
        }
        all.push(&self.mine);
        alg::strictest(&all)
    }

    /// Writes in the log each lock the table in force now holds otherwise than `before` (a new one included).
    fn record(&mut self, before: &Table, at: i64) {
        let now = self.in_force();
        for e in &now.items {
            if before.get(&e.name) != Some(e) {
                self.log.push(LogLine { at, name: e.name.clone(), status: e.status, since: e.since });
            }
        }
        let n = self.log.len();
        if n > MAX_LOG {
            self.log.drain(..n - MAX_LOG);
        }
    }

    /// An official table offered (its signature already checked): stricter than the one taken, it is taken; looser in
    /// anything, its stricter parts are taken at once and the whole waits for the user (7-5 §8.3).
    pub fn offer(&mut self, t: Table, at: i64) -> Offered {
        let issued = self.pending.as_ref().map(|p| p.issued).max(self.official.as_ref().map(|o| o.issued));
        if issued.is_some_and(|i| t.issued <= i) {
            return Offered::Stale;
        }
        let before = self.in_force();
        let base = self.official.clone().unwrap_or_else(alg::builtin);
        let loosened = alg::looser(&t, &base);
        let out = if loosened.is_empty() {
            self.official = Some(t);
            self.pending = None;
            Offered::Taken
        } else {
            let mut stricter = alg::strictest(&[&base, &t]);
            stricter.issued = base.issued;
            self.official = Some(stricter);
            self.pending = Some(t);
            Offered::Waiting(loosened)
        };
        self.record(&before, at);
        out
    }

    /// The locks the waiting table loosens.
    pub fn loosened(&self) -> Vec<String> {
        let Some(p) = &self.pending else { return vec![] };
        alg::looser(p, self.official.as_ref().unwrap_or(&alg::builtin()))
    }

    /// The user accepts the waiting table (7-5 §8.3).
    pub fn accept(&mut self, at: i64) -> bool {
        let Some(p) = self.pending.take() else { return false };
        let before = self.in_force();
        self.official = Some(p);
        self.record(&before, at);
        true
    }

    /// D807 (7-5 §8.4, item 2): the user's own tightening made on another of their computers: the stricter of the two,
    /// lock by lock. `false`: nothing changed.
    pub fn take_own(&mut self, other: &Table, at: i64) -> bool {
        let mut m = alg::strictest(&[&self.mine, other]);
        m.issued = self.mine.issued;
        if m == self.mine {
            return false;
        }
        let before = self.in_force();
        self.mine = m;
        self.record(&before, at);
        true
    }

    /// The user stops a lock early (7-5 §8.5): only ever stricter than the table in force. `false`: not stricter.
    pub fn tighten(&mut self, name: &str, status: Status, since: i64) -> bool {
        let now = self.in_force();
        let Some(cur) = now.get(name) else { return false };
        let e = Entry { name: name.to_string(), kind: cur.kind, status, since };
        if alg::looser(&Table { issued: 0, items: vec![e.clone()] }, &Table { issued: 0, items: vec![cur.clone()] }).is_empty() && &e != cur {
            match self.mine.items.iter_mut().find(|m| m.name == name) {
                Some(m) => *m = e,
                None => self.mine.items.push(e),
            }
            true
        } else {
            false
        }
    }
}

/// 7-5 §4.2 (D656): the drill algorithms (`test-dup`, `test-sha256`) known in this whole process. Only in a build with
/// the non-default `drill` feature; the worker turns it on with `ONEDESK_TEST_HOOKS=1` and `ONEDESK_DRILL_ALGS=test-dup`.
#[cfg(feature = "drill")]
pub fn enable_drill() {
    onedesk_formats::keys::drill::enable();
}

fn word<T: Serialize>(v: T) -> String {
    serde_json::to_value(v).ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default()
}

impl Inner {
    /// The table in force on this computer (the program's own without an identity folder).
    pub(crate) fn algorithms(&self) -> Table {
        self.person_store().map(|s| s.alg_state().in_force()).unwrap_or_else(alg::builtin)
    }

    pub(crate) fn algorithms_view(&self, store: &Store) -> AlgorithmsView {
        let s = store.alg_state();
        let t = s.in_force();
        let items = t.items.iter().map(|e| AlgorithmRow { name: e.name.clone(), kind: word(e.kind), status: word(e.status), since: e.since, mine: s.mine.get(&e.name) == Some(e) }).collect();
        let log = s.log.iter().map(|l| AlgorithmLogLine { at: l.at, name: l.name.clone(), status: word(l.status), since: l.since }).collect();
        let mut root_keys = vec!["ed25519".to_string()];
        if let Some(p) = store.me() {
            root_keys.extend(p.root_keys.iter().map(|k| onedesk_formats::keys::alg_of(&k.key).to_string()));
        }
        // 8-0 §8.4: each of this person's computers and the lock it gets things in.
        let newest = t.in_use(alg::Kind::Box, now_ms()).into_iter().filter_map(onedesk_formats::envelope::suite_rank).max();
        let devices = store
            .me()
            .map(|p| {
                crate::locks::devices_of(&p, &Default::default())
                    .iter()
                    .map(|d| {
                        let suite = crate::locks::pick_one(d, &t, now_ms()).map(|x| x.suite.to_string());
                        let modern = suite.as_deref().and_then(onedesk_formats::envelope::suite_rank) == newest && newest.is_some();
                        onedesk_protocol::DeviceLock { device: d.device.clone(), name: d.device_name.clone(), suite, modern }
                    })
                    .collect()
            })
            .unwrap_or_default();
        AlgorithmsView { items, loosened: s.loosened(), log, root_keys, devices }
    }

    /// A table changed here: the page and everyone watching the identity are told.
    pub(crate) async fn algorithms_changed(&self, store: &Store) -> KResult<serde_json::Value> {
        // 7-5 §9.1 first step: a later lock in use gets its root key and this device's key (on the custodian).
        let t = store.alg_state().in_force();
        let in_use = t.in_use(alg::Kind::Sign, now_ms());
        store.follow_table(&in_use).map_err(crate::identity::id_error)?;
        // D805: each organisation whose root is here gets it too, and its memberships are issued again with `also`; a
        // line in the activity says so.
        let orgs = store.org_follow_table(&in_use).map_err(crate::identity::id_error)?;
        for o in orgs {
            let summary = serde_json::json!({ "org": o.fingerprint, "algs": o.algs, "members": o.members });
            let _ = self.execute(crate::pipeline::Actor::Core, crate::pipeline::Command::Audit { op: "identity.orgLaterKey".into(), object: o.name, summary }).await;
        }
        // 8-0 §7.2 item 2: and its receiving key of a later suite now in use.
        if store.custodian() {
            if let Err(e) = store.follow_box() {
                eprintln!("onedesk: the new lock could not be added to this device: {e:?}");
            }
        }
        if let Ok(a) = self.app_identity() {
            self.emit_identity_changed(&a);
        }
        serde_json::to_value(self.algorithms_view(store)).map_err(internal)
    }

    /// 7-5 §8.2: an `algorithms.json` offered (by hand, or by a plugin that brought it from a release place). Only the
    /// official publisher's counts; its stricter parts are taken at once, a loosening waits for the user. The caller holds
    /// the identity folder's lock.
    pub(crate) fn algorithms_offer(&self, store: &Store, bytes: &[u8]) -> KResult<Offered> {
        let official = self.cfg.official.clone().ok_or_else(|| invalid("notOfficial"))?;
        let read = alg::read(bytes, &|r: &str| self.known_person(r)).map_err(format_error)?;
        match self.recheck(&read.signing) {
            Signing::Valid { fingerprint, .. } if onedesk_formats::identity::same(&fingerprint, &official) => {}
            Signing::Invalid { why } => return Err(format_error(why.into())),
            _ => return Err(invalid("notOfficial")),
        }
        let mut s = store.alg_state();
        let out = s.offer(read.table, now_ms());
        if out != Offered::Stale {
            store.save_alg_state(&s).map_err(crate::identity::id_error)?;
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use onedesk_formats::algorithms::Kind;

    fn e(name: &str, status: Status, since: i64) -> Entry {
        Entry { name: name.into(), kind: Kind::Sign, status, since }
    }

    #[test]
    fn stricter_tables_are_taken_looser_ones_wait() {
        let mut s = AlgState::default();
        assert_eq!(s.in_force().get("ed25519").unwrap().status, Status::InUse);
        let t1 = Table { issued: 1, items: vec![e("ed25519", Status::VerifyOnly, 10), e("test-dup", Status::InUse, 5)] };
        assert_eq!(s.offer(t1.clone(), 100), Offered::Taken);
        assert_eq!(s.in_force().get("ed25519").unwrap().status, Status::VerifyOnly);
        assert_eq!(s.log.len(), 2, "ed25519 only verified, test-dup in use: {:?}", s.log);
        assert_eq!(s.offer(t1, 101), Offered::Stale);
        // Back in use, and test-dup retired: test-dup's retirement now, ed25519's loosening waits.
        let t2 = Table { issued: 2, items: vec![e("ed25519", Status::InUse, 0), e("test-dup", Status::Retired, 50)] };
        assert_eq!(s.offer(t2, 102), Offered::Waiting(vec!["ed25519".into()]));
        let f = s.in_force();
        assert_eq!((f.get("ed25519").unwrap().status, f.get("test-dup").unwrap().status), (Status::VerifyOnly, Status::Retired));
        assert_eq!(s.loosened(), vec!["ed25519".to_string()]);
        assert!(s.accept(103));
        assert_eq!(s.in_force().get("ed25519").unwrap().status, Status::InUse);
        assert!(s.pending.is_none() && s.loosened().is_empty());
    }

    #[test]
    fn the_user_only_tightens() {
        let mut s = AlgState::default();
        assert!(s.tighten("sha256", Status::Retired, 500));
        assert_eq!(s.in_force().retired_from("sha256"), Some(500));
        assert!(!s.tighten("sha256", Status::VerifyOnly, 0), "looser");
        assert!(!s.tighten("sha256", Status::Retired, 600), "later");
        assert!(s.tighten("sha256", Status::Retired, 400));
        assert!(!s.tighten("nothing", Status::Retired, 1));
        // An official table cannot undo it.
        s.offer(Table { issued: 1, items: vec![e("sha256", Status::InUse, 0)] }, 1);
        assert_eq!(s.in_force().retired_from("sha256"), Some(400));
    }
}
