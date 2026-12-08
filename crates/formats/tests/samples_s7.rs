//! Stage 7 step 2 (docs/blueprint/stages/7-shared-books.md §15.2, attachments A §2–§3 and B §2): the formats of shared
//! books — a members version in an `op: "unit"` entry, `share.json`, a submitted item, the host's receipt and an
//! invitation. Samples in `tests/data/s7/`, written by hand once and never changed (rule R7); `expected.json` holds
//! what is worked out of them.

use std::path::PathBuf;

use onedesk_formats::share::{self, Back, Invite, ShareInfo, Submit, SubmitOp};
use serde_json::{Map, Value};

fn dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/data/s7")
}
fn obj(name: &str) -> Map<String, Value> {
    let bytes = std::fs::read(dir().join(name)).unwrap_or_else(|e| panic!("{name}: {e}"));
    serde_json::from_slice(&bytes).unwrap()
}
fn expected() -> Value {
    serde_json::from_slice(&std::fs::read(dir().join("expected.json")).unwrap()).unwrap()
}

#[test]
fn a_members_version_reads_and_its_hash_and_mv_are_as_written_down() {
    let m = share::read_members(&obj("members-v1.json")).unwrap();
    assert_eq!(m.v, 1);
    assert_eq!(m.prev, None);
    assert_eq!(m.rows.len(), 2);
    assert_eq!(m.remark.as_deref(), Some("first"));
    let e = expected();
    assert_eq!(share::members_hash(&m), e["members-v1"]["hash"].as_str().unwrap());
    assert_eq!(share::mv(&m), e["members-v1"]["mv"].as_str().unwrap());
    // The entry's own keys (`prev`, `n`, `hash`…) are not the version's: the same version written alone reads the same.
    let alone = share::members_entry(&m);
    assert_eq!(share::read_members(&alone).unwrap(), m);
}

#[test]
fn a_key_a_later_version_adds_is_skipped() {
    let m = share::read_members(&obj("members-v2-newer-keys.json")).unwrap();
    assert_eq!((m.v, m.prev.as_deref(), m.writer.is_some()), (2, Some("PREV"), true));
    assert_eq!(m.cutoffs[0].writers["w2"], 7);
}

#[test]
fn each_rule_of_a_members_version_has_a_sample_that_breaks_it() {
    for (name, why) in [
        ("members-bad-change.json", "badChange"),
        ("members-bad-version.json", "badVersion"),
        ("members-no-keeper.json", "badVersion"),
        ("members-not-members.json", "schema"),
    ] {
        assert_eq!(share::read_members(&obj(name)).unwrap_err(), why, "{name}");
    }
}

#[test]
fn the_files_of_the_shared_box_read() {
    let s: ShareInfo = serde_json::from_value(Value::Object(obj("share.json"))).unwrap();
    assert_eq!(s.format, share::SHARE_FORMAT);
    let a: Submit = serde_json::from_value(Value::Object(obj("submit-save.json"))).unwrap();
    assert!(matches!(&a.op, SubmitOp::Save { values, .. } if values["body.qty"] == 5));
    assert_eq!((a.chain, a.op.target()), (Some(2), "resource:r1"));
    let b: Submit = serde_json::from_value(Value::Object(obj("submit-run.json"))).unwrap();
    assert!(matches!(&b.op, SubmitOp::Run { action, .. } if action == "post"));
    assert_eq!(share::submit_parts(&share::submit_path(&b.unit, &b.w, b.n)), Some((b.w.clone(), b.n)));
    let back: Back = serde_json::from_value(Value::Object(obj("back.json"))).unwrap();
    assert_eq!(back.items[0].result, share::POSTED);
    assert_eq!(back.items[1].result, share::RETURNED);
    assert!(!back.items[1].text.is_empty(), "a returned item says why without the plugin");
    let i: Invite = serde_json::from_value(Value::Object(obj("invite.json"))).unwrap();
    assert_eq!(i.format, share::INVITE_FORMAT);
    assert!(!i.place.label.is_empty());
}

/// Writes `expected.json` (run by hand once: `cargo test -p onedesk-formats --test samples_s7 -- --ignored`).
#[test]
#[ignore]
fn write_expected() {
    let m = share::read_members(&obj("members-v1.json")).unwrap();
    let v = serde_json::json!({ "members-v1": { "hash": share::members_hash(&m), "mv": share::mv(&m) } });
    std::fs::write(dir().join("expected.json"), serde_json::to_vec_pretty(&v).unwrap()).unwrap();
}
