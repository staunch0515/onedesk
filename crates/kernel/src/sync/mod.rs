//! Stage 5 (同-23 to 同-33, 同-43): the sync module. It takes this copy's journal to a sync box and takes the other
//! copies' from it; it encrypts, signs and checks; it keeps the book keys. It never touches a network or a folder
//! itself: everything in the box goes through a [`BoxStore`] — in the app a plugin implementing `onedesk.store/1`
//! (stage 5 §7.3), in tests anything that keeps files.
//!
//! The box (stage 5 §6.1):
//!
//! ```text
//! box.json                         which workspace (in the clear, ids only)
//! tips/<writer>                    how far each writer has written each unit (only that writer replaces it)
//! <unit>/keys/<epoch>-<issuer>-<device>   the unit's book key for one device
//! <unit>/log/<writer>/<from>-<to>  a segment of entries, never changed
//! <unit>/snap/<ts>-<writer>        a snapshot
//! <unit>/seen/<writer>             how far that writer has taken every writer of the unit, and its self-check
//! ckpt/<ts>-<writer>               a checkpoint: the list of one whole set of snapshots (stage 5 §5-1, D906)
//! ```
//!
//! A round ([`Inner::sync_round`]): read the tips; write this copy's new entries as segments and its tips; take the
//! segments others wrote that this copy lacks; write the `seen` of every unit that moved, and compare the self-check
//! with the other copies' (同-43).

pub mod auto;
pub mod checkpoint;
pub mod clean;
pub mod handoff;
pub mod keys;
pub mod master;
pub mod pair;
pub mod plugin_store;
pub mod rekey;
pub mod revoke;
pub mod round;
pub mod rpc;
pub mod setup;
pub mod share;
pub mod snapshot;

use std::future::Future;
use std::pin::Pin;

use crate::util::KResult;

/// What a box store's calls return.
pub type Fut<'a, T> = Pin<Box<dyn Future<Output = KResult<T>> + Send + 'a>>;

/// A place that keeps files (同-32): the four things a sync box needs, and replacing the two files a copy keeps up to
/// date. Names are paths relative to the box, with `/`.
pub trait BoxStore: Send + Sync {
    /// Every file whose name starts with `prefix` (at any depth), as full names; files being written, a cloud drive's
    /// conflict copies and the like may be there too (the caller skips names it did not write).
    fn list<'a>(&'a self, prefix: &'a str) -> Fut<'a, Vec<String>>;
    /// A file's bytes; `None` when it is not there (any more).
    fn read<'a>(&'a self, name: &'a str) -> Fut<'a, Option<Vec<u8>>>;
    /// A new file, whole or not at all. `false` when one of that name is there already (it is left as it is).
    fn write<'a>(&'a self, name: &'a str, bytes: Vec<u8>) -> Fut<'a, bool>;
    /// Writes a file over the one of that name (only a copy's own `tips` and `seen`).
    fn replace<'a>(&'a self, name: &'a str, bytes: Vec<u8>) -> Fut<'a, ()>;
    /// Removes a file; fine when it is not there.
    fn remove<'a>(&'a self, name: &'a str) -> Fut<'a, ()>;
}

/// `box.json`.
pub const BOX_INFO: &str = "box.json";

/// The tips file of a writer.
pub fn tips_path(writer: &str) -> String {
    format!("tips/{writer}")
}

/// The `seen` file of a writer in a unit.
pub fn seen_path(unit: &str, writer: &str) -> String {
    format!("{unit}/seen/{writer}")
}
