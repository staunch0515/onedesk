//! 7-5 (7-0 §5): changing locks, with the drill algorithm `test-dup` switched on for this whole test program (D656).
//! §7: the contacts pin a person's later root keys; a card without one is refused (7-0 §5.8 second item). Temporary
//! folders and an in-memory keychain only.

mod common;

use common::*;
use onedesk_formats::card2::{self, CardBody, RootKey};
use onedesk_formats::keys::{self, drill, DrillSigner, Signer};
use onedesk_kernel::person::SeedSigner;
use serde_json::{json, Value};

async fn world() -> (Env, Client) {
    drill::enable();
    let tmp = tempfile::tempdir().unwrap();
    let root = plugins_with(tmp.path(), &[]);
    let env = open_with(tmp, &root, config_for(&root));
    let c = Client::in_proc(env.kernel.clone());
    c.hello().await;
    c.ok("app.identityCreate", json!({ "name": "Li" })).await;
    (env, c)
}

fn code(e: &onedesk_protocol::ProtocolError) -> String {
    let c = serde_json::to_value(e.code).unwrap();
    format!("{}/{}", c.as_str().unwrap(), e.params.get("reason").map(String::as_str).unwrap_or(""))
}

const SEED: [u8; 32] = [21; 32];

/// Zhang's card, signed by the first-generation root and, when `later` is given, listing it and signed by it too.
fn card(name: &str, serial: u64, later: Option<&DrillSigner>) -> String {
    let root = SeedSigner::new(SEED, "Zhang");
    let mut b = CardBody { kind: "person".into(), name: name.into(), serial, updated_at: serial as i64, ..Default::default() };
    let also: Vec<&dyn Signer> = later.iter().map(|l| *l as &dyn Signer).collect();
    if let Some(l) = later {
        b.set_root_keys(&[RootKey { key: l.public_key(), since: 1 }]);
    }
    String::from_utf8(card2::to_bytes(&card2::make_also(&root, &also, &b).unwrap())).unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_pinned_later_root_key_keeps_out_a_card_signed_with_the_first_generation_only() {
    let (_env, li) = world().await;
    let genuine = DrillSigner::root_from(&SEED, "Zhang");
    let r = li.ok("contact.addCard", json!({ "card": card("Zhang", 1, Some(&genuine)) })).await;
    let id = r["id"].as_str().unwrap().to_string();
    let pinned = li.ok("resource.get", json!({ "id": id })).await["body"]["rootKeys"].clone();
    assert_eq!(pinned, json!([genuine.public_key()]), "pinned without asking");

    // A forger who broke the first generation: a newer card without the later key, or with one of their own.
    let e = li.call("contact.addCard", json!({ "card": card("Boss", 9, None) })).await.unwrap_err();
    assert_eq!(code(&e), "invalid/rootKeyMissing");
    let theirs = DrillSigner::new(&[99; 32], "Zhang");
    let e = li.call("contact.addCard", json!({ "card": card("Boss", 9, Some(&theirs)) })).await.unwrap_err();
    assert_eq!(code(&e), "invalid/rootKeyMissing");
    let c = li.ok("resource.get", json!({ "id": id })).await;
    assert_eq!(c["name"], "Zhang", "nothing of theirs got in");

    // Zhang's own newer card goes in as always.
    li.ok("contact.addCard", json!({ "card": card("Zhang Wei", 2, Some(&genuine)) })).await;
    assert_eq!(li.ok("resource.get", json!({ "id": id })).await["name"], "Zhang Wei");

    // Only the user forgets them; then a card without the key goes in again (and pins nothing).
    li.ok("contact.clearRootKeys", json!({ "id": id })).await;
    assert_eq!(li.ok("resource.get", json!({ "id": id })).await["body"]["rootKeys"], Value::Null);
    li.ok("contact.addCard", json!({ "card": card("Zhang Wei", 3, None) })).await;
    assert_eq!(li.ok("resource.get", json!({ "id": id })).await["body"]["rootKeys"], Value::Null);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_contact_without_a_later_key_takes_one_when_it_comes() {
    let (_env, li) = world().await;
    let r = li.ok("contact.addCard", json!({ "card": card("Zhang", 1, None) })).await;
    let id = r["id"].as_str().unwrap().to_string();
    assert_eq!(li.ok("resource.get", json!({ "id": id })).await["body"]["rootKeys"], Value::Null);
    let genuine = DrillSigner::root_from(&SEED, "Zhang");
    li.ok("contact.addCard", json!({ "card": card("Zhang", 2, Some(&genuine)) })).await;
    assert_eq!(li.ok("resource.get", json!({ "id": id })).await["body"]["rootKeys"], json!([genuine.public_key()]));
    assert!(keys::fingerprint(&genuine.public_key()).is_some());
}
