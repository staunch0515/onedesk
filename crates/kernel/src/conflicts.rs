//! Stage 4 §12.3: proposals “a change from another device”, worked out on every copy from the registers that have
//! more than one head. They are this copy's own (never in the journal, never in a digest).

use serde_json::Value;

use crate::store::{self, Row};

/// `body.source` of such a proposal.
pub const SOURCE: &str = "conflict";

/// Whether a row is one of them.
pub fn is_conflict(r: &Row) -> bool {
    r.kind == store::KIND_PROPOSAL && r.body.get("source").and_then(Value::as_str) == Some(SOURCE)
}
