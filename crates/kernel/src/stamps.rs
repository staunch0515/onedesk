//! D487 §23 (docs/redesign/book.md, K6): stamps. A plugin puts a stamp on one of its resources (a signature, a seal —
//! the kernel only keeps the name and the signer it is given); from the first stamp on, the resource's content is fixed
//! and what its embeds and calls show is kept as it was then (`within` gives it back). Taking the stamps off needs a
//! reason. The kernel knows no document and no signature.
//! - `host.resources.stamp(id, { label, signer })`, `host.resources.unstamp(id, { reason })`: a page event or a run of
//!   the plugin whose kind it is, a command or a run (the user's act; never an AI, an event handler or a pure call).

use onedesk_protocol::*;
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};

use crate::kernel::Inner;
use crate::manifest::{Plugin, Registry};
use crate::pipeline::{Command, Outcome, Tx};
use crate::sandbox::CallInfo;
use crate::store;
use crate::util::*;

/// D487 §23 (K4): most fields in one `flow` node.
pub const MAX_FLOW_FIELDS: usize = 500;
/// Most stamps on one resource.
pub const MAX_STAMPS: usize = 20;
/// Longest label, signer, reason (characters).
pub const MAX_STAMP_TEXT: usize = 200;
/// Most references kept as they were (the rest show as they are).
pub const MAX_FROZEN: usize = 500;

/// The key of one reference as shown: target, section, parameters, inline.
pub fn frozen_key(target: &str, section: Option<&str>, params: Option<&str>, inline: bool) -> String {
    json!([target, section.unwrap_or(""), params.map(str::trim).unwrap_or(""), inline]).to_string()
}

/// D832: what the backing of old stamps did: how many stamps got a base now, how many could not (content changed).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Backing {
    pub backed: usize,
    pub skipped: usize,
}

/// D487 §33 (K18): a stamp's signature: when, by which key (and the name it had), over which content.
#[derive(Debug, Clone)]
pub struct StampSig {
    pub at: i64,
    /// The root of whoever signed (stage 2: the person's, or an organisation's).
    pub key: String,
    pub name: String,
    pub hash: String,
    /// Format 1 (before stage 2): the root's signature. Empty for a signature block.
    pub signature: String,
    /// Stage 2 (身-27): the signature block (a device signed), JSON.
    pub seal: Option<String>,
}

/// What a stamp's signature covers of the resource: its kind, name, description, tags and content (body keys in order;
/// a secret field only by its name), and what its references showed when the first stamp went on. Not where it is.
pub fn content_hash(r: &store::Row, frozen: &[(String, String)]) -> String {
    crate::identity::sha256_hex(content_value(r, frozen).to_string().as_bytes())
}

/// The object [`content_hash`] is the SHA-256 of (spec §11.2; its keys in order).
pub fn content_value(r: &store::Row, frozen: &[(String, String)]) -> serde_json::Value {
    let mut f: Vec<&(String, String)> = frozen.iter().collect();
    f.sort();
    json!({ "kind": r.kind, "name": r.name, "description": r.description, "tags": r.tags, "body": r.body, "frozen": f })
}

/// 7-0 §6.2 (D622, spec §26.1): a stamp's base — what it was put on, the text signed, the signature block — as kept.
pub fn base(id: &str, content: &serde_json::Value, message: &str, seal: &str) -> Vec<u8> {
    serde_json::to_vec(&json!({ "format": 1, "resource": id, "content": content, "message": message, "seal": seal })).unwrap_or_default()
}

/// A stamp's base checked: the content's SHA-256 is the one the text names, the text is the base's resource, and the
/// signature block is good over the text for `stamp`.
pub fn check_base(bytes: &[u8], known: onedesk_formats::seal::Known) -> onedesk_formats::Signing {
    use onedesk_formats::{Reason, Signing};
    let bad = |what| Signing::Invalid { why: Reason::Schema(what) };
    let Ok(v) = serde_json::from_slice::<serde_json::Value>(bytes) else { return bad("base") };
    let (Some(id), Some(content), Some(message), Some(seal)) = (v["resource"].as_str(), v.get("content"), v["message"].as_str(), v["seal"].as_str()) else { return bad("base") };
    let lines: Vec<&str> = message.split('\n').collect();
    if lines.len() != 6 || lines[0] != "onedesk-stamp/1" || lines[1] != id || lines[2] != crate::identity::sha256_hex(content.to_string().as_bytes()) {
        return Signing::Invalid { why: Reason::BadSignature };
    }
    match serde_json::from_str::<onedesk_formats::seal::SealFile>(seal) {
        Ok(s) => onedesk_formats::seal::verify_block(&s, message.as_bytes(), "stamp", known),
        Err(_) => bad("seal"),
    }
}

/// The text a stamp's signature is of.
pub fn stamp_message(id: &str, hash: &str, label: &str, signer: &str, at: i64) -> String {
    format!("onedesk-stamp/1\n{id}\n{hash}\n{label}\n{signer}\n{at}")
}

fn frozen_of(c: &Connection, id: &str) -> rusqlite::Result<Vec<(String, String)>> {
    let mut st = c.prepare_cached("SELECT key, result FROM frozen WHERE resource_id = ?1")?;
    let v = st.query_map([id], |r| Ok((r.get(0)?, r.get(1)?)))?;
    v.collect()
}

pub(crate) fn is_stamped(c: &Connection, id: &str) -> rusqlite::Result<bool> {
    c.query_row("SELECT EXISTS(SELECT 1 FROM stamps WHERE resource_id = ?1)", [id], |r| r.get(0))
}

/// D487 §23 (K6): nothing changes a stamped resource's content; it may be moved.
pub fn guard(conn: &Connection, cmd: &Command) -> KResult<()> {
    let id = match cmd {
        Command::Update { id, .. } | Command::Params { id, .. } | Command::Restore { id, .. } | Command::Delete { id } | Command::Purge { id } => id,
        _ => return Ok(()),
    };
    if is_stamped(conn, id).map_err(crate::pipeline::db_err)? {
        return Err(err_p(ErrorCode::Denied, &[("reason", "stamped")]));
    }
    Ok(())
}

/// A stamp's signature block's result (`StampInfo.verified`): `valid`, `invalid`, or `tooNew` when it is signed in a
/// way this OneDesk does not know yet (7-0 §4.5, D599) — "update OneDesk", not "changed".
fn verdict(ok: bool, signing: &onedesk_formats::Signing) -> &'static str {
    match signing {
        _ if ok => "valid",
        onedesk_formats::Signing::Invalid { why } if why.is_too_new() => "tooNew",
        _ => "invalid",
    }
}

impl Inner {
    /// 7-5 §9.2 (D801): a stamp whose signature checks, once every lock it is made with is retired by now: `unproven`
    /// unless its original (`digest`, the bytes when here) is proven to have been there before that day. Otherwise
    /// `valid`.
    #[cfg_attr(not(feature = "letters"), allow(unused_variables))]
    fn valid_or_unproven(&self, signing: &onedesk_formats::Signing, digest: Option<&str>, bytes: Option<&[u8]>) -> &'static str {
        if self.plugin_signing(signing).status != "unproven" {
            return "valid";
        }
        #[cfg(feature = "letters")]
        if let Some(d) = digest {
            if self.signing_with_proof(signing, d, bytes).is_ok_and(|s| s.status == "valid") {
                return "valid";
            }
        }
        "unproven"
    }

    /// Whether the first generation (Ed25519) is retired by now: a stamp of format 1 (the root's bare signature, before
    /// stage 2) has no original to be proven by, so it is then `unproven` (spec §28.5, D793 ⑥, D801).
    fn first_generation_retired(&self) -> bool {
        self.algorithms().retired_from("ed25519").is_some_and(|t| t <= now_ms())
    }

    pub(crate) fn stamped(&self, id: &str) -> KResult<bool> {
        self.read(|c| is_stamped(c, id))
    }

    pub(crate) fn stamps_of(&self, id: &str) -> KResult<Option<Vec<StampInfo>>> {
        type Raw = (String, String, i64, Option<String>, Option<String>, Option<String>, Option<String>, Option<String>);
        let raw: Vec<Raw> = self.read(|c| {
            let mut st = c.prepare_cached("SELECT label, signer, at, signer_key, signer_name, content_hash, signature, seal FROM stamps WHERE resource_id = ?1 ORDER BY ts, seq")?;
            let v = st.query_map([id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?, r.get(7)?)))?;
            v.collect()
        })?;
        if raw.is_empty() {
            // Stage 6 §7.2: a page of a received letter shows the issuer's stamps.
            return match self.read(|c| store::get_any(c, id))? {
                Some(row) => self.letter_stamps_of(&row),
                None => Ok(None),
            };
        }
        // D487 §33: each signature checked against the content as it is now.
        let frozen = self.read(|c| frozen_of(c, id))?;
        let row = self.read(|c| store::get_any(c, id))?;
        let now = row.as_ref().map(|r| content_hash(r, &frozen));
        let v = raw
            .into_iter()
            .map(|(label, signer, at, key, name, hash, sig, seal)| {
                let (verified, signed_by) = match (key, hash, sig) {
                    // Stage 2: a device's signature block, checked against the cards kept here.
                    (Some(key), Some(hash), _) if seal.is_some() => {
                        let block: Option<onedesk_formats::seal::SealFile> = seal.as_deref().and_then(|s| serde_json::from_str(s).ok());
                        let msg = stamp_message(id, &hash, &label, &signer, at);
                        let signing = match block {
                            Some(b) if now.as_deref() == Some(hash.as_str()) => onedesk_formats::seal::verify_block(&b, msg.as_bytes(), "stamp", &|root: &str| self.known_person(root)),
                            Some(_) => onedesk_formats::Signing::Invalid { why: onedesk_formats::Reason::BadSignature },
                            None => onedesk_formats::Signing::Invalid { why: onedesk_formats::Reason::BadSignature },
                        };
                        let ok = matches!(signing, onedesk_formats::Signing::Valid { .. }) && signing.public_key() == Some(key.as_str());
                        let by = self.signed_by_signing(&signing, name.as_deref().unwrap_or("")).unwrap_or_else(|| self.signed_by(&key, name.as_deref().unwrap_or("")));
                        let v = match (verdict(ok, &signing), &row) {
                            // Its base, kept as an original when it was put on (D622): the content is what was signed.
                            ("valid", Some(r)) => {
                                let b = base(id, &content_value(r, &frozen), &msg, seal.as_deref().unwrap_or_default());
                                self.valid_or_unproven(&signing, Some(&crate::blobs::hash(&b)), Some(&b))
                            }
                            (v, _) => v,
                        };
                        (v, Some(by))
                    }
                    (Some(key), Some(hash), Some(sig)) => {
                        let ok = now.as_deref() == Some(hash.as_str()) && crate::identity::verify(&key, stamp_message(id, &hash, &label, &signer, at).as_bytes(), &sig);
                        (if !ok { "invalid" } else if self.first_generation_retired() { "unproven" } else { "valid" }, Some(self.signed_by(&key, name.as_deref().unwrap_or(""))))
                    }
                    _ => ("unsigned", None),
                };
                StampInfo { label, signer, at, verified: Some(verified.into()), signed_by }
            })
            .collect();
        Ok(Some(v))
    }

    /// Stage 6 §7.2 (D573): a resource's stamps as a letter carries them — what each signed and the results its
    /// references showed then — so the recipient can check them against the copy (`page` is filled in by the letter).
    pub(crate) fn carried_stamps(&self, id: &str) -> KResult<Vec<Value>> {
        type Raw = (String, String, i64, Option<String>, Option<String>, Option<String>, Option<String>, Option<String>);
        let (raw, frozen): (Vec<Raw>, Vec<(String, String)>) = self.read(|c| {
            let mut st = c.prepare_cached("SELECT label, signer, at, signer_key, signer_name, content_hash, signature, seal FROM stamps WHERE resource_id = ?1 ORDER BY ts, seq")?;
            let v = st.query_map([id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?, r.get(7)?)))?.collect::<rusqlite::Result<Vec<Raw>>>()?;
            Ok((v, frozen_of(c, id)?))
        })?;
        let mut frozen = frozen;
        frozen.sort();
        Ok(raw
            .into_iter()
            .map(|(label, signer, at, key, name, hash, sig, seal)| {
                json!({ "label": label, "signer": signer, "at": at, "signerKey": key, "signerName": name, "contentHash": hash,
                        "signature": sig, "seal": seal, "frozen": frozen })
            })
            .collect())
    }

    /// Stage 6 §7.2 (D573): the stamps a received letter carried for one of its pages (wherever it was moved), each
    /// checked against the page as it is here: signed for its id where it was issued, the results its references
    /// showed then as the letter gives them.
    #[cfg(not(feature = "letters"))]
    pub(crate) fn letter_stamps_of(&self, _row: &store::Row) -> KResult<Option<Vec<StampInfo>>> {
        Ok(None)
    }

    #[cfg(feature = "letters")]
    pub(crate) fn letter_stamps_of(&self, row: &store::Row) -> KResult<Option<Vec<StampInfo>>> {
        if row.origin != store::ORIGIN_COPY {
            return Ok(None);
        }
        let Some(root) = row.origin_ref.as_deref() else { return Ok(None) };
        let Some((letter, extra)) = self.read(|c| crate::letters::letter_with_extra(c, root))? else { return Ok(None) };
        let Some(sent_id) = letter.pages.get(&row.id) else { return Ok(None) };
        let carried: Vec<&Value> = extra.get("stamps").and_then(Value::as_array).into_iter().flatten().filter(|s| s.get("page").and_then(Value::as_str) == Some(row.id.as_str())).collect();
        if carried.is_empty() {
            return Ok(None);
        }
        let s = |v: &Value, k: &str| v.get(k).and_then(Value::as_str).map(String::from);
        let letter_in: Option<String> = self.read(|c| {
            c.query_row("SELECT digest FROM originals WHERE ref = ?1 AND what = ?2 ORDER BY at LIMIT 1", rusqlite::params![root, crate::originals::LETTER_IN], |r| r.get(0)).optional()
        })?;
        let v = carried
            .into_iter()
            .map(|st| {
                let (label, signer, at) = (s(st, "label").unwrap_or_default(), s(st, "signer").unwrap_or_default(), st.get("at").and_then(Value::as_i64).unwrap_or(0));
                let frozen: Vec<(String, String)> = st.get("frozen").and_then(Value::as_array).into_iter().flatten().filter_map(|p| Some((p.get(0)?.as_str()?.to_string(), p.get(1)?.as_str()?.to_string()))).collect();
                let now = content_hash(row, &frozen);
                let (key, hash, name) = (s(st, "signerKey"), s(st, "contentHash"), s(st, "signerName").unwrap_or_default());
                let (verified, signed_by) = match (key, hash) {
                    (Some(key), Some(hash)) => {
                        let msg = stamp_message(sent_id, &hash, &label, &signer, at);
                        let v = match s(st, "seal").and_then(|x| serde_json::from_str::<onedesk_formats::seal::SealFile>(&x).ok()) {
                            Some(b) => {
                                let signing = onedesk_formats::seal::verify_block(&b, msg.as_bytes(), "stamp", &|r: &str| self.known_person(r));
                                let ok = now == hash && matches!(signing, onedesk_formats::Signing::Valid { .. }) && signing.public_key() == Some(key.as_str());
                                match verdict(ok, &signing) {
                                    // The letter it came in is its original here (D801).
                                    "valid" => self.valid_or_unproven(&signing, letter_in.as_deref(), None),
                                    v => v,
                                }
                            }
                            None => {
                                let ok = now == hash && s(st, "signature").is_some_and(|sig| crate::identity::verify(&key, msg.as_bytes(), &sig));
                                if !ok { "invalid" } else if self.first_generation_retired() { "unproven" } else { "valid" }
                            }
                        };
                        (v, Some(self.signed_by(&key, &name)))
                    }
                    _ => ("unsigned", None),
                };
                StampInfo { label, signer, at, verified: Some(verified.into()), signed_by }
            })
            .collect();
        Ok(Some(v))
    }

    /// D832 (7-0 §6.2): a backing (补底) for each signed stamp put on before originals were kept: its base, the very
    /// bytes it would have been kept as then, kept now as an original marked as backed. Its date is the day it is kept,
    /// never the stamp's own time, so a proof of it only shows the stamp was there by then; the stamp's own time is
    /// unchanged. Only a stamp whose content is still what it signed can be backed (else the base cannot be written
    /// again); a stamp whose base is kept already is left alone. Run once after the workspace opens (nothing to do the
    /// next time), not when a stamp is read: reading writes nothing. How many were backed, and how many could not be
    /// (their content no longer what was signed: nothing is added to them, nobody is told).
    #[cfg(feature = "letters")]
    pub(crate) async fn back_old_stamps(&self) -> KResult<Backing> {
        type Raw = (String, String, String, i64, String, String);
        let raw: Vec<Raw> = self.read(|c| {
            let mut st = c.prepare("SELECT resource_id, label, signer, at, content_hash, seal FROM stamps WHERE seal IS NOT NULL AND content_hash IS NOT NULL ORDER BY resource_id, ts, seq")?;
            let v = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?)))?;
            v.collect()
        })?;
        let mut out = Backing::default();
        for (id, label, signer, at, hash, seal) in raw {
            let frozen = self.read(|c| frozen_of(c, &id))?;
            let Some(row) = self.read(|c| store::get_any(c, &id))?.filter(|r| content_hash(r, &frozen) == hash) else {
                out.skipped += 1;
                continue;
            };
            let b = base(&id, &content_value(&row, &frozen), &stamp_message(&id, &hash, &label, &signer, at), &seal);
            let digest = crate::blobs::hash(&b);
            let kept: bool = self.read(|c| c.query_row("SELECT EXISTS(SELECT 1 FROM originals WHERE digest = ?1)", [&digest], |r| r.get(0)))?;
            if kept {
                continue;
            }
            self.keep_backing(&id, &b).await?;
            out.backed += 1;
        }
        Ok(out)
    }

    pub(crate) fn stamp_log_of(&self, id: &str) -> KResult<Option<Vec<StampLogEntry>>> {
        let v: Vec<StampLogEntry> = self.read(|c| {
            let mut st = c.prepare_cached("SELECT action, label, signer, reason, rev, at FROM stamp_log WHERE resource_id = ?1 ORDER BY id")?;
            let v = st.query_map([id], |r| {
                Ok(StampLogEntry { action: r.get(0)?, label: r.get(1)?, signer: r.get(2)?, reason: r.get(3)?, rev: r.get(4)?, at: r.get(5)? })
            })?;
            v.collect()
        })?;
        Ok((!v.is_empty()).then_some(v))
    }

    /// What a reference in a stamped resource showed when the first stamp went on (none: show it as it is).
    pub(crate) fn frozen_embed(&self, within: &str, p: &ResourceEmbedParams) -> KResult<Option<EmbedResult>> {
        let key = frozen_key(&p.id, p.section.as_deref(), p.params.as_deref(), p.inline == Some(true));
        let found: Option<String> = self.read(|c| c.query_row("SELECT result FROM frozen WHERE resource_id = ?1 AND key = ?2", [within, &key], |r| r.get(0)).optional())?;
        Ok(found.and_then(|s| serde_json::from_str(&s).ok()))
    }

    /// What every embed and call of `id` shows now, by key.
    async fn freeze(&self, id: &str, env_id: Option<String>) -> KResult<Vec<(String, String)>> {
        let mut out = Vec::new();
        for r in self.refs_outgoing(id)? {
            if out.len() >= MAX_FROZEN {
                break;
            }
            let (embed, call) = (r.embed == Some(true), r.call == Some(true));
            let Some(target) = r.target.as_ref().map(|t| t.id.clone()) else { continue };
            if !embed && !call {
                continue;
            }
            let key = frozen_key(&target, r.section.as_deref(), r.params.as_deref(), call && !embed);
            if out.iter().any(|(k, _)| k == &key) {
                continue;
            }
            let p = ResourceEmbedParams {
                id: target,
                section: r.section.clone(),
                env_id: env_id.clone(),
                locale: None,
                args: None,
                params: r.params.clone(),
                inline: (call && !embed).then_some(true),
                within: None,
            };
            if let Ok(e) = self.resource_embed(p).await {
                out.push((key, serde_json::to_string(&e).map_err(internal)?));
            }
        }
        Ok(out)
    }

    /// `host.resources.stamp` / `host.resources.unstamp`.
    pub(crate) async fn host_stamp(&self, plugin: &'static Plugin, info: &CallInfo, op: &str, args: &Value) -> KResult<Value> {
        if info.ai {
            return Err(err_p(ErrorCode::Denied, &[("reason", "aiReadOnly")]));
        }
        // The user's act: a page event, a command or a run — not an event handler, not a pure computation.
        if info.pure || info.event {
            return Err(denied("notInRun"));
        }
        let id = args.get(0).and_then(Value::as_str).ok_or_else(|| invalid_params("id must be a string"))?;
        let o = args.get(1).cloned().unwrap_or(Value::Null);
        let text = |k: &str| -> KResult<String> {
            let v = o.get(k).and_then(Value::as_str).map(str::trim).unwrap_or("").to_string();
            if v.chars().count() > MAX_STAMP_TEXT {
                return Err(invalid_params(format!("{k} is too long")));
            }
            Ok(v)
        };
        let row = self.read(|c| store::get(c, id))?.ok_or_else(|| not_found("resource"))?;
        if Registry::split(&row.kind).map(|(p, _)| p) != Some(plugin.id.as_str()) {
            return Err(denied("foreignKind"));
        }
        let me = self.me.upgrade().ok_or_else(|| internal("kernel stopped"))?;
        let actor = plugin.actor();
        match op {
            "stamp" => {
                let label = text("label")?;
                if label.is_empty() {
                    return Err(invalid_params("label"));
                }
                let signer = text("signer")?;
                // The first stamp keeps what the references show now.
                let first = !self.stamped(id)?;
                let frozen = if first { self.freeze(id, info.env_id.clone()).await? } else { vec![] };
                // D487 §33 (K18): signed with the workspace's identity, when it has one.
                let kept = if first { frozen.clone() } else { self.read(|c| frozen_of(c, id))? };
                let hash = content_hash(&row, &kept);
                let at = now_ms();
                // Stage 2: signed by this device when it belongs to a person (no person: an unsigned stamp, as before).
                // D849 (D741): in a shared book this person writes in an organisation's name, in that name — the
                // membership must allow `stamp` (the book's table already said the change is theirs to make).
                #[cfg(feature = "sync")]
                let org = self.read(|c| crate::units::unit_of(c, id)).ok().and_then(|u| self.share_me_in(&u).ok()).and_then(|(a, _)| a.org.map(|(o, _)| o));
                #[cfg(not(feature = "sync"))]
                let org: Option<String> = None;
                let sealed = self.sealer(org.as_deref(), "stamp");
                if org.is_some() {
                    sealed.as_ref().map_err(Clone::clone)?;
                }
                let sig = match sealed {
                    Ok(sealer) => {
                        let msg = stamp_message(id, &hash, &label, &signer, at);
                        let mut block = onedesk_formats::seal::make_block(&sealer, msg.as_bytes(), false).map_err(format_error)?;
                        let member = block.member.as_ref().and_then(|d| onedesk_formats::identity::open_membership(d).ok()).map(|m| m.id);
                        // The stamp's time is the one in its own message.
                        block.at = at;
                        block.signature = onedesk_formats::seal::Sealer::sign(&sealer, &onedesk_formats::seal::message(&block.as_root, at, &sealer.device_id, member.as_deref(), msg.as_bytes())).map_err(format_error)?;
                        Some(StampSig { at, key: sealer.root_key.clone(), name: onedesk_formats::seal::Sealer::name(&sealer), hash, signature: String::new(), seal: Some(serde_json::to_string(&block).map_err(internal)?) })
                    }
                    Err(_) => None,
                };
                // 7-0 §6.2 (D622): a signed stamp keeps its base, an original that outlives taking the stamp off.
                let kept_base = sig.as_ref().and_then(|s| Some(base(id, &content_value(&row, &kept), &stamp_message(id, &s.hash, &label, &signer, s.at), s.seal.as_deref()?)));
                me.execute(actor, Command::Stamp { id: id.to_string(), label, signer, frozen, sig }).await?;
                #[cfg(feature = "letters")]
                if let Some(b) = kept_base {
                    self.keep_original_as(plugin.actor(), crate::originals::STAMP, Some(id), &b, crate::blobs::TYPE_JSON).await?;
                }
                #[cfg(not(feature = "letters"))]
                let _ = kept_base;
            }
            "unstamp" => {
                let reason = text("reason")?;
                if reason.is_empty() {
                    return Err(invalid("noReason"));
                }
                me.execute(actor, Command::Unstamp { id: id.to_string(), reason }).await?;
            }
            _ => return Err(err_p(ErrorCode::UnknownMethod, &[("method", &format!("resources.{op}"))])),
        }
        Ok(json!({ "stamps": self.stamps_of(id)?.unwrap_or_default() }))
    }
}

impl Tx<'_> {
    pub(crate) fn stamp(&mut self, id: &str, label: &str, signer: &str, frozen: &[(String, String)], sig: Option<&StampSig>) -> KResult<Outcome> {
        let row = store::get(self.tx, id).map_err(crate::pipeline::db_err)?.ok_or_else(|| not_found("resource"))?;
        let count: i64 = self.tx.query_row("SELECT COUNT(*) FROM stamps WHERE resource_id = ?1", [id], |r| r.get(0)).map_err(crate::pipeline::db_err)?;
        if count as usize >= MAX_STAMPS {
            return Err(invalid("tooManyStamps"));
        }
        let actor = self.actor.as_text();
        if count == 0 {
            self.tx.execute("DELETE FROM frozen WHERE resource_id = ?1", [id]).map_err(crate::pipeline::db_err)?;
            for (k, v) in frozen {
                self.tx.execute("INSERT OR REPLACE INTO frozen (resource_id, key, result) VALUES (?1, ?2, ?3)", params![id, k, v]).map_err(crate::pipeline::db_err)?;
            }
            // Stage 4 §12.9: what the stamp fixes.
            crate::apply::fix_values(self.tx, &row).map_err(crate::pipeline::db_err)?;
        }
        // A signature is of the content as it is now: it must not have changed since it was signed.
        if let Some(s) = sig {
            let kept = frozen_of(self.tx, id).map_err(crate::pipeline::db_err)?;
            if content_hash(&row, &kept) != s.hash {
                return Err(err_p(ErrorCode::Conflict, &[("reason", "changedOnDisk")]));
            }
        }
        let at = sig.map(|s| s.at).unwrap_or(self.at);
        // Stage 4 §2 item 11: stamps are told apart by a timestamp; the journal entry of this stamp gives it (until
        // then it has a stand-in, replaced in the same transaction).
        let pending = format!("pending-{}", count + 1);
        self.tx
            .execute(
                "INSERT INTO stamps (resource_id, ts, seq, label, signer, at, actor, signer_key, signer_name, content_hash, signature, seal) VALUES (?1, ?12, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
                params![id, count + 1, label, signer, at, actor, sig.map(|s| &s.key), sig.map(|s| &s.name), sig.map(|s| &s.hash), sig.map(|s| s.signature.as_str()).filter(|s| !s.is_empty()), sig.and_then(|s| s.seal.as_ref()), pending],
            )
            .map_err(crate::pipeline::db_err)?;
        self.tx
            .execute("INSERT INTO stamp_log (resource_id, action, label, signer, rev, at, actor, ts) VALUES (?1, 'stamp', ?2, ?3, ?4, ?5, ?6, ?7)", params![id, label, signer, row.rev, self.at, actor, pending])
            .map_err(crate::pipeline::db_err)?;
        // Stage 4 §9.3: the stamp travels with the resource's unit (and the frozen results when it is the first).
        let frozen_now: Vec<Value> = if count == 0 { frozen.iter().map(|(k, v)| json!({ "key": k, "result": v })).collect() } else { vec![] };
        self.aux_of(id, "stamp", json!({
            "seq": count + 1, "label": label, "signer": signer, "at": at, "actor": actor,
            "signerKey": sig.map(|s| &s.key), "signerName": sig.map(|s| &s.name), "contentHash": sig.map(|s| &s.hash),
            "signature": sig.map(|s| s.signature.as_str()).filter(|s| !s.is_empty()), "seal": sig.and_then(|s| s.seal.as_ref()),
            "frozen": frozen_now, "pending": pending, "values": crate::apply::fixed_values(self.tx, id).map_err(crate::pipeline::db_err)?,
        }))?;
        self.audit("resource.stamp", id, &json!({ "label": label, "signer": signer, "rev": row.rev }))?;
        Ok(Outcome { id: Some(id.to_string()), changed: true, rows: vec![row], ..Default::default() })
    }

    pub(crate) fn unstamp(&mut self, id: &str, reason: &str) -> KResult<Outcome> {
        let row = store::get(self.tx, id).map_err(crate::pipeline::db_err)?.ok_or_else(|| not_found("resource"))?;
        // Stage 4 §12.9: the stamps taken off, so another copy takes off these and keeps one made there meanwhile.
        let taken: Vec<String> = self
            .tx
            .prepare("SELECT ts FROM stamps WHERE resource_id = ?1 ORDER BY ts")
            .and_then(|mut st| st.query_map([id], |r| r.get(0))?.collect())
            .map_err(crate::pipeline::db_err)?;
        let n = self.tx.execute("DELETE FROM stamps WHERE resource_id = ?1", [id]).map_err(crate::pipeline::db_err)?;
        if n == 0 {
            return Ok(Outcome { id: Some(id.to_string()), changed: false, ..Default::default() });
        }
        self.tx.execute("DELETE FROM frozen WHERE resource_id = ?1", [id]).map_err(crate::pipeline::db_err)?;
        let actor = self.actor.as_text();
        self.tx
            .execute("INSERT INTO stamp_log (resource_id, action, reason, rev, at, actor, ts) VALUES (?1, 'unstamp', ?2, ?3, ?4, ?5, 'pending-unstamp')", params![id, reason, row.rev, self.at, actor])
            .map_err(crate::pipeline::db_err)?;
        self.aux_of(id, "unstamp", json!({ "reason": reason, "pending": "pending-unstamp", "stamps": taken }))?;
        // Stage 4 §12.9: the content is the newest of each register again (a change another copy made meanwhile).
        crate::apply::unfix(self.tx, id).map_err(crate::pipeline::db_err)?;
        self.audit("resource.unstamp", id, &json!({ "reason": reason, "stamps": n, "rev": row.rev }))?;
        Ok(Outcome { id: Some(id.to_string()), changed: true, rows: vec![row], ..Default::default() })
    }
}
