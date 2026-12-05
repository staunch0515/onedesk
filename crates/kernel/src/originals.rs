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
const WHATS: [&str; 6] = [LETTER_IN, LETTER_OUT, REPLY_IN, REPLY_OUT, PROPOSAL_IN, PROPOSAL_OUT];

/// The type its file is recorded with: a letter file (a zip).
pub const TYPE: &str = "application/vnd.onedesk.letter+zip";

impl Inner {
    /// Keeps `bytes` (signed, unchanged) as the original of `what` about resource `rid`.
    pub(crate) async fn keep_original(&self, actor: Actor, what: &'static str, rid: &str, bytes: &[u8]) -> KResult<()> {
        let blob = crate::blobs::hash(bytes);
        crate::blobs::write_file(&self.ws.dir, &blob, bytes).map_err(internal)?;
        self.execute(actor, Command::Original { what: what.into(), rid: rid.to_string(), blob, size: bytes.len() as i64 }).await?;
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
                let blob: Option<String> = self.read(|c| c.query_row("SELECT blob FROM originals WHERE digest = ?1 LIMIT 1", [&p.digest], |r| r.get(0)).optional())?;
                let blob = blob.ok_or_else(|| not_found("original"))?;
                let path = crate::blobs::path(&self.ws.dir, &blob);
                let bytes = tokio::task::spawn_blocking(move || std::fs::read(path)).await.map_err(internal)?.map_err(|_| invalid("notHere"))?;
                // The bytes are what was kept: a changed file is said so, not checked as if it were the original.
                if crate::blobs::hash(&bytes) != p.digest {
                    return Err(invalid("blobMismatch"));
                }
                let signing = match tokio::task::spawn_blocking(move || crate::packages::read_package(&bytes)).await.map_err(internal)? {
                    Ok(read) => self.recheck(&read.signing),
                    Err(e) => match e.params.get("reason").map(String::as_str) {
                        Some("tooNew") => onedesk_formats::Signing::Invalid { why: onedesk_formats::Reason::TooNewAlg(e.params.get("name").cloned().unwrap_or_default()) },
                        _ => onedesk_formats::Signing::Invalid { why: onedesk_formats::Reason::BadSignature },
                    },
                };
                to_value(OriginalCheck { digest: p.digest, signing: self.plugin_signing(&signing) })
            }
            _ => Err(err_p(onedesk_protocol::ErrorCode::UnknownMethod, &[("method", m)])),
        }
    }
}

fn parse<T: serde::de::DeserializeOwned>(v: Value) -> KResult<T> {
    serde_json::from_value(if v.is_null() { json!({}) } else { v }).map_err(|e| invalid_params(e.to_string()))
}

/// The originals kept (of one resource, or all), newest first.
pub fn list(c: &Connection, resource: Option<&str>) -> rusqlite::Result<Vec<OriginalInfo>> {
    let mut st = c.prepare("SELECT digest, what, ref, at, size FROM originals WHERE ?1 IS NULL OR ref = ?1 ORDER BY at DESC, digest")?;
    let v = st.query_map([resource], |r| Ok(OriginalInfo { digest: r.get(0)?, what: r.get(1)?, resource: r.get(2)?, at: r.get(3)?, size: r.get(4)?, here: false }))?;
    v.collect()
}

/// The files of the originals of `unit` (they go with it to the other computers).
pub fn blobs_of_unit(c: &Connection, unit: &str) -> rusqlite::Result<Vec<String>> {
    c.prepare_cached("SELECT DISTINCT blob FROM originals WHERE unit = ?1")?.query_map([unit], |r| r.get(0))?.collect()
}

/// A row of `originals` (here, or as another computer kept it); its file is noted as coming when it is not here.
pub(crate) fn record(c: &Connection, what: &str, rid: Option<&str>, at: i64, blob: &str, size: i64, unit: &str) -> rusqlite::Result<()> {
    if !WHATS.contains(&what) || !crate::blobs::is_blob(blob) {
        return Ok(());
    }
    c.prepare_cached("INSERT INTO blobs (hash, type, size, created_at) VALUES (?1, '', 0, ?2) ON CONFLICT(hash) DO NOTHING")?.execute(params![blob, at])?;
    c.prepare_cached("INSERT OR IGNORE INTO originals (digest, what, ref, at, blob, size, unit) VALUES (?1, ?2, ?3, ?4, ?1, ?5, ?6)")?.execute(params![blob, what, rid, at, size, unit])?;
    Ok(())
}

impl Tx<'_> {
    pub(crate) fn original(&mut self, what: &str, rid: &str, blob: &str, size: i64) -> KResult<Outcome> {
        let unit = crate::units::unit_of(self.tx, rid).map_err(db_err)?;
        self.tx
            .execute(
                "INSERT INTO blobs (hash, type, size, created_at) VALUES (?1, ?2, ?3, ?4) ON CONFLICT(hash) DO UPDATE SET type = excluded.type, size = excluded.size WHERE blobs.type = ''",
                params![blob, TYPE, size, self.at],
            )
            .map_err(db_err)?;
        record(self.tx, what, Some(rid), self.at, blob, size, &unit).map_err(db_err)?;
        self.journal.borrow_mut().aux(unit, None, "original", json!({ "digest": blob, "what": what, "ref": rid, "at": self.at, "size": size }));
        self.audit("original.keep", rid, &json!({ "what": what, "digest": blob, "size": size }))?;
        Ok(Outcome { changed: true, ..Default::default() })
    }
}
