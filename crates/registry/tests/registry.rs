//! The identity registry (stage 2, design §8): run on a random local port in a temporary folder; people and devices
//! made in memory.

use std::net::SocketAddr;

use ed25519_dalek::{Signer as _, SigningKey};
use onedesk_formats::card2::{self, CardBody, Person};
use onedesk_formats::doc::Doc;
use onedesk_formats::identity::{self as notes, DeviceCert, PairRequest, Revocation};
use onedesk_formats::keys::{self, hex, Signer};
use serde_json::{json, Value};

struct Key(SigningKey);
impl Signer for Key {
    fn public_key(&self) -> String {
        hex(self.0.verifying_key().as_bytes())
    }
    fn name(&self) -> String {
        "t".into()
    }
    fn sign(&self, m: &[u8]) -> Result<String, onedesk_formats::FormatError> {
        Ok(hex(&self.0.sign(m).to_bytes()))
    }
}

fn key(seed: u8) -> Key {
    Key(SigningKey::from_bytes(&[seed; 32]))
}
fn fp(k: &Key) -> String {
    keys::fingerprint(&k.public_key()).unwrap()
}

fn cert(root: &Key, dev: &Key) -> Doc {
    let c = DeviceCert { root: fp(root), root_key: root.public_key(), device: fp(dev), name: "Mac".into(), sign_key: dev.public_key(), box_key: "11".repeat(32), since: 1, issued: 1, former_ids: vec![], ..Default::default() };
    Doc::make(&c, notes::DEVICE, root).unwrap()
}

fn card(root: &Key, serial: u64, devices: Vec<Doc>, revoked: Vec<Doc>) -> String {
    let b = CardBody { kind: "person".into(), name: "Zhang".into(), org: String::new(), root_key: String::new(), fingerprint: String::new(), serial, updated_at: 1, devices, revoked, previous: vec![], member_of: vec![], ..Default::default() };
    String::from_utf8(card2::to_bytes(&card2::make(root, &b).unwrap())).unwrap()
}

async fn start() -> (tempfile::TempDir, String) {
    let t = tempfile::tempdir().unwrap();
    let reg = onedesk_registry::Registry::open(t.path()).unwrap();
    let (tx, rx) = tokio::sync::oneshot::channel();
    tokio::spawn(reg.serve("127.0.0.1:0".parse::<SocketAddr>().unwrap(), Some(tx)));
    let addr = rx.await.unwrap();
    (t, format!("http://{addr}"))
}

/// A tiny HTTP/1.1 client (the registry speaks plain JSON).
async fn http(base: &str, method: &str, path: &str, body: &str, signer: Option<&Key>) -> (u16, Value) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let addr = base.trim_start_matches("http://");
    let mut s = tokio::net::TcpStream::connect(addr).await.unwrap();
    let mut head = format!("{method} {path} HTTP/1.1\r\nhost: {addr}\r\ncontent-length: {}\r\nconnection: close\r\n", body.len());
    if let Some(k) = signer {
        let at = onedesk_registry::now_ms();
        let sig = k.sign(onedesk_registry::signed_message(method, path, at, body.as_bytes()).as_bytes()).unwrap();
        head.push_str(&format!("onedesk-sig: {} {at} {sig}\r\n", fp(k).replace(' ', "")));
    }
    head.push_str("\r\n");
    s.write_all(head.as_bytes()).await.unwrap();
    s.write_all(body.as_bytes()).await.unwrap();
    let mut out = Vec::new();
    s.read_to_end(&mut out).await.unwrap();
    let text = String::from_utf8_lossy(&out).into_owned();
    let status: u16 = text.split_whitespace().nth(1).unwrap().parse().unwrap();
    let json = text.split("\r\n\r\n").nth(1).and_then(|b| serde_json::from_str(b).ok()).unwrap_or(Value::Null);
    (status, json)
}

#[tokio::test]
async fn register_look_up_log_in_and_revoke() {
    let (_t, base) = start().await;
    let (root, a, b) = (key(1), key(2), key(3));
    let c1 = card(&root, 1, vec![cert(&root, &a)], vec![]);
    // Signed by a device of the card: a number; again: the same number.
    let (st, _) = http(&base, "POST", "/v1/register", &c1, Some(&b)).await;
    assert_eq!(st, 403, "a device not on the card");
    let (st, r) = http(&base, "POST", "/v1/register", &c1, Some(&a)).await;
    assert_eq!(st, 201);
    let number = r["number"].as_str().unwrap().to_string();
    assert_eq!(number.len(), 8);
    assert_eq!(http(&base, "POST", "/v1/register", &c1, Some(&a)).await.1["number"], number.as_str());
    // Looked up by number (typed with a dash, in lower case) and by fingerprint.
    let typed = format!("{}-{}", &number[..4], &number[4..]).to_lowercase();
    let (st, r) = http(&base, "GET", &format!("/v1/card/{typed}"), "", None).await;
    assert_eq!(st, 200);
    assert_eq!(r["card"].as_str().unwrap(), c1);
    let (st, _) = http(&base, "GET", &format!("/v1/card?fp={}", fp(&root).replace(' ', "")), "", None).await;
    assert_eq!(st, 200);
    assert_eq!(http(&base, "GET", "/v1/card/ZZZZZZZZ", "", None).await.0, 404);

    // A new device asks; a device of the person lists, the root signs it in, the card goes up.
    let req = PairRequest { number: number.clone(), name: "New".into(), sign_key: b.public_key(), box_key: "22".repeat(32), at: onedesk_registry::now_ms(), box_keys: vec![], receives: None };
    let doc = Doc::make(&req, notes::PAIR, &b).unwrap();
    assert_eq!(http(&base, "POST", &format!("/v1/pair/{number}"), &serde_json::to_string(&doc).unwrap(), None).await.0, 201);
    // A request signed by another key than the one it names: refused.
    let forged = Doc::make(&req, notes::PAIR, &key(9)).unwrap();
    assert_eq!(http(&base, "POST", &format!("/v1/pair/{number}"), &serde_json::to_string(&forged).unwrap(), None).await.0, 400);
    assert_eq!(http(&base, "GET", &format!("/v1/pair/{number}"), "", None).await.0, 403, "not signed");
    let (st, r) = http(&base, "GET", &format!("/v1/pair/{number}"), "", Some(&a)).await;
    assert_eq!((st, r["requests"].as_array().unwrap().len()), (200, 1));
    let c2 = card(&root, 2, vec![cert(&root, &a), cert(&root, &b)], vec![]);
    assert_eq!(http(&base, "PUT", &format!("/v1/card/{number}"), &c2, Some(&a)).await.0, 200);
    let dev_b = fp(&b).replace(' ', "");
    assert_eq!(http(&base, "DELETE", &format!("/v1/pair/{number}/{dev_b}"), "", Some(&a)).await.0, 200);
    assert_eq!(http(&base, "GET", &format!("/v1/pair/{number}"), "", Some(&a)).await.1["requests"].as_array().unwrap().len(), 0);

    // B is revoked. An older card (without the revocation) cannot take it back: `stale`, with what is there.
    let rev = Revocation { root: fp(&root), root_key: root.public_key(), target: "device".into(), id: fp(&b), at: 1, reason: "lost".into(), issued: 1 };
    let c3 = card(&root, 3, vec![cert(&root, &a), cert(&root, &b)], vec![Doc::make(&rev, notes::REVOKE, &root).unwrap()]);
    assert_eq!(http(&base, "PUT", &format!("/v1/card/{number}"), &c3, Some(&a)).await.0, 200);
    let (st, r) = http(&base, "PUT", &format!("/v1/card/{number}"), &c2, Some(&a)).await;
    assert_eq!((st, r["error"].as_str()), (409, Some("stale")));
    let back = Person::open(&serde_json::from_str(r["card"].as_str().unwrap()).unwrap()).unwrap();
    assert!(back.revoked_at("device", &fp(&b)).is_some());
    // The revoked device can no longer write.
    assert_eq!(http(&base, "PUT", &format!("/v1/card/{number}"), &c3, Some(&b)).await.0, 403);
    // A signature taken once.
    let at = onedesk_registry::now_ms();
    let path = format!("/v1/pair/{number}");
    let sig = a.sign(onedesk_registry::signed_message("GET", &path, at, b"").as_bytes()).unwrap();
    let raw = |sig: String| {
        let base = base.clone();
        let path = path.clone();
        let dev = fp(&a).replace(' ', "");
        async move {
            use tokio::io::{AsyncReadExt, AsyncWriteExt};
            let addr = base.trim_start_matches("http://").to_string();
            let mut s = tokio::net::TcpStream::connect(&addr).await.unwrap();
            s.write_all(format!("GET {path} HTTP/1.1\r\nhost: {addr}\r\nonedesk-sig: {dev} {at} {sig}\r\nconnection: close\r\n\r\n").as_bytes()).await.unwrap();
            let mut out = String::new();
            s.read_to_string(&mut out).await.unwrap();
            out.split_whitespace().nth(1).unwrap().to_string()
        }
    };
    assert_eq!(raw(sig.clone()).await, "200");
    assert_eq!(raw(sig).await, "403");
    let _ = json!({});
}

/// 7-0 §8.3, §8.7 (D630): postmarks are signed and logged; the head covers the log; an entry changed afterwards (a
/// back-dated postmark) no longer adds up to a head a reader kept.
#[tokio::test]
async fn postmarks_go_into_a_log_whose_head_a_reader_can_hold_it_to() {
    use onedesk_formats::postmark::{self, Head, Slip};
    let (dir, base) = start().await;
    let root = "ab".repeat(32);
    let (st, v) = http(&base, "POST", "/v1/postmark", &json!({ "hash": "sha256", "root": root }).to_string(), None).await;
    assert_eq!(st, 200, "{v}");
    let first: Slip = serde_json::from_value(v).unwrap();
    postmark::check(&first, "sha256", &root).unwrap();
    assert_eq!(first.index, 0);
    let (_, v) = http(&base, "POST", "/v1/postmark", &json!({ "hash": "sha256", "root": "cd".repeat(32) }).to_string(), None).await;
    let second: Slip = serde_json::from_value(v).unwrap();
    assert_eq!(second.index, 1);
    assert_eq!(second.registry, first.registry);
    // Not a fingerprint: refused.
    assert_eq!(http(&base, "POST", "/v1/postmark", r#"{"hash":"sha256","root":"x"}"#, None).await.0, 400);

    // The head: signed, covering both entries; the entries add up to it.
    let (_, v) = http(&base, "GET", "/v1/log/head", "", None).await;
    let head: Head = serde_json::from_value(v).unwrap();
    postmark::check_head(&head).unwrap();
    assert_eq!(head.size, 2);
    let (_, v) = http(&base, "GET", "/v1/log/entries?from=0&count=10", "", None).await;
    let slips: Vec<Slip> = serde_json::from_value(v["entries"].clone()).unwrap();
    assert_eq!(slips, vec![first.clone(), second.clone()]);
    assert_eq!(postmark::log_root(&slips.iter().map(postmark::entry).collect::<Vec<_>>()), head.root);

    // The registry back-dates the first entry: its signature it can make again, but the log no longer adds up to the
    // head the reader kept.
    let mut back = first.clone();
    back.at -= 86_400_000;
    let db = rusqlite::Connection::open(dir.path().join("registry.db")).unwrap();
    db.execute("UPDATE log SET slip = ?1 WHERE idx = 0", [serde_json::to_string(&back).unwrap()]).unwrap();
    let (_, v) = http(&base, "GET", "/v1/log/entries?from=0&count=10", "", None).await;
    let now: Vec<Slip> = serde_json::from_value(v["entries"].clone()).unwrap();
    assert_ne!(postmark::log_root(&now.iter().map(postmark::entry).collect::<Vec<_>>()), head.root);
}
