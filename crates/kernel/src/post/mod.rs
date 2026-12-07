//! Stage 6 §6.3–§6.5 (共-14, 共-14a, D572): mailboxes. A mailbox is a place that keeps files, shared by a few people
//! (a shared folder, a WebDAV address, a git repository), kept by the same plugins and through the same
//! [`BoxStore`] calls as a sync box (`onedesk.store/1`). Each person has a slot; whoever sends writes into the
//! recipient's slot; the recipient takes it and says so; the sender then removes it. Letters in it are sealed (D571):
//! whoever can see the folder sees who wrote to whom, not what.
//!
//! ```text
//! post.json                                   {"format":1,"kind":"onedesk-post"}, in the clear
//! cards/<root>.odid                           each person's own card (only that person replaces it)
//! to/<recipient root>/<sender root>-<random>.odletter   written by the sender, never changed; removed by the sender
//! to/<recipient root>/anon-<random>.odletter            an anonymous reply (stage 6.5 §9.5): the same, unnamed
//! took/<root>                                 the names that person has taken (only that person replaces it)
//! ```
//!
//! Roots are written compact (no spaces, lower case). A name that is not exactly one of these is never touched (a
//! cloud drive's conflict copies, `._` files, files being written). One device of a person takes the letters (the
//! mailbox's `receiveOn`); every device can send.

pub mod round;
pub mod rpc;

use onedesk_formats::identity::compact;
use serde_json::Value;

use crate::kernel::Inner;
use crate::sync::BoxStore;
use crate::util::*;

/// `post.json`.
pub const POST_INFO: &str = "post.json";
pub const POST_FORMAT: u64 = 1;
pub const POST_KIND: &str = "onedesk-post";
/// A letter not taken after this long: the sender is told (it stays: a letter waits until it is taken).
pub const NOT_TAKEN_MS: i64 = 7 * 24 * 3600 * 1000;

pub fn card_path(root: &str) -> String {
    format!("cards/{}.odid", compact(root))
}

pub fn took_path(root: &str) -> String {
    format!("took/{}", compact(root))
}

pub fn slot(root: &str) -> String {
    format!("to/{}/", compact(root))
}

/// A new letter's name in `to`'s slot, from `from`.
pub fn letter_path(to: &str, from: &str) -> String {
    format!("{}{}-{}.odletter", slot(to), compact(from), new_id())
}

/// Stage 6.5 §9.5 (D702): an anonymous reply's name in `to`'s slot: `anon-<random>`, nothing of who wrote it.
pub const ANON: &str = "anon";

pub fn anon_path(to: &str) -> String {
    format!("{}{ANON}-{}.odletter", slot(to), new_id())
}

fn plain(s: &str) -> bool {
    !s.is_empty() && s.len() <= 128 && s.bytes().all(|b| b.is_ascii_digit() || b.is_ascii_lowercase())
}

/// The sender (compact root) of a letter's name in `me`'s slot, when the name is exactly one OneDesk writes.
pub fn sender_of(name: &str, me: &str) -> Option<String> {
    let rest = name.strip_prefix(&slot(me))?.strip_suffix(".odletter")?;
    let (from, random) = rest.split_once('-')?;
    (plain(from) && plain(random)).then(|| from.to_string())
}

/// The root of a card's name, when it is exactly one OneDesk writes.
pub fn card_root_of(name: &str) -> Option<String> {
    let root = name.strip_prefix("cards/")?.strip_suffix(".odid")?;
    plain(root).then(|| root.to_string())
}

/// `post.json` as written.
pub fn post_info() -> Vec<u8> {
    serde_json::to_vec(&serde_json::json!({ "format": POST_FORMAT, "kind": POST_KIND })).unwrap_or_default()
}

/// Whether `post.json` says a mailbox this version reads (`Err`: newer, or not a mailbox).
pub fn check_info(bytes: &[u8]) -> KResult<()> {
    let v: Value = serde_json::from_slice(bytes).map_err(|_| invalid("notMailbox"))?;
    if v.get("kind").and_then(Value::as_str) != Some(POST_KIND) {
        return Err(invalid("notMailbox"));
    }
    match v.get("format").and_then(Value::as_u64) {
        Some(POST_FORMAT) => Ok(()),
        Some(f) if f > POST_FORMAT => Err(err_p(onedesk_protocol::ErrorCode::Invalid, &[("reason", "tooNew"), ("what", "mailbox")])),
        _ => Err(invalid("notMailbox")),
    }
}

impl Inner {
    /// This device's id (compact), when it has a person.
    pub(crate) fn this_device(&self) -> Option<String> {
        self.person_store().and_then(|s| s.device_file()).map(|d| compact(&d.device))
    }

    /// The kinds that are mailboxes: the kinds a plugin implementing `onedesk.store/1` anchors besides its sync box
    /// kind (`implements.kinds`). `(full kind, plugin)`.
    pub(crate) fn mailbox_kinds(&self) -> Vec<(String, String)> {
        let iface = crate::sync::plugin_store::INTERFACE;
        let mut out = Vec::new();
        for p in self.implementers(iface) {
            let imp = &p.manifest.implements[iface];
            for k in &imp.kinds {
                if imp.kind.as_deref() != Some(k.as_str()) {
                    out.push((p.full(k), p.id.clone()));
                }
            }
        }
        out
    }

    /// Whether resource `id` is a mailbox (of a mailbox kind, not deleted).
    pub(crate) fn is_mailbox(&self, id: &str) -> KResult<bool> {
        let kinds = self.mailbox_kinds();
        Ok(self.read(|c| crate::store::get(c, id))?.is_some_and(|r| kinds.iter().any(|(k, _)| *k == r.kind)))
    }

    /// Stage 6 §6.3: makes the place a mailbox (`post.json`, when it is empty or one already) and puts this person's
    /// card into it. Which device takes the letters: this one, unless one is said already.
    pub(crate) async fn post_setup(&self, store: &dyn BoxStore, mailbox: &str) -> KResult<()> {
        let me = self.person().ok_or_else(|| invalid("noIdentity"))?;
        match store.read(POST_INFO).await? {
            Some(b) => check_info(&b)?,
            None => {
                // Not a folder that holds something else (a sync box, other files).
                let any = store.list("").await?.into_iter().any(|n| !n.rsplit('/').next().unwrap_or("").starts_with('.'));
                if any {
                    return Err(invalid("notEmpty"));
                }
                store.write(POST_INFO, post_info()).await?;
            }
        }
        self.put_card(store, &me).await?;
        let row = self.read(|c| crate::store::get(c, mailbox))?.ok_or_else(|| not_found("resource"))?;
        let on = row.body.get("receiveOn").and_then(Value::as_str).unwrap_or_default();
        if on.is_empty() {
            let device = self.this_device().ok_or_else(|| invalid("noIdentity"))?;
            self.set_receive_on(mailbox, &device).await?;
        }
        Ok(())
    }

    /// Which device of the person takes the letters of `mailbox`.
    pub(crate) async fn set_receive_on(&self, mailbox: &str, device: &str) -> KResult<()> {
        use crate::pipeline::{Actor, Command};
        let mut body = onedesk_protocol::JsonMap::new();
        body.insert("receiveOn".into(), serde_json::json!(compact(device)));
        let changes = crate::pipeline::Changes { body, ..Default::default() };
        self.execute(Actor::User, Command::Update { id: mailbox.to_string(), changes, basis: None, overwrite: vec![] }).await?;
        Ok(())
    }

    /// This person's card in the mailbox, replaced when it changed (new devices, revocations).
    pub(crate) async fn put_card(&self, store: &dyn BoxStore, me: &onedesk_formats::card2::Person) -> KResult<bool> {
        let bytes = onedesk_formats::card2::to_bytes(&crate::person::Stored::of(me).card());
        let name = card_path(&me.root);
        match store.read(&name).await? {
            Some(old) if old == bytes => Ok(false),
            Some(_) => {
                store.replace(&name, bytes).await?;
                Ok(true)
            }
            None => {
                if !store.write(&name, bytes.clone()).await? {
                    store.replace(&name, bytes).await?;
                }
                Ok(true)
            }
        }
    }
}
