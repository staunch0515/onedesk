//! Before stage 7 (docs/blueprint/stages/7-0-signature-agility.md §6, D600): originals. What was received or sent
//! signed — a letter, a reply, a proposal — is kept as its signed bytes, unchanged: a file (a blob, by its SHA-256) and
//! a row of `originals`. It is the archive's voucher (原-34): deleting the resource, even emptying the trash, leaves it
//! (§6.4). It goes to this person's other computers as a side record `original` of the resource's unit — not tied to
//! the resource's id, which the journal blanks when the resource is purged — the bytes as the files a page uses.

use onedesk_protocol::{OriginalCheck, OriginalCheckParams, OriginalInfo, OriginalListParams};
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};

use crate::kernel::Inner;
use crate::pipeline::{db_err, Actor, Command, Outcome, Tx};
use crate::util::*;

/// What an original is (`originals.what`).
pub const LETTER_IN: &str = "letter-in";
pub const LETTER_OUT: &str = "letter-out";
pub const REPLY_IN: &str = "reply-in";
pub const REPLY_OUT: &str = "reply-out";
pub const PROPOSAL_IN: &str = "proposal-in";
pub const PROPOSAL_OUT: &str = "proposal-out";
/// 7-0 §6.2 (D622): a stamp's base — what it was put on, the text signed and its signature block, as JSON.
pub const STAMP: &str = "stamp";
/// 7-0 §6.2 (D622): a resource package as printed here (signed), and as imported.
pub const PACKAGE_OUT: &str = "package-out";
pub const PACKAGE_IN: &str = "package-in";
/// 7-0 §7.3 (D622): an account-page summary — how far this device had written a unit's journal, and that entry's hash.
pub const JOURNAL: &str = "journal";
/// 7-0 §7.7 (D661): an earlier single-item proof, kept when a renewing volume takes it (its text, unchanged).
pub const PROOF: &str = "proof";
/// D804: a revocation (of a device or a member) as it came on a card — its signed text, unchanged — so that a volume can
/// prove when it existed: the V7 exception counts from the earlier of its date and that time.
pub const REVOCATION: &str = "revocation";
/// 7-0 §6.2 (D830): an identity card as it came in (a contact's: imported, from a letter, a book, a mailbox), in its
/// single-file form; each version once.
pub const CARD: &str = "card";
/// Stage 7 §12 (D739, D850): a master copy's item handed in (`submit/`), the host's receipt (`back/`) — the box file as
/// it was, with its name (`onedesk-box-original/1`) — and an invitation to a shared book (its JSON; the letter carrying
/// it is kept as a letter).
pub const SUBMIT: &str = "submit";
pub const BACK: &str = "back";
pub const INVITE: &str = "invite";
pub const WHATS: [&str; 16] = [LETTER_IN, LETTER_OUT, REPLY_IN, REPLY_OUT, PROPOSAL_IN, PROPOSAL_OUT, STAMP, PACKAGE_OUT, PACKAGE_IN, JOURNAL, PROOF, REVOCATION, CARD, SUBMIT, BACK, INVITE];
/// The format a box file is kept in as an original.
pub const BOX_ORIGINAL: &str = "onedesk-box-original/1";

/// The type its file is recorded with: a letter file (a zip).
pub const TYPE: &str = "application/vnd.onedesk.letter+zip";
/// A resource package file.
pub const TYPE_PACKAGE: &str = "application/vnd.onedesk.package+zip";

/// The file name ending an original of `what` is written out with (7-0 §7.8 export).
pub fn extension(what: &str) -> &'static str {
    match what {
        STAMP | JOURNAL | REVOCATION | SUBMIT | BACK | INVITE => "json",
        PROOF => "odproof",
        CARD => "odid",
        PACKAGE_OUT | PACKAGE_IN => "odpack",
        _ => "odletter",
    }
}

impl Inner {
    /// Keeps `bytes` (signed, unchanged) as the original of `what` about resource `rid`.
    pub(crate) async fn keep_original(&self, actor: Actor, what: &'static str, rid: &str, bytes: &[u8]) -> KResult<()> {
        self.keep_original_as(actor, what, Some(rid), bytes, TYPE).await.map(|_| ())
    }

    /// Keeps `bytes` as an original of `what` (about `rid`, if any), its file recorded as `ty`. Its digest.
    pub(crate) async fn keep_original_as(&self, actor: Actor, what: &'static str, rid: Option<&str>, bytes: &[u8], ty: &str) -> KResult<String> {
        let blob = crate::blobs::hash(bytes);
        crate::blobs::write_file(&self.ws.dir, &blob, bytes).map_err(internal)?;
        self.execute(actor, Command::Original { what: what.into(), rid: rid.map(String::from), blob: blob.clone(), size: bytes.len() as i64, ty: ty.into(), backed: false }).await?;
        Ok(blob)
    }

    /// D832: keeps a stamp's base for a stamp put on before originals were kept, marked as backed (dated today).
    pub(crate) async fn keep_backing(&self, rid: &str, bytes: &[u8]) -> KResult<String> {
        let blob = crate::blobs::hash(bytes);
        crate::blobs::write_file(&self.ws.dir, &blob, bytes).map_err(internal)?;
        let cmd = Command::Original { what: STAMP.into(), rid: Some(rid.into()), blob: blob.clone(), size: bytes.len() as i64, ty: crate::blobs::TYPE_JSON.into(), backed: true };
        self.execute(Actor::Core, cmd).await?;
        Ok(blob)
    }

    /// D830 (7-0 §6.2): keeps a card that came in (its single-file bytes) as an original about contact `rid`, unless
    /// these very bytes are kept already: a card seen again is not kept twice, a new version of it is.
    pub(crate) async fn keep_card(&self, rid: &str, bytes: &[u8]) -> KResult<()> {
        let digest = crate::blobs::hash(bytes);
        let kept: bool = self.read(|c| c.query_row("SELECT EXISTS(SELECT 1 FROM originals WHERE digest = ?1 AND what = ?2)", params![digest, CARD], |r| r.get(0)))?;
        if !kept {
            self.keep_original_as(Actor::Core, CARD, Some(rid), bytes, "application/json").await?;
        }
        Ok(())
    }

    /// D804: keeps each revocation on `p`'s card not yet kept, as an original about `rid` (a contact; none for one's own).
    pub(crate) async fn keep_revocations(&self, rid: Option<&str>, p: &onedesk_formats::card2::Person) -> KResult<()> {
        for (_, doc) in p.revoked.values() {
            let bytes = doc.signed.as_bytes();
            let digest = crate::blobs::hash(bytes);
            let kept: bool = self.read(|c| c.query_row("SELECT EXISTS(SELECT 1 FROM originals WHERE digest = ?1)", [&digest], |r| r.get(0)))?;
            if !kept {
                self.keep_original_as(Actor::Core, REVOCATION, rid, bytes, "application/json").await?;
            }
        }
        Ok(())
    }

    pub(crate) async fn handle_originals(&self, m: &str, params: Value) -> KResult<Value> {
        match m {
            onedesk_protocol::method_s7::ORIGINAL_LIST => {
                let p: OriginalListParams = parse(params)?;
                let rows = self.read(|c| list(c, p.resource.as_deref()))?;
                let out: Vec<OriginalInfo> = rows.into_iter().map(|mut o| { o.here = crate::blobs::path(&self.ws.dir, &o.digest).exists(); o }).collect();
                to_value(out)
            }
            onedesk_protocol::method_s7::ORIGINAL_CHECK => {
                let p: OriginalCheckParams = parse(params)?;
                let row: Option<(String, String)> = self.read(|c| c.query_row("SELECT blob, what FROM originals WHERE digest = ?1 ORDER BY at LIMIT 1", [&p.digest], |r| Ok((r.get(0)?, r.get(1)?))).optional())?;
                let (blob, what) = row.ok_or_else(|| not_found("original"))?;
                let path = crate::blobs::path(&self.ws.dir, &blob);
                let bytes = tokio::task::spawn_blocking(move || std::fs::read(path)).await.map_err(internal)?.map_err(|_| invalid("notHere"))?;
                // The bytes are what was kept: a changed file is said so, not checked as if it were the original.
                if crate::blobs::hash(&bytes) != p.digest {
                    return Err(invalid("blobMismatch"));
                }
                let kept = bytes.clone();
                let signing = match what.as_str() {
                    // 7-0 §6.2 (D622): a stamp's base is checked as the stamp was; an account-page summary is not signed.
                    STAMP => self.recheck(&crate::stamps::check_base(&bytes, &|root: &str| self.known_person(root))),
                    // D834: a revocation is kept as its signed text, without the signature (D804), so like an account-page
                    // summary it is not checked here; the card it came on is.
                    JOURNAL | REVOCATION | INVITE => onedesk_formats::Signing::Unsigned,
                    // D850: a box file is opened with the book's keys here and its signature checked again.
                    #[cfg(feature = "sync")]
                    SUBMIT | BACK => self.recheck(&self.check_box_original(&bytes)),
                    // D830: a card is signed by its own root; its notes are checked with it.
                    CARD => match onedesk_formats::card2::read_any(&bytes) {
                        Ok(c) => {
                            let key = c.root_key().to_string();
                            onedesk_formats::Signing::Valid { fingerprint: crate::identity::fingerprint(&key).unwrap_or_default(), public_key: key, name: c.name().to_string(), by: None }
                        }
                        Err(e) if e.reason.is_too_new() => onedesk_formats::Signing::Invalid { why: e.reason },
                        Err(_) => onedesk_formats::Signing::Invalid { why: onedesk_formats::Reason::BadSignature },
                    },
                    _ => self.check_package_original(bytes).await?,
                };
                // 7-0 §7.6 (D624): with the proof it has here (a device revoked after the proven time is no reason to doubt).
                let signing = self.signing_with_proof(&signing, &p.digest, Some(&kept))?;
                to_value(OriginalCheck { digest: p.digest, signing })
            }
            _ => Err(err_p(onedesk_protocol::ErrorCode::UnknownMethod, &[("method", m)])),
        }
    }

    /// A letter, reply, proposal or package kept as an original, its signature checked again.
    async fn check_package_original(&self, bytes: Vec<u8>) -> KResult<onedesk_formats::Signing> {
        Ok(match tokio::task::spawn_blocking(move || crate::packages::read_package(&bytes)).await.map_err(internal)? {
                    Ok(read) => self.recheck(&read.signing),
                    Err(e) => match e.params.get("reason").map(String::as_str) {
                        Some("tooNew") => onedesk_formats::Signing::Invalid { why: onedesk_formats::Reason::TooNewAlg(e.params.get("name").cloned().unwrap_or_default()) },
                        _ => onedesk_formats::Signing::Invalid { why: onedesk_formats::Reason::BadSignature },
                    },
        })
    }
}

fn parse<T: serde::de::DeserializeOwned>(v: Value) -> KResult<T> {
    serde_json::from_value(if v.is_null() { json!({}) } else { v }).map_err(|e| invalid_params(e.to_string()))
}

/// The originals kept (of one resource, or all), newest first.
pub fn list(c: &Connection, resource: Option<&str>) -> rusqlite::Result<Vec<OriginalInfo>> {
    let mut st = c.prepare("SELECT digest, what, ref, at, size, backed FROM originals WHERE ?1 IS NULL OR ref = ?1 ORDER BY at DESC, digest")?;
    let v = st.query_map([resource], |r| {
        let backed: i64 = r.get(5)?;
        Ok(OriginalInfo { digest: r.get(0)?, what: r.get(1)?, resource: r.get(2)?, at: r.get(3)?, size: r.get(4)?, here: false, backed: (backed != 0).then_some(true) })
    })?;
    v.collect()
}

/// The files of the originals of `unit` (they go with it to the other computers).
pub fn blobs_of_unit(c: &Connection, unit: &str) -> rusqlite::Result<Vec<String>> {
    c.prepare_cached("SELECT DISTINCT blob FROM originals WHERE unit = ?1")?.query_map([unit], |r| r.get(0))?.collect()
}

/// A row of `originals` (here, or as another computer kept it); its file is noted as coming when it is not here.
/// `backed` (D832): a stamp's base kept later than the stamp.
#[allow(clippy::too_many_arguments)]
pub(crate) fn record(c: &Connection, what: &str, rid: Option<&str>, at: i64, blob: &str, size: i64, unit: &str, backed: bool) -> rusqlite::Result<()> {
    if !WHATS.contains(&what) || !crate::blobs::is_blob(blob) {
        return Ok(());
    }
    c.prepare_cached("INSERT INTO blobs (hash, type, size, created_at) VALUES (?1, '', 0, ?2) ON CONFLICT(hash) DO NOTHING")?.execute(params![blob, at])?;
    c.prepare_cached("INSERT OR IGNORE INTO originals (digest, what, ref, at, blob, size, unit, backed) VALUES (?1, ?2, ?3, ?4, ?1, ?5, ?6, ?7)")?.execute(params![blob, what, rid, at, size, unit, backed as i64])?;
    Ok(())
}

impl Tx<'_> {
    pub(crate) fn original(&mut self, what: &str, rid: Option<&str>, blob: &str, size: i64, ty: &str, backed: bool) -> KResult<Outcome> {
        let unit = match rid {
            Some(rid) => crate::units::unit_of(self.tx, rid),
            None => crate::units::workspace_unit(self.tx),
        }
        .map_err(db_err)?;
        self.tx
            .execute(
                "INSERT INTO blobs (hash, type, size, created_at) VALUES (?1, ?2, ?3, ?4) ON CONFLICT(hash) DO UPDATE SET type = excluded.type, size = excluded.size WHERE blobs.type = ''",
                params![blob, ty, size, self.at],
            )
            .map_err(db_err)?;
        record(self.tx, what, rid, self.at, blob, size, &unit, backed).map_err(db_err)?;
        let mut d = json!({ "digest": blob, "what": what, "ref": rid, "at": self.at, "size": size });
        if backed {
            d["backed"] = json!(true);
        }
        self.journal.borrow_mut().aux(unit, None, "original", d);
        self.audit(if backed { "original.back" } else { "original.keep" }, rid.unwrap_or(what), &json!({ "what": what, "digest": blob, "size": size }))?;
        Ok(Outcome { changed: true, ..Default::default() })
    }
}
