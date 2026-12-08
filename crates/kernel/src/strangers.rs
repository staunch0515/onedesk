//! Stage 6.5 §8.2–§8.3 (D699, D700): letters from strangers, and people blocked.
//!
//! - A stranger is someone not in the contacts. A letter one put into this person's mailbox slot is not taken: its
//!   outside (who, the subject, how many tasks) is read and the file kept here as it came (`letters_pending`), until
//!   the user takes it, declines it or blocks the sender. With `letters.strangers` = `refuse` it is not kept at all.
//!   Either way it is written into `took`, so it leaves the mailbox. Replies, proposals, letters a plugin handed over
//!   from a subscription and files the user opened themselves are never held so.
//! - A contact marked `blocked`: nothing of theirs is taken (`blocked`), whichever way it came.

use rusqlite::types::Value as Sql;
use rusqlite::OptionalExtension;
use serde_json::{json, Value};

use crate::kernel::Inner;
use crate::manifest::Plugin;
use crate::packages::user_acting;
use crate::pipeline::{Actor, Changes, Command};
use crate::sandbox::CallInfo;
use crate::store;
use crate::util::*;

/// The workspace setting: what is done with a stranger's letter (`ask`, the default, or `refuse`).
pub const CONFIG_STRANGERS: &str = "letters.strangers";
/// How long a stranger's letter waits (§8.2): 30 days.
pub const PENDING_KEEP_MS: i64 = 30 * 24 * 3600 * 1000;

/// A stranger's letter, as `letter_bytes` saw its outside.
#[derive(Debug, Clone)]
pub struct Stranger {
    pub fingerprint: String,
    pub key: String,
    pub name: String,
    pub subject: String,
    pub tasks: usize,
}

impl Stranger {
    pub fn json(&self) -> Value {
        json!({ "stranger": { "fingerprint": self.fingerprint, "key": self.key, "name": self.name, "subject": self.subject, "tasks": self.tasks } })
    }

    pub fn from_json(v: &Value) -> Option<Stranger> {
        let s = v.get("stranger")?;
        let t = |k: &str| s.get(k).and_then(Value::as_str).unwrap_or_default().to_string();
        Some(Stranger { fingerprint: t("fingerprint"), key: t("key"), name: t("name"), subject: t("subject"), tasks: s.get("tasks").and_then(Value::as_u64).unwrap_or(0) as usize })
    }
}

/// The person a card file (format 2) is of, when it checks out and is theirs.
fn card_person(text: &str) -> Option<onedesk_formats::card2::Person> {
    match onedesk_formats::card2::read_any(text.as_bytes()).ok()? {
        onedesk_formats::card2::AnyCard::V2(p) => Some(p),
        _ => None,
    }
}

/// A waiting letter's row: mailbox, sender's root, key and name, their card (if the mailbox had one), the bytes.
type PendingRow = (String, String, String, String, Option<String>, Vec<u8>);

impl Inner {
    /// The contact of a fingerprint, if there is one.
    pub(crate) fn contact_of(&self, fp: &str) -> Option<store::Row> {
        let id = self
            .read(|c| {
                c.query_row(
                    "SELECT id FROM resources WHERE kind = ?1 AND deleted_at IS NULL AND json_extract(body, '$.fingerprint') = ?2",
                    rusqlite::params![store::KIND_CONTACT, onedesk_formats::identity::canonical(fp)],
                    |r| r.get::<_, String>(0),
                )
                .optional()
            })
            .ok()
            .flatten()?;
        self.read(|c| store::get(c, &id)).ok().flatten()
    }

    /// Whether the person of `fp` is blocked here (D700).
    pub(crate) fn is_blocked(&self, fp: &str) -> bool {
        self.contact_of(fp).is_some_and(|r| r.body.get("blocked").and_then(Value::as_bool) == Some(true))
    }

    /// Whether the person of `fp` is a stranger: neither this person nor in the contacts.
    pub(crate) fn is_stranger(&self, fp: &str) -> bool {
        !crate::identity::among(&self.my_roots(), fp) && self.contact_of(fp).is_none()
    }

    /// Whether strangers' letters are refused rather than held.
    pub(crate) fn strangers_refused(&self) -> bool {
        self.config_param(CONFIG_STRANGERS).ok().flatten().is_some_and(|(_, v)| v == "refuse")
    }

    /// A stranger's letter from `mailbox`, kept to wait for the user (the file as it came; `card` their card file in the
    /// mailbox, when there is one).
    pub(crate) async fn pending_keep(&self, mailbox: &str, s: &Stranger, card: Option<String>, bytes: Vec<u8>) -> KResult<String> {
        let id = new_id();
        self.sync_local(vec![(
            "INSERT INTO letters_pending (id, mailbox, from_root, from_key, from_name, card, subject, tasks, at, bytes) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)".into(),
            vec![
                Sql::Text(id.clone()),
                Sql::Text(mailbox.into()),
                Sql::Text(s.fingerprint.clone()),
                Sql::Text(s.key.clone()),
                Sql::Text(s.name.clone()),
                card.map(Sql::Text).unwrap_or(Sql::Null),
                Sql::Text(s.subject.clone()),
                Sql::Integer(s.tasks as i64),
                Sql::Integer(now_ms()),
                Sql::Blob(bytes),
            ],
        )])
        .await?;
        Ok(id)
    }

    /// Strangers' letters older than 30 days, and those of people since blocked, forgotten.
    pub(crate) async fn pending_tidy(&self) -> KResult<()> {
        let rows: Vec<(String, String, i64)> = self.read(|c| c.prepare("SELECT id, from_root, at FROM letters_pending")?.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect())?;
        let old = now_ms() - PENDING_KEEP_MS;
        let gone: Vec<(String, Vec<Sql>)> = rows
            .into_iter()
            .filter(|(_, fp, at)| *at < old || self.is_blocked(fp))
            .map(|(id, _, _)| ("DELETE FROM letters_pending WHERE id = ?1".to_string(), vec![Sql::Text(id)]))
            .collect();
        if !gone.is_empty() {
            self.sync_local(gone).await?;
        }
        Ok(())
    }

    /// `letters.pending()`: the strangers' letters waiting, newest first.
    pub(crate) fn pending_list(&self) -> KResult<Value> {
        type Row = (String, String, String, String, Option<String>, String, i64, i64);
        let rows: Vec<Row> = self.read(|c| {
            c.prepare("SELECT id, mailbox, from_root, from_name, card, subject, tasks, at FROM letters_pending ORDER BY at DESC")?
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?, r.get(7)?)))?
                .collect()
        })?;
        Ok(Value::Array(
            rows.into_iter()
                .map(|(id, mailbox, fp, name, card, subject, tasks, at)| {
                    let card = card.as_deref().and_then(card_person);
                    let org = card.as_ref().map(|c| c.org.clone()).filter(|o| !o.is_empty());
                    let name = card.as_ref().map(|c| c.name.clone()).filter(|n| !n.is_empty()).unwrap_or(name);
                    json!({ "id": id, "mailbox": mailbox, "from": { "name": name, "fingerprint": fp, "org": org, "code": onedesk_formats::identity::check_code(&fp) }, "subject": subject, "tasks": tasks, "at": at })
                })
                .collect(),
        ))
    }

    fn pending_row(&self, id: &str) -> KResult<PendingRow> {
        self.read(|c| {
            c.query_row("SELECT mailbox, from_root, from_key, from_name, card, bytes FROM letters_pending WHERE id = ?1", [id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?)))
                .optional()
        })?
        .ok_or_else(|| not_found("pending"))
    }

    /// The sender of a waiting letter into the contacts (not checked): their card when the mailbox had one, else
    /// their key and name as the letter says.
    async fn pending_contact(&self, key: &str, name: &str, card: Option<&str>) -> KResult<String> {
        if let Some(p) = card.and_then(card_person) {
            if let Ok(r) = self.contact_person(&p, "post", None).await {
                return Ok(r.id);
            }
        }
        Ok(self.contact_put(key, name, "", "letter", None, None, None).await?.id)
    }

    /// `letters.accept(id)`: the waiting letter taken as any other (its sender now in the contacts, not checked).
    pub(crate) async fn pending_accept(&self, id: &str) -> KResult<Value> {
        let (mailbox, from, key, name, card, bytes) = self.pending_row(id)?;
        self.pending_contact(&key, &name, card.as_deref()).await?;
        let parent = self.read(|c| store::get(c, &mailbox))?.and_then(|r| r.body.get("inbox").and_then(Value::as_str).map(String::from)).filter(|s| !s.is_empty());
        let out = Box::pin(self.letter_from_bytes(bytes, parent, Some(&onedesk_formats::identity::compact(&from)), Some(&mailbox))).await;
        let v = out?;
        self.sync_local(vec![("DELETE FROM letters_pending WHERE id = ?1".into(), vec![Sql::Text(id.into())])]).await?;
        Ok(v)
    }

    /// `letters.decline(id)`: the waiting letter forgotten (another from the same person waits again).
    pub(crate) async fn pending_decline(&self, id: &str) -> KResult<()> {
        self.pending_row(id)?;
        self.sync_local(vec![("DELETE FROM letters_pending WHERE id = ?1".into(), vec![Sql::Text(id.into())])]).await
    }

    /// Blocks (`on`) or unblocks the person of `fp`: their contact marked; a stranger waiting is made a contact first.
    pub(crate) async fn block(&self, fp: &str, on: bool) -> KResult<()> {
        let row = match self.contact_of(fp) {
            Some(r) => r,
            None if !on => return Ok(()),
            None => {
                let waiting: Option<(String, String, Option<String>)> = self.read(|c| {
                    c.query_row("SELECT from_key, from_name, card FROM letters_pending WHERE from_root = ?1 LIMIT 1", [onedesk_formats::identity::canonical(fp)], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
                        .optional()
                })?;
                let (key, name, card) = waiting.ok_or_else(|| not_found("contact"))?;
                let id = self.pending_contact(&key, &name, card.as_deref()).await?;
                self.read(|c| store::get(c, &id))?.ok_or_else(|| not_found("contact"))?
            }
        };
        let changes = Changes { body: [("blocked".to_string(), if on { json!(true) } else { Value::Null })].into_iter().collect(), ..Default::default() };
        self.execute(Actor::User, Command::Update { id: row.id, changes, basis: None, overwrite: vec![] }).await?;
        if on {
            self.pending_tidy().await?;
        }
        Ok(())
    }

    /// `host.letters.pending/accept/decline/block` (§8.4): the inbox's buttons. Reading is any call's; the rest only in
    /// an action the user took on a page.
    pub(crate) async fn host_letters_strangers(&self, plugin: &'static Plugin, info: &CallInfo, op: &str, args: &Value) -> KResult<Value> {
        if !plugin.manifest.requires.letters.file && !plugin.manifest.requires.letters.receive {
            return Err(denied("notRequested"));
        }
        if op == "pending" {
            return self.pending_list();
        }
        if !user_acting(info) {
            return Err(denied("notInteractive"));
        }
        let s = |i: usize, what: &str| args.get(i).and_then(Value::as_str).filter(|s| !s.is_empty()).map(String::from).ok_or_else(|| invalid_params(what));
        match op {
            "accept" => Box::pin(self.pending_accept(&s(0, "id")?)).await,
            "decline" => self.pending_decline(&s(0, "id")?).await.map(|_| Value::Null),
            "block" => {
                let on = args.get(1).and_then(Value::as_bool).unwrap_or(true);
                self.block(&s(0, "fingerprint")?, on).await.map(|_| Value::Null)
            }
            _ => Err(err_p(onedesk_protocol::ErrorCode::UnknownMethod, &[("method", &format!("letters.{op}"))])),
        }
    }
}
