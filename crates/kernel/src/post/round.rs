//! Stage 6 §6.3–§6.5: one round with a mailbox, and rounds by themselves.
//!
//! A round: put this person's card (when it changed); write the letters waiting here; remove the ones the recipient
//! took and tell about ones not taken for a week; on the device that takes the letters, take what is in this
//! person's slot, say which were taken, and merge the cards of people already in the contacts.

use std::collections::{BTreeSet, HashMap};
use std::sync::{Mutex, Weak};
use std::time::Duration;

use onedesk_formats::identity::compact;
use rusqlite::types::Value as Sql;
use serde_json::{json, Value};

use super::*;

/// How often the loop looks.
const TICK: Duration = Duration::from_secs(5);
/// How often a mailbox is looked at when it says nothing.
const DEFAULT_EVERY_S: i64 = 60;

/// One round at a time per kernel, and how each mailbox's last one went.
#[derive(Default)]
pub struct PostState {
    pub busy: tokio::sync::Mutex<()>,
    pub last: Mutex<HashMap<String, Value>>,
    pub looked: Mutex<HashMap<String, i64>>,
}

/// What a round did.
#[derive(Debug, Default, Clone)]
pub struct PostRound {
    pub sent: usize,
    pub removed: usize,
    /// The resources of the letters taken, and the letters the replies answered.
    pub received: Vec<String>,
    pub notices: Vec<Value>,
}

impl PostRound {
    pub fn json(&self) -> Value {
        json!({ "sent": self.sent, "removed": self.removed, "received": self.received, "notices": self.notices })
    }
}

impl Inner {
    /// A letter (sealed bytes) to go to `recipient` (a root) through `mailbox`: kept here until a round writes it.
    ///
    /// Stage 6.5 §9.5 (D702): an anonymous reply (`anonymous`: not before when it goes) is named `anon-<random>`.
    pub(crate) async fn post_queue(&self, mailbox: &str, recipient: &str, recipient_name: &str, letter: &str, bytes: Vec<u8>, anonymous: Option<i64>) -> KResult<String> {
        let me = self.person().ok_or_else(|| invalid("noIdentity"))?;
        let name = if anonymous.is_some() { anon_path(recipient) } else { letter_path(recipient, &me.root) };
        self.sync_local(vec![(
            "INSERT INTO post_sent (mailbox, name, recipient, recipient_name, letter, bytes, at, send_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)".into(),
            vec![
                Sql::Text(mailbox.into()),
                Sql::Text(name.clone()),
                Sql::Text(compact(recipient)),
                Sql::Text(recipient_name.into()),
                Sql::Text(letter.into()),
                Sql::Blob(bytes),
                Sql::Integer(now_ms()),
                anonymous.map(Sql::Integer).unwrap_or(Sql::Null),
            ],
        )])
        .await?;
        Ok(name)
    }

    /// Letters of `mailbox` written here and not yet in the mailbox.
    pub(crate) fn post_unsent(&self, mailbox: &str) -> KResult<usize> {
        self.read(|c| c.query_row("SELECT COUNT(*) FROM post_sent WHERE mailbox = ?1 AND written IS NULL", [mailbox], |r| r.get::<_, i64>(0)))
            .map(|n| n as usize)
    }

    /// Whether this device takes `mailbox`'s letters.
    pub(crate) fn receives(&self, mailbox: &str) -> KResult<bool> {
        let row = self.read(|c| crate::store::get(c, mailbox))?.ok_or_else(|| not_found("resource"))?;
        let on = row.body.get("receiveOn").and_then(Value::as_str).map(compact).unwrap_or_default();
        Ok(!on.is_empty() && Some(on) == self.this_device())
    }

    /// One round with `store`, the mailbox `mailbox` stands for.
    pub(crate) async fn post_round(&self, store: &dyn BoxStore, mailbox: &str) -> KResult<PostRound> {
        let me = self.person().ok_or_else(|| invalid("noIdentity"))?;
        check_info(&store.read(POST_INFO).await?.ok_or_else(|| invalid("notMailbox"))?)?;
        let mut out = PostRound::default();
        self.put_card(store, &me).await?;

        // Out: what waits here.
        type Waiting = (String, Vec<u8>);
        let waiting: Vec<Waiting> = self.read(|c| {
            // Stage 6.5 §9.5: an anonymous reply waits until its time — by the kernel's clock (the system clock; D716:
            // the interface tests move it, so an answer that waits hours can be seen to go).
            c.prepare("SELECT name, bytes FROM post_sent WHERE mailbox = ?1 AND written IS NULL AND (send_at IS NULL OR send_at <= ?2) ORDER BY at")?
                .query_map(rusqlite::params![mailbox, self.cfg.clock.now()], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect()
        })?;
        for (name, bytes) in waiting {
            store.write(&name, bytes).await?;
            self.sync_local(vec![(
                "UPDATE post_sent SET written = ?3, bytes = NULL WHERE mailbox = ?1 AND name = ?2".into(),
                vec![Sql::Text(mailbox.into()), Sql::Text(name), Sql::Integer(now_ms())],
            )])
            .await?;
            out.sent += 1;
        }

        // Taken: removed; not taken for a week: told once.
        type Open = (String, String, String, i64, Option<i64>);
        let open: Vec<Open> = self.read(|c| {
            c.prepare("SELECT name, recipient, recipient_name, at, warned FROM post_sent WHERE mailbox = ?1 AND written IS NOT NULL AND taken IS NULL")?
                .query_map([mailbox], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)))?
                .collect()
        })?;
        let mut tooks: HashMap<String, BTreeSet<String>> = HashMap::new();
        for (name, recipient, recipient_name, at, warned) in open {
            if !tooks.contains_key(&recipient) {
                let t = store.read(&took_path(&recipient)).await?.map(|b| String::from_utf8_lossy(&b).lines().map(|l| l.trim().to_string()).collect()).unwrap_or_default();
                tooks.insert(recipient.clone(), t);
            }
            let last = name.rsplit('/').next().unwrap_or_default();
            if tooks[&recipient].contains(last) {
                store.remove(&name).await?;
                self.sync_local(vec![(
                    "UPDATE post_sent SET taken = ?3 WHERE mailbox = ?1 AND name = ?2".into(),
                    vec![Sql::Text(mailbox.into()), Sql::Text(name), Sql::Integer(now_ms())],
                )])
                .await?;
                out.removed += 1;
            } else if warned.is_none() && now_ms() - at >= NOT_TAKEN_MS {
                out.notices.push(json!({ "code": "notTaken", "name": recipient_name, "at": at }));
                self.sync_local(vec![(
                    "UPDATE post_sent SET warned = ?3 WHERE mailbox = ?1 AND name = ?2".into(),
                    vec![Sql::Text(mailbox.into()), Sql::Text(name), Sql::Integer(now_ms())],
                )])
                .await?;
            }
        }

        if !self.receives(mailbox)? {
            return Ok(out);
        }

        // In: this person's slot.
        let mine = compact(&me.root);
        let names = store.list(&slot(&mine)).await?;
        let seen: HashMap<String, String> = self.read(|c| {
            c.prepare("SELECT name, outcome FROM post_seen WHERE mailbox = ?1")?.query_map([mailbox], |r| Ok((r.get(0)?, r.get(1)?)))?.collect()
        })?;
        let parent = self.read(|c| crate::store::get(c, mailbox))?.and_then(|r| r.body.get("inbox").and_then(Value::as_str).map(String::from)).filter(|s| !s.is_empty());
        let mut taken: BTreeSet<String> = BTreeSet::new();
        for name in &names {
            let Some(from) = sender_of(name, &mine) else { continue };
            // Stage 6.5 §9.5 (D702): an anonymous reply says no sender (`""`: it must be one).
            let from = if from == ANON { String::new() } else { from };
            let last = name.rsplit('/').next().unwrap_or_default().to_string();
            let bytes = match seen.get(name) {
                Some(o) if o == "ok" => {
                    taken.insert(last);
                    continue;
                }
                // A file refused may only have been half there (a cloud drive still bringing it down): looked at again
                // once its length changed. A refusal is kept as `<reason>@<length>`.
                Some(o) => {
                    let Some(b) = store.read(name).await? else { continue };
                    if o.rsplit_once('@').and_then(|(_, n)| n.parse::<usize>().ok()) == Some(b.len()) {
                        continue;
                    }
                    b
                }
                None => {
                    let Some(b) = store.read(name).await? else { continue };
                    b
                }
            };
            let len = bytes.len();
            let file = bytes.clone();
            let outcome = match Box::pin(self.letter_from_bytes(bytes, parent.clone(), Some(&from), Some(mailbox))).await {
                Ok(v) => {
                    if let Some(r) = v.get("resource").and_then(Value::as_str) {
                        out.received.push(r.to_string());
                    }
                    // Stage 6.5 §8.2 (D699): a stranger's letter waits for the user, or is not taken at all; either
                    // way it leaves the mailbox.
                    if let Some(st) = crate::strangers::Stranger::from_json(&v) {
                        if self.strangers_refused() {
                            out.notices.push(json!({ "code": "strangerRefused", "name": st.name, "fingerprint": st.fingerprint }));
                        } else {
                            let card = store.read(&card_path(&st.fingerprint)).await?.and_then(|b| String::from_utf8(b).ok());
                            self.pending_keep(mailbox, &st, card, file).await?;
                            out.notices.push(json!({ "code": "strangerPending", "name": st.name, "fingerprint": st.fingerprint }));
                        }
                    }
                    "ok".to_string()
                }
                Err(e) => {
                    let reason = e.params.get("reason").cloned().unwrap_or_else(|| format!("{:?}", e.code));
                    match reason.as_str() {
                        "alreadyReceived" => "ok".to_string(),
                        // §8.3 (D700): a person blocked: taken away, nothing kept, nothing said.
                        "blocked" => "ok".to_string(),
                        // Somewhere to put it may come later: tried again next round.
                        "noInbox" => {
                            out.notices.push(json!({ "code": "noInbox" }));
                            continue;
                        }
                        // Stage 6.5 §9.3 (D711): a request for a ballot, on a device without the call's key: left for the
                        // one that has it (or this one, once its keychain has it).
                        "waitBallotKey" => continue,
                        _ => {
                            out.notices.push(json!({ "code": "refused", "reason": reason, "file": last }));
                            format!("{reason}@{len}")
                        }
                    }
                }
            };
            self.sync_local(vec![(
                "INSERT OR REPLACE INTO post_seen (mailbox, name, at, outcome) VALUES (?1, ?2, ?3, ?4)".into(),
                vec![Sql::Text(mailbox.into()), Sql::Text(name.clone()), Sql::Integer(now_ms()), Sql::Text(outcome.clone())],
            )])
            .await?;
            if outcome == "ok" {
                taken.insert(last);
            }
        }
        self.pending_tidy().await?;
        // `took`: the names taken that are still there (the sender removes them once it sees them here).
        let text: String = taken.iter().map(|n| format!("{n}\n")).collect();
        let tp = took_path(&mine);
        if store.read(&tp).await?.unwrap_or_default() != text.as_bytes() && !store.write(&tp, text.clone().into_bytes()).await? {
            store.replace(&tp, text.into_bytes()).await?;
        }
        // Forget what the senders removed.
        let present: BTreeSet<&String> = names.iter().collect();
        let gone: Vec<String> = seen.keys().filter(|n| !present.contains(n)).cloned().collect();
        if !gone.is_empty() {
            self.sync_local(gone.into_iter().map(|n| ("DELETE FROM post_seen WHERE mailbox = ?1 AND name = ?2".to_string(), vec![Sql::Text(mailbox.into()), Sql::Text(n)])).collect()).await?;
        }

        // Cards of people already in the contacts: merged (new devices, revocations), without asking.
        for (root, p) in self.post_cards_in(store).await? {
            if self.known_person(&root).is_some() {
                let _ = self.contact_person(&p, "post", None).await;
            }
        }
        Ok(out)
    }

    /// The cards in the mailbox other than this person's: (root fingerprint, person).
    pub(crate) async fn post_cards_in(&self, store: &dyn BoxStore) -> KResult<Vec<(String, onedesk_formats::card2::Person)>> {
        let mine: Vec<String> = self.my_roots().iter().map(|r| compact(r)).collect();
        let mut out = Vec::new();
        for name in store.list("cards/").await? {
            let Some(root) = card_root_of(&name) else { continue };
            if mine.contains(&root) {
                continue;
            }
            let Some(bytes) = store.read(&name).await? else { continue };
            let Ok(onedesk_formats::card2::AnyCard::V2(p)) = onedesk_formats::card2::read_any(&bytes) else { continue };
            // The name says whose it is: a card put into someone else's name is not taken.
            if compact(&p.root) != root {
                continue;
            }
            out.push((p.root.clone(), p));
        }
        Ok(out)
    }

    /// A round with mailbox `mailbox` now (its plugin keeps it); the status told.
    pub(crate) async fn post_now(&self, mailbox: &str) -> KResult<Value> {
        if !self.is_mailbox(mailbox)? {
            return Err(invalid("notMailbox"));
        }
        let _one = self.post_state.busy.lock().await;
        let store = self.plugin_store(mailbox)?;
        let res = self.post_round(&store, mailbox).await;
        self.post_state.looked.lock().unwrap().insert(mailbox.to_string(), now_ms());
        let report = match &res {
            Ok(r) => json!({ "at": now_ms(), "ok": true, "round": r.json() }),
            Err(e) => json!({ "at": now_ms(), "ok": false, "error": { "code": e.code, "params": e.params } }),
        };
        // Notices stay until a round has new ones (a week-old letter is told once).
        {
            let mut last = self.post_state.last.lock().unwrap();
            let keep = last.get(mailbox).and_then(|v| v["round"]["notices"].as_array().cloned()).unwrap_or_default();
            let mut report = report;
            if res.as_ref().is_ok_and(|r| r.notices.is_empty()) && !keep.is_empty() {
                report["round"]["notices"] = Value::Array(keep);
            }
            last.insert(mailbox.to_string(), report);
        }
        self.emit(onedesk_protocol::topic_s6::POST_STATUS, None, None);
        Ok(res?.json())
    }

    /// The mailboxes here: (id, auto, every seconds).
    fn mailboxes(&self) -> KResult<Vec<(String, bool, i64)>> {
        let mut out = Vec::new();
        for (kind, _) in self.mailbox_kinds() {
            for r in self.read(|c| crate::store::of_kind(c, &kind))? {
                let auto = r.body.get("auto").and_then(Value::as_bool).unwrap_or(true);
                let every = r.body.get("every").and_then(Value::as_i64).filter(|s| *s >= 10).unwrap_or(DEFAULT_EVERY_S);
                out.push((r.id, auto, every));
            }
        }
        Ok(out)
    }
}

/// Rounds by themselves: a mailbox with letters waiting here, or whose interval has passed. Held weakly: it ends
/// with the kernel. The first look is right after the workspace opens.
pub(crate) async fn run(me: Weak<Inner>) {
    loop {
        tokio::time::sleep(TICK).await;
        let Some(k) = me.upgrade() else { return };
        if k.person().is_none() {
            continue;
        }
        let Ok(boxes) = k.mailboxes() else { continue };
        for (id, auto, every) in boxes {
            if !auto {
                continue;
            }
            let looked = k.post_state.looked.lock().unwrap().get(&id).copied().unwrap_or(0);
            let since = now_ms() - looked;
            // Letters waiting here go out soon; a mailbox that fails is not tried more than every ten seconds.
            if since >= every * 1000 || (since >= 10_000 && k.post_unsent(&id).unwrap_or(0) > 0) {
                let _ = k.post_now(&id).await;
            }
        }
    }
}
