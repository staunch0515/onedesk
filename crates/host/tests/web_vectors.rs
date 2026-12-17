//! The browser's identity code (`src/workbench/web/identity.ts`, stage 4.5 §8.2) against the Rust formats: a card and
//! a recovery card made here, and what the TypeScript made from them (`ts`), checked here the way the host and the
//! registry check them. The file is written in two steps:
//!
//! 1. `cargo test -p onedesk-host --test web_vectors -- --ignored write_web_vectors` writes the Rust part;
//! 2. `OD_WRITE_WEB_VECTORS=1 pnpm vitest run src/workbench/web/identity.test.ts` adds the `ts` part.
//!
//! Every other run only reads it: the TypeScript test checks it gets the same `ts`, this one checks `ts` is right.

use std::path::PathBuf;

use ed25519_dalek::{Signer as _, SigningKey};
use onedesk_formats::card2::{self, CardBody, Person};
use onedesk_formats::doc::Doc;
use onedesk_formats::identity::{self, DeviceCert, DEVICE};
use onedesk_formats::keys::{self, Signer};
use onedesk_formats::{recovery, FormatError};
use onedesk_host::server::login;
use serde_json::{json, Value};

struct Seeded(SigningKey);

impl Signer for Seeded {
    fn public_key(&self) -> String {
        keys::hex(self.0.verifying_key().as_bytes())
    }
    fn name(&self) -> String {
        "Ann".into()
    }
    fn sign(&self, message: &[u8]) -> Result<String, FormatError> {
        Ok(keys::hex(&self.0.sign(message).to_bytes()))
    }
}

fn file() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../src/workbench/web/identity-vectors.json")
}

const NUMBER: &str = "ABCD2345";

#[test]
#[ignore = "writes src/workbench/web/identity-vectors.json"]
fn write_web_vectors() {
    let seed = [5u8; 32];
    let root = Seeded(SigningKey::from_bytes(&seed));
    let mac = Seeded(SigningKey::from_bytes(&[6u8; 32]));
    let root_fp = keys::fingerprint(&root.public_key()).unwrap();
    let cert = DeviceCert {
        root: root_fp.clone(),
        root_key: root.public_key(),
        device: keys::fingerprint(&mac.public_key()).unwrap(),
        name: "Ann's Mac".into(),
        sign_key: mac.public_key(),
        box_key: "08".repeat(32),
        since: 1_700_000_000_000,
        issued: 1_700_000_000_000,
        former_ids: vec![], ..Default::default()
    };
    let body = CardBody {
        kind: "person".into(),
        name: "Ann".into(),
        org: String::new(),
        root_key: String::new(),
        fingerprint: String::new(),
        serial: 3,
        updated_at: 1_700_000_000_000,
        devices: vec![Doc::make(&cert, DEVICE, &root).unwrap()],
        revoked: vec![],
        previous: vec![],
        member_of: vec![], ..Default::default()
    };
    let card = card2::make(&root, &body).unwrap();
    let mac_device = keys::fingerprint(&mac.public_key()).unwrap();
    let v = json!({
        "rust": {
            "number": NUMBER,
            "rootSeed": keys::hex(&seed),
            "recovery": recovery::encode(&seed).join("-"),
            "rootKey": root.public_key(),
            "rootFingerprint": root_fp,
            "card": String::from_utf8(card2::to_bytes(&card)).unwrap(),
            "macDevice": mac_device,
            "macCheckCode": identity::check_code(&mac_device),
        },
        "browser": {
            "seed": keys::hex(&[9u8; 32]),
            "name": "Chrome",
            "boxKey": "07".repeat(32),
            "now": 1_800_000_000_000i64,
            "origin": "https://desk.example",
            "challenge": "00112233445566778899aabbccddeeff",
        },
        "ts": Value::Null,
    });
    std::fs::write(file(), serde_json::to_string_pretty(&v).unwrap() + "\n").unwrap();
}

#[test]
fn what_the_browser_makes_is_what_the_host_and_registry_accept() {
    let v: Value = serde_json::from_slice(&std::fs::read(file()).unwrap()).unwrap();
    let (rust, browser, ts) = (&v["rust"], &v["browser"], &v["ts"]);
    let s = |x: &Value| x.as_str().unwrap().to_string();
    // The recovery card is the root's seed; its fingerprint and the check code are the Rust ones.
    let seed = recovery::decode(&s(&rust["recovery"])).unwrap();
    assert_eq!(keys::hex(&seed), s(&rust["rootSeed"]));
    assert_eq!(keys::fingerprint(&s(&rust["rootKey"])).unwrap(), s(&rust["rootFingerprint"]));
    assert!(ts.is_object(), "run the TypeScript step (see the top of this file)");
    let pk = s(&ts["publicKey"]);
    let device = keys::fingerprint(&pk).unwrap();
    assert_eq!(s(&ts["device"]), device);
    assert_eq!(s(&ts["checkCode"]), identity::check_code(&device));
    assert_eq!(s(&ts["macCheckCode"]), s(&rust["macCheckCode"]));
    // The login request opens with the browser's own key.
    let pair: Doc = serde_json::from_value(ts["pair"].clone()).unwrap();
    let p = identity::open_pair(&pair).unwrap();
    assert_eq!((p.number.as_str(), p.name.as_str(), p.box_key.as_str()), (NUMBER, "Chrome", s(&browser["boxKey"]).as_str()));
    // D920: a browser opens nothing; it says so, and the computer approving it writes that into its certificate.
    assert_eq!(p.receives, Some(false));
    // The card the browser made with the recovery card: same person, every old note kept, the browser on it.
    let now = browser["now"].as_i64().unwrap();
    let current = login::read_card(&s(&rust["card"])).unwrap();
    let recovered: Person = login::check_recovered(Some(&current), &s(&ts["recoveredCard"]), &device, now).unwrap();
    assert_eq!(recovered.serial, current.serial + 1);
    assert_eq!(recovered.devices.len(), 2);
    // D920: the certificate the browser signed for itself with the recovery card says it opens nothing too, and so it
    // is never a recipient.
    let (cert, _) = recovered.devices.values().find(|(c, _)| identity::same(&c.device, &device)).unwrap();
    assert!(!cert.receives());
    assert!(recovered.devices.values().filter(|(c, _)| !identity::same(&c.device, &device)).all(|(c, _)| c.receives()));
    // Its login answer is good on that card.
    login::check_answer(&recovered, &s(&browser["origin"]), &device, &s(&browser["challenge"]), &s(&ts["answer"]), now).unwrap();
    // And the registry takes the card on the browser's signature.
    let header = s(&ts["registrySignature"]);
    let parts: Vec<&str> = header.split(' ').collect();
    assert_eq!(parts[0], identity::compact(&device));
    let at: i64 = parts[1].parse().unwrap();
    let msg = onedesk_registry::signed_message("PUT", &format!("/v1/card/{NUMBER}"), at, s(&ts["recoveredCard"]).as_bytes());
    assert!(keys::verify(&pk, msg.as_bytes(), parts[2]));
}
