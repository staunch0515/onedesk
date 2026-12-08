//! Stage 4 §14 (同-20, 同-21): what every table of the workspace database is, for sync. Every `CREATE TABLE` of the
//! migrations has a row here (`pnpm lint` checks it); a new table's design says which class it is.

/// The class of a table.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Class {
    /// Its content goes to the other copies (through the journal: resources by their registers, the rest as side
    /// records).
    Synced,
    /// This copy's own; never in the journal.
    Local,
    /// Worked out from synced data on every copy (an index, the history, the conflict proposals).
    Derived,
    /// The journal itself: each copy keeps its own copy of the entries.
    Journal,
    /// Gone (dropped by a later migration) or only there during one migration.
    Gone,
}

/// Every table, and why it is in its class.
pub const TABLES: &[(&str, Class, &str)] = &[
    // Rows of `core:plugin-state` (permission confirmations included, 插-20), rows with an `external_key` and the
    // conflict proposals are this copy's; columns `ai_visible`, `external_key`, `state` are local; `parent_id`,
    // `deleted_at`, `delete_batch`, `unit`, `rev`, `updated_*` are derived.
    ("resources", Class::Synced, "by register; see the comment above"),
    ("field_heads", Class::Synced, "the heads of each register (they go with a snapshot, §2 item 5)"),
    ("field_replaced", Class::Synced, "writes replaced before they arrived"),
    ("purged", Class::Synced, "tombstones"),
    ("stamps", Class::Synced, "aux stamp"),
    ("stamp_log", Class::Synced, "aux stamp / unstamp"),
    ("stamp_values", Class::Synced, "what the earliest stamp fixed (§12.9)"),
    ("frozen", Class::Synced, "aux stamp"),
    ("copies", Class::Synced, "aux copy; the package file is fetched when needed"),
    ("sealed", Class::Synced, "aux sealed"),
    ("letters", Class::Synced, "aux letter"),
    ("letter_replies", Class::Synced, "aux reply"),
    ("originals", Class::Synced, "aux original; the file is fetched as the files a page uses (7-0 §6)"),
    ("proofs", Class::Synced, "aux proof: the volume, then each witness added later (7-0 §7)"),
    ("proof_leaves", Class::Derived, "from the leaves of each volume"),
    ("witness_trust", Class::Synced, "aux trust: whom the person takes as a witness (7-0 §8.4)"),
    ("secret_names", Class::Synced, "aux secretName: only the names, the values stay in this computer's keychain"),
    ("owner", Class::Synced, "aux owner, the workspace unit"),
    ("pack_links", Class::Synced, "aux links: what an imported package said each reference points to (D825)"),
    ("pack_targets", Class::Synced, "aux links: what a target outside its package is (D825)"),
    ("pack_roots", Class::Synced, "aux links / linkGuess: the reader's switch for each import (D824)"),
    ("wakes", Class::Synced, "aux wake: every copy knows the alarm, only its device rings it (stage 6 §10.2)"),
    ("journal", Class::Journal, "the journal"),
    ("journal_seen", Class::Local, "how far this copy has each chain, and the hash of its last entry (stage 5 §10.1)"),
    ("aux_log", Class::Synced, "the side records of each unit as they came; the digest and the snapshots read them (stage 5 §9.1)"),
    ("journal_waiting", Class::Local, "entries waiting here"),
    ("unit_keys", Class::Local, "book keys from the box, sealed with this workspace's keyring key (stage 5 §6.2)"),
    ("peers", Class::Local, "the other copies seen in the sync box (stage 5 §10)"),
    ("peer_seen", Class::Local, "how far the other copies have each chain (their seen files)"),
    ("handoffs", Class::Local, "secrets handed to or received from another device (names only, stage 5 §16)"),
    ("unit_sync", Class::Local, "each unit's sync state and self-check here (stage 5 §12)"),
    ("snapshot_rows", Class::Local, "rows taken from a snapshot, until every entry it already held has come (stage 5 §25.12)"),
    ("snapshot_cover", Class::Local, "how far each loaded snapshot had the other units (stage 5 §25.12)"),
    ("post_sent", Class::Local, "letters sent from this device through a mailbox, until taken (stage 6 §6.7)"),
    ("post_seen", Class::Local, "files of this person's mailbox slot handled on this device (stage 6 §6.7)"),
    ("letters_pending", Class::Local, "a stranger's letters waiting for the user, on the device that takes the mailbox (stage 6.5 §8.2)"),
    ("ballots_issued", Class::Synced, "aux ballot: whom a call's ballots were given (stage 6.5 §9.3)"),
    ("ballots_used", Class::Synced, "aux ballot: the ballots replies came with (stage 6.5 §9.3)"),
    ("ballot_mine", Class::Local, "the ballots this device asked for, and the answer waiting for one (stage 6.5 §9.3)"),
    ("unit_members", Class::Derived, "from the op unit entries of a shared unit (stage 7, attachment A §2)"),
    ("unit_cutoffs", Class::Derived, "from the same entries' cutoffs"),
    ("unit_share", Class::Local, "how this computer reaches a shared unit's box, and the snapshot it was built from (stage 7 §6.6)"),
    ("share_signers", Class::Local, "who signed each writer's files in a shared box (attachment A §8)"),
    ("submits", Class::Local, "what this device handed the host of a master copy (attachment B §3)"),
    ("posted", Class::Local, "on the host: every item done, once (attachment B §4.1)"),
    ("writers", Class::Derived, "from the aux writer records"),
    ("pending_loosen", Class::Local, "a rule another copy lifted, until this user answers (§12.10)"),
    ("overridden", Class::Local, "a value that is not text which lost to a later write, for the history (§18.1)"),
    ("meta", Class::Local, "this copy's writer, its device id and its rebuilt-once marks"),
    ("revisions", Class::Derived, "this copy's history (同-16)"),
    ("audit", Class::Local, "同-21"),
    ("audit_counts", Class::Local, "同-21"),
    ("resource_meta", Class::Local, "favourite synced through aux favorite; last use and use count are this copy's"),
    ("plugin_storage", Class::Local, "a plugin's own key-value store"),
    ("ui_state", Class::Local, "the shell's state"),
    ("search", Class::Derived, "the full-text index"),
    ("refs", Class::Derived, "references, resolved from synced data only (§14.4)"),
    ("runs", Class::Local, "runs happen on one computer"),
    ("run_artifacts", Class::Local, "with the runs"),
    ("upgrade_batches", Class::Local, "takeovers; the resources' changes go through the journal"),
    ("upgrade_items", Class::Local, "with the batches"),
    ("blobs", Class::Derived, "the files' list; the files themselves are fetched when needed (stage 5)"),
    ("blob_uses", Class::Derived, "aux blob says which file a resource uses"),
    ("identity", Class::Local, "before stage 2: read only"),
    ("outbox", Class::Gone, "dropped by 0027 (核-17)"),
    ("stamps_by_ts", Class::Gone, "only during 0028"),
];

/// Configuration parameters that are this computer's (§14.3): written into the configuration node's `params` but never
/// into the journal nor a digest. `mcp.*` is every parameter under `mcp.`.
pub const LOCAL_PARAMS: &[&str] = &["ui.language", "mcp.*"];

/// Whether the parameter `name` of a configuration node is this computer's.
pub fn local_param(name: &str) -> bool {
    LOCAL_PARAMS.iter().any(|p| match p.strip_suffix('*') {
        Some(prefix) => name.starts_with(prefix),
        None => name == *p,
    })
}

/// The class of `table` (`None`: not listed).
pub fn class(table: &str) -> Option<Class> {
    TABLES.iter().find(|(t, _, _)| *t == table).map(|(_, c, _)| *c)
}

/// Stage 5 §20.1: whether `sql` writes only the sync module's local tables (`Command::SyncLocal`).
pub fn sync_local_statement(sql: &str) -> bool {
    let s = sql.trim_start().to_ascii_lowercase();
    let tables = ["unit_keys", "peers", "peer_seen", "unit_sync", "handoffs", "post_sent", "post_seen", "letters_pending", "ballot_mine", "unit_share", "share_signers", "submits", "posted"];
    // A copy that has just taken the box's workspace id forgets what it wrote under its own (stage 5 §11.2).
    if ["delete from journal ", "delete from journal_seen ", "delete from aux_log "].iter().any(|p| s.starts_with(p)) {
        return true;
    }
    let target = ["insert or ignore into ", "insert or replace into ", "insert into ", "update ", "delete from "]
        .iter()
        .find_map(|p| s.strip_prefix(p))
        .and_then(|rest| rest.split(|ch: char| ch.is_whitespace() || ch == '(').next());
    match target {
        Some("meta") => s.contains("'sync.") || s.contains("key = 'workspace_id'"),
        Some(t) => tables.contains(&t),
        None => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every table a migration makes is listed (the lint does the same from the files).
    #[test]
    fn every_table_has_a_class() {
        for (name, sql) in crate::workspace::MIGRATIONS {
            for line in sql.lines() {
                let l = line.trim().to_ascii_uppercase();
                let Some(rest) = l.strip_prefix("CREATE TABLE ").or_else(|| l.strip_prefix("CREATE VIRTUAL TABLE ")) else { continue };
                let rest = rest.trim_start_matches("IF NOT EXISTS ").trim();
                let t: String = rest.chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '_').collect::<String>().to_ascii_lowercase();
                assert!(class(&t).is_some(), "{name}: table {t} has no class in sync_classes.rs");
            }
        }
        assert!(local_param("mcp.allowProposals") && local_param("ui.language") && !local_param("protection.readonly"));
    }
}
