//! D487 §35 (docs/redesign/book.md, K19): sending and replying. A letter is a signed package (the format of K9, variant
//! `letter`) of one resource and the pages attached below it, addressed to identities (K18); its recipient keeps it
//! under a resource of a kind that takes letters (`letters: true`): the letter itself as an ordinary resource, its pages
//! as read-only copies with ids of their own. A reply (variant `reply`) carries no resources, only what the recipient
//! did for each page (data its role gives) and a general response, signed; it goes back only to the letter it answers,
//! only from one of its recipients. The kernel knows no homework, no memo: what can be asked of a page and what comes
//! back is the business of the role that page plays (the interface `onedesk.letter/1` of the letters plugin).
//! - `host.letters.write(root, opts)`: a letter (`{ pages, to, subject, comment, due, tasks, rootKind, path }`) or, from a
//!   received letter, its reply (`{ reply: { pages: [{ page, task, data, summary }], response }, path }`).
//! - `host.letters.info(id)`: a letter (by its resource or any resource in it) as this workspace knows it.
//! - `host.letters.contacts()`: the contacts one may write to (name, fingerprint, checked).
//! - `letter.inspect` / `letter.receive` (the user's).
//!
//! Stage 6 §6.2 (共-13, D571): a letter with recipients, and every reply, is sealed whole into an envelope (spec §12.11)
//! for each live device of each recipient and of the sender; a letter to anyone is only signed. Reading opens the
//! envelope with this device's receiving key first. The card a signature carries is merged into the contacts.

use std::collections::{HashMap, HashSet};

use onedesk_protocol::*;
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};

use crate::kernel::Inner;
use crate::manifest::Plugin;
use crate::packages::{write_package, PackRow, PackageFile, ReadPackage, ORIGIN_COPY};
use onedesk_formats::envelope;
use onedesk_formats::Signing;
use crate::pipeline::{Actor, Command, Outcome, Tx};
use crate::sandbox::CallInfo;
use crate::store::{self, Row};
use crate::util::*;

pub const METHODS: &[&str] = &[method5::LETTER_INSPECT, method5::LETTER_RECEIVE];
pub const EVENT_RECEIVED: &str = "letter.received";
pub const EVENT_REPLIED: &str = "letter.replied";
pub const EVENT_REPLY: &str = "letter.reply";
/// Stage 6.5 §9.3 (D711): how the ballot of a received letter went (`ready` or `refused`).
pub const EVENT_BALLOT: &str = "letter.ballot";
/// Most pages attached to one letter; most bytes of what one reply carries.
pub const MAX_PAGES: usize = 50;
pub const MAX_REPLY_BYTES: usize = 1024 * 1024;
const MAX_TEXT: usize = 4000;
/// Most bytes of the readable text of one page kept (stage 6 §7.3).
pub const MAX_KEPT_TEXT: usize = 64 * 1024;

/// What a letter or reply says beside its resources (`package.json` → `letter`; the format library's).
pub use onedesk_formats::package::LetterMeta;

/// One row of `letters`.
#[derive(Debug, Clone)]
pub struct LetterRow {
    pub id: String,
    pub dir: String,
    pub resource_id: String,
    pub peer_key: Option<String>,
    pub peer_name: String,
    pub subject: String,
    pub comment: String,
    pub due: Option<String>,
    pub to: Vec<String>,
    pub tasks: Vec<Value>,
    /// Local id → id as sent.
    pub pages: HashMap<String, String>,
    pub at: i64,
}

fn letter_row(r: &rusqlite::Row) -> rusqlite::Result<LetterRow> {
    let j = |s: Option<String>| s.and_then(|s| serde_json::from_str::<Value>(&s).ok());
    Ok(LetterRow {
        id: r.get(0)?,
        dir: r.get(1)?,
        resource_id: r.get(2)?,
        peer_key: r.get(3)?,
        peer_name: r.get(4)?,
        subject: r.get(5)?,
        comment: r.get(6)?,
        due: r.get(7)?,
        to: j(r.get(8)?).and_then(|v| serde_json::from_value(v).ok()).unwrap_or_default(),
        tasks: j(r.get(9)?).and_then(|v| v.as_array().cloned()).unwrap_or_default(),
        pages: j(r.get(10)?).and_then(|v| serde_json::from_value(v).ok()).unwrap_or_default(),
        at: r.get(11)?,
    })
}

const LETTER_COLUMNS: &str = "id, dir, resource_id, peer_key, peer_name, subject, comment, due, to_json, tasks_json, pages_json, at";

pub fn letter_by_resource(c: &Connection, id: &str) -> rusqlite::Result<Option<LetterRow>> {
    c.query_row(&format!("SELECT {LETTER_COLUMNS} FROM letters WHERE resource_id = ?1"), [id], letter_row).optional()
}

/// A letter found by its resource, with what it says beside its pages and tasks (stage 6 §7: `kept`, `receipt`,
/// `stamps`; `{}` for letters before it).
pub fn letter_with_extra(c: &Connection, id: &str) -> rusqlite::Result<Option<(LetterRow, Value)>> {
    let Some(l) = letter_by_resource(c, id)? else { return Ok(None) };
    let extra: Option<String> = c.query_row("SELECT extra_json FROM letters WHERE id = ?1 AND dir = ?2", params![l.id, l.dir], |r| r.get(0)).optional()?.flatten();
    Ok(Some((l, extra.and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_else(|| json!({})))))
}

/// What a received letter says beside its pages and tasks, as kept in `letters.extra_json`.
fn extra_of(m: &LetterMeta) -> Option<String> {
    (m.receipt || !m.kept.is_empty() || !m.stamps.is_empty() || m.chain.is_some() || m.call.is_some() || m.invite.is_some()).then(|| {
        let mut v = json!({ "kept": m.kept, "receipt": m.receipt, "stamps": m.stamps });
        // Stage 6.5 (D695): a call's public part.
        if let Some(c) = &m.call {
            v["call"] = c.clone();
        }
        // Stage 6 §11.3 (D581): a step of a routing, the earlier people's replies as checked when it came.
        if let Some(c) = &m.chain {
            v["chain"] = c.clone();
        }
        // Stage 7 §6.6 (D723): an invitation to a shared book.
        if let Some(i) = &m.invite {
            v["invite"] = i.clone();
        }
        v.to_string()
    })
}

pub fn letter_by_id(c: &Connection, id: &str, dir: &str) -> rusqlite::Result<Option<LetterRow>> {
    c.query_row(&format!("SELECT {LETTER_COLUMNS} FROM letters WHERE id = ?1 AND dir = ?2"), params![id, dir], letter_row).optional()
}

/// The id a resource has in a letter: the same each time that letter is sent, never one of a workspace's own.
fn local_id(letter: &str, sent: &str) -> String {
    onedesk_formats::package::letter_resource_id(letter, sent)
}

pub(crate) fn cut(s: &str) -> String {
    s.trim().chars().take(MAX_TEXT).collect()
}

/// Everything of one received letter, written in one transaction.
#[derive(Debug, Clone)]
pub struct LetterPlan {
    pub meta: LetterMeta,
    pub from_key: String,
    pub from_name: String,
    pub parent: String,
    pub rows: Vec<PackRow>,
    pub root: String,
    pub versions: HashMap<String, Option<String>>,
    pub blobs: Vec<BlobInfo>,
    pub sealed: Vec<crate::packages::SealedEntry>,
    /// Local page id → id as sent.
    pub pages: HashMap<String, String>,
    /// Stage 6.5 (D696): how it came when a plugin handed it over (`{ plugin, publisher }`).
    pub via: Option<Value>,
    /// D822: what the letter says of targets outside it.
    pub targets: std::collections::BTreeMap<String, onedesk_formats::package::PackTarget>,
}

impl Tx<'_> {
    /// D487 §35 (K19): a letter put under `parent`: its root an ordinary resource of the letters plugin, its pages
    /// read-only copies; its row in `letters`.
    pub(crate) fn receive_letter(&mut self, plan: LetterPlan) -> KResult<Outcome> {
        for b in &plan.blobs {
            self.tx
                .execute(
                    "INSERT INTO blobs (hash, type, size, width, height, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6) ON CONFLICT(hash) DO NOTHING",
                    params![b.blob, b.r#type, b.size as i64, b.width, b.height, self.at],
                )
                .map_err(crate::pipeline::db_err)?;
        }
        let actor = self.actor.as_text();
        let mut placed: HashSet<String> = HashSet::from([plan.parent.clone()]);
        let mut rows_out = Vec::new();
        let mut pending: Vec<&PackRow> = plan.rows.iter().collect();
        while !pending.is_empty() {
            let before = pending.len();
            let mut rest = Vec::new();
            for r in pending {
                let parent = if r.id == plan.root { Some(plan.parent.clone()) } else { r.parent.clone() };
                if parent.as_ref().is_some_and(|p| !placed.contains(p)) {
                    rest.push(r);
                    continue;
                }
                if store::get_any(self.tx, &r.id).map_err(crate::pipeline::db_err)?.is_some() {
                    return Err(invalid("alreadyReceived"));
                }
                let tree = if r.kind == store::KIND_GROUP {
                    Some(store::TREE_RESOURCES.to_string())
                } else {
                    self.rules.get(&r.kind).and_then(|k| k.tree.clone()).or(Some(store::TREE_RESOURCES.to_string()))
                };
                let root = r.id == plan.root;
                let ord = if root { self.next_ord(tree.as_deref(), Some(&plan.parent))? } else { crate::order_key::of_position(r.pos) };
                let row = Row {
                    id: r.id.clone(),
                    kind: r.kind.clone(),
                    plugin_version: plan.versions.get(&r.kind).cloned().flatten(),
                    tree,
                    parent_id: parent,
                    ord,
                    name: r.name.clone(),
                    description: r.description.clone(),
                    tags: r.tags.clone(),
                    body: r.body.clone(),
                    origin: if root { "original".into() } else { ORIGIN_COPY.into() },
                    origin_ref: if root { None } else { Some(plan.root.clone()) },
                    state: "ok".into(),
                    rev: 1,
                    created_at: self.at,
                    created_by: actor.clone(),
                    updated_at: self.at,
                    updated_by: actor.clone(),
                    deleted_at: None,
                    default_env: None,
                    unit_root: self.unit_root_of(&r.kind),
                };
                self.insert(&row)?;
                self.revision(&row, "import", &["*".to_string()])?;
                placed.insert(row.id.clone());
                rows_out.push(row);
            }
            if rest.len() == before {
                return Err(invalid("badPackage"));
            }
            pending = rest;
        }
        // D825: what the letter says its references point to, kept for the letter.
        self.keep_links(&plan.root, &plan.rows, &plan.targets, &HashMap::new())?;
        for row in &rows_out {
            self.refs_after(row, None)?;
            self.connect_name(row)?;
        }
        for s in &plan.sealed {
            self.tx
                .execute(
                    "INSERT INTO sealed (resource_id, field, salt, hashes) VALUES (?1, ?2, ?3, ?4) ON CONFLICT(resource_id, field) DO UPDATE SET salt = excluded.salt, hashes = excluded.hashes",
                    params![s.resource, s.field, s.salt, serde_json::to_string(&s.hashes).unwrap_or_default()],
                )
                .map_err(crate::pipeline::db_err)?;
        }
        for s in &plan.sealed {
            self.aux_of(&s.resource, "sealed", json!({ "field": s.field, "salt": s.salt, "hashes": s.hashes }))?;
        }
        let pages = json!(plan.pages);
        let m = &plan.meta;
        let extra = match (extra_of(m), &plan.via) {
            (Some(x), Some(v)) => {
                let mut x: Value = serde_json::from_str(&x).unwrap_or_else(|_| json!({}));
                x["via"] = v.clone();
                Some(x.to_string())
            }
            (None, Some(v)) => Some(json!({ "via": v }).to_string()),
            (x, None) => x,
        };
        self.tx
            .execute(
                &format!("INSERT INTO letters ({LETTER_COLUMNS}, extra_json) VALUES (?1, 'in', ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)"),
                params![m.id, plan.root, plan.from_key, plan.from_name, m.subject, m.comment, m.due, json!(m.to).to_string(), json!(m.tasks).to_string(), pages.to_string(), self.at, extra],
            )
            .map_err(crate::pipeline::db_err)?;
        self.aux_of(&plan.root, "letter", json!({
            "id": m.id, "dir": "in", "resource": plan.root, "peerKey": plan.from_key, "peerName": plan.from_name, "subject": m.subject,
            "comment": m.comment, "due": m.due, "to": m.to, "tasks": m.tasks, "pages": plan.pages, "at": self.at,
            "kept": m.kept, "receipt": m.receipt, "stamps": m.stamps, "chain": m.chain, "call": m.call,
        }))?;
        self.audit("letter.receive", &plan.root, &json!({ "letter": m.id, "from": crate::identity::fingerprint(&plan.from_key), "pages": rows_out.len() - 1 }))?;
        Ok(Outcome { id: Some(plan.root.clone()), changed: true, rows: rows_out, ..Default::default() })
    }
}

impl Inner {
    /* ------------------------------------------------------------------ host.letters */

    pub(crate) async fn host_letters(&self, plugin: &'static Plugin, info: &CallInfo, op: &str, args: &Value) -> KResult<Value> {
        // Stage 6 §8.3 (D574): filing what it fetched needs `requires.letters`, not the reading of resources.
        if op == "file" {
            return self.host_letters_file(plugin, info, args).await;
        }
        // Stage 6.5 §7.5 (D696): a call it fetched, handed over to be taken.
        if op == "receive" {
            return Box::pin(self.host_letters_receive(plugin, info, args)).await;
        }
        // Stage 6.5 §8.4 (D699, D700): strangers' letters waiting, and blocking.
        if matches!(op, "pending" | "accept" | "decline" | "block") {
            return Box::pin(self.host_letters_strangers(plugin, info, op, args)).await;
        }
        if !plugin.manifest.requires.resources {
            return Err(denied("notRequested"));
        }
        match op {
            "info" => {
                let id = args.get(0).and_then(Value::as_str).ok_or_else(|| invalid_params("id must be a string"))?;
                Ok(self.letter_info(id)?.unwrap_or(Value::Null))
            }
            // Stage 6 (D591): who this workspace signs as — the name of its identity, the one its stamps and letters are
            // signed with (null before one is made). A page offers it as the signer when nothing else is given.
            // Stage 6.5 §7.2 (D713): with the organisations this person is a member of now (root and name, as their
            // card shows them anyway), for a strategy matching calls by organisation on this computer.
            "me" => Ok(self
                .person()
                .map(|p| {
                    let now = now_ms();
                    let orgs: Vec<Value> = self
                        .person_store()
                        .map(|s| s.memberships())
                        .unwrap_or_default()
                        .into_iter()
                        .filter(|(m, _)| m.since <= now && m.until.is_none_or(|u| u > now))
                        .map(|(m, _)| json!({ "root": m.org, "name": m.org_name }))
                        .collect();
                    json!({ "name": p.name, "orgs": orgs })
                })
                .unwrap_or(Value::Null)),
            "contacts" => {
                let rows = self.read(|c| store::of_kind(c, store::KIND_CONTACT))?;
                Ok(Value::Array(
                    rows.into_iter()
                        .map(|r| {
                            let can = crate::identity::stored_person(&r).is_some_and(|p| !live_devices(&p).is_empty());
                            json!({ "id": r.id, "name": r.name, "fingerprint": r.body.get("fingerprint"), "checked": r.body.get("checked").and_then(Value::as_bool).unwrap_or(false), "canEncrypt": can, "blocked": r.body.get("blocked").and_then(Value::as_bool).unwrap_or(false) })
                        })
                        .collect(),
                ))
            }
            // Stage 6 §7.4 (共-12, D573): a page a received letter of this plugin's came with, filed where the user
            // keeps such things (the user's choice, or a rule of theirs when it arrives); it stays a read-only copy.
            "place" => {
                if info.pure {
                    return Err(denied("notInRun"));
                }
                let page = args.get(0).and_then(Value::as_str).ok_or_else(|| invalid_params("page must be a string"))?;
                let parent = args.get(1).and_then(Value::as_str).ok_or_else(|| invalid_params("parent must be a string"))?;
                let row = self.read(|c| store::get(c, page))?.ok_or_else(|| not_found("resource"))?;
                let letter = row.origin_ref.as_deref().filter(|_| row.origin == ORIGIN_COPY).map(|r| self.read(|c| letter_by_resource(c, r))).transpose()?.flatten();
                let Some(letter) = letter.filter(|l| l.dir == "in" && l.pages.contains_key(page)) else { return Err(invalid("notALetterPage")) };
                let root = self.read(|c| store::get_any(c, &letter.resource_id))?.ok_or_else(|| not_found("resource"))?;
                if crate::manifest::Registry::split(&root.kind).map(|(p, _)| p) != Some(plugin.id.as_str()) {
                    return Err(denied("foreignKind"));
                }
                let place = self.read(|c| store::get(c, parent))?.ok_or_else(|| not_found("resource"))?;
                // Done for the user (their choice, or a rule of theirs): the page and the place are mostly other
                // plugins' kinds, which a plugin may not move itself; the checks above keep it to its own letters' pages, and
                // the move is recorded as the user's.
                self.execute(Actor::User, Command::Move { id: page.to_string(), dest: crate::pipeline::MoveDest::Inside(Some(parent.to_string())) }).await?;
                // The place may be another plugin's (a book): its name, for saying where the page went.
                Ok(json!({ "name": place.name }))
            }
            "write" => Box::pin(self.letters_write(plugin, info, args)).await,
            // Stage 6.5 §9.3 (D711): a received letter's ballot, asked for when a route is given.
            "ballot" => {
                let id = args.get(0).and_then(Value::as_str).ok_or_else(|| invalid_params("id must be a string"))?;
                Box::pin(self.ballot_state(info, id, args.get(1))).await
            }
            "mailboxes" => {
                // Stage 6 §6.7: the mailboxes a letter can go through (set up ones).
                #[cfg(feature = "post")]
                {
                    // The kinds first: asking them reads the database too (not inside another read).
                    let kinds = self.mailbox_kinds();
                    let st = self.read(|c| -> rusqlite::Result<Vec<Row>> {
                        let mut v = Vec::new();
                        for (k, _) in &kinds {
                            v.extend(store::of_kind(c, k)?);
                        }
                        Ok(v)
                    })?;
                    Ok(Value::Array(st.into_iter().filter(|r| r.deleted_at.is_none() && r.body.get("receiveOn").and_then(Value::as_str).is_some_and(|s| !s.is_empty())).map(|r| json!({ "id": r.id, "name": r.name })).collect()))
                }
                #[cfg(not(feature = "post"))]
                Ok(json!([]))
            }
            _ => Err(err_p(ErrorCode::UnknownMethod, &[("method", &format!("letters.{op}"))])),
        }
    }

    /// `host.letters.write(root, options)`: a letter (the resource `root` and its pages) or a reply (to the received
    /// letter `root`), signed, sealed and sent through a mailbox or written into a file.
    pub(crate) async fn letters_write(&self, plugin: &'static Plugin, info: &CallInfo, args: &Value) -> KResult<Value> {
        if info.pure {
            return Err(denied("notInRun"));
        }
        if !plugin.manifest.requires.files {
            return Err(denied("notRequested"));
        }
        self.sealer(None, "letters")?;
        let root = args.get(0).and_then(Value::as_str).ok_or_else(|| invalid_params("root must be a string"))?.to_string();
        let o = args.get(1).cloned().unwrap_or(Value::Null);
        // Stage 6 §6.7: through a mailbox (`route: { post: <mailbox> }`), or into a file (`path`, or `route: { file }`).
        let route = o.get("route").cloned().unwrap_or(Value::Null);
        let mailbox = route.get("post").and_then(Value::as_str).map(String::from);
        // Readable-letter design §9 (D595): a letter to anyone, embedded in a PDF the run's window lays out,
        // written into a file (`route: { readable: true, file }`).
        let readable = route.get("readable").and_then(Value::as_bool) == Some(true);
        if readable && mailbox.is_some() {
            return Err(invalid_params("route"));
        }
        // Stage 6 §7.8 (D573): in an event handler only a receipt goes — a reply saying it arrived, nothing
        // else, through a mailbox (no files, no dialogs).
        // Stage 6 §11.3 (D581): or a routing passed on to its next person, checked below.
        let chain = self.chain_order(&o)?;
        if info.event {
            let r = o.get("reply");
            let receipt = r.is_some_and(|r| r.get("pages").and_then(Value::as_array).is_none_or(|p| p.is_empty()) && r.get("response") == Some(&json!({ "received": true })));
            if mailbox.is_none() || !(receipt || chain.is_some()) {
                return Err(denied("notInRun"));
            }
        }
        let raw = match &mailbox {
            Some(_) => String::new(),
            None => route.get("file").or_else(|| o.get("path")).and_then(Value::as_str).ok_or_else(|| invalid_params("path"))?.to_string(),
        };
        let row = self.read(|c| store::get(c, &root))?.ok_or_else(|| not_found("resource"))?;
        if crate::manifest::Registry::split(&row.kind).map(|(p, _)| p) != Some(plugin.id.as_str()) {
            return Err(denied("foreignKind"));
        }
        // Who it is sealed for (stage 6 §6.2): a reply, the letter's sender; a letter, its recipients (none: anyone).
        let mut anon: Option<(crate::person::SeedSigner, Option<i64>)> = None;
        let mut spent: Option<String> = None;
        let (pkg, blobs, sealed_for) = match self.read(|c| letter_by_resource(c, &root))?.filter(|l| l.dir == "in") {
            // A reply goes to its letter's sender only.
            Some(_) if readable => return Err(invalid("notReadable")),
            Some(letter) => {
                let (mut p, b) = self.reply_package(&letter, &o)?;
                // Stage 6.5 §9.2 (D702, D711): as the call allows — signed, or by a one-time key; with a ballot
                // when it takes one answer each (asked for first: the answer then waits for it).
                let Some(way) = self.reply_way(&letter, &o)? else {
                    return Box::pin(self.ballot_wait(plugin, &letter, &root, &o)).await;
                };
                anon = way.anon;
                if let (Some(b), Some(m)) = (way.ballot, p.letter.as_mut()) {
                    m.ballot = Some(b);
                    spent = Some(letter.id.clone());
                }
                if let Some((k, _)) = &anon {
                    p.publisher = ANON_PUBLISHER.into();
                    p.publisher_name = String::new();
                    if let Some(m) = p.letter.as_mut() {
                        m.anonymous = Some(json!({ "key": onedesk_formats::keys::Signer::public_key(k) }));
                    }
                }
                let fp = letter.peer_key.as_deref().and_then(crate::identity::fingerprint).ok_or_else(|| no_card(&letter.peer_name))?;
                (p, b, vec![(fp, letter.peer_name.clone())])
            }
            None => {
                let (p, b) = self.letter_package(plugin, &row, &o).await?;
                if info.event {
                    self.may_pass_on(&root, &p, chain.as_deref())?;
                }
                let to = p.letter.as_ref().map(|m| m.to.clone()).unwrap_or_default();
                let named = to.into_iter().map(|fp| { let n = self.contact_name(&fp).unwrap_or_else(|| fp.clone()); (fp, n) }).collect();
                (p, b, named)
            }
        };
        if readable && !sealed_for.is_empty() {
            return Err(invalid("notReadable"));
        }
        // 8-0 §8 (D867): the lock for each device; an anonymous reply only to the caller's devices (D702).
        let picked = self.letter_recipients(&sealed_for, anon.is_none())?;
        // Signed by this workspace's identity (stage 1: `signature.json`, over the bytes as they are).
        // Stage 6.5 §9.4–§9.5 (D702): an anonymous reply by its one-time key, sealed for the caller's devices only.
        let mut data = match &anon {
            Some((k, _)) => onedesk_formats::package::write_anonymous(&pkg, &blobs, k).map_err(format_error)?,
            None => {
                let who = self.sealer(None, "letters")?;
                write_package(&pkg, &blobs, Some(&who))?
            }
        };
        // 7-0 §6.2 (D600): the stub — the signed letter or reply as it went, before its envelope.
        let original = data.clone();
        if !picked.to.is_empty() {
            data = crate::locks::seal(&picked.to, &data).map_err(format_error)?;
        }
        // A readable letter: the pages laid out by the window, the letter embedded, checked as a reader would
        // (§25.4) before it is written.
        let mut code = None;
        if readable {
            let signed = data.clone();
            let read = tokio::task::spawn_blocking(move || onedesk_formats::package::read(&signed)).await.map_err(internal)?.map_err(format_error)?;
            let c = onedesk_formats::readable::code(&data);
            let pdf = self.layout_readable(info, crate::readable_letters::layout_of("", &read, c.clone())).await?;
            let letter = data;
            data = tokio::task::spawn_blocking(move || -> Result<Vec<u8>, onedesk_formats::FormatError> {
                let out = onedesk_formats::readable::wrap(&pdf, &letter)?;
                onedesk_formats::readable::check(&out)?;
                Ok(out)
            })
            .await
            .map_err(internal)?
            .map_err(format_error)?;
            code = Some(c);
        }
        let path = match mailbox {
            Some(mb) => self.letter_to_mailbox(&mb, &sealed_for, &pkg, data, anon.as_ref().map(|(_, at)| at.unwrap_or_else(now_ms))).await?,
            None => self.letter_to_file(plugin, &raw, data).await?,
        };
        let meta = pkg.letter.clone().unwrap_or_default();
        if pkg.variant == "letter" {
            // Sent: kept (sending it again keeps its id and its replies).
            // A reply names each page as it is here.
            let pages: HashMap<String, String> = meta.pages.values().map(|o| (o.clone(), o.clone())).collect();
            let me = self.me()?.ok_or_else(|| invalid("noIdentity"))?;
            // A routing (D581): the letter is to all of its people (their replies are taken whenever they
            // come); who has been sent it so far is kept beside it.
            let (to, extra) = match &chain {
                Some(order) => {
                    let mut sent: Vec<String> = self.read(|c| letter_with_extra(c, &root))?.and_then(|(_, x)| x.pointer("/chain/sent").cloned()).and_then(|v| serde_json::from_value(v).ok()).unwrap_or_default();
                    for t in &meta.to {
                        if !sent.contains(t) {
                            sent.push(t.clone());
                        }
                    }
                    (order.clone(), Some(json!({ "chain": { "order": order, "sent": sent } })))
                }
                None => (meta.to.clone(), None),
            };
            // Stage 6.5 (D695): a call is kept beside the letter as sent.
            let extra = match (&meta.call, extra) {
                (Some(c), Some(mut x)) => {
                    x["call"] = c.clone();
                    Some(x)
                }
                (Some(c), None) => Some(json!({ "call": c })),
                (None, x) => x,
            };
            self.execute(
                plugin.actor(),
                Command::Letter {
                    row: Box::new(LetterRow { id: meta.id.clone(), dir: "out".into(), resource_id: root.clone(), peer_key: Some(me.public_key), peer_name: me.name, subject: meta.subject.clone(), comment: meta.comment.clone(), due: meta.due.clone(), to, tasks: meta.tasks.clone(), pages, at: now_ms() }),
                    op: "letter.send".into(),
                    path: path.clone(),
                    extra,
                },
            )
            .await?;
            self.keep_original(plugin.actor(), crate::originals::LETTER_OUT, &root, &original).await?;
        } else {
            let summary = if anon.is_some() { json!({ "letter": meta.in_reply_to, "anonymous": true }) } else { json!({ "letter": meta.in_reply_to }) };
            self.execute(plugin.actor(), Command::Audit { op: "letter.reply".into(), object: path.clone(), summary }).await?;
            self.keep_original(plugin.actor(), crate::originals::REPLY_OUT, &root, &original).await?;
            // A ballot goes once (§9.4): its one-time key is forgotten.
            if let Some(l) = &spent {
                self.ballot_spent(l).await?;
            }
        }
        let mut out = json!({ "path": path, "letter": meta.id });
        if let Some(c) = code {
            out["code"] = json!(c);
        }
        // 8-0 §8.4: the devices sealed to with the old lock, and those left out.
        picked.notes_into(&mut out);
        Ok(out)
    }

    /// The letter's bytes into a file in a folder granted to the plugin: the path written.
    async fn letter_to_file(&self, plugin: &'static Plugin, raw: &str, data: Vec<u8>) -> KResult<String> {
                let (grants, rawp) = self.files_scope_pub(plugin, raw)?;
                let path = tokio::task::spawn_blocking(move || -> KResult<String> {
                    use std::io::Write;
                    let mut part = crate::files::part_file(&grants, &rawp, false)?;
                    let shown = crate::files::resolve(&grants, &rawp)?.display().to_string();
                    let mut f = part.take_file();
                    f.write_all(&data).map_err(internal)?;
                    f.sync_all().map_err(internal)?;
                    drop(f);
                    part.commit(false)?;
                    Ok(shown)
                })
                .await
                .map_err(internal)??;
                Ok(path)
    }

    /// Stage 6 §6.3: the sealed letter into each recipient's slot of `mailbox` (written by the next round): what the
    /// letter is recorded as sent to (`post:<mailbox>`).
    #[cfg(feature = "post")]
    pub(crate) async fn letter_to_mailbox(&self, mailbox: &str, people: &[(String, String)], pkg: &PackageFile, data: Vec<u8>, anonymous: Option<i64>) -> KResult<String> {
        if !self.is_mailbox(mailbox)? {
            return Err(invalid("notMailbox"));
        }
        if people.is_empty() {
            // A letter to anyone has no slot to go to.
            return Err(invalid("noRecipient"));
        }
        let id = pkg.letter.as_ref().map(|m| m.id.clone()).unwrap_or_default();
        for (fp, name) in people {
            self.post_queue(mailbox, fp, name, &id, data.clone(), anonymous).await?;
        }
        Ok(format!("post:{mailbox}"))
    }

    #[cfg(not(feature = "post"))]
    pub(crate) async fn letter_to_mailbox(&self, _: &str, _: &[(String, String)], _: &PackageFile, _: Vec<u8>, _: Option<i64>) -> KResult<String> {
        Err(invalid("notMailbox"))
    }

    /// The devices a letter or reply for `people` (root fingerprint, name) is sealed to, and the lock of each (8-0 §8,
    /// D867): each live device of each of them and, `with_me`, of the sender. Nobody: none (a letter to anyone).
    /// Someone whose card is not here: `noCard`; someone with no device that can be sealed to: `noModernDevice`.
    pub(crate) fn letter_recipients(&self, people: &[(String, String)], with_me: bool) -> KResult<crate::locks::Picked> {
        if people.is_empty() {
            return Ok(Default::default());
        }
        let mut groups = Vec::new();
        for (fp, name) in people {
            let person = self.known_person(fp);
            let devices = person.as_ref().map(|p| self.lock_devices(p)).unwrap_or_default();
            if devices.is_empty() {
                // D920: live devices, but every one opens nothing (browsers of the web version).
                if person.is_some_and(|p| p.devices.values().any(|(c, _)| p.revoked_at("device", &c.device).is_none())) {
                    return Err(crate::locks::no_modern(name));
                }
                return Err(no_card(name));
            }
            groups.push((name.clone(), devices));
        }
        if with_me {
            if let Some(p) = self.person() {
                groups.push((p.name.clone(), self.lock_devices(&p)));
            }
        } else if let Some(p) = self.person() {
            let mine: HashSet<String> = live_devices(&p).into_iter().map(|(d, _, _)| d).collect();
            for (_, ds) in groups.iter_mut() {
                ds.retain(|d| !mine.contains(&d.device));
            }
        }
        self.pick_groups(&groups)
    }

    /// Stage 6.5 §6.3 (D695): the call a plugin gives, as the letter will carry it: read and held to the rules (a list
    /// written as contacts or fingerprints; `due` the letter's when it gives none); a call taking one answer each gets
    /// its ballot key here — the same one each time the letter is sent again — its secret into the keychain.
    async fn call_of(&self, given: &Value, letter: &str, to: &[String], due: Option<&str>) -> KResult<Value> {
        use onedesk_formats::call;
        let mut c = call::read_call(given).map_err(|_| invalid_params("call"))?;
        let mut list = Vec::new();
        for t in &c.who.list {
            let fp = self.recipient_fp(t)?;
            if !list.contains(&fp) {
                list.push(fp);
            }
        }
        c.who.list = list;
        if c.due.as_deref().is_none_or(|d| d.trim().is_empty()) {
            c.due = due.map(cut).filter(|d| !d.is_empty());
        }
        c.ballot_key = None;
        if c.answer.anonymous == "ballot" {
            let name = ballot_secret(letter);
            let before = self.read(|c| letter_with_extra(c, &self.letter_resource_of(c, letter)?))?.and_then(|(_, x)| x.pointer("/call/ballotKey").and_then(Value::as_str).map(String::from));
            let key = match (before, self.secret_value(&name)?) {
                (Some(k), Some(_)) => k,
                _ => {
                    let (pk, sk) = tokio::task::spawn_blocking(onedesk_formats::ballot::generate).await.map_err(internal)?.map_err(format_error)?;
                    self.secret_set(&name, &sk, false).await?;
                    pk
                }
            };
            c.ballot_key = Some(key);
        }
        call::check_call(&c, to.is_empty()).map_err(|why| err_p(ErrorCode::Invalid, &[("reason", why)]))?;
        serde_json::to_value(&c).map_err(internal)
    }

    /// The resource a letter sent from here is kept as ("" when none).
    fn letter_resource_of(&self, c: &Connection, letter: &str) -> rusqlite::Result<String> {
        Ok(letter_by_id(c, letter, "out")?.map(|l| l.resource_id).unwrap_or_default())
    }

    /// A letter: its root (as the plugin's `rootKind`, if given) and each attached page with what is below it; withheld
    /// fields go as a student's edition takes them (fingerprints only).
    async fn letter_package(&self, plugin: &'static Plugin, root: &Row, o: &Value) -> KResult<(PackageFile, crate::packages::Entries)> {
        let s = |k: &str| o.get(k).and_then(Value::as_str).map(cut).unwrap_or_default();
        let pages: Vec<String> = serde_json::from_value(o.get("pages").cloned().unwrap_or(json!([]))).map_err(|_| invalid_params("pages"))?;
        if pages.is_empty() || pages.len() > MAX_PAGES {
            return Err(invalid_params("pages"));
        }
        // Recipients: contacts (by id) or fingerprints.
        let mut to = Vec::new();
        for t in o.get("to").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str) {
            let fp = self.recipient_fp(t)?;
            if !to.contains(&fp) {
                to.push(fp);
            }
        }
        let tasks: Vec<Value> = o.get("tasks").and_then(Value::as_array).cloned().unwrap_or_default().into_iter().take(MAX_PAGES * 4).collect();
        let mut root_row = root.clone();
        if let Some(k) = o.get("rootKind").and_then(Value::as_str) {
            let full = plugin.full(k);
            if self.registry.kind(&full).is_none() {
                return Err(invalid_params("rootKind"));
            }
            root_row.kind = full;
        }
        let mut resources = vec![PackRow { id: root_row.id.clone(), kind: root_row.kind.clone(), parent: None, pos: 0, name: root_row.name.clone(), description: root_row.description.clone(), tags: root_row.tags.clone(), body: root_row.body.clone(), links: Default::default() }];
        let mut blobs: crate::packages::Entries = Vec::new();
        let mut seen: HashSet<String> = HashSet::from([root_row.id.clone()]);
        for (i, id) in pages.iter().enumerate() {
            let page = self.read(|c| store::get(c, id))?.ok_or_else(|| not_found("resource"))?;
            let (rows, b) = self.snapshot_pub(&page)?;
            for mut r in rows {
                if !seen.insert(r.id.clone()) {
                    continue;
                }
                if r.id == page.id {
                    r.parent = Some(root_row.id.clone());
                    r.pos = i as i64;
                }
                resources.push(r);
            }
            for (h, bytes) in b {
                if !blobs.iter().any(|(x, _)| *x == h) {
                    blobs.push((h, bytes));
                }
            }
        }
        let id = self.read(|c| letter_by_resource(c, &root.id))?.filter(|l| l.dir == "out").map(|l| l.id).unwrap_or_else(new_id);
        // Stage 6 §11.3 (D581): a step of a routing — to its next person, with the replies of those before.
        let chain = match self.chain_order(o)? {
            Some(order) => Some(self.chain_step(&id, &order, &to)?),
            None => None,
        };
        // Withheld fields as a student's edition has them, fingerprinted for the ids the letter gives.
        let mut held = PackageFile { format: onedesk_formats::package::WRITE_FORMAT, publisher: String::new(), publisher_name: String::new(), root: root_row.id.clone(), title: String::new(), edition: 1, printing: 1, variant: "letter".into(), published_at: 0, resources, sealed: vec![], publisher_key: None, signature: None, letter: None, requires: vec![], starter: false, changed: None, targets: Default::default() };
        let lid = id.clone();
        self.withhold_as(&mut held, &HashMap::new(), &move |x: &str| local_id(&lid, x)).await;
        let (resources, sealed) = (held.resources, held.sealed);
        // Ids of the letter's own: a recipient keeps them; which was which here stays with the letter.
        let map: HashMap<String, String> = resources.iter().map(|r| (r.id.clone(), local_id(&id, &r.id))).collect();
        let page_map: std::collections::BTreeMap<String, String> = resources.iter().skip(1).map(|r| (map[&r.id].clone(), r.id.clone())).collect();
        let resources: Vec<PackRow> = resources
            .into_iter()
            .map(|r| PackRow {
                id: map[&r.id].clone(),
                parent: r.parent.as_ref().map(|p| map.get(p).cloned().unwrap_or_else(|| p.clone())),
                // D822: a reference to a page of the letter points to its id in the letter.
                links: r.links.iter().map(|(t, x)| (t.clone(), map.get(x).cloned().unwrap_or_else(|| x.clone()))).collect(),
                ..r
            })
            .collect();
        // Stage 6 §7.2–§7.3 (D573): what to keep of which page, readable without its plugin; the stamps as issued here.
        let mut kept = Vec::new();
        for k in o.get("kept").and_then(Value::as_array).into_iter().flatten().take(MAX_PAGES) {
            let Some(n) = k.get("page").and_then(Value::as_str).and_then(|p| map.get(p)).filter(|n| page_map.contains_key(*n)) else { return Err(invalid_params("kept")) };
            let text = k.get("text").and_then(Value::as_str).unwrap_or_default();
            if text.len() > MAX_KEPT_TEXT {
                return Err(invalid_params("kept"));
            }
            let facts: serde_json::Map<String, Value> =
                k.get("facts").and_then(Value::as_object).map(|f| f.iter().filter_map(|(a, v)| v.as_str().map(|x| (a.clone(), json!(cut(x))))).take(32).collect()).unwrap_or_default();
            kept.push(json!({ "page": n, "facts": facts, "text": text }));
        }
        let mut stamps = Vec::new();
        for (orig, local) in &map {
            if *orig == root_row.id {
                continue;
            }
            for mut st in self.carried_stamps(orig)? {
                st["page"] = json!(local);
                stamps.push(st);
            }
        }
        let receipt = o.get("receipt").and_then(Value::as_bool).unwrap_or(false);
        // Stage 6.5 §6.3 (D695): a call — its rules checked here, its ballot key made here.
        let call = match o.get("call").filter(|v| !v.is_null()) {
            Some(c) => Some(Box::pin(self.call_of(c, &id, &to, o.get("due").and_then(Value::as_str))).await?),
            None => None,
        };
        if call.is_some() && chain.is_some() {
            return Err(invalid_params("call"));
        }
        // Stage 7 §6.6 (D723): an invitation to a shared book this device keeps the members of.
        let invite = match o.get("invite").filter(|v| !v.is_null()) {
            #[cfg(feature = "sync")]
            Some(i) => {
                let inv = self.share_invite(i)?;
                self.keep_json_original(crate::originals::INVITE, &inv).await?;
                Some(inv)
            }
            #[cfg(not(feature = "sync"))]
            Some(_) => return Err(invalid_params("invite")),
            None => None,
        };
        let me = self.me()?.ok_or_else(|| invalid("noIdentity"))?;
        let pkg = PackageFile {
            format: onedesk_formats::package::WRITE_FORMAT,
            publisher: self.ws.id.clone(),
            publisher_name: me.name.clone(),
            root: map[&root_row.id].clone(),
            title: s("subject"),
            edition: 1,
            printing: 1,
            variant: "letter".into(),
            published_at: now_ms(),
            resources,
            sealed,
            publisher_key: None,
            signature: None,
            letter: Some(LetterMeta { id, subject: s("subject"), comment: s("comment"), due: o.get("due").and_then(Value::as_str).map(cut).filter(|d| !d.is_empty()), to, tasks: tasks.iter().map(|t| { let mut t = t.clone(); if let Some(p) = t.get("page").and_then(Value::as_str) { if let Some(n) = map.get(p) { t["page"] = json!(n); } } t }).collect(), in_reply_to: None, reply: None, pages: page_map, kept, receipt, stamps, proposal: None, chain, call, anonymous: None, ballot: None, invite }),
            requires: vec![],
            starter: false,
            changed: None, targets: Default::default(),
        };
        // D822: the targets outside the letter, described as this workspace has them.
        let mut pkg = pkg;
        let none = PackageFile { resources: vec![], targets: Default::default(), ..pkg.clone() };
        pkg.targets = self.read(|c| crate::packages::targets_of(c, &pkg, &none))?;
        Ok((pkg, blobs))
    }

    /// A reply to a received letter: what was done for each page (its role's data, page ids as sent) and the response.
    /// Stage 6.5 §9.2 (D702, D710, D711): how a reply to `letter` goes, as its call allows: signed (the call, if any,
    /// takes signed answers) or by a one-time key — through a mailbox, when it goes (`anonymous: true` waits 1 to 24
    /// hours, never past the due date; `{ "when": "now" }` goes at the next round); with the ballot a call taking one
    /// answer each needs. `None`: that ballot is not here yet (the answer waits for it).
    fn reply_way(&self, letter: &LetterRow, o: &Value) -> KResult<Option<Way>> {
        let asked = o.get("anonymous").filter(|a| a.as_bool() != Some(false) && !a.is_null());
        let call = self.read(|c| letter_with_extra(c, &letter.resource_id))?.and_then(|(_, x)| x.get("call").cloned()).and_then(|c| onedesk_formats::call::read_call(&c).ok());
        let way = call.as_ref().map(|c| c.answer.anonymous.as_str()).unwrap_or("no");
        match asked {
            None if call.as_ref().is_some_and(|c| !c.answer.signed) => return Err(invalid("signedNotAllowed")),
            Some(_) if !matches!(way, "open" | "ballot") => return Err(invalid("anonymousNotAllowed")),
            _ => {}
        }
        let at = asked.map(|a| if a.get("when").and_then(Value::as_str) == Some("now") { None } else { Some(later(letter.due.as_deref())) });
        if way != "ballot" {
            let anon = match at {
                Some(at) => Some((crate::person::SeedSigner::generate("").map_err(|_| internal("one-time key"))?.0, at)),
                None => None,
            };
            return Ok(Some(Way { anon, ballot: None }));
        }
        // One each (§9.3): the ballot got for this letter, its one-time key signing an anonymous answer.
        match self.ballot_ready(&letter.id)? {
            crate::ballots::Mine::Ready { key, sig } => {
                let ballot = json!({ "key": onedesk_formats::keys::Signer::public_key(key.as_ref()), "sig": sig });
                Ok(Some(Way { anon: at.map(|at| (*key, at)), ballot: Some(ballot) }))
            }
            crate::ballots::Mine::Waiting => Ok(None),
            crate::ballots::Mine::Refused(why) => Err(err_p(ErrorCode::Invalid, &[("reason", "ballotRefused"), ("why", &why)])),
            crate::ballots::Mine::Used => Err(invalid("ballotUsed")),
        }
    }

    fn reply_package(&self, letter: &LetterRow, o: &Value) -> KResult<(PackageFile, crate::packages::Entries)> {
        let r = o.get("reply").cloned().unwrap_or(Value::Null);
        let mut pages = Vec::new();
        for p in r.get("pages").and_then(Value::as_array).into_iter().flatten() {
            let local = p.get("page").and_then(Value::as_str).unwrap_or_default();
            let Some(sent) = letter.pages.get(local) else { return Err(invalid_params("page")) };
            pages.push(json!({ "page": sent, "task": p.get("task"), "data": p.get("data"), "summary": p.get("summary").and_then(Value::as_str).map(cut) }));
        }
        let reply = json!({ "pages": pages, "response": r.get("response").cloned().unwrap_or(Value::Null) });
        if reply.to_string().len() > MAX_REPLY_BYTES {
            return Err(err_p(ErrorCode::Invalid, &[("reason", "tooLarge")]));
        }
        let me = self.me()?.ok_or_else(|| invalid("noIdentity"))?;
        let pkg = PackageFile {
            format: onedesk_formats::package::WRITE_FORMAT,
            publisher: self.ws.id.clone(),
            publisher_name: me.name,
            root: letter.id.clone(),
            title: letter.subject.clone(),
            edition: 1,
            printing: 1,
            variant: "reply".into(),
            published_at: now_ms(),
            resources: vec![],
            sealed: vec![],
            publisher_key: None,
            signature: None,
            letter: Some(LetterMeta { id: new_id(), subject: letter.subject.clone(), in_reply_to: Some(letter.id.clone()), reply: Some(reply), ..Default::default() }),
            requires: vec![],
            starter: false,
            changed: None, targets: Default::default(),
        };
        Ok((pkg, vec![]))
    }

    /// A recipient as a fingerprint: a contact (by id) or a fingerprint.
    fn recipient_fp(&self, t: &str) -> KResult<String> {
        let fp = match self.read(|c| store::get(c, t))?.filter(|r| r.kind == store::KIND_CONTACT) {
            Some(r) => r.body.get("fingerprint").and_then(Value::as_str).unwrap_or_default().to_string(),
            None => t.to_string(),
        };
        if fp.split(' ').count() != 8 {
            return Err(invalid_params("to"));
        }
        Ok(fp)
    }

    /// Stage 6 §11.3 (D581): the people of a routing in order (fingerprints), from `chain.order` (contacts or
    /// fingerprints); `None` without `chain`.
    fn chain_order(&self, o: &Value) -> KResult<Option<Vec<String>>> {
        let Some(c) = o.get("chain").filter(|v| !v.is_null()) else { return Ok(None) };
        let list = c.get("order").and_then(Value::as_array).ok_or_else(|| invalid_params("chain"))?;
        let mut order = Vec::new();
        for t in list {
            let fp = self.recipient_fp(t.as_str().ok_or_else(|| invalid_params("chain"))?)?;
            if order.contains(&fp) {
                return Err(invalid_params("chain"));
            }
            order.push(fp);
        }
        if order.len() < 2 || order.len() > MAX_PAGES {
            return Err(invalid_params("chain"));
        }
        Ok(Some(order))
    }

    /// The step of a routing a letter is: its one recipient is one of `order`; everyone before has replied, and their
    /// replies go with it as they signed them.
    fn chain_step(&self, letter: &str, order: &[String], to: &[String]) -> KResult<Value> {
        let [next] = to else { return Err(invalid_params("chain")) };
        let at = order.iter().position(|f| f == next).ok_or_else(|| invalid_params("chain"))?;
        type Rep = (String, String, i64, String, Option<String>);
        let reps: Vec<Rep> = self.read(|c| {
            let mut st = c.prepare("SELECT from_key, from_name, at, payload, signed FROM letter_replies WHERE letter_id = ?1")?;
            let v = st.query_map([letter], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)))?;
            v.collect()
        })?;
        let mut before = Vec::new();
        for fp in &order[..at] {
            let Some((_, name, when, payload, Some(signed))) = reps.iter().find(|r| crate::identity::fingerprint(&r.0).as_deref() == Some(fp.as_str())).cloned() else {
                return Err(err_p(ErrorCode::Invalid, &[("reason", "chainNotAnswered")]));
            };
            let payload: Value = serde_json::from_str(&payload).unwrap_or(Value::Null);
            before.push(json!({ "who": fp, "name": name, "at": when, "response": payload.get("response").cloned().unwrap_or(Value::Null), "reply": signed }));
        }
        Ok(json!({ "of": letter, "step": at + 1, "ofTotal": order.len(), "before": before }))
    }

    /// In the handler of `letter.replied` a routing goes on by itself only as the user sent it (共-17, §2 第 11 条):
    /// the same people in the same order, to someone not sent it yet, the same pages — which may have grown inside
    /// (a review record written under a page since), but take in nothing from elsewhere.
    fn may_pass_on(&self, root: &str, pkg: &PackageFile, order: Option<&[String]>) -> KResult<()> {
        let refuse = || denied("notInRun");
        let Some(order) = order else { return Err(refuse()) };
        let Some((l, extra)) = self.read(|c| letter_with_extra(c, root))?.filter(|(l, _)| l.dir == "out") else { return Err(refuse()) };
        let was: Vec<String> = extra.pointer("/chain/order").cloned().and_then(|v| serde_json::from_value(v).ok()).unwrap_or_default();
        let sent: Vec<String> = extra.pointer("/chain/sent").cloned().and_then(|v| serde_json::from_value(v).ok()).unwrap_or_default();
        let meta = pkg.letter.as_ref().ok_or_else(refuse)?;
        let pages_then: HashSet<&String> = l.pages.keys().collect();
        let pages_now: HashSet<&String> = meta.pages.values().collect();
        if was != order || meta.to.iter().any(|t| sent.contains(t)) || !pages_then.is_subset(&pages_now) {
            return Err(refuse());
        }
        for p in pages_now.difference(&pages_then) {
            if !self.read(|c| -> rusqlite::Result<bool> {
                let mut at = store::get(c, p)?.and_then(|r| r.parent_id);
                // A tree is never this deep; the bound only ends a loop.
                for _ in 0..256 {
                    match at {
                        Some(id) if pages_then.contains(&id) => return Ok(true),
                        Some(id) => at = store::get(c, &id)?.and_then(|r| r.parent_id),
                        None => break,
                    }
                }
                Ok(false)
            })? {
                return Err(refuse());
            }
        }
        Ok(())
    }

    /// A received step of a routing: each earlier reply checked — signed by the one it names, a reply to this very
    /// letter, saying what the list says it said. What it says is shown from the signed reply.
    async fn chain_view(&self, meta: &LetterMeta, pages: &HashMap<String, String>) -> Value {
        let ch = meta.chain.clone().unwrap_or(Value::Null);
        let local: HashMap<&String, &String> = pages.iter().map(|(l, s)| (s, l)).collect();
        let mut before = Vec::new();
        for e in ch.get("before").and_then(Value::as_array).into_iter().flatten().take(MAX_PAGES) {
            let who = e.get("who").and_then(Value::as_str).unwrap_or_default().to_string();
            let claimed = e.get("response").cloned().unwrap_or(Value::Null);
            let mut item = json!({ "who": who, "name": e.get("name").and_then(Value::as_str).map(cut), "at": e.get("at").and_then(Value::as_i64), "verified": false, "response": claimed, "pages": [] });
            let bytes = e.get("reply").and_then(Value::as_str).filter(|s| s.len() <= 4 * MAX_REPLY_BYTES).and_then(onedesk_formats::keys::unhex);
            let read = match bytes {
                Some(b) => tokio::task::spawn_blocking(move || crate::packages::read_package(&b)).await.ok().and_then(Result::ok),
                None => None,
            };
            if let Some(r) = read {
                let signing = self.recheck(&r.signing);
                let m = r.pkg.letter.clone().unwrap_or_default();
                let signer = r.pkg.publisher_key.as_deref().and_then(crate::identity::fingerprint);
                let reply = m.reply.clone().unwrap_or(Value::Null);
                let response = reply.get("response").cloned().unwrap_or(Value::Null);
                let ok = matches!(signing, Signing::Valid { .. }) && r.pkg.variant == "reply" && m.in_reply_to.as_deref() == Some(meta.id.as_str()) && signer.as_deref().is_some_and(|s| crate::identity::same(s, &who)) && response == claimed;
                item["verified"] = json!(ok);
                item["name"] = json!(r.pkg.publisher_name);
                item["at"] = json!(r.pkg.published_at);
                item["response"] = response;
                if let Some(by) = self.signed_by_signing(&signing, &r.pkg.publisher_name).filter(|_| ok) {
                    item["from"] = json!(by);
                }
                let ps: Vec<Value> = reply
                    .get("pages")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(|p| {
                        let sent = p.get("page").and_then(Value::as_str)?.to_string();
                        let page = local.get(&sent).map(|l| (*l).clone())?;
                        Some(json!({ "page": page, "task": p.get("task"), "summary": p.get("summary") }))
                    })
                    .collect();
                item["pages"] = json!(ps);
            }
            before.push(item);
        }
        json!({ "of": ch.get("of"), "step": ch.get("step"), "ofTotal": ch.get("ofTotal"), "before": before })
    }

    /// A letter as this workspace knows it, found by its resource or any resource below it.
    pub(crate) fn letter_info(&self, id: &str) -> KResult<Option<Value>> {
        let mut cur = self.read(|c| store::get(c, id))?;
        let mut letter = None;
        // Stage 6 §7.4: a page of a received letter moved elsewhere still belongs to it.
        if let Some(root) = cur.as_ref().filter(|r| r.origin == ORIGIN_COPY).and_then(|r| r.origin_ref.clone()) {
            letter = self.read(|c| letter_by_resource(c, &root))?;
        }
        while let Some(r) = cur.filter(|_| letter.is_none()) {
            if let Some(l) = self.read(|c| letter_by_resource(c, &r.id))? {
                letter = Some(l);
                break;
            }
            cur = match r.parent_id {
                Some(p) => self.read(|c| store::get(c, &p))?,
                None => None,
            };
        }
        let Some(l) = letter else { return Ok(None) };
        let who = |key: &Option<String>, name: &str| key.as_ref().map(|k| json!(self.signed_by(k, name))).unwrap_or(Value::Null);
        let to: Vec<Value> = l
            .to
            .iter()
            .map(|fp| {
                let c = self.read(|c| c.query_row("SELECT name, json_extract(body, '$.checked') FROM resources WHERE kind = ?1 AND deleted_at IS NULL AND json_extract(body, '$.fingerprint') = ?2", params![store::KIND_CONTACT, fp], |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<bool>>(1)?))).optional()).ok().flatten();
                json!({ "fingerprint": fp, "name": c.as_ref().map(|x| x.0.clone()), "checked": c.and_then(|x| x.1).unwrap_or(false) })
            })
            .collect();
        // With each page's name: pages are mostly other plugins' kinds, which the letters plugin cannot read, and a
        // filed one is no longer below the letter.
        let pages: Vec<Value> = l
            .pages
            .iter()
            .map(|(local, sent)| {
                let name = self.read(|c| store::get(c, local)).ok().flatten().map(|r| r.name);
                json!({ "id": local, "sent": sent, "name": name })
            })
            .collect();
        let mut out = json!({ "id": l.id, "dir": l.dir, "resource": l.resource_id, "from": who(&l.peer_key, &l.peer_name), "subject": l.subject, "comment": l.comment,
                              "due": l.due, "to": to, "tasks": l.tasks, "pages": pages, "at": l.at });
        // Stage 6 §7 (D573): the pages to keep with what they are, whether a receipt is asked, the issuer's stamps.
        if let Some((_, extra)) = self.read(|c| letter_with_extra(c, &l.resource_id))? {
            out["kept"] = extra.get("kept").cloned().unwrap_or(json!([]));
            out["receipt"] = json!(extra.get("receipt").and_then(Value::as_bool).unwrap_or(false));
            // Stage 7 §6.6 (D723): an invitation, and whether this copy has joined that book.
            if let Some(i) = extra.get("invite").filter(|v| v.is_object()) {
                out["invite"] = i.clone();
                let unit = i.get("unit").and_then(Value::as_str).unwrap_or_default().to_string();
                let joined: bool = self.read(|c| c.query_row("SELECT EXISTS(SELECT 1 FROM unit_share WHERE unit = ?1 AND left_at IS NULL)", [&unit], |r| r.get(0)))?;
                out["invite"]["joined"] = json!(joined);
            }
            // Stage 6 §8.3 (D574): a filing — nobody signed it; where it came from.
            if let Some(src) = extra.get("source").filter(|v| v.is_object()) {
                out["source"] = src.clone();
                out["filed"] = json!(true);
            }
            let mut stamped = Vec::new();
            for local in l.pages.keys() {
                let Some(row) = self.read(|c| store::get(c, local))? else { continue };
                if let Some(st) = self.letter_stamps_of(&row)? {
                    stamped.push(json!({ "page": local, "parent": row.parent_id, "stamps": st }));
                }
            }
            out["stamps"] = Value::Array(stamped);
            // Stage 6 §11.3 (D581): a routing — sent: its people in order and who has been sent it; received: the
            // step it is and the earlier people's replies, each checked against their signature.
            if let Some(c) = extra.get("chain") {
                out["chain"] = c.clone();
            }
            // Stage 6.5 (D695): a call's public part (without its ballot key: nothing a page needs), how it came.
            if let Some(c) = extra.get("call").filter(|c| c.is_object()) {
                let mut c = c.clone();
                if let Some(m) = c.as_object_mut() {
                    m.remove("ballotKey");
                }
                out["call"] = c;
            }
            if let Some(v) = extra.get("via").filter(|v| v.is_object()) {
                out["via"] = v.clone();
            }
        }
        if l.dir == "out" {
            type Rep = (String, String, i64, String);
            let reps: Vec<Rep> = self.read(|c| {
                let mut st = c.prepare("SELECT from_key, from_name, at, payload FROM letter_replies WHERE letter_id = ?1 ORDER BY at")?;
                let v = st.query_map([&l.id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?;
                v.collect()
            })?;
            // Stage 6.5 (D711): a call taking one answer each — how many ballots were given and used.
            if out.pointer("/call/answer/anonymous").and_then(Value::as_str) == Some("ballot") {
                out["ballots"] = self.ballot_counts(&l.id)?;
            }
            out["replies"] = Value::Array(
                reps.into_iter()
                    .map(|(k, n, at, p)| {
                        let payload: Value = serde_json::from_str(&p).unwrap_or(Value::Null);
                        json!({ "from": reply_from(self.signed_by(&k, &n), &payload), "at": at, "pages": payload.get("pages"), "response": payload.get("response") })
                    })
                    .collect(),
            );
        }
        Ok(Some(out))
    }

    /* ------------------------------------------------------------------ letter.inspect / letter.receive */

    pub(crate) async fn handle_letters(&self, m: &str, params: Value) -> KResult<Value> {
        let path = params.get("path").and_then(Value::as_str).ok_or_else(|| invalid_params("path"))?.to_string();
        let bytes = tokio::task::spawn_blocking(move || read_letter_file(&path)).await.map_err(internal)??;
        let parent = params.get("parent").and_then(Value::as_str).map(String::from);
        self.letter_bytes(m == method5::LETTER_INSPECT, bytes, parent, None, None, None).await
    }

    /// Stage 6 §6.4: a letter or reply that came through a mailbox, taken: `from`, the sender its name says (compact
    /// root), must be who signed it (`badSender`).
    pub(crate) async fn letter_from_bytes(&self, bytes: Vec<u8>, parent: Option<String>, from: Option<&str>, mailbox: Option<&str>) -> KResult<Value> {
        self.letter_bytes(false, bytes, parent, from, mailbox, None).await
    }

    /// Stage 6.5 (D696): a letter a plugin handed over (`via`: how it came), taken.
    pub(crate) async fn letter_bytes_via(&self, bytes: Vec<u8>, parent: Option<String>, via: Option<Value>) -> KResult<Value> {
        self.letter_bytes(false, bytes, parent, None, None, via).await
    }

    /// `letter.inspect` (`inspect`) or `letter.receive` of a letter file's bytes.
    async fn letter_bytes(&self, inspect: bool, bytes: Vec<u8>, parent: Option<String>, from: Option<&str>, mailbox: Option<&str>, via: Option<Value>) -> KResult<Value> {
        // A readable letter (D595, public specification §25): the letter embedded in it, taken as any other.
        let from_pdf = bytes.starts_with(b"%PDF-");
        let bytes = if from_pdf { onedesk_formats::readable::unwrap(&bytes).map_err(format_error)? } else { bytes };
        // Sealed (stage 6 §6.2): opened with this device's receiving key; not for it, or changed: `notForYou`.
        let sealed = match envelope::header(&bytes) {
            Ok(_) => true,
            Err(e) if e.reason.is_too_new() => return Err(format_error(e)),
            Err(_) => false,
        };
        // 8-0 §8.4: the lock this device's item used; opened after it was retired, the panel says so (§8.2).
        let mut suite: Option<String> = None;
        let bytes = if sealed {
            let opened = match self.person_store().and_then(|s| s.device_box().ok()) {
                Some(b) => match envelope::open_saying(&bytes, &b) {
                    Ok(x) => Some(x),
                    // This device's item in a lock a newer OneDesk knows: "update first", as a signature would say.
                    Err(e) if e.reason.is_too_new() => return Err(format_error(e)),
                    Err(_) => None,
                },
                None => None,
            };
            match opened {
                Some((b, used)) => {
                    suite = Some(used);
                    b
                }
                None if inspect => {
                    return Ok(json!({ "kind": "letter", "subject": "", "comment": "", "due": null, "tasks": 0, "pages": 0, "from": null, "fromName": "",
                                      "sentAt": 0, "inReplyTo": null, "refused": "notForYou", "sealed": true, "places": [] }));
                }
                None => return Err(invalid("notForYou")),
            }
        } else {
            bytes
        };
        // As signed (a reply is kept so, for a routing to pass on, D581).
        let signed = onedesk_formats::keys::hex(&bytes);
        // 7-0 §6.2 (D600): the original, as signed (after its envelope), kept once it is taken.
        let original = bytes.clone();
        let mut read = tokio::task::spawn_blocking(move || crate::packages::read_package(&bytes)).await.map_err(internal)??;
        read.signing = self.recheck(&read.signing);
        // A signature in a newer way: "update OneDesk first" (stage 1 §3.8).
        if matches!(&read.signing, Signing::Invalid { why } if why.is_too_new()) {
            return Err(crate::packages::signing_error(&read.signing).unwrap_or_else(|| invalid("badSignature")));
        }
        let check = self.letter_check(&read)?;
        let read_signing = read.signing.clone();
        let ReadPackage { pkg, blobs, .. } = read;
        if inspect {
            let mut info = check.info;
            info["sealed"] = json!(sealed);
            if let Some(used) = &suite {
                info["suite"] = json!(used);
                if self.algorithms().retired_from(used).is_some_and(|since| now_ms() >= since) {
                    info["weakSuite"] = json!(true);
                }
            }
            if from_pdf {
                info["readable"] = json!(true);
            }
            return Ok(info);
        }
        // Through a mailbox: the name says who sent it; it must be who signed it (before anything else is said of it).
        if let Some(f) = from {
            let signer = pkg.publisher_key.as_deref().and_then(crate::identity::fingerprint);
            // Stage 6.5 §9.5 (D702): an unnamed file (`anon-`) must be an anonymous reply.
            let anonymous = pkg.variant == "reply" && pkg.letter.as_ref().is_some_and(|m| m.anonymous.is_some());
            if f.is_empty() != anonymous || (!f.is_empty() && check.refused.as_deref() != Some("badSignature") && !signer.as_deref().is_some_and(|s| crate::identity::same(s, f))) {
                return Err(invalid("badSender"));
            }
        }
        // Stage 6.5 §8.3 (D700): nothing of a person blocked is taken, whichever way it came (said before anything else
        // of a file truly theirs).
        let signer_fp = pkg.publisher_key.as_deref().and_then(crate::identity::fingerprint).unwrap_or_default();
        if matches!(read_signing, Signing::Valid { .. }) && self.is_blocked(&signer_fp) {
            return Err(invalid("blocked"));
        }
        if let Some(why) = check.refused {
            return Err(err_p(ErrorCode::Invalid, &[("reason", &why)]));
        }
        // §8.2 (D699): a letter a stranger put into the mailbox is only looked at from outside; the round holds it.
        if from.is_some_and(|f| !f.is_empty()) && pkg.variant == "letter" && self.is_stranger(&signer_fp) {
            let m = pkg.letter.clone().unwrap_or_default();
            let s = crate::strangers::Stranger { fingerprint: signer_fp, key: pkg.publisher_key.clone().unwrap_or_default(), name: pkg.publisher_name.clone(), subject: m.subject, tasks: m.tasks.len() };
            return Ok(s.json());
        }
        let key = pkg.publisher_key.clone().unwrap_or_default();
        let meta = pkg.letter.clone().unwrap_or_default();
        // Stage 6.5 §9.3 (D711): a request for a ballot, answered by itself; the answer to one this person asked.
        if pkg.variant == "reply" {
            match meta.ballot.as_ref().and_then(onedesk_formats::call::read_ballot) {
                Some(onedesk_formats::call::Ballot::Ask(ask)) => return Box::pin(self.ballot_issue(&meta, &read_signing, &pkg.publisher_name, &ask, mailbox)).await,
                Some(b @ (onedesk_formats::call::Ballot::Issued(_) | onedesk_formats::call::Ballot::Refused(_))) => return Box::pin(self.ballot_back(&meta, b)).await,
                _ => {}
            }
        }
        if pkg.variant == "reply" {
            let out = self.take_reply(&pkg, &meta, &key, signed, &crate::blobs::hash(&original)).await?;
            if let Some(rid) = out.get("resource").and_then(Value::as_str) {
                self.keep_original(Actor::User, crate::originals::REPLY_IN, rid, &original).await?;
            }
            self.learn_from(&read_signing).await;
            return Ok(out);
        }
        // Stage 6 §9.5 (D577): a reader's proposal of changes to this workspace's book.
        if pkg.variant == "proposal" {
            let out = self.take_proposal(&pkg, &meta, &key, mailbox).await?;
            if let Some(rid) = out.get("resource").and_then(Value::as_str) {
                self.keep_original(Actor::User, crate::originals::PROPOSAL_IN, rid, &original).await?;
            }
            self.learn_from(&read_signing).await;
            return Ok(out);
        }
        let parent = match parent {
            Some(p) => p,
            None => match check.places.as_slice() {
                [only] => only.clone(),
                _ => return Err(invalid("noInbox")),
            },
        };
        if !check.places.contains(&parent) {
            return Err(invalid("noInbox"));
        }
        // The letter's ids are its own (`local_id`); which page was which where it was sent from comes with it.
        let rows: Vec<PackRow> = pkg.resources.clone();
        let ids: HashSet<&str> = rows.iter().map(|r| r.id.as_str()).collect();
        let pages: HashMap<String, String> = meta.pages.iter().filter(|(k, _)| ids.contains(k.as_str())).map(|(k, v)| (k.clone(), v.clone())).collect();
        let sealed = pkg.sealed.clone();
        // Each image was checked against its name as the file was read.
        let mut infos = Vec::new();
        for (_, b) in &blobs {
            infos.push(crate::blobs::prepare(&self.ws.dir, b)?);
        }
        let versions = pkg.resources.iter().map(|r| (r.kind.clone(), self.registry.kind(&r.kind).map(|(p, _)| p.version.clone()))).collect();
        let root = pkg.root.clone();
        let mut meta = meta;
        if meta.chain.is_some() {
            meta.chain = Some(self.chain_view(&meta, &pages).await);
        }
        let plan = LetterPlan { meta: meta.clone(), from_key: key.clone(), from_name: pkg.publisher_name.clone(), parent: parent.clone(), rows, root: root.clone(), versions, blobs: infos, sealed: sealed.clone(), pages, via, targets: pkg.targets.clone() };
        self.execute(Actor::User, Command::ReceiveLetter(Box::new(plan))).await?;
        self.keep_original(Actor::User, crate::originals::LETTER_IN, &root, &original).await?;
        for s in &sealed {
            self.secret_set(&crate::packages::sealed_secret(&s.resource, &s.field), &s.value, false).await?;
        }
        self.contact_put(&key, &pkg.publisher_name, "", "letter", None, None, None).await?;
        self.learn_from(&read_signing).await;
        if let Some(r) = self.read(|c| store::get(c, &parent))? {
            if let Some((pid, _)) = crate::manifest::Registry::split(&r.kind) {
                self.deliver(pid, EVENT_RECEIVED, json!({ "letter": root, "parent": parent }));
            }
        }
        Ok(json!({ "resource": root }))
    }

    /// `original`: the digest of the reply's original, kept once it is taken (7-0 §6); the events carry it (6.5 K8, D704).
    async fn take_reply(&self, pkg: &PackageFile, meta: &LetterMeta, key: &str, signed: String, original: &str) -> KResult<Value> {
        let sent = meta.in_reply_to.clone().unwrap_or_default();
        let letter = self.read(|c| letter_by_id(c, &sent, "out"))?.ok_or_else(|| invalid("noLetter"))?;
        let mut payload = meta.reply.clone().unwrap_or(Value::Null);
        // Stage 6.5 (D702): an anonymous reply is kept by its one-time key, marked so; nothing says who.
        let anonymous = meta.anonymous.is_some();
        let mark = match meta.ballot.as_ref().and_then(onedesk_formats::call::read_ballot) {
            Some(onedesk_formats::call::Ballot::Use { sig, .. }) => Some(onedesk_formats::ballot::mark(&sig)),
            _ => None,
        };
        if anonymous && payload.is_object() {
            payload["anonymous"] = match &mark {
                // What the caller's pages show of it: "anonymous · ballot #a3f9".
                Some(m) => json!({ "ballot": m.get(..4).unwrap_or_default() }),
                None => json!({}),
            };
        }
        if let Some(m) = mark {
            self.execute(Actor::User, Command::Ballot { letter: sent.clone(), person: None, mark: Some(m) }).await?;
        }
        self.execute(Actor::User, Command::Reply { letter: letter.id.clone(), from_key: key.to_string(), from_name: pkg.publisher_name.clone(), payload: payload.clone(), signed: Some(signed) }).await?;
        // Stage 6 §9.6 (D577): the publisher's answer to a proposal this reader sent.
        if self.is_proposal_letter(&letter) {
            self.take_proposal_answer(&letter.resource_id, &payload).await?;
            return Ok(json!({ "resource": letter.resource_id }));
        }
        let from = reply_from(self.signed_by(key, &pkg.publisher_name), &payload);
        if let Some(r) = self.read(|c| store::get(c, &letter.resource_id))? {
            if let Some((pid, _)) = crate::manifest::Registry::split(&r.kind) {
                self.deliver(pid, EVENT_REPLIED, json!({ "letter": r.id, "from": from, "response": payload.get("response"), "original": original }));
            }
        }
        // Each page's role takes what came back for it.
        for p in payload.get("pages").and_then(Value::as_array).into_iter().flatten() {
            let Some(page) = p.get("page").and_then(Value::as_str) else { continue };
            if !letter.pages.contains_key(page) {
                continue;
            }
            if let Some(r) = self.read(|c| store::get(c, page))? {
                if let Some((pid, _)) = crate::manifest::Registry::split(&r.kind) {
                    self.deliver(pid, EVENT_REPLY, json!({ "letter": letter.resource_id, "page": page, "task": p.get("task"), "data": p.get("data"), "summary": p.get("summary"), "from": from, "original": original }));
                }
            }
        }
        Ok(json!({ "resource": letter.resource_id }))
    }

    /// What a letter or reply file is, whether it may be taken, and where a letter may go.
    fn letter_check(&self, read: &ReadPackage) -> KResult<Checked> {
        let pkg = &read.pkg;
        let meta = pkg.letter.clone().unwrap_or_default();
        // Letters and replies are always signed (spec §13.3): unsigned is refused like a wrong signature.
        let signed = matches!(read.signing, Signing::Valid { .. });
        let mine = self.me()?;
        let from = if signed { self.signed_by_signing(&read.signing, &pkg.publisher_name) } else { None };
        let fp = pkg.publisher_key.as_deref().and_then(crate::identity::fingerprint).unwrap_or_default();
        let places: Vec<(String, String)> = self.letter_places(pkg.resources.first().map(|r| r.kind.as_str()))?;
        let mut sent_subject = None;
        let refused: Option<&str> = if !matches!(pkg.variant.as_str(), "letter" | "reply" | "proposal") || pkg.letter.is_none() || (pkg.variant == "proposal") != meta.proposal.is_some() {
            Some("badPackage")
        } else if !signed {
            Some("badSignature")
        } else if mine.is_none() {
            Some("noIdentity")
        } else if pkg.publisher_key.as_deref().is_some_and(|k| self.is_mine(k)) {
            Some("ownPackage")
        } else if pkg.variant == "proposal" {
            // Stage 6 §9.5 (D577): to this workspace's person, once, about its own resources, from whom it takes them.
            let roots = self.my_roots();
            if !meta.to.iter().any(|t| roots.contains(t)) {
                Some("notForYou")
            } else if self.proposal_received(&meta.id)? {
                Some("alreadyReceived")
            } else {
                self.proposal_refusal(&meta, pkg.publisher_key.as_deref().unwrap_or_default(), &pkg.publisher_name)?
            }
        } else if pkg.variant == "letter" {
            // Stage 2: addressed to a root; one we were before counts too.
            let roots = self.my_roots();
            if !meta.to.is_empty() && !meta.to.iter().any(|t| roots.contains(t)) {
                Some("notForYou")
            } else if self.read(|c| letter_by_id(c, &meta.id, "in"))?.is_some() {
                Some("alreadyReceived")
            } else if meta.call.as_ref().is_some_and(|c| onedesk_formats::call::read_call(c).ok().is_none_or(|c| onedesk_formats::call::check_call(&c, meta.to.is_empty()).is_err())) {
                // Stage 6.5 (D695): a call that does not keep its own rules is not taken.
                Some("badCall")
            } else if places.is_empty() {
                Some("noInbox")
            } else {
                None
            }
        } else {
            let back = meta.ballot.as_ref().and_then(onedesk_formats::call::read_ballot).filter(|b| matches!(b, onedesk_formats::call::Ballot::Issued(_) | onedesk_formats::call::Ballot::Refused(_)));
            if back.is_some() {
                // Stage 6.5 §9.3 (D711): the caller's answer to this person's request for a ballot, about a letter received.
                match self.read(|c| letter_by_id(c, meta.in_reply_to.as_deref().unwrap_or(""), "in"))? {
                    None => Some("noLetter"),
                    Some(l) if !l.peer_key.as_deref().and_then(crate::identity::fingerprint).is_some_and(|p| crate::identity::same(&p, &fp)) => Some("badSender"),
                    Some(l) => {
                        sent_subject = Some(l.subject);
                        None
                    }
                }
            } else {
            match self.read(|c| letter_by_id(c, meta.in_reply_to.as_deref().unwrap_or(""), "out"))? {
                None => Some("noLetter"),
                Some(l) => match self.reply_refusal(&l, &meta, pkg.publisher_key.as_deref().unwrap_or_default(), &read.signing)? {
                    Some(why) => Some(why),
                    // A request for a ballot is checked against who may answer when it is answered.
                    None if meta.anonymous.is_none() && meta.ballot.is_none() && !l.to.is_empty() && !l.to.contains(&fp) => Some("notRecipient"),
                    None => {
                        sent_subject = Some(l.subject);
                        None
                    }
                },
            }
            }
        };
        let from = if meta.anonymous.is_some() && pkg.variant == "reply" { Some(SignedBy { name: String::new(), fingerprint: String::new(), known: "anonymous".into(), device_name: None, via: None, mark: None }) } else { from };
        let tasks = meta.tasks.len();
        let info = json!({
            "kind": pkg.variant, "subject": meta.subject, "comment": meta.comment, "due": meta.due, "tasks": tasks,
            "pages": pkg.resources.len().saturating_sub(1), "from": from, "fromName": pkg.publisher_name, "sentAt": pkg.published_at,
            "inReplyTo": sent_subject, "refused": refused,
            "places": places.iter().map(|(id, name)| json!({ "id": id, "name": name })).collect::<Vec<_>>(),
        });
        Ok(Checked { info, refused: refused.map(String::from), places: places.into_iter().map(|(id, _)| id).collect() })
    }

    /// Stage 6.5 §9.3–§9.4 (D702, D710, D711): whether a reply to `sent` may be taken as its call says: an anonymous
    /// one only when the call takes them, signed by the one-time key it names (directly: no device, no card); a signed
    /// one only when the call takes signed answers; with a call taking one answer each, an answer only with a ballot
    /// stamped for this letter and its one-time key, not used before, and a request for one only signed.
    fn reply_refusal(&self, sent: &LetterRow, meta: &LetterMeta, key: &str, signing: &Signing) -> KResult<Option<&'static str>> {
        use onedesk_formats::call::Ballot;
        let call = self.read(|c| letter_with_extra(c, &sent.resource_id))?.and_then(|(_, x)| x.get("call").cloned()).and_then(|c| onedesk_formats::call::read_call(&c).ok());
        let way = call.as_ref().map(|c| c.answer.anonymous.as_str()).unwrap_or("no");
        let ballot = meta.ballot.as_ref().map(onedesk_formats::call::read_ballot);
        if let Some(Some(Ballot::Ask(_))) = &ballot {
            return Ok((way != "ballot" || meta.anonymous.is_some()).then_some("badBallot"));
        }
        match &meta.anonymous {
            None if call.as_ref().is_some_and(|c| !c.answer.signed) => return Ok(Some("signedNotAllowed")),
            None => {}
            Some(a) => {
                if !matches!(way, "open" | "ballot") {
                    return Ok(Some("anonymousNotAllowed"));
                }
                let direct = matches!(signing, Signing::Valid { by: None, .. });
                if !direct || onedesk_formats::call::anonymous_key(a).as_deref() != Some(key) {
                    return Ok(Some("badSignature"));
                }
            }
        }
        if way != "ballot" {
            return Ok(ballot.is_some().then_some("badBallot"));
        }
        let Some(Some(Ballot::Use { key: one, sig })) = ballot else { return Ok(Some("badBallot")) };
        let call_key = call.and_then(|c| c.ballot_key).unwrap_or_default();
        // An anonymous answer is signed by the very key its ballot was stamped for.
        if meta.anonymous.is_some() && one != key {
            return Ok(Some("badBallot"));
        }
        // Checking a stamp is quick (a fraction of a millisecond); only making the key is slow.
        if !onedesk_formats::ballot::check(&call_key, &sent.id, &one, &sig) {
            return Ok(Some("badBallot"));
        }
        if crate::ballots::used(self, &sent.id, &onedesk_formats::ballot::mark(&sig))? {
            return Ok(Some("ballotUsed"));
        }
        Ok(None)
    }

    /// The resources a letter may be put under: of a kind that takes letters. 7-0 §8.4 (D632): a letter whose root is of a
    /// plugin with kinds that take its own letters (`letters: "own"`) goes only there; the others never do.
    fn letter_places(&self, root_kind: Option<&str>) -> KResult<Vec<(String, String)>> {
        use crate::manifest::LetterPlace;
        let owner = root_kind.and_then(crate::manifest::Registry::split).map(|(p, _)| p.to_string());
        let mut own = Vec::new();
        let mut any = Vec::new();
        for p in self.registry.plugins() {
            if !self.plugin_enabled(&p.id) {
                continue;
            }
            for k in &p.manifest.contributes.kinds {
                let into = match k.letters {
                    LetterPlace::Any => &mut any,
                    LetterPlace::Own if owner.as_deref() == Some(p.id.as_str()) => &mut own,
                    _ => continue,
                };
                for r in self.read(|c| store::of_kind(c, &p.full(&k.id)))? {
                    into.push((r.id, r.name));
                }
            }
        }
        let own_kinds = owner.as_deref().and_then(|o| self.registry.plugin(o)).is_some_and(|p| p.manifest.contributes.kinds.iter().any(|k| k.letters == LetterPlace::Own));
        Ok(if own_kinds { own } else { any })
    }
}

struct Checked {
    info: Value,
    refused: Option<String>,
    places: Vec<String>,
}

/// A `letters` row as a journal side record (stage 4 §9.3, `aux letter`).
pub fn letter_json(l: &LetterRow) -> Value {
    json!({ "id": l.id, "dir": l.dir, "resource": l.resource_id, "peerKey": l.peer_key, "peerName": l.peer_name, "subject": l.subject,
            "comment": l.comment, "due": l.due, "to": l.to, "tasks": l.tasks, "pages": l.pages, "at": l.at })
}

/// The `letters` row (`op`: what it is audited as).
pub fn write_letter(c: &Connection, l: &LetterRow) -> rusqlite::Result<()> {
    c.execute(
        &format!(
            "INSERT INTO letters ({LETTER_COLUMNS}) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)
             ON CONFLICT(id, dir) DO UPDATE SET resource_id = excluded.resource_id, subject = excluded.subject, comment = excluded.comment, due = excluded.due,
             to_json = excluded.to_json, tasks_json = excluded.tasks_json, pages_json = excluded.pages_json, at = excluded.at"
        ),
        params![l.id, l.dir, l.resource_id, l.peer_key, l.peer_name, l.subject, l.comment, l.due, json!(l.to).to_string(), json!(l.tasks).to_string(), json!(l.pages).to_string(), l.at],
    )?;
    Ok(())
}

pub fn write_reply(c: &Connection, letter: &str, from_key: &str, from_name: &str, payload: &Value, at: i64, signed: Option<&str>) -> rusqlite::Result<()> {
    c.execute(
        "INSERT INTO letter_replies (letter_id, from_key, from_name, at, payload, signed) VALUES (?1, ?2, ?3, ?4, ?5, ?6)
         ON CONFLICT(letter_id, from_key) DO UPDATE SET from_name = excluded.from_name, at = excluded.at, payload = excluded.payload, signed = excluded.signed",
        params![letter, from_key, from_name, at, payload.to_string(), signed],
    )?;
    Ok(())
}

/// The devices of a person that are not revoked and receive (D920: not a browser of the web version): (device id,
/// root, receiving key).
pub(crate) fn live_devices(p: &onedesk_formats::card2::Person) -> Vec<(String, String, String)> {
    p.devices
        .values()
        .filter(|(d, _)| p.revoked_at("device", &d.device).is_none() && d.receives())
        .map(|(d, _)| (d.device.clone(), d.root.clone(), d.box_key.clone()))
        .collect()
}

/// Stage 6.5 (D703): the keychain name of a call's ballot key (the caller's).
/// How a reply goes (`reply_way`): its one-time key and when (anonymous), its ballot.
pub(crate) struct Way {
    pub anon: Option<(crate::person::SeedSigner, Option<i64>)>,
    pub ballot: Option<Value>,
}

/// Who a reply is from, as plugins see it: the signer, or for an anonymous reply `{ anonymous: true, ballot? }` (D702).
fn reply_from(by: SignedBy, payload: &Value) -> Value {
    match payload.get("anonymous") {
        Some(a) => {
            let mut v = json!({ "anonymous": true });
            if let Some(b) = a.get("ballot") {
                v["ballot"] = b.clone();
            }
            v
        }
        None => serde_json::to_value(by).unwrap_or(Value::Null),
    }
}

/// Stage 6.5 §9.4 (D702): what an anonymous reply says it is published by (no workspace, no name).
pub const ANON_PUBLISHER: &str = "anonymous";

/// Stage 6.5 §9.5 (§0.4): when an anonymous reply goes through a mailbox — a random time 1 to 24 hours from now, never
/// past the end of the due date (`YYYY-MM-DD`, UTC); never before now.
pub(crate) fn later(due: Option<&str>) -> i64 {
    const HOUR: i64 = 3600 * 1000;
    let mut b = [0u8; 8];
    let _ = getrandom::fill(&mut b);
    let now = now_ms();
    let at = now + HOUR + (u64::from_le_bytes(b) % (23 * HOUR as u64)) as i64;
    let end = due.and_then(|d| {
        let mut it = d.get(..10)?.split('-');
        let (y, m, dd) = (it.next()?.parse().ok()?, it.next()?.parse().ok()?, it.next()?.parse().ok()?);
        Some((crate::retention::days_from_civil(y, m, dd) + 1) * 24 * HOUR - 1)
    });
    end.map_or(at, |e| at.min(e)).max(now)
}

pub(crate) fn ballot_secret(letter: &str) -> String {
    format!("ballot.{letter}")
}

/// Cannot seal for someone whose card is not here (only their key): say who.
pub(crate) fn no_card(name: &str) -> ProtocolError {
    err_p(ErrorCode::Invalid, &[("reason", "noCard"), ("name", name)])
}

/// A letter file's bytes (sealed or not), as big as a package may be.
fn read_letter_file(path: &str) -> KResult<Vec<u8>> {
    let meta = std::fs::metadata(path).map_err(|_| not_found("file"))?;
    // A readable letter (a PDF) may be bigger than the letter it carries.
    let pdf = std::path::Path::new(path).extension().is_some_and(|e| e.eq_ignore_ascii_case("pdf"));
    let most = if pdf { onedesk_formats::readable::MAX_PDF_BYTES as u64 } else { crate::packages::MAX_PACKAGE_BYTES + 64 * 1024 };
    if !meta.is_file() || meta.len() > most {
        return Err(invalid("badPackage"));
    }
    std::fs::read(path).map_err(|_| not_found("file"))
}
