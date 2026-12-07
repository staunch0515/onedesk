//! D487 §21 (K9): a read-only copy of a published subtree is written only by its import. A core rule (stage 4 §16.1:
//! another copy's rows may arrive through sync on a device without the packages module), so it lives here.

use onedesk_protocol::ErrorCode;
use rusqlite::Connection;

use crate::pipeline::{Command, MoveDest};
use crate::store::{self, Row, ORIGIN_COPY};
use crate::util::{err_p, KResult};

fn in_copy(conn: &Connection, id: &str) -> KResult<Option<Row>> {
    Ok(store::get(conn, id)
        .map_err(crate::pipeline::db_err)?
        .filter(|r| r.origin == ORIGIN_COPY))
}

/// Stage 6 §7.4 (共-12, D573): a page a received letter came with (not a page inside one): a copy whose origin is
/// the letter (not itself a copy) and whose parent is not a copy. It may be moved anywhere writable — the user files
/// it — and stays a read-only copy; or deleted.
fn letter_page(conn: &Connection, r: &Row) -> KResult<bool> {
    let Some(origin) = r.origin_ref.as_deref().filter(|o| *o != r.id) else { return Ok(false) };
    if store::get_any(conn, origin).map_err(crate::pipeline::db_err)?.is_none_or(|o| o.origin == ORIGIN_COPY) {
        return Ok(false);
    }
    Ok(match r.parent_id.as_deref() {
        Some(p) => in_copy(conn, p)?.is_none(),
        None => true,
    })
}

/// D487 §21 (K9): nothing writes inside a read-only copy but its import; the whole copy may be deleted (its root).
pub fn guard_copy(conn: &Connection, cmd: &Command, rules: &std::collections::HashMap<String, crate::pipeline::KindRule>) -> KResult<()> {
    let refuse = || Err(err_p(ErrorCode::Denied, &[("reason", "readOnlyCopy")]));
    // Stage 5 §15 (书-21): a reader's layer (bookmarks, notes) may go into a copy.
    let reader = |kind: &str| rules.get(kind).is_some_and(|r| r.reader_layer);
    let is_root = |r: &Row| r.origin_ref.as_deref() == Some(r.id.as_str()) || letter_page(conn, r).unwrap_or(false);
    match cmd {
        Command::Update { id, .. } | Command::Params { id, .. } | Command::Restore { id, .. } => {
            if in_copy(conn, id)?.is_some() {
                return refuse();
            }
        }
        Command::Create(n) if reader(&n.kind) => {}
        Command::Create(n) => {
            if let Some(p) = &n.parent {
                if in_copy(conn, p)?.is_some() {
                    return refuse();
                }
            }
        }
        Command::Move { id, dest } => {
            if in_copy(conn, id)?.is_some_and(|r| !is_root(&r)) {
                return refuse();
            }
            if store::get(conn, id).map_err(crate::pipeline::db_err)?.is_some_and(|r| reader(&r.kind)) {
                return Ok(());
            }
            let target = match dest {
                MoveDest::Inside(Some(p)) => in_copy(conn, p)?,
                MoveDest::Before(t) | MoveDest::After(t) => {
                    in_copy(conn, t)?.filter(|r| !is_root(r))
                }
                _ => None,
            };
            if target.is_some() {
                return refuse();
            }
        }
        Command::Delete { id } if in_copy(conn, id)?.is_some_and(|r| !is_root(&r)) => return refuse(),
        _ => {}
    }
    Ok(())
}


impl crate::kernel::Inner {
    /// What a read-only copy came from (its publisher, edition…), when the packages module is there.
    pub(crate) fn copy_of_row(&self, r: &Row) -> crate::util::KResult<Option<onedesk_protocol::CopyInfo>> {
        #[cfg(feature = "packages")]
        if r.origin == ORIGIN_COPY {
            return Ok(self.copy_info(r.origin_ref.as_deref())?.map(|c| self.with_links(c, r)));
        }
        let _ = r;
        Ok(None)
    }

    /// D824: the import's switch, when `r` came with a package that said where its references point.
    #[cfg(feature = "packages")]
    fn with_links(&self, mut info: onedesk_protocol::CopyInfo, r: &Row) -> onedesk_protocol::CopyInfo {
        if let Ok(Some((root, guess))) = self.read(|c| match crate::pack_links::root_of(c, r)? {
            Some(root) => Ok(Some((root.clone(), crate::pack_links::guess(c, &root)?))),
            None => Ok(None),
        }) {
            info.links_root = Some(root);
            info.guess = Some(guess);
        }
        info
    }

    /// Where a starter came from, when the packages module is there.
    pub(crate) fn starter_of_row(&self, r: &Row) -> Option<onedesk_protocol::CopyInfo> {
        #[cfg(feature = "packages")]
        if r.origin == store::ORIGIN_STARTER {
            return self.starter_info(r.origin_ref.as_deref()).map(|c| self.with_links(c, r));
        }
        let _ = r;
        None
    }
}
