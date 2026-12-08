//! A workspace database as an app of a given published version left it after real use (rule 6, D460: upgrade
//! tests run on databases that hold data, from the first release — 1.1.0 — on).
//!
//! Nothing binary is kept in the repository: `sample_database(dir, k)` applies the first `k` migrations and then
//! writes rows with plain SQL, the way the kernel of that version stored them (shapes taken from a real workspace:
//! parameters in `body.params`, whole-record snapshots in `revisions`, one audit row per change…). Only the tables
//! and columns that exist at version `k` are written, so the same sample serves every starting version.
//!
//! Used with `#[path = "common/sample_db.rs"] mod sample_db;` (not part of `common`, so the other test programs
//! do not compile it).
#![allow(dead_code)]

use std::path::Path;

use onedesk_kernel::workspace::{DB_FILE, INFO_FILE, MIGRATIONS};
use rusqlite::{params, Connection};
use serde_json::{json, Value};

/// The first formal release (git tag `v1.1.0`) registered migrations 0001–0014.
pub const V_1_1_0: usize = 14;
pub const V_1_1_0_LAST: &str = "0014_ai_visible_default_off";

pub const WORKSPACE_ID: &str = "5d0c3a9e1f7b4c62a8e4b1d93f06c7a2";
pub const WORKSPACE_NAME: &str = "研发部日常";

/// A stable 32-hex id for a readable tag (ids in a real workspace are random; here they must be repeatable).
pub fn rid(tag: &str) -> String {
    let fnv = |seed: u64| tag.bytes().fold(seed, |h, b| (h ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3));
    format!("{:016x}{:016x}", fnv(0xcbf2_9ce4_8422_2325), fnv(0x8422_2325_cbf2_9ce4))
}

/// Milliseconds: `day` days and `min` minutes after the workspace was created (2026-08-06).
pub fn at(day: i64, min: i64) -> i64 {
    1_786_000_000_000 + day * 86_400_000 + min * 60_000
}

#[derive(Clone)]
pub struct Res {
    pub id: String,
    pub kind: &'static str,
    pub plugin_version: Option<&'static str>,
    pub tree: &'static str,
    pub parent: Option<String>,
    pub pos: i64,
    pub name: String,
    pub description: String,
    pub tags: Value,
    pub body: Value,
    pub origin: &'static str,
    pub origin_ref: Option<String>,
    pub external_key: Option<String>,
    pub state: &'static str,
    pub created_at: i64,
    pub created_by: &'static str,
    pub updated_at: i64,
    pub updated_by: &'static str,
    pub deleted_at: Option<i64>,
    pub delete_batch: Option<String>,
}

fn res(tag: &str, kind: &'static str, tree: &'static str, parent: Option<&str>, pos: i64, name: &str, created: i64) -> Res {
    Res {
        id: rid(tag),
        kind,
        plugin_version: None,
        tree,
        parent: parent.map(rid),
        pos,
        name: name.into(),
        description: String::new(),
        tags: json!([]),
        body: json!({}),
        origin: "original",
        origin_ref: None,
        external_key: None,
        state: "ok",
        created_at: created,
        created_by: "user",
        updated_at: created,
        updated_by: "user",
        deleted_at: None,
        delete_batch: None,
    }
}

/// The whole record after a change, as `revisions.snapshot` holds it.
fn snapshot(r: &Res, rev: i64) -> String {
    json!({
        "id": r.id, "kind": r.kind, "pluginVersion": r.plugin_version, "tree": r.tree, "parentId": r.parent, "pos": r.pos,
        "name": r.name, "description": r.description, "tags": r.tags, "body": r.body, "origin": r.origin,
        "originRef": r.origin_ref, "state": r.state, "rev": rev, "createdAt": r.created_at, "createdBy": r.created_by,
        "updatedAt": r.updated_at, "updatedBy": r.updated_by, "deletedAt": r.deleted_at,
    })
    .to_string()
}

/// One resource with its history: `steps` are (operation, changed fields, the record after it), oldest first.
/// Writes the row (the last step), one revision per step and the audit row the pipeline wrote with each.
fn put(conn: &Connection, steps: &[(&str, Value, Res)]) {
    let (_, _, last) = steps.last().expect("at least the creation");
    conn.execute(
        "INSERT INTO resources (id, kind, plugin_version, tree, parent_id, pos, name, description, tags, body, origin, origin_ref,
                                external_key, state, rev, created_at, created_by, updated_at, updated_by, deleted_at, delete_batch)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20, ?21)",
        params![
            last.id, last.kind, last.plugin_version, last.tree, last.parent, last.pos, last.name, last.description,
            last.tags.to_string(), last.body.to_string(), last.origin, last.origin_ref, last.external_key, last.state,
            steps.len() as i64, last.created_at, last.created_by, last.updated_at, last.updated_by, last.deleted_at, last.delete_batch
        ],
    )
    .unwrap();
    for (i, (op, fields, r)) in steps.iter().enumerate() {
        let rev = i as i64 + 1;
        conn.execute(
            "INSERT INTO revisions (resource_id, rev, at, actor, op, fields, snapshot) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![r.id, rev, r.updated_at, r.updated_by, op, fields.to_string(), snapshot(r, rev)],
        )
        .unwrap();
        let params_only = fields.as_array().is_some_and(|f| !f.is_empty() && f.iter().all(|x| x.as_str().is_some_and(|s| s.starts_with("params."))));
        let (audit_op, summary) = match *op {
            "create" => ("resource.create", json!({ "kind": r.kind })),
            "move" => ("resource.move", json!({ "parent": r.parent, "pos": r.pos })),
            "delete" => ("resource.delete", json!({ "batch": r.delete_batch, "count": 1, "ids": [r.id] })),
            "restore" => ("resource.restore", json!({ "fields": fields })),
            _ if r.kind == "core:plugin-state" => ("plugin.state", json!({ "fields": fields })),
            _ if params_only => ("params.set", json!({ "fields": [], "params": fields.as_array().map_or(0, Vec::len) })),
            _ => ("resource.update", json!({ "fields": fields })),
        };
        let object = if audit_op == "plugin.state" { r.name.clone() } else { r.id.clone() };
        audit(conn, r.updated_at, r.updated_by, audit_op, &object, summary, "ok");
    }
}

fn audit(conn: &Connection, at: i64, actor: &str, op: &str, object: &str, summary: Value, result: &str) -> i64 {
    conn.execute(
        "INSERT INTO audit (at, actor, op, object, summary, result) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![at, actor, op, object, summary.to_string(), result],
    )
    .unwrap();
    conn.last_insert_rowid()
}

fn text_param(value: &str) -> Value {
    json!({ "type": "text", "value": value })
}

/// What the search index holds for a record: tags and every string in the body.
fn search_text(r: &Res) -> String {
    fn strings(v: &Value, out: &mut Vec<String>) {
        match v {
            Value::String(s) => out.push(s.clone()),
            Value::Array(a) => a.iter().for_each(|x| strings(x, out)),
            Value::Object(o) => o.iter().for_each(|(k, x)| {
                if !matches!(x, Value::Object(_) | Value::Array(_)) {
                    out.push(k.clone());
                }
                strings(x, out)
            }),
            _ => {}
        }
    }
    let mut out = vec![];
    if !r.description.is_empty() {
        out.push(r.description.clone());
    }
    strings(&r.tags, &mut out);
    strings(&r.body, &mut out);
    out.join("\n")
}

/// Ids of the sample's resources that tests name.
pub struct Sample {
    pub env_default: String,
    pub env_test: String,
    pub env_prod: String,
    pub config: String,
    pub group_gateway: String,
    pub group_orders: String,
    pub group_reports: String,
    /// `test.alpha:item` (its plugin is installed in tests): three revisions, tags, a favorite.
    pub item_query: String,
    /// `test.alpha:item`: created, edited, then restored to the first text.
    pub item_refund: String,
    /// `test.alpha:item` at the top level, created by a plugin, with an external key.
    pub item_checklist: String,
    /// `test.alpha:item` whose source file is gone (`state = missing`).
    pub item_missing: String,
    /// `demo.notes:note` (a plugin that is not installed): nested body.
    pub note_refund: String,
    pub note_weekly: String,
    pub note_review: String,
    /// One deleted batch: a group and the two items under it.
    pub deleted_group: String,
    pub deleted_items: [String; 2],
    pub delete_batch: String,
    /// Runs (from 0005): finished, failed, kept under a name, and one still `running` when the app was killed.
    pub run_ok: String,
    pub run_failed: String,
    pub run_kept: String,
    pub run_running: String,
}

impl Sample {
    pub fn ids() -> Sample {
        Sample {
            env_default: rid("env/default"),
            env_test: rid("env/test"),
            env_prod: rid("env/prod"),
            config: rid("config/workspace"),
            group_gateway: rid("group/gateway"),
            group_orders: rid("group/orders"),
            group_reports: rid("group/reports"),
            item_query: rid("item/query-order"),
            item_refund: rid("item/create-refund"),
            item_checklist: rid("item/checklist"),
            item_missing: rid("item/missing-file"),
            note_refund: rid("note/refund-flow"),
            note_weekly: rid("note/weekly-47"),
            note_review: rid("note/review"),
            deleted_group: rid("deleted/group"),
            deleted_items: [rid("deleted/item-1"), rid("deleted/item-2")],
            delete_batch: rid("batch/old-api"),
            run_ok: rid("run/ok"),
            run_failed: rid("run/failed"),
            run_kept: rid("run/kept"),
            run_running: rid("run/running"),
        }
    }
}

/// Builds the database of an app at version `k` (the first `k` migrations) in `dir` and fills it.
pub fn sample_database(dir: &Path, k: usize) -> Sample {
    assert!((1..=MIGRATIONS.len()).contains(&k));
    std::fs::create_dir_all(dir).unwrap();
    std::fs::write(
        dir.join(INFO_FILE),
        serde_json::to_vec_pretty(&json!({ "id": WORKSPACE_ID, "name": WORKSPACE_NAME, "lastOpenedAt": at(100, 0) })).unwrap(),
    )
    .unwrap();
    let conn = Connection::open(dir.join(DB_FILE)).unwrap();
    conn.pragma_update(None, "journal_mode", "WAL").unwrap();
    // The rows are written the way the apps before 0025 (stage 4's order keys) wrote them; a later version's sample
    // is that data carried up by its own migrations, as an upgraded database would be.
    let migrate = |from: usize, to: usize| {
        for (i, (_, sql)) in MIGRATIONS.iter().enumerate().take(to).skip(from) {
            conn.execute_batch(sql).unwrap();
            conn.execute(
                "INSERT INTO meta (key, value) VALUES ('schema_version', ?1) ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                [(i + 1).to_string()],
            )
            .unwrap();
        }
    };
    let written_at = k.min(BEFORE_ORDER_KEYS);
    migrate(0, written_at);
    conn.execute("INSERT INTO meta (key, value) VALUES ('workspace_id', ?1)", [WORKSPACE_ID]).unwrap();
    let s = Sample::ids();
    let live = fill_resources(&conn, k);
    fill_side_tables(&conn, &s);
    if k >= 2 {
        fill_search(&conn, k, &live);
        // 0002: a `restore` revision names the history entry it restored.
        conn.execute("UPDATE revisions SET restored_from = '1:body.text' WHERE resource_id = ?1 AND op = 'restore'", [&s.item_refund]).unwrap();
    }
    if k >= 5 {
        fill_runs(&conn, k, &s);
    }
    if k >= 6 {
        fill_versions_and_secrets(&conn, k, &s);
    }
    if k >= 8 {
        fill_refs(&conn, k, &s);
    }
    if k >= 15 {
        fill_after_1_1_0(&conn, k, &s);
    }
    migrate(written_at, k);
    if k >= 27 {
        fill_journal(&conn, &s);
    }
    if k >= 28 {
        // 0028 (stage 4 §10, §13): a register changed on two devices, a write replaced before it arrived, a tombstone,
        // a loosened rule waiting.
        conn.execute("INSERT INTO field_heads (resource_id, field, ts, value) VALUES (?1, 'name', '019fd5e544000001-77aa00bb11cc22dd', '\"旧名\"')", [&s.item_refund]).unwrap();
        conn.execute("INSERT INTO field_heads (resource_id, field, ts, value) VALUES (?1, 'name', '019fd5e544000002-5a3c9e01d2b4f687', NULL)", [&s.item_refund]).unwrap();
        conn.execute("INSERT INTO field_replaced (resource_id, field, ts) VALUES (?1, 'description', '019fd5e544000003-77aa00bb11cc22dd')", [&s.item_refund]).unwrap();
        conn.execute("INSERT INTO purged (id, ts, unit) VALUES ('0f0f0f0f0f0f0f0f0f0f0f0f0f0f0f0f', '019fd5e544000004-5a3c9e01d2b4f687', ?1)", [WORKSPACE_ID]).unwrap();
        conn.execute("INSERT INTO pending_loosen (resource_id, field, ts, strict) VALUES (?1, 'body.text', '019fd5e544000005-77aa00bb11cc22dd', 'readonly')", [&s.item_refund]).unwrap();
    }
    if k >= 29 && !rows_in(&conn, "stamp_values") {
        // 0029 (stage 4 §12.9): what a stamp fixed (the migration fills it for the stamps there were).
        conn.execute("INSERT INTO stamp_values (resource_id, field, value) VALUES (?1, 'name', '\"评审过的\"')", [&s.item_refund]).unwrap();
    }
    if k >= 31 && !rows_in(&conn, "aux_log") {
        // 0031 (stage 5 §9.1): a side record as it came (a favourite marked on another copy).
        conn.execute(
            "INSERT INTO aux_log (unit, ts, what, rid, data) VALUES (?1, '019fd5e544000007-77aa00bb11cc22dd', 'favorite', ?2, ?3)",
            params![WORKSPACE_ID, s.item_refund, format!("{{\"id\":\"{}\",\"on\":true}}", s.item_refund)],
        )
        .unwrap();
    }
    if k >= 36 {
        // 0036 (stage 6 §7): the letter asks to be told it arrived and keeps its page, with what it is.
        let extra = json!({ "receipt": true, "kept": [{ "page": "p1", "facts": { "issuer": "某某商店", "number": "CK-202612-003" }, "text": "# 出库单" }], "stamps": [] });
        conn.execute("UPDATE letters SET extra_json = ?1 WHERE extra_json IS NULL", [extra.to_string()]).unwrap();
    }
    if k >= 37 && !rows_in(&conn, "wakes") {
        // 0037 (stage 6 §10.2): an alarm set on another device.
        conn.execute("INSERT INTO wakes (resource, at, device, set_at) VALUES (?1, 1796000600000, 'dev-b', 1796000000000)", [s.item_refund.as_str()]).unwrap();
    }
    if k >= 38 {
        // 0038 (stage 6 §11.3): a reply kept as its sender signed it, for a routing to pass on.
        conn.execute("UPDATE letter_replies SET signed = '504b03040a' WHERE signed IS NULL", []).unwrap();
    }
    if k >= 39 && !rows_in(&conn, "originals") {
        // 0039 (7-0 §6): a received letter's signed bytes kept as they came.
        conn.execute(
            "INSERT INTO originals (digest, what, ref, at, blob, size, unit) VALUES ('a3f1c2d4e5f60718293a4b5c6d7e8f90a1b2c3d4e5f60718293a4b5c6d7e8f9', 'letter-in', ?1, 1796000003000, 'a3f1c2d4e5f60718293a4b5c6d7e8f90a1b2c3d4e5f60718293a4b5c6d7e8f9', 2048, ?2)",
            params![s.note_review, WORKSPACE_ID],
        )
        .unwrap();
    }
    if k >= 40 && !rows_in(&conn, "proofs") {
        // 0040 (7-0 §7): a volume over that original, witnessed by nobody yet.
        let d = "a3f1c2d4e5f60718293a4b5c6d7e8f90a1b2c3d4e5f60718293a4b5c6d7e8f9";
        let leaves = format!(r#"[{{"digest":"{d}","what":"letter-in"}}]"#);
        conn.execute(
            "INSERT INTO proofs (id, hash, root, made, by, count, leaves, witnesses, unit, at) VALUES ('0f1e2d3c4b5a69788796a5b4c3d2e1f0', 'sha256', '7c1b0d4ae6a8b49f0d1c2e3f405162738495a6b7c8d9eaf0b1c2d3e4f5061728', 1796000004000, 'AAAA BBBB CCCC DDDD EEEE FFFF 0000 1111', 1, ?1, '[]', ?2, 1796000004000)",
            params![leaves, WORKSPACE_ID],
        )
        .unwrap();
        conn.execute("INSERT INTO proof_leaves (digest, proof) VALUES (?1, '0f1e2d3c4b5a69788796a5b4c3d2e1f0')", [d]).unwrap();
    }
    if k >= 43 && !rows_in(&conn, "pack_links") {
        // 0043 (D825): what an imported package said a reference points to, a target outside it, and the reader's switch.
        conn.execute("INSERT INTO pack_links (resource_id, text, target_id, root) VALUES (?1, '常用表', 'e019c0ffee0000000000000000000001', ?1)", [&s.item_query]).unwrap();
        conn.execute("INSERT INTO pack_targets (id, name, place) VALUES ('e019c0ffee0000000000000000000001', '常用表', '{\"root\":\"77b0c0ffee0000000000000000000001\",\"title\":\"常用表\"}')", []).unwrap();
        conn.execute("INSERT INTO pack_roots (root, guess) VALUES (?1, 0)", [&s.item_query]).unwrap();
    }
    if k >= 42 && conn.query_row("SELECT NOT EXISTS(SELECT 1 FROM originals WHERE backed = 1)", [], |r| r.get::<_, bool>(0)).unwrap() {
        // 0042 (D832): a stamp's base backed later than the stamp.
        conn.execute(
            "INSERT INTO originals (digest, what, ref, at, blob, size, unit, backed) VALUES ('b4c2d1e0f9a8b7c6d5e4f3a2b1c0d9e8f7a6b5c4d3e2f1a0b9c8d7e6f5a4b3c2', 'stamp', ?1, 1796000007000, 'b4c2d1e0f9a8b7c6d5e4f3a2b1c0d9e8f7a6b5c4d3e2f1a0b9c8d7e6f5a4b3c2', 512, ?2, 1)",
            params![s.note_review, WORKSPACE_ID],
        )
        .unwrap();
    }
    if k >= 45 && !rows_in(&conn, "unit_members") {
        // 0045 (stage 7): a shared book's members version and cutoff, the box it is shared through, who signs one of
        // its writers, an item handed to its host and one the host posted.
        let m = r#"{"v":1,"after":null,"custodian":{"person":"AAAA BBBB CCCC DDDD EEEE FFFF 0000 1111"},"keeper":"9999 8888 7777 6666 5555 4444 3333 2222","writer":null,"rows":[],"cutoffs":[]}"#;
        conn.execute("INSERT INTO unit_members (unit, v, hash, data, keeper, writer, custodian, ts) VALUES ('5a5a0000000000000000000000000001', 1, 'h1', ?1, '9999 8888 7777 6666 5555 4444 3333 2222', NULL, 'AAAA BBBB CCCC DDDD EEEE FFFF 0000 1111', 't1')", [m]).unwrap();
        conn.execute("INSERT INTO unit_cutoffs (unit, writer, upto, v) VALUES ('5a5a0000000000000000000000000001', 'w2', 7, 1)", []).unwrap();
        conn.execute("INSERT INTO unit_share (unit, store, label, parent, custodian, sent, joined_at) VALUES ('5a5a0000000000000000000000000001', NULL, '坚果云', NULL, 'AAAA BBBB CCCC DDDD EEEE FFFF 0000 1111', 3, 1796000013000)", []).unwrap();
        conn.execute("INSERT INTO share_signers (unit, writer, person, device, org, title) VALUES ('5a5a0000000000000000000000000001', 'w2', 'AAAA BBBB CCCC DDDD EEEE FFFF 0000 2222', 'd2', NULL, NULL)", []).unwrap();
        conn.execute("INSERT INTO submits (unit, writer, seq, proposal, op, chain, status, back, at) VALUES ('5a5a0000000000000000000000000001', 'w2', 1, 'p1', '{}', NULL, 'waiting', NULL, 1796000014000)", []).unwrap();
        conn.execute("INSERT INTO posted (unit, writer, seq, result, item, receipt, at) VALUES ('5a5a0000000000000000000000000001', 'w2', 1, 'posted', '{}', NULL, 1796000015000)", []).unwrap();
    }
    if k >= 44 && !rows_in(&conn, "letters_pending") {
        // 0044 (stage 6.5 §15.1): a stranger's letter waiting; a ballot given and one used; one asked for here; an
        // anonymous reply waiting for its time.
        conn.execute(
            "INSERT INTO letters_pending (id, mailbox, from_root, from_key, from_name, card, subject, tasks, at, bytes) VALUES ('p1', ?1, 'cccc', 'cc11', 'Zhang San', NULL, '居家办公情况调查', 1, 1796000008000, X'504b0304')",
            [s.item_refund.as_str()],
        )
        .unwrap();
        conn.execute("INSERT INTO ballots_issued (letter, person, at) VALUES ('L1', 'bbbb', 1796000009000)", []).unwrap();
        conn.execute("INSERT INTO ballots_used (letter, mark, at) VALUES ('L1', 'a3f9c0de', 1796000010000)", []).unwrap();
        conn.execute("INSERT INTO ballot_mine (letter, state, at, sig, refused, pending) VALUES ('L2', 'asked', 1796000011000, NULL, NULL, '{}')", []).unwrap();
        conn.execute(
            "INSERT INTO post_sent (mailbox, name, recipient, recipient_name, letter, bytes, at, send_at) VALUES (?1, 'to/bbbb/anon-0c1d2e.odletter', 'bbbb', 'Li Ming', 'L3', X'00', 1796000012000, 1796000099000)",
            [s.item_refund.as_str()],
        )
        .unwrap();
    }
    if k >= 41 && !rows_in(&conn, "witness_trust") {
        // 0041 (7-0 §8.4): a time-stamp service the person's register asked, and a checked contact taken off the list.
        conn.execute("INSERT INTO witness_trust (key, kind, name, trusted, at) VALUES ('5d41402abc4b2a76b9719d911017c592ae2c7f1e3b8d0f6a4c5e7b9d1f3a5c7e', 'rfc3161', 'FreeTSA', 1, 1796000005000)", []).unwrap();
        conn.execute("INSERT INTO witness_trust (key, kind, name, trusted, at) VALUES ('AAAA BBBB CCCC DDDD EEEE FFFF 0000 2222', 'sig', 'Li Ming', 0, 1796000006000)", []).unwrap();
    }
    if k >= 35 && !rows_in(&conn, "post_seen") {
        // 0035 (stage 6 §6.7): a letter through a mailbox written and not taken yet; one taken from this person's slot.
        conn.execute(
            "INSERT INTO post_sent (mailbox, name, recipient, recipient_name, letter, bytes, at, written, taken, warned) VALUES (?1, 'to/bbbb/aaaa-0a1b2c.odletter', 'bbbb', 'Li Ming', 'L1', NULL, 1796000000000, 1796000001000, NULL, NULL)",
            [s.item_refund.as_str()],
        )
        .unwrap();
        conn.execute("INSERT INTO post_seen (mailbox, name, at, outcome) VALUES (?1, 'to/aaaa/bbbb-3d4e5f.odletter', 1796000002000, 'ok')", [s.item_refund.as_str()]).unwrap();
    }
    if k >= 34 && !rows_in(&conn, "snapshot_cover") {
        // 0034 (stage 5 §25.12): a row taken from a snapshot that already held two entries of another unit.
        conn.execute("INSERT INTO snapshot_rows (resource_id, unit) VALUES (?1, ?2)", params![s.item_refund, WORKSPACE_ID]).unwrap();
        conn.execute("INSERT INTO snapshot_cover (unit, other, writer, upto) VALUES (?1, 'b00c0000000000000000000000000001', '77aa00bb11cc22dd', 2)", [WORKSPACE_ID]).unwrap();
    }
    if k >= 33 && !rows_in(&conn, "handoffs") {
        // 0033 (stage 5 §16): a secret handed to another device, not taken yet.
        conn.execute("INSERT INTO handoffs (file, dir, secret, device, at, done) VALUES ('inbox/devb/5a3c9e01d2b4f687-0a0b', 'out', 'api-key', 'dev-b', 1796000000000, NULL)", []).unwrap();
    }
    if k >= 32 && !rows_in(&conn, "unit_sync") {
        // 0032 (stage 5 §20.1): a sync box in use: a book key, another copy, how far it is, this unit's state.
        conn.execute("INSERT INTO unit_keys (unit, epoch, issuer, sealed, since) VALUES (?1, 1, '5a3c9e01d2b4f687', X'00112233', 1796000000000)", [WORKSPACE_ID]).unwrap();
        conn.execute("INSERT INTO peers (writer, device, last_tips, away, cutoff) VALUES ('77aa00bb11cc22dd', 'dev-b', 1796000000000, 0, NULL)", []).unwrap();
        conn.execute("INSERT INTO peer_seen (writer, unit, of_writer, upto) VALUES ('77aa00bb11cc22dd', ?1, '5a3c9e01d2b4f687', 2)", [WORKSPACE_ID]).unwrap();
        conn.execute("INSERT INTO unit_sync (unit, sent_to, synced_at) VALUES (?1, 2, 1796000000000)", [WORKSPACE_ID]).unwrap();
    }
    if k >= 30 && !rows_in(&conn, "overridden") {
        // 0030 (stage 4 §18.1): a number another copy's later write overrode.
        conn.execute(
            "INSERT INTO overridden (resource_id, field, value, shown, at, actor, ts) VALUES (?1, 'body.priority', '2', '3', 1796000000000, 'sync', '019fd5e544000006-77aa00bb11cc22dd')",
            [&s.item_refund],
        )
        .unwrap();
    }
    s
}

/// 0027 (stage 4 §9): a journal as an app of that version writes it: one writer, a creation and a change of the
/// refund item, chained; another device's progress and an entry waiting for what it refers to.
fn fill_journal(conn: &Connection, s: &Sample) {
    use onedesk_formats::journal as fmt;
    let writer = "5a3c9e01d2b4f687";
    conn.execute("INSERT INTO meta (key, value) VALUES ('journal.writer', ?1)", [writer]).unwrap();
    conn.execute("INSERT INTO writers (writer, device, since) VALUES (?1, 'local-0011223344556677', ?2)", params![writer, at(50, 0)]).unwrap();
    let mut prev = String::new();
    for (n, op, body) in [
        (1, "create", json!({ "kind": "test.alpha:item", "tree": "resources", "unitRoot": false, "pluginVersion": "0.1.0",
                              "fields": { "name": { "v": "退款流程说明", "r": [] } }, "place": { "parent": null, "ord": "c002" } })),
        (2, "set", json!({ "fields": { "body.text": { "v": "改过的退款流程", "r": [] } } })),
    ] {
        let ts = format!("{:012x}0000-{writer}", at(50, n));
        let mut e = body.as_object().unwrap().clone();
        for (k, v) in [("f", json!(1)), ("unit", json!(WORKSPACE_ID)), ("w", json!(writer)), ("n", json!(n)), ("ts", json!(ts)), ("prev", json!(prev)),
                       ("commit", json!(format!("c{n}"))), ("op", json!(op)), ("id", json!(s.item_refund)),
                       ("by", json!({ "person": "", "device": "local-0011223344556677", "actor": "user" }))] {
            e.insert(k.into(), v);
        }
        let hash = fmt::hash(&e);
        e.insert("hash".into(), json!(hash));
        conn.execute(
            "INSERT INTO journal (unit, writer, seq, ts, op, rid, f, data, packed, prev, hash) VALUES (?1, ?2, ?3, ?4, ?5, ?6, 1, ?7, 0, ?8, ?9)",
            params![WORKSPACE_ID, writer, n, ts, op, s.item_refund, fmt::canonical(&Value::Object(e)).into_bytes(), prev, hash],
        )
        .unwrap();
        prev = hash;
    }
    conn.execute("INSERT INTO journal_seen (unit, writer, upto) VALUES (?1, '77aa00bb11cc22dd', 4)", [WORKSPACE_ID]).unwrap();
    conn.execute(
        "INSERT INTO journal_waiting (unit, writer, seq, reason, data, packed, since) VALUES (?1, '77aa00bb11cc22dd', 6, 'missingParent', X'7B7D', 0, ?2)",
        params![WORKSPACE_ID, at(51, 0)],
    )
    .unwrap();
}

fn rows_in(conn: &Connection, table: &str) -> bool {
    conn.query_row(&format!("SELECT EXISTS(SELECT 1 FROM {table})"), [], |r| r.get(0)).unwrap()
}

/// The last version whose `resources` has the `pos` column (0025 replaces it by order keys).
pub const BEFORE_ORDER_KEYS: usize = 24;

/// Trees `env`, `config`, `resources` and the plugin states. Returns the records that are not deleted.
fn fill_resources(conn: &Connection, _k: usize) -> Vec<Res> {
    let mut live: Vec<Res> = vec![];
    let mut add = |steps: &[(&str, Value, Res)]| {
        put(conn, steps);
        let last = &steps.last().unwrap().2;
        if last.deleted_at.is_none() {
            live.push(last.clone());
        }
    };
    let core = |mut r: Res| {
        r.created_by = "core";
        r.updated_by = "core";
        r
    };

    /* ---- environments: Default → 测试环境, 生产环境 (values based on the parent's) */
    let env0 = core(res("env/default", "core:env", "env", None, 0, "Default", at(0, 0)));
    let env1 = Res {
        body: json!({ "params": { "host": text_param("gateway.dev.example.com"), "超时秒数": text_param("30"), "签名密钥": { "type": "secret", "value": "支付网关/测试密钥" } } }),
        updated_at: at(1, 12),
        updated_by: "user",
        ..env0.clone()
    };
    add(&[("create", json!(["*"]), env0), ("update", json!(["params.host", "params.超时秒数", "params.签名密钥"]), env1)]);
    let based = |v: &str, on: &str| json!({ "type": "text", "value": v, "based_on": { "source": rid("env/default"), "value": on } });
    let test0 = res("env/test", "core:env", "env", Some("env/default"), 0, "测试环境", at(1, 20));
    let test1 = Res { body: json!({ "params": { "host": based("gateway.test.example.com", "gateway.dev.example.com") } }), updated_at: at(1, 22), ..test0.clone() };
    add(&[("create", json!(["*"]), test0), ("update", json!(["params.host"]), test1)]);
    let prod0 = res("env/prod", "core:env", "env", Some("env/default"), 1, "生产环境", at(1, 25));
    let prod1 = Res {
        body: json!({ "params": { "host": based("gateway.example.com", "gateway.dev.example.com"), "超时秒数": based("10", "30") } }),
        description: "只读账号；改动前先在测试环境验证".into(),
        updated_at: at(3, 5),
        ..prod0.clone()
    };
    add(&[("create", json!(["*"]), prod0), ("update", json!(["description", "params.host", "params.超时秒数"]), prod1)]);

    /* ---- configuration */
    let cfg0 = core(res("config/workspace", "core:config", "config", None, 0, "Workspace", at(0, 0)));
    let cfg1 = Res { body: json!({ "params": { "ui.theme": text_param("dark"), "ui.language": text_param("zh-CN") } }), updated_at: at(0, 9), updated_by: "user", ..cfg0.clone() };
    add(&[("create", json!(["*"]), cfg0), ("update", json!(["params.ui.theme", "params.ui.language"]), cfg1)]);

    /* ---- plugin states (first sight, then the active version) */
    for (pos, (plugin, active, confirmed)) in
        [("test.alpha", "0.1.0", Some("files")), ("test.beta", "0.1.0", None), ("test.runner", "0.1.0", None), ("demo.notes", "0.3.2", None)].into_iter().enumerate()
    {
        let mut st0 = core(res(&format!("plugin-state/{plugin}"), "core:plugin-state", "core:plugin-state", None, pos as i64, plugin, at(0, 1)));
        st0.id = rid(&format!("plugin-state/{plugin}"));
        let mut p = serde_json::Map::new();
        p.insert("active".into(), text_param(active));
        p.insert("seen".into(), text_param("1"));
        let mut fields = vec![];
        if let Some(c) = confirmed {
            p.insert(format!("confirmed.{active}"), text_param(c));
            fields.push(format!("params.confirmed.{active}"));
        }
        fields.extend(["params.seen".to_string(), "params.active".to_string()]);
        let st1 = Res { body: json!({ "params": p }), ..st0.clone() };
        add(&[("create", json!(["*"]), st0), ("update", json!(fields), st1)]);
    }

    /* ---- resources: 支付网关 / 订单接口 / … */
    let alpha = |mut r: Res| {
        r.plugin_version = Some("0.1.0");
        r
    };
    let notes = |mut r: Res| {
        r.plugin_version = Some("0.3.2");
        r
    };
    let mut gateway = res("group/gateway", "core:group", "resources", None, 0, "支付网关", at(2, 0));
    gateway.description = "对接第三方支付的全部接口和说明".into();
    add(&[("create", json!(["*"]), gateway)]);
    let orders0 = res("group/orders", "core:group", "resources", Some("group/gateway"), 0, "订单", at(2, 1));
    let orders1 = Res { name: "订单接口".into(), updated_at: at(2, 3), ..orders0.clone() };
    add(&[("create", json!(["*"]), orders0), ("update", json!(["name"]), orders1)]);

    // Created at the top level, moved into the group, then edited.
    let q0 = alpha(Res {
        body: json!({ "text": "GET /v2/orders/{orderId}" }),
        ..res("item/query-order", "test.alpha:item", "resources", None, 1, "查询订单状态", at(2, 10))
    });
    let q1 = Res { parent: Some(rid("group/orders")), pos: 0, updated_at: at(2, 11), ..q0.clone() };
    let q2 = Res {
        tags: json!(["订单", "只读"]),
        description: "按订单号查询支付状态，失败时参见 [[退款流程说明]]".into(),
        body: json!({ "text": "GET /v2/orders/{orderId}\n超时按 {{超时秒数}} 秒；状态含义见 [[退款流程说明]]，对账见 [[尚未写的对账文档]]" }),
        updated_at: at(9, 40),
        ..q1.clone()
    };
    add(&[("create", json!(["*"]), q0), ("move", json!(["parent", "pos"]), q1), ("update", json!(["description", "tags", "body.text"]), q2)]);

    // Edited, then the first text restored.
    let r0 = alpha(Res {
        body: json!({ "text": "POST /v2/refunds\n{\"orderId\": \"…\", \"amount\": 0}" }),
        ..res("item/create-refund", "test.alpha:item", "resources", Some("group/orders"), 1, "创建退款单", at(2, 30))
    });
    let r1 = Res { body: json!({ "text": "POST /v3/refunds（草稿，未上线）" }), updated_at: at(5, 0), ..r0.clone() };
    let r2 = Res { body: r0.body.clone(), updated_at: at(5, 7), ..r1.clone() };
    add(&[("create", json!(["*"]), r0), ("update", json!(["body.text"]), r1), ("restore", json!(["body.text"]), r2)]);

    // A kind whose plugin is not installed here: nested JSON the kernel must carry untouched.
    let n0 = notes(Res {
        tags: json!(["流程", "财务"]),
        body: json!({
            "title": "退款流程说明",
            "owner": { "name": "王芳", "dept": "财务结算组", "contacts": ["wangfang@example.com", "分机 8021"] },
            "sections": [
                { "heading": "一、适用范围", "text": "仅限已支付且未发货的订单；跨境订单另见附录。", "children": [] },
                { "heading": "二、步骤", "text": "", "children": [
                    { "heading": "2.1 发起", "text": "客服在后台提交，金额 ≤ 原订单金额。", "done": true },
                    { "heading": "2.2 审核", "text": "超过 ¥5,000 需主管复核（见 [[上线检查清单]]）。", "done": false }
                ] }
            ],
            "limits": { "perDay": 200, "maxAmount": 50000.5, "currencies": ["CNY", "USD"], "autoApprove": false, "note": null }
        }),
        ..res("note/refund-flow", "demo.notes:note", "resources", Some("group/gateway"), 1, "退款流程说明", at(3, 0))
    });
    add(&[("create", json!(["*"]), n0)]);

    add(&[("create", json!(["*"]), res("group/reports", "core:group", "resources", None, 1, "周报与纪要", at(4, 0)))]);
    let w0 = notes(Res {
        body: json!({ "title": "第 47 周周报", "sections": [{ "heading": "本周完成", "text": "退款接口联调完成；[[查询订单状态]] 增加超时配置。" }] }),
        ..res("note/weekly-47", "demo.notes:note", "resources", Some("group/reports"), 0, "第 47 周周报", at(20, 0))
    });
    let w1 = Res {
        body: json!({ "title": "第 47 周周报", "sections": [
            { "heading": "本周完成", "text": "退款接口联调完成；[[查询订单状态]] 增加超时配置。" },
            { "heading": "下周计划", "text": "灰度 10% 流量；补充对账文档。" }
        ] }),
        updated_at: at(21, 30),
        updated_by: "plugin:demo.notes@0.3.2",
        ..w0.clone()
    };
    add(&[("create", json!(["*"]), w0), ("update", json!(["body.sections"]), w1)]);
    let v0 = notes(Res {
        tags: json!(["评审"]),
        body: json!({ "title": "评审纪要 2026-11-12", "attendees": ["王芳", "李雷", "韩梅梅"], "decisions": [{ "no": 1, "text": "退款上限维持 ¥50,000", "owner": "李雷" }] }),
        ..res("note/review", "demo.notes:note", "resources", Some("group/reports"), 1, "评审纪要 2026-11-12", at(22, 0))
    });
    add(&[("create", json!(["*"]), v0)]);

    // Brought in by a plugin, which finds it again by its external key. (1.1.0 wrote no origin but `original`.)
    let c0 = alpha(Res {
        external_key: Some("jira:OPS-1287".into()),
        created_by: "plugin:test.alpha@0.1.0",
        updated_by: "plugin:test.alpha@0.1.0",
        body: json!({ "text": "1. 备份数据库\n2. 关闭旧版回调\n3. 通知客服" }),
        ..res("item/checklist", "test.alpha:item", "resources", None, 2, "上线检查清单", at(6, 0))
    });
    let c1 = Res { body: json!({ "text": "1. 备份数据库\n2. 关闭旧版回调\n3. 通知客服\n4. 观察 30 分钟" }), updated_at: at(8, 15), updated_by: "user", ..c0.clone() };
    add(&[("create", json!(["*"]), c0), ("update", json!(["body.text"]), c1)]);

    // Its file was removed outside the app.
    let m0 = alpha(Res {
        external_key: Some("file:/Users/demo/Documents/支付/旧版对账脚本.sql".into()),
        state: "missing",
        body: json!({ "text": "SELECT order_id, SUM(amount) FROM refunds GROUP BY 1;" }),
        ..res("item/missing-file", "test.alpha:item", "resources", None, 3, "旧版对账脚本", at(7, 0))
    });
    add(&[("create", json!(["*"]), m0)]);

    /* ---- one deleted batch: a group and what was under it */
    let batch = rid("batch/old-api");
    let gone = |mut r: Res| {
        r.deleted_at = Some(at(30, 0));
        r.updated_at = at(30, 0);
        r.delete_batch = Some(batch.clone());
        r
    };
    let dg = res("deleted/group", "core:group", "resources", None, 4, "旧版接口（已下线）", at(2, 40));
    let d1 = alpha(Res { body: json!({ "text": "GET /v1/orders?id=" }), ..res("deleted/item-1", "test.alpha:item", "resources", Some("deleted/group"), 0, "v1 查询订单", at(2, 41)) });
    let d2 = alpha(Res {
        tags: json!(["废弃"]),
        body: json!({ "text": "POST /v1/refund" }),
        ..res("deleted/item-2", "test.alpha:item", "resources", Some("deleted/group"), 1, "v1 退款", at(2, 42))
    });
    for r in [dg, d1, d2] {
        add(&[("create", json!(["*"]), r.clone()), ("delete", json!(["deleted"]), gone(r))]);
    }
    live
}

/// 0001's other tables: favorites and use counts, plugin storage, interface state, the outbox, a refused call.
fn fill_side_tables(conn: &Connection, s: &Sample) {
    for (id, favorite, last, count) in [
        (&s.item_query, 1, Some(at(40, 3)), 57),
        (&s.note_refund, 1, Some(at(38, 0)), 12),
        (&s.item_checklist, 0, Some(at(8, 15)), 4),
        (&s.deleted_items[0], 0, Some(at(2, 41)), 1),
        (&s.group_gateway, 1, None, 0),
    ] {
        conn.execute("INSERT INTO resource_meta (resource_id, favorite, last_used_at, use_count) VALUES (?1, ?2, ?3, ?4)", params![id, favorite, last, count]).unwrap();
    }
    for (plugin, version, key, value) in [
        ("test.alpha", "0.1.0", "recent", json!([s.item_query, s.item_refund])),
        ("demo.notes", "0.3.2", "settings", json!({ "模板": "周报", "autosave": true, "fontSize": 15 })),
        ("demo.notes", "0.3.1", "settings", json!({ "模板": "空白" })),
    ] {
        conn.execute("INSERT INTO plugin_storage (plugin, version, key, value) VALUES (?1, ?2, ?3, ?4)", params![plugin, version, key, value.to_string()]).unwrap();
    }
    for (client, key, value) in [
        ("main", "layout", json!({ "sidebar": 280, "info": true, "tree": "resources" })),
        ("main", "tabs", json!({ "open": [format!("resource:{}", s.item_query), format!("resource:{}", s.note_weekly)], "active": 0 })),
        ("main", format!("expanded:{}", "resources").as_str(), json!([s.group_gateway, s.group_orders])),
    ] {
        conn.execute("INSERT INTO ui_state (client, key, value) VALUES (?1, ?2, ?3)", params![client, key, value.to_string()]).unwrap();
    }
    for (t, kind, payload) in [
        (at(9, 40), "resource.changed", json!({ "id": s.item_query, "rev": 3 })),
        (at(30, 0), "resource.deleted", json!({ "batch": s.delete_batch, "ids": [s.deleted_group, s.deleted_items[0], s.deleted_items[1]] })),
    ] {
        conn.execute("INSERT INTO outbox (at, kind, payload) VALUES (?1, ?2, ?3)", params![t, kind, payload.to_string()]).unwrap();
    }
    audit(conn, at(10, 2), "plugin:test.beta@0.1.0", "resource.update", &s.item_query, json!({ "reason": "notOwner" }), "failed:denied");
    audit(conn, at(12, 0), "user", "resource.setFavorite", &s.item_query, json!({ "favorite": true }), "ok");
}

/// 0002–0004: one row per live, visible resource (0002 keyed it by an `id` column, 0003 by the resource's rowid).
fn fill_search(conn: &Connection, k: usize, live: &[Res]) {
    for r in live.iter().filter(|r| r.tree != "core:plugin-state") {
        if k == 2 {
            conn.execute("INSERT INTO search (id, name, text) VALUES (?1, ?2, ?3)", params![r.id, r.name, search_text(r)]).unwrap();
        } else {
            conn.execute("INSERT INTO search (rowid, name, text) VALUES ((SELECT rowid FROM resources WHERE id = ?1), ?2, ?3)", params![r.id, r.name, search_text(r)])
                .unwrap();
        }
    }
    conn.execute("INSERT INTO meta (key, value) VALUES ('search_built', '1')", []).unwrap();
}

/// 0005 (and 0013's artifacts): runs of the fixture runner plugin.
fn fill_runs(conn: &Connection, k: usize, s: &Sample) {
    struct Run<'a> {
        id: &'a str,
        title: &'a str,
        resource: Option<&'a str>,
        env: Option<(&'a str, &'a str)>,
        started: i64,
        ended: Option<i64>,
        status: &'a str,
        input: Value,
        progress: Option<Value>,
        summary: Option<Value>,
        error: Option<Value>,
        output: Option<Value>,
        kept: Option<&'a str>,
    }
    let runs = [
        Run {
            id: &s.run_ok,
            title: "查询订单状态",
            resource: Some(&s.item_query),
            env: Some((&s.env_test, "测试环境")),
            started: at(9, 41),
            ended: Some(at(9, 41) + 812),
            status: "success",
            input: json!({ "orderId": "SO-20261112-0031" }),
            progress: None,
            summary: Some(json!({ "rows": 1, "durationMs": 812 })),
            error: None,
            output: Some(json!({ "type": "table", "columns": [{ "key": "no", "label": "订单号" }, { "key": "status", "label": "状态" }, { "key": "amount", "label": "金额" }],
                                 "rows": [["SO-20261112-0031", "已支付", 128.5]], "total": 1, "truncated": false })),
            kept: None,
        },
        Run {
            id: &s.run_failed,
            title: "创建退款单",
            resource: Some(&s.item_refund),
            env: Some((&s.env_prod, "生产环境")),
            started: at(10, 0),
            ended: Some(at(10, 0) + 10_004),
            status: "error",
            input: json!({ "orderId": "SO-20261112-0031", "amount": 128.5 }),
            progress: None,
            summary: None,
            error: Some(json!({ "code": "timeout", "message": "" })),
            output: None,
            kept: None,
        },
        Run {
            id: &s.run_kept,
            title: "查询订单状态",
            resource: Some(&s.item_query),
            env: Some((&s.env_prod, "生产环境")),
            started: at(15, 5),
            ended: Some(at(15, 5) + 430),
            status: "success",
            input: json!({ "orderId": "SO-20261118-0007" }),
            progress: None,
            summary: Some(json!({ "rows": 2, "message": "两笔拆单", "durationMs": 430 })),
            error: None,
            output: Some(json!({ "type": "text", "text": "拆单：SO-20261118-0007-A / -B" })),
            kept: Some("拆单订单的返回样例"),
        },
        // The app was killed while this one ran: the next start ends it (kernel-design §8).
        Run {
            id: &s.run_running,
            title: "上线检查清单",
            resource: Some(&s.item_checklist),
            env: None,
            started: at(40, 0),
            ended: None,
            status: "running",
            input: json!({}),
            progress: Some(json!({ "fraction": 0.4, "message": "第 2 步，共 5 步" })),
            summary: None,
            error: None,
            output: None,
            kept: None,
        },
    ];
    for (i, r) in runs.iter().enumerate() {
        conn.execute(
            "INSERT INTO runs (id, seq, title, icon, resource_id, resource_kind, plugin, action, action_label, tab_id, env_id, env_name, actor, source,
                               started_at, ended_at, status, params, input, progress, summary, error, output, kept, kept_name, in_task_panel)
             VALUES (?1, ?2, ?3, 'box', ?4, ?5, 'test.runner', 'test.runner:run', '\"action.run\"', ?6, ?7, ?8, 'user', 'user',
                     ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20)",
            params![
                r.id,
                i as i64 + 1,
                r.title,
                r.resource,
                r.resource.map(|_| "test.alpha:item"),
                r.resource.map(|id| format!("tab-{}", &id[..6])),
                r.env.map(|e| e.0),
                r.env.map(|e| e.1),
                r.started,
                r.ended,
                r.status,
                json!({ "host": "gateway.test.example.com" }).to_string(),
                r.input.to_string(),
                r.progress.as_ref().map(Value::to_string),
                r.summary.as_ref().map(Value::to_string),
                r.error.as_ref().map(Value::to_string),
                r.output.as_ref().map(Value::to_string),
                i64::from(r.kept.is_some()),
                r.kept,
                i64::from(r.ended.is_none()),
            ],
        )
        .unwrap();
        audit(conn, r.started, "user", "run.start", r.id, json!({ "action": "test.runner:run", "resource": r.resource }), "ok");
        if let Some(end) = r.ended {
            audit(conn, end, "user", "run.end", r.id, json!({ "status": r.status, "code": r.error.as_ref().map(|e| e["code"].clone()) }), "ok");
        }
    }
    if k >= 13 {
        conn.execute(
            "INSERT INTO run_artifacts (id, run_id, plugin, name, kind, data, created_at) VALUES (?1, ?2, 'test.runner', '拆单分析', 'analysis', ?3, ?4)",
            params![rid("artifact/split"), s.run_kept, json!({ "orders": 2, "note": "同一用户 3 秒内两次提交" }).to_string(), at(15, 6)],
        )
        .unwrap();
    }
}

/// 0006, 0007, 0011: a takeover of resources by a newer plugin version, secret names, merged audit counts.
fn fill_versions_and_secrets(conn: &Connection, k: usize, s: &Sample) {
    let batch = rid("upgrade/demo.notes-0.3.2");
    conn.execute(
        "INSERT INTO upgrade_batches (id, plugin, from_version, to_version, at, undone_at) VALUES (?1, 'demo.notes', '0.3.1', '0.3.2', ?2, NULL)",
        params![batch, at(19, 0)],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO upgrade_batches (id, plugin, from_version, to_version, at, undone_at) VALUES (?1, 'demo.notes', '0.3.0', '0.3.1', ?2, ?3)",
        params![rid("upgrade/demo.notes-0.3.1"), at(18, 0), at(18, 30)],
    )
    .unwrap();
    if k >= 7 {
        conn.execute("UPDATE upgrade_batches SET prev_active = from_version", []).unwrap();
    }
    conn.execute("INSERT INTO upgrade_items (batch, resource_id, old_version, old_rev, new_rev) VALUES (?1, ?2, '0.3.1', 1, 1)", params![batch, s.note_refund]).unwrap();
    conn.execute("INSERT INTO upgrade_items (batch, resource_id, old_version, old_rev, new_rev) VALUES (?1, ?2, '0.3.1', 1, 2)", params![batch, s.note_weekly]).unwrap();
    for (name, t) in [("支付网关/测试密钥", at(1, 10)), ("github.token", at(14, 0))] {
        conn.execute("INSERT INTO secret_names (name, updated_at) VALUES (?1, ?2)", params![name, t]).unwrap();
    }
    // 37 reads of one secret within one run share one audit row.
    let seq = audit(conn, at(15, 5), "plugin:test.runner@0.1.0", "secret.read", "支付网关/测试密钥", json!({ "run": s.run_kept }), "ok");
    conn.execute(
        "INSERT INTO audit_counts (run_id, op, object, audit_seq, count, first_at, last_at) VALUES (?1, 'secret.read', '支付网关/测试密钥', ?2, 37, ?3, ?4)",
        params![s.run_kept, seq, at(15, 5), at(15, 5) + 400],
    )
    .unwrap();
    if k >= 11 {
        conn.execute("UPDATE audit_counts SET last_summary = ?1, failures = 2", [json!({ "run": s.run_kept, "exit": 0 }).to_string()]).unwrap();
    }
}

/// 0008, 0010: references found in text (`[[name]]`): resolved, never resolved, and one whose target was deleted.
fn fill_refs(conn: &Connection, k: usize, s: &Sample) {
    for (source, field, seq, text, target) in [
        (&s.item_query, "body.text", 0, "退款流程说明", Some(&s.note_refund)),
        (&s.item_query, "body.text", 1, "尚未写的对账文档", None),
        (&s.item_query, "description", 0, "退款流程说明", Some(&s.note_refund)),
        (&s.note_refund, "body.sections", 0, "上线检查清单", Some(&s.item_checklist)),
        (&s.note_weekly, "body.sections", 0, "查询订单状态", Some(&s.item_query)),
        (&s.note_review, "body.decisions", 0, "v1 退款", Some(&s.deleted_items[1])),
    ] {
        conn.execute("INSERT INTO refs (source_id, field, seq, text, target_id) VALUES (?1, ?2, ?3, ?4, ?5)", params![source, field, seq, text, target]).unwrap();
    }
    if k >= 10 {
        conn.execute("UPDATE refs SET ever = 1 WHERE target_id IS NOT NULL", []).unwrap();
    }
    // The table was built, for plugins that declared no reference fields the kernel still knows.
    conn.execute("INSERT INTO meta (key, value) VALUES ('refs_built', '1'), ('refs_decl', '{}')", []).unwrap();
}

/// Rows of the tables that came after 1.1.0 (0015–0020), for the databases of later versions.
fn fill_after_1_1_0(conn: &Connection, k: usize, s: &Sample) {
    // 0015: pages of this group and this item open in a named environment.
    conn.execute("UPDATE resources SET default_env = ?1 WHERE id IN (?2, ?3)", params![s.env_test, s.group_orders, s.item_refund]).unwrap();
    if k >= 16 {
        let hash = "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08";
        conn.execute("INSERT INTO blobs (hash, type, size, width, height, created_at) VALUES (?1, 'image/png', 48213, 1280, 720, ?2)", params![hash, at(41, 0)]).unwrap();
        conn.execute("INSERT INTO blob_uses (resource_id, hash) VALUES (?1, ?2)", params![s.note_review, hash]).unwrap();
    }
    if k >= 17 {
        conn.execute(
            "INSERT INTO copies (root_id, publisher, publisher_name, title, edition, printing, variant, published_at, imported_at)
             VALUES (?1, 'a3c1e5d7b9f24680a3c1e5d7b9f24680', '架构组', '接口规范', 2, 1, 'reader', ?2, ?3)",
            params![rid("copy/api-spec"), at(35, 0), at(42, 0)],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO sealed (resource_id, field, salt, hashes) VALUES (?1, 'body.answer', 'c2FsdC0xMjM0', ?2)",
            params![rid("copy/api-spec/page-3"), json!(["3a7bd3e2360a3d29eea436fcfb7e44c735d117c42d1c1835420b6b9942dd4f1b"]).to_string()],
        )
        .unwrap();
    }
    if k >= 18 {
        conn.execute("INSERT INTO stamps (resource_id, seq, label, signer, at, actor) VALUES (?1, 1, '已评审', '李雷', ?2, 'user')", params![s.note_review, at(43, 0)]).unwrap();
        conn.execute(
            "INSERT INTO stamp_log (resource_id, action, label, signer, reason, rev, at, actor) VALUES (?1, 'stamp', '已评审', '李雷', NULL, 1, ?2, 'user')",
            params![s.note_review, at(43, 0)],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO frozen (resource_id, key, result) VALUES (?1, 'body.decisions:0', ?2)",
            params![s.note_review, json!({ "text": "v1 退款", "state": "deleted" }).to_string()],
        )
        .unwrap();
    }
    if k >= 19 {
        conn.execute(
            "INSERT INTO identity (id, name, org, public_key, created_at) VALUES (1, '李雷', '研发部', 'MCowBQYDK2VwAyEAq0m1Zb0m3k8u8mJ1o0r5c3xw2v9y7t6s5r4q3p2o1n0=', ?1)",
            [at(44, 0)],
        )
        .unwrap();
    }
    if k >= 20 {
        conn.execute(
            "INSERT INTO letters (id, dir, resource_id, peer_key, peer_name, subject, comment, due, to_json, tasks_json, pages_json, at)
             VALUES (?1, 'out', ?2, NULL, '韩梅梅', '请确认评审纪要', '周五前回复即可', '2026-11-20', ?3, '[]', ?4, ?5)",
            params![rid("letter/review"), s.note_review, json!([{ "name": "韩梅梅" }]).to_string(), json!([s.note_review]).to_string(), at(45, 0)],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO letter_replies (letter_id, from_key, from_name, at, payload) VALUES (?1, 'b4d2f6a8c0e13579b4d2f6a8c0e13579', '韩梅梅', ?2, ?3)",
            params![rid("letter/review"), at(46, 0), json!({ "text": "已确认，无异议" }).to_string()],
        )
        .unwrap();
    }
    if k >= 22 {
        // Stage 2: the workspace's owner, and a stamp signed by a device (its signature block).
        conn.execute("INSERT INTO owner (id, root, root_key, since) VALUES (1, '38CD CCC6 92DE 4055 3D82 EC04 13A2 A8EE', 'ab12', ?1)", [at(47, 0)]).unwrap();
        conn.execute("UPDATE stamps SET seal = '{\"format\":2}' WHERE resource_id = ?1", [&s.note_review]).unwrap();
    }
}
