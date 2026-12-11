//! Stage 6 §9 (书-16, 共-15, D577): a reader proposes changes to a book they hold as a read-only copy, and mails them
//! to its publisher — as a proofreader marks up the proofs and posts them back. While proposing, the copy's pages are
//! editable; saving writes nothing into the copy but goes into one unsent proposal for the whole copy (`core:proposal`,
//! status `draft`, with `outgoing`), kept in the kernel's group “sent by me” of the tree of proposals. Sent, it is a
//! letter of variant `proposal`, signed and sealed for the publisher (through a mailbox or a file). The publisher takes
//! it as an ordinary proposal by `person:<fingerprint>` (checked: their own resources only, `notYours`; whose they take,
//! the workspace setting `proposals.from`) and reviews it as any other; when it is decided, the answer goes back as a
//! reply (`proposals.reply`: by itself through the mailbox it came by, when asked, or never), and the reader's
//! proposal shows what was accepted. Copies keep the publisher's ids, so the items need no translating.

use std::collections::BTreeMap;

use onedesk_protocol::*;
use rusqlite::OptionalExtension;
use serde_json::{json, Value};

use crate::kernel::Inner;
use crate::letters::{cut, letter_by_id, no_card, LetterMeta, LetterRow};
use crate::packages::{write_package, PackageFile};
use crate::pipeline::{Actor, Command, NewResource};
use crate::proposals::{MAX_COMMENT, MAX_ITEMS, STATUS_PENDING};
use crate::store::{self, Row};
use crate::util::*;

/// The kernel's group of the proposals this reader made (named for the shell to say in its language).
pub const SENT_GROUP: &str = "core:proposals.sent";
pub const STATUS_DRAFT: &str = "draft";
pub const STATUS_SENT: &str = "sent";
/// Workspace settings (configuration parameters): whose proposals are taken — `anyone` (the default), `contacts`
/// (people in the contacts), `nobody`; and the answer after a review — `auto` (the default: by itself, through the
/// mailbox it came by), `ask` (the user sends it), `off`.
pub const CONFIG_FROM: &str = "proposals.from";
pub const CONFIG_REPLY: &str = "proposals.reply";

type Obj = serde_json::Map<String, Value>;

fn obj(v: Option<&Value>) -> Obj {
    v.and_then(Value::as_object).cloned().unwrap_or_default()
}

fn s_of(m: &Obj, k: &str) -> String {
    m.get(k).and_then(Value::as_str).unwrap_or_default().to_string()
}

fn u_of(m: &Obj, k: &str) -> u32 {
    m.get(k).and_then(Value::as_u64).unwrap_or(0) as u32
}

/// How many places a proposal's items change (fields; a delete or a create counts one).
fn places(items: &[Value]) -> u32 {
    items.iter().map(|i| i.get("changes").and_then(Value::as_object).map_or(1, |c| c.len().max(1)) as u32).sum()
}

impl Inner {
    pub(crate) async fn handle_proposal_mail(&self, m: &str, params: Value) -> KResult<Value> {
        let v = |r: KResult<Value>| r;
        match m {
            method_s6::PROPOSAL_START => {
                let p: ProposalStartParams = crate::kernel::parse(params)?;
                v(serde_json::to_value(self.proposal_start(&p.resource_id).await?).map_err(internal))
            }
            method_s6::PROPOSAL_DRAFT_EDIT => {
                let p: ProposalDraftEditParams = crate::kernel::parse(params)?;
                v(serde_json::to_value(self.proposal_draft_edit(p).await?).map_err(internal))
            }
            method_s6::PROPOSAL_SEND => {
                let p: ProposalSendParams = crate::kernel::parse(params)?;
                v(serde_json::to_value(self.proposal_send(p).await?).map_err(internal))
            }
            method_s6::PROPOSAL_DISCARD => {
                let p: ProposalIdParams = crate::kernel::parse(params)?;
                self.proposal_discard(&p.id).await?;
                Ok(Value::Null)
            }
            method_s6::PROPOSAL_REPLY => {
                let p: ProposalReplyParams = crate::kernel::parse(params)?;
                v(serde_json::to_value(self.proposal_reply(&p.id, p.route).await?).map_err(internal))
            }
            _ => Err(err_p(ErrorCode::UnknownMethod, &[("method", m)])),
        }
    }

    /// The root of the published copy a resource is in (a read-only copy imported from a package).
    fn copy_root_of(&self, id: &str) -> KResult<String> {
        let row = self.read(|c| store::get(c, id))?.ok_or_else(|| not_found("resource"))?;
        let root = row.origin_ref.clone().filter(|_| row.origin == store::ORIGIN_COPY).ok_or_else(|| invalid("notCopy"))?;
        self.copy_info(Some(&root))?.ok_or_else(|| invalid("notCopy"))?;
        Ok(root)
    }

    /// The unsent proposal for a copy (one at most).
    pub(crate) fn draft_for(&self, root: &str) -> KResult<Option<Row>> {
        let id: Option<String> = self.read(|c| {
            c.query_row(
                "SELECT id FROM resources WHERE kind = ?1 AND deleted_at IS NULL AND json_extract(body, '$.status') = ?2 AND json_extract(body, '$.outgoing.copy') = ?3 LIMIT 1",
                rusqlite::params![store::KIND_PROPOSAL, STATUS_DRAFT, root],
                |r| r.get(0),
            )
            .optional()
        })?;
        match id {
            Some(id) => self.read(|c| store::get(c, &id)),
            None => Ok(None),
        }
    }

    /// Stage 6 §9.2: whether a page of a copy is being edited into a proposal: what the shell is told, and this
    /// resource's changes so far (shown as its values).
    pub(crate) fn proposing_for(&self, r: &Row) -> Option<(ProposingInfo, JsonMap)> {
        let root = r.origin_ref.clone().filter(|_| r.origin == store::ORIGIN_COPY)?;
        let draft = self.draft_for(&root).ok().flatten()?;
        let items = draft.body.get("items").and_then(Value::as_array).cloned().unwrap_or_default();
        let mine = items.iter().find(|i| i.get("id").and_then(Value::as_str) == Some(r.id.as_str())).map(|i| obj(i.get("changes"))).unwrap_or_default();
        let out = obj(draft.body.get("outgoing"));
        Some((ProposingInfo { proposal: draft.id.clone(), title: s_of(&out, "copyTitle"), count: places(&items) }, mine.into_iter().collect()))
    }

    /// The kernel's group “sent by me” in the tree of proposals (made the first time).
    async fn sent_group(&self) -> KResult<String> {
        let found: Option<String> = self.read(|c| {
            c.query_row(
                "SELECT id FROM resources WHERE kind = ?1 AND tree = ?2 AND parent_id IS NULL AND name = ?3 AND deleted_at IS NULL LIMIT 1",
                rusqlite::params![store::KIND_GROUP, store::TREE_PROPOSALS, SENT_GROUP],
                |r| r.get(0),
            )
            .optional()
        })?;
        if let Some(id) = found {
            return Ok(id);
        }
        let n = NewResource {
            kind: store::KIND_GROUP.into(),
            tree: Some(store::TREE_PROPOSALS.into()),
            parent: None,
            name: SENT_GROUP.into(),
            description: String::new(),
            tags: vec![],
            body: JsonMap::new(),
            plugin_version: None,
        };
        self.execute(Actor::Core, Command::Create(n)).await?.id.ok_or_else(|| internal("no id"))
    }

    /// `proposal.start`: the copy's unsent proposal (made, empty, if there is none).
    pub(crate) async fn proposal_start(&self, resource: &str) -> KResult<ProposalDraftResult> {
        let root = self.copy_root_of(resource)?;
        if let Some(d) = self.draft_for(&root)? {
            let items = d.body.get("items").and_then(Value::as_array).cloned().unwrap_or_default();
            return Ok(ProposalDraftResult { id: d.id, count: places(&items) });
        }
        let info = self.copy_info(Some(&root))?.ok_or_else(|| invalid("notCopy"))?;
        let key: Option<String> = self.read(|c| c.query_row("SELECT publisher_key FROM copies WHERE root_id = ?1", [&root], |r| r.get(0)).optional().map(Option::flatten))?;
        let key = key.ok_or_else(|| invalid("noPublisherKey"))?;
        let fp = crate::identity::fingerprint(&key).ok_or_else(|| invalid("noPublisherKey"))?;
        let group = self.sent_group().await?;
        let mut body = JsonMap::new();
        body.insert("proposer".into(), json!("user"));
        body.insert("status".into(), json!(STATUS_DRAFT));
        body.insert("items".into(), json!([]));
        body.insert(
            "outgoing".into(),
            json!({ "to": fp, "toKey": key, "toName": info.publisher_name, "copy": root, "copyTitle": info.title, "edition": info.edition, "printing": info.printing,
                    "sentAt": null, "path": null, "letter": null, "answer": null }),
        );
        let n = NewResource { kind: store::KIND_PROPOSAL.into(), tree: None, parent: Some(group), name: info.title.clone(), description: String::new(), tags: vec![], body, plugin_version: None };
        let id = self.execute(Actor::User, Command::Propose(n)).await?.id.ok_or_else(|| internal("no id"))?;
        Ok(ProposalDraftResult { id, count: 0 })
    }

    /// `proposal.draftEdit`: saving a copy's page while proposing. Only what a proposal may change (text fields, the
    /// same rule as any proposal); a value equal to the copy's takes that change back.
    pub(crate) async fn proposal_draft_edit(&self, p: ProposalDraftEditParams) -> KResult<ProposalDraftResult> {
        let root = self.copy_root_of(&p.resource_id)?;
        let draft = self.draft_for(&root)?.ok_or_else(|| invalid("notProposing"))?;
        let row = self.read(|c| store::get(c, &p.resource_id))?.ok_or_else(|| not_found("resource"))?;
        let allowed = self.proposable_fields(&format!("resource:{}", row.id), &row.kind, row.plugin_version.as_deref()).await;
        let mut items = draft.body.get("items").and_then(Value::as_array).cloned().unwrap_or_default();
        let at = items.iter().position(|i| i.get("id").and_then(Value::as_str) == Some(row.id.as_str()));
        let mut item = at.map(|i| items[i].clone()).unwrap_or_else(|| json!({ "op": "update", "id": row.id, "changes": {}, "was": {}, "result": null }));
        let mut changes = obj(item.get("changes"));
        let mut was = obj(item.get("was"));
        for (path, value) in &p.changes {
            if !allowed.contains_key(path) || !value.is_string() {
                return Err(err_p(ErrorCode::Invalid, &[("reason", "proposalField"), ("item", "1"), ("field", path)]));
            }
            let now = store::value_at(&row, path).unwrap_or(Value::Null);
            let same = value == &now || (now.is_null() && value.as_str() == Some(""));
            if same {
                changes.remove(path);
                was.remove(path);
            } else {
                changes.insert(path.clone(), value.clone());
                was.entry(path.clone()).or_insert(now);
            }
        }
        item["changes"] = Value::Object(changes.clone());
        item["was"] = Value::Object(was);
        item["rev"] = json!(row.rev);
        match (at, changes.is_empty()) {
            (Some(i), true) => {
                items.remove(i);
            }
            (Some(i), false) => items[i] = item,
            (None, false) => items.push(item),
            (None, true) => {}
        }
        if items.len() > MAX_ITEMS {
            return Err(err_p(ErrorCode::Invalid, &[("reason", "proposalTooLarge"), ("max", &MAX_ITEMS.to_string())]));
        }
        let count = places(&items);
        let mut body = JsonMap::new();
        body.insert("items".into(), Value::Array(items));
        self.execute(Actor::User, Command::ProposalBody { id: draft.id.clone(), body, description: None, op: "proposal.draft".into() }).await?;
        Ok(ProposalDraftResult { id: draft.id, count })
    }

    fn outgoing_draft(&self, id: &str) -> KResult<Row> {
        let row = self.read(|c| store::get(c, id))?.filter(|r| r.kind == store::KIND_PROPOSAL).ok_or_else(|| not_found("proposal"))?;
        if row.body.get("status").and_then(Value::as_str) != Some(STATUS_DRAFT) || !row.body.contains_key("outgoing") {
            return Err(invalid("proposalClosed"));
        }
        Ok(row)
    }

    /// `proposal.discard`: an unsent proposal thrown away (to the deleted items, as anything deleted).
    pub(crate) async fn proposal_discard(&self, id: &str) -> KResult<()> {
        let row = self.outgoing_draft(id)?;
        self.execute(Actor::User, Command::Delete { id: row.id }).await?;
        Ok(())
    }

    /// The sealed bytes where the route says: a mailbox, or a file the user chose. → where it went.
    async fn post_or_file(&self, route: &ProposalRoute, people: &[(String, String)], pkg: &PackageFile, data: Vec<u8>) -> KResult<String> {
        match (&route.post, &route.file) {
            (Some(mb), _) => self.letter_to_mailbox(mb, people, pkg, data, None).await,
            (None, Some(path)) => {
                let to = std::path::PathBuf::from(path);
                if !to.is_absolute() {
                    return Err(invalid_params("path must be absolute"));
                }
                let shown = to.display().to_string();
                tokio::task::spawn_blocking(move || std::fs::write(&to, &data)).await.map_err(internal)?.map_err(|_| invalid("cannotWrite"))?;
                Ok(shown)
            }
            (None, None) => Err(invalid_params("route")),
        }
    }

    /// Signed by this workspace and sealed for `people` (and this person's devices).
    /// The package signed, and sealed for `people`: (the signed bytes, kept as the original (7-0 §6.2), the sealed ones).
    /// 8-0 §8 (D867): with the devices told about (`weak`, `skipped`).
    fn sealed(&self, pkg: &PackageFile, people: &[(String, String)]) -> KResult<(Vec<u8>, Vec<u8>, crate::locks::Picked)> {
        let picked = self.letter_recipients(people, true)?;
        let who = self.sealer(None, "letters")?;
        let data = write_package(pkg, &[], Some(&who))?;
        let sealed = crate::locks::seal(&picked.to, &data).map_err(format_error)?;
        Ok((data, sealed, picked))
    }

    fn package(&self, root: String, title: String, variant: &str, letter: LetterMeta) -> KResult<PackageFile> {
        let me = self.me()?.ok_or_else(|| invalid("noIdentity"))?;
        Ok(PackageFile {
            format: onedesk_formats::package::WRITE_FORMAT,
            publisher: self.ws.id.clone(),
            publisher_name: me.name,
            root,
            title,
            edition: 1,
            printing: 1,
            variant: variant.into(),
            published_at: now_ms(),
            resources: vec![],
            sealed: vec![],
            publisher_key: None,
            signature: None,
            letter: Some(letter),
            requires: vec![],
            starter: false,
            changed: None, targets: Default::default(),
        })
    }

    /// `proposal.send`: the unsent proposal as a letter of variant `proposal` to the copy's publisher.
    pub(crate) async fn proposal_send(&self, p: ProposalSendParams) -> KResult<ProposalSendResult> {
        let row = self.outgoing_draft(&p.id)?;
        let items = row.body.get("items").and_then(Value::as_array).cloned().unwrap_or_default();
        if items.is_empty() {
            return Err(invalid("proposalEmpty"));
        }
        let out = obj(row.body.get("outgoing"));
        let comment: String = p.comment.as_deref().map(|c| c.trim().chars().take(MAX_COMMENT).collect()).unwrap_or_else(|| row.description.clone());
        let fp = s_of(&out, "to");
        let people = vec![(fp.clone(), s_of(&out, "toName"))];
        if self.known_person(&fp).is_none() {
            return Err(no_card(&s_of(&out, "toName")));
        }
        let letter_id = new_id();
        let sent: Vec<Value> = items.iter().map(|i| json!({ "op": "update", "id": i.get("id"), "changes": i.get("changes"), "was": i.get("was") })).collect();
        let proposal = json!({ "title": row.name, "comment": comment, "copy": out.get("copy"), "edition": out.get("edition"), "printing": out.get("printing"), "items": sent });
        let meta = LetterMeta { id: letter_id.clone(), subject: cut(&row.name), comment: comment.clone(), to: vec![fp.clone()], proposal: Some(proposal), ..Default::default() };
        let pkg = self.package(letter_id.clone(), row.name.clone(), "proposal", meta)?;
        let (original, data, picked) = self.sealed(&pkg, &people)?;
        let path = self.post_or_file(&p.route, &people, &pkg, data).await?;
        let me = self.me()?.ok_or_else(|| invalid("noIdentity"))?;
        let letter = LetterRow {
            id: letter_id.clone(),
            dir: "out".into(),
            resource_id: row.id.clone(),
            peer_key: Some(me.public_key),
            peer_name: me.name,
            subject: row.name.clone(),
            comment: comment.clone(),
            due: None,
            to: vec![fp],
            tasks: vec![],
            pages: Default::default(),
            at: now_ms(),
        };
        self.execute(Actor::User, Command::Letter { row: Box::new(letter), op: "proposal.send".into(), path: path.clone(), extra: None }).await?;
        self.keep_original(Actor::User, crate::originals::PROPOSAL_OUT, &row.id, &original).await?;
        let mut o = out.clone();
        o.insert("sentAt".into(), json!(now_ms()));
        o.insert("path".into(), json!(path));
        o.insert("letter".into(), json!(letter_id));
        let mut body = JsonMap::new();
        body.insert("status".into(), json!(STATUS_SENT));
        body.insert("outgoing".into(), Value::Object(o));
        self.execute(Actor::User, Command::ProposalBody { id: row.id, body, description: Some(comment), op: "proposal.sent".into() }).await?;
        Ok(ProposalSendResult { path, weak: picked.weak_devices(), skipped: picked.skipped_devices() })
    }

    /* ------------------------------------------------------------------ the publisher's side */

    /// Why a proposal letter is not taken (checked with the others when a letter is looked at): the setting says
    /// not from them (`proposalsOff`), or it is about anything but this workspace's own resources (`notYours`).
    pub(crate) fn proposal_refusal(&self, meta: &LetterMeta, key: &str, name: &str) -> KResult<Option<&'static str>> {
        let from = self.config_param(CONFIG_FROM)?.map(|(_, v)| v).unwrap_or_default();
        let known = self.signed_by(key, name).known;
        if from == "nobody" || (from == "contacts" && known == "unknown") {
            return Ok(Some("proposalsOff"));
        }
        let p = obj(meta.proposal.as_ref());
        let items = p.get("items").and_then(Value::as_array).cloned().unwrap_or_default();
        if items.is_empty() || items.len() > MAX_ITEMS {
            return Ok(Some("badPackage"));
        }
        for it in &items {
            let id = it.get("id").and_then(Value::as_str).unwrap_or_default();
            let mine = self.read(|c| store::get(c, id))?.is_some_and(|r| r.origin != store::ORIGIN_COPY && self.in_stored_tree(&r) && !self.hidden_tree(&r));
            if it.get("op").and_then(Value::as_str) != Some("update") || !mine {
                return Ok(Some("notYours"));
            }
        }
        Ok(None)
    }

    /// A reader's proposal taken (its checks were made): an ordinary proposal by `person:<fingerprint>`, each item
    /// against this workspace's resource as it is now (a change made here since shows as such when reviewed).
    pub(crate) async fn take_proposal(&self, pkg: &PackageFile, meta: &LetterMeta, key: &str, via: Option<&str>) -> KResult<Value> {
        let p = obj(meta.proposal.as_ref());
        let fp = crate::identity::fingerprint(key).unwrap_or_default();
        let mut items = Vec::new();
        for (i, it) in p.get("items").and_then(Value::as_array).cloned().unwrap_or_default().iter().enumerate() {
            let id = it.get("id").and_then(Value::as_str).unwrap_or_default();
            let row = self.read(|c| store::get(c, id))?.ok_or_else(|| invalid("notYours"))?;
            let allowed = self.proposable_fields(&format!("resource:{id}"), &row.kind, row.plugin_version.as_deref()).await;
            let changes = obj(it.get("changes"));
            if changes.is_empty() {
                return Err(invalid("badPackage"));
            }
            for (path, v) in &changes {
                if !allowed.contains_key(path) || !v.is_string() {
                    return Err(err_p(ErrorCode::Invalid, &[("reason", "proposalField"), ("item", &(i + 1).to_string()), ("field", path)]));
                }
            }
            let was = obj(it.get("was"));
            items.push(json!({ "op": "update", "id": id, "changes": changes, "was": was, "rev": row.rev, "result": null }));
        }
        let title: String = p.get("title").and_then(Value::as_str).map(cut).filter(|t| !t.is_empty()).unwrap_or_else(|| cut(&meta.subject));
        let comment: String = p.get("comment").and_then(Value::as_str).unwrap_or_default().chars().take(MAX_COMMENT).collect();
        let mut body = JsonMap::new();
        body.insert("proposer".into(), json!(format!("person:{fp}")));
        body.insert("status".into(), json!(STATUS_PENDING));
        body.insert("items".into(), Value::Array(items));
        body.insert(
            "incoming".into(),
            json!({ "letter": meta.id, "from": fp, "fromKey": key, "fromName": pkg.publisher_name, "copy": p.get("copy"), "copyTitle": cut(&pkg.title),
                    "edition": p.get("edition"), "printing": p.get("printing"), "via": via, "repliedAt": null }),
        );
        let n = NewResource { kind: store::KIND_PROPOSAL.into(), tree: None, parent: None, name: title, description: comment, tags: vec![], body, plugin_version: None };
        let letter = LetterRow {
            id: meta.id.clone(),
            dir: "in".into(),
            resource_id: String::new(),
            peer_key: Some(key.to_string()),
            peer_name: pkg.publisher_name.clone(),
            subject: cut(&meta.subject),
            comment: String::new(),
            due: None,
            to: meta.to.clone(),
            tasks: vec![],
            pages: Default::default(),
            at: now_ms(),
        };
        let id = self.execute(Actor::User, Command::ReceiveProposal { proposal: n, letter: Box::new(letter) }).await?.id.ok_or_else(|| internal("no id"))?;
        self.contact_put(key, &pkg.publisher_name, "", "letter", None, None, None).await?;
        Ok(json!({ "resource": id }))
    }

    /// After a review: a reader's proposal that is decided gets its answer by itself when the setting says so and it
    /// came through a mailbox (a file has no way back but the user's).
    pub(crate) async fn after_review(&self, id: &str) {
        let Ok(Some(row)) = self.read(|c| store::get(c, id)) else { return };
        let inc = obj(row.body.get("incoming"));
        if inc.is_empty() || !inc.get("repliedAt").is_none_or(Value::is_null) || s_of(&inc, "via").is_empty() {
            return;
        }
        if crate::proposals::is_open(&row.body) {
            return;
        }
        let setting = self.config_param(CONFIG_REPLY).ok().flatten().map(|(_, v)| v).unwrap_or_default();
        if setting == "ask" || setting == "off" {
            return;
        }
        if let Err(e) = self.proposal_reply(id, None).await {
            // The proposal's page still offers to send it.
            eprintln!("onedesk: the answer to proposal {id} did not go: {e:?}");
        }
    }

    /// `proposal.reply`: what was accepted of a reader's proposal, back to them (its mailbox, or `route`).
    pub(crate) async fn proposal_reply(&self, id: &str, route: Option<ProposalRoute>) -> KResult<ProposalSendResult> {
        let row = self.read(|c| store::get(c, id))?.filter(|r| r.kind == store::KIND_PROPOSAL).ok_or_else(|| not_found("proposal"))?;
        let inc = obj(row.body.get("incoming"));
        if inc.is_empty() {
            return Err(invalid("notIncoming"));
        }
        if crate::proposals::is_open(&row.body) {
            return Err(invalid("proposalOpen"));
        }
        let items = row.body.get("items").and_then(Value::as_array).cloned().unwrap_or_default();
        let results: Vec<Value> = items.iter().enumerate().map(|(i, it)| json!({ "index": i, "result": it.get("result") })).collect();
        let status = row.body.get("status").cloned().unwrap_or(Value::Null);
        let comment = row.body.get("reviewComment").cloned().unwrap_or(Value::Null);
        let reply = json!({ "pages": [], "response": { "proposal": { "status": status, "items": results, "comment": comment } } });
        let letter = s_of(&inc, "letter");
        let meta = LetterMeta { id: new_id(), subject: cut(&row.name), in_reply_to: Some(letter.clone()), reply: Some(reply), ..Default::default() };
        let pkg = self.package(letter, row.name.clone(), "reply", meta)?;
        let people = vec![(s_of(&inc, "from"), s_of(&inc, "fromName"))];
        let (original, data, picked) = self.sealed(&pkg, &people)?;
        let route = route.unwrap_or_else(|| ProposalRoute { post: Some(s_of(&inc, "via")).filter(|v| !v.is_empty()), file: None });
        let path = self.post_or_file(&route, &people, &pkg, data).await?;
        let mut i = inc.clone();
        i.insert("repliedAt".into(), json!(now_ms()));
        let mut body = JsonMap::new();
        body.insert("incoming".into(), Value::Object(i));
        self.execute(Actor::User, Command::ProposalBody { id: row.id.clone(), body, description: None, op: "proposal.reply".into() }).await?;
        self.keep_original(Actor::User, crate::originals::REPLY_OUT, &row.id, &original).await?;
        Ok(ProposalSendResult { path, weak: picked.weak_devices(), skipped: picked.skipped_devices() })
    }

    /* ------------------------------------------------------------------ the reader's side, the answer */

    /// The publisher's answer to a proposal sent (a reply to its letter): each item's result, the whole status, and
    /// what they said.
    pub(crate) async fn take_proposal_answer(&self, id: &str, payload: &Value) -> KResult<()> {
        let Some(row) = self.read(|c| store::get(c, id))?.filter(|r| r.kind == store::KIND_PROPOSAL) else { return Ok(()) };
        let answer = obj(payload.get("response").and_then(|r| r.get("proposal")));
        if answer.is_empty() {
            return Ok(());
        }
        let mut items = row.body.get("items").and_then(Value::as_array).cloned().unwrap_or_default();
        let mut by_index: BTreeMap<usize, String> = BTreeMap::new();
        for r in answer.get("items").and_then(Value::as_array).into_iter().flatten() {
            if let (Some(i), Some(res)) = (r.get("index").and_then(Value::as_u64), r.get("result").and_then(Value::as_str)) {
                if res == "accepted" || res == "rejected" {
                    by_index.insert(i as usize, res.to_string());
                }
            }
        }
        for (i, it) in items.iter_mut().enumerate() {
            if let Some(res) = by_index.get(&i) {
                it["result"] = json!(res);
            }
        }
        let accepted = by_index.values().filter(|r| *r == "accepted").count();
        let rejected = by_index.values().filter(|r| *r == "rejected").count();
        let status = match s_of(&answer, "status").as_str() {
            s @ ("accepted" | "partial" | "rejected") => s.to_string(),
            _ => STATUS_SENT.to_string(),
        };
        let mut out = obj(row.body.get("outgoing"));
        let comment: String = s_of(&answer, "comment").chars().take(MAX_COMMENT).collect();
        out.insert("answer".into(), json!({ "status": status, "comment": comment, "at": now_ms(), "accepted": accepted, "rejected": rejected }));
        let mut body = JsonMap::new();
        body.insert("status".into(), json!(status));
        body.insert("items".into(), Value::Array(items));
        body.insert("outgoing".into(), Value::Object(out));
        self.execute(Actor::User, Command::ProposalBody { id: row.id, body, description: None, op: "proposal.answered".into() }).await?;
        Ok(())
    }

    /// What `proposal.get` says of a proposal sent or received.
    pub(crate) fn mail_views(&self, row: &Row) -> (Option<ProposalOutgoing>, Option<ProposalIncoming>) {
        let out = row.body.get("outgoing").and_then(Value::as_object).map(|o| {
            let a = o.get("answer").and_then(Value::as_object);
            ProposalOutgoing {
                to: s_of(o, "to"),
                to_name: s_of(o, "toName"),
                copy: s_of(o, "copy"),
                copy_title: s_of(o, "copyTitle"),
                edition: u_of(o, "edition"),
                printing: u_of(o, "printing"),
                sent_at: o.get("sentAt").and_then(Value::as_i64),
                path: o.get("path").and_then(Value::as_str).map(String::from),
                answer: a.map(|a| ProposalAnswer {
                    status: s_of(a, "status"),
                    comment: Some(s_of(a, "comment")).filter(|c| !c.is_empty()),
                    at: a.get("at").and_then(Value::as_i64).unwrap_or(0),
                    accepted: u_of(a, "accepted"),
                    rejected: u_of(a, "rejected"),
                }),
            }
        });
        let inc = row.body.get("incoming").and_then(Value::as_object).map(|i| ProposalIncoming {
            from: self.signed_by(&s_of(i, "fromKey"), &s_of(i, "fromName")),
            copy_title: s_of(i, "copyTitle"),
            edition: u_of(i, "edition"),
            printing: u_of(i, "printing"),
            via: Some(s_of(i, "via")).filter(|v| !v.is_empty()),
            replied_at: i.get("repliedAt").and_then(Value::as_i64),
            reply: self.config_param(CONFIG_REPLY).ok().flatten().map(|(_, v)| v).filter(|v| v == "ask" || v == "off").unwrap_or_else(|| "auto".into()),
        });
        (out, inc)
    }

    /// Whether a received letter row is a proposal's (an answer to it is taken by the proposal, not by a plugin).
    pub(crate) fn is_proposal_letter(&self, l: &LetterRow) -> bool {
        self.read(|c| store::get(c, &l.resource_id)).ok().flatten().is_some_and(|r| r.kind == store::KIND_PROPOSAL)
    }

    /// The letter a proposal came with was received already.
    pub(crate) fn proposal_received(&self, id: &str) -> KResult<bool> {
        Ok(self.read(|c| letter_by_id(c, id, "in"))?.is_some())
    }
}
