#![cfg(all(feature = "letters", feature = "network", feature = "files"))]
//! 7-0 §8 (D627–D633): witnesses other than this device. A time-stamp service on the register's list is reached with
//! bytes (a request and its answer written as hex); its token witnesses a volume and, once the person has the service on
//! their list, proves the originals in it; written out, the token checks alone. A registry's postmark the same way; one
//! changed afterwards is refused. A checked colleague signs someone else's root; taken off the list, their witness no
//! longer counts. A request for a witness goes to the register that answers it, never into the inbox. Local servers made
//! of test certificates only (no real service is reached); temporary folders and an in-memory keychain.

mod common;

use std::path::{Path, PathBuf};

use common::*;
use ed25519_dalek::{Signer as _, SigningKey};
use onedesk_formats::keys::{self, hex};
use onedesk_formats::{postmark, proof, tsa};
use onedesk_kernel::util::now_ms;
use serde_json::{json, Value};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

const MAIN: &str = r#"
async function probe(ctx, context) {
  const a = (context && context.args) || {};
  const [cap, op] = String(a.method).split(".");
  try {
    const r = await ctx.host[cap][op](...(a.args || []));
    return [{ type: "copy", text: JSON.stringify({ ok: r === undefined ? null : r }) }];
  } catch (e) {
    return [{ type: "copy", text: JSON.stringify({ error: e.code || String(e), params: e.params || {} }) }];
  }
}
export default { activate(host) { host.commands.handle("probe", probe); } };
"#;

const DATA: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../formats/tests/data/tsa");

fn tsa_key() -> Vec<u8> {
    keys::unhex(std::fs::read_to_string(format!("{DATA}/tsa.key.hex")).unwrap().trim()).unwrap()
}
fn tsa_cert() -> Vec<u8> {
    std::fs::read(format!("{DATA}/tsa.der")).unwrap()
}

fn plugin(root: &Path, id: &str, requires: Value, kinds: Value) {
    let pkg = root.join(id).join("0.1.0");
    std::fs::create_dir_all(&pkg).unwrap();
    let m = json!({ "id": id, "version": "0.1.0", "apiVersion": "2", "name": "n", "icon": "box", "main": "main.js", "requires": requires,
        "contributes": { "kinds": kinds, "commands": [{ "id": "probe", "label": "probe", "icon": "box" }] } });
    std::fs::write(pkg.join("manifest.json"), serde_json::to_vec_pretty(&m).unwrap()).unwrap();
    std::fs::write(pkg.join("main.js"), MAIN).unwrap();
}

fn kind(id: &str, extra: Value) -> Value {
    let mut v = json!({ "id": id, "label": id, "icon": "box", "tree": "resources", "draggable": true, "accepts": ["*"] });
    v.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
    v
}

/// `test.reg`: a register whose `services` (rows with a `url`) grant the network, that may reach the registry and takes
/// only its own letters; `test.mail`: the inbox; `test.plain`: may reach nothing; `test.post`: may reach the registry
/// alone (as the postmark plugin).
fn plugins(dir: &Path) -> PathBuf {
    let root = plugins_with(dir, &[]);
    plugin(
        &root,
        "test.reg",
        json!({ "resources": true, "files": true, "evidence": true, "network": { "fromResources": true, "registry": true } }),
        json!([kind("reg", json!({ "letters": "own", "fields": { "services": { "type": "rows", "grants": "network" } } })), kind("ask", json!({})), kind("page", json!({ "fields": { "text": { "type": "longtext" } } }))]),
    );
    plugin(&root, "test.mail", json!({ "resources": true, "files": true }), json!([kind("box", json!({ "letters": true })), kind("sent", json!({})), kind("page", json!({ "fields": { "text": { "type": "longtext" } } }))]));
    plugin(&root, "test.plain", json!({ "resources": true, "evidence": true }), json!([kind("thing", json!({}))]));
    plugin(&root, "test.post", json!({ "network": { "registry": true } }), json!([]));
    root
}

/// A local HTTP server: a time-stamp service answering each request with a token from the test certificate (`at`), or,
/// for any other path, the bytes 0..=255.
async fn server(at: i64) -> u16 {
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = l.local_addr().unwrap().port();
    tokio::spawn(async move {
        let mut serial = 100u64;
        loop {
            let Ok((mut s, _)) = l.accept().await else { break };
            serial += 1;
            let serial = serial;
            tokio::spawn(async move {
                let mut buf = Vec::new();
                let mut chunk = [0u8; 4096];
                let (head_end, len) = loop {
                    let n = s.read(&mut chunk).await.unwrap_or(0);
                    if n == 0 {
                        return;
                    }
                    buf.extend_from_slice(&chunk[..n]);
                    if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                        let head = String::from_utf8_lossy(&buf[..i]).to_ascii_lowercase();
                        let len = head.lines().find_map(|l| l.strip_prefix("content-length:").map(|v| v.trim().parse::<usize>().unwrap_or(0))).unwrap_or(0);
                        break (i + 4, len);
                    }
                };
                while buf.len() < head_end + len {
                    let n = s.read(&mut chunk).await.unwrap_or(0);
                    if n == 0 {
                        break;
                    }
                    buf.extend_from_slice(&chunk[..n]);
                }
                let first = String::from_utf8_lossy(&buf[..buf.iter().position(|b| *b == b'\r').unwrap_or(0)]).to_string();
                let body = if first.contains(" /tsr ") {
                    tsa::testing::answer(&tsa_key(), &tsa_cert(), &buf[head_end..head_end + len], at, serial).unwrap()
                } else {
                    (0..=255u8).collect()
                };
                let mut out = format!("HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len()).into_bytes();
                out.extend(body);
                let _ = s.write_all(&out).await;
            });
        }
    });
    port
}

struct W {
    env: Env,
    c: Client,
    out: PathBuf,
}

async fn side(root: &Path, name: &str, registry: Option<String>) -> W {
    let mut cfg = config_for(root);
    cfg.registry = registry;
    let env = open_with(tempfile::tempdir().unwrap(), root, cfg);
    let c = Client::in_proc(env.kernel.clone());
    c.hello().await;
    let out = env.path().join("out");
    std::fs::create_dir_all(&out).unwrap();
    for p in ["test.reg", "test.mail"] {
        c.ok("plugin.grantFolder", json!({ "plugin": p, "path": out.display().to_string() })).await;
    }
    c.ok("app.identityCreate", json!({ "name": name })).await;
    W { env, c, out }
}

async fn make(c: &Client, kind: &str, parent: Option<&str>, name: &str, body: Value) -> String {
    let target = match parent {
        Some(p) => format!("new:{kind}?parent={p}"),
        None => format!("new:{kind}"),
    };
    let mut changes = json!({ "name": name });
    for (k, v) in body.as_object().unwrap() {
        changes[format!("body.{k}")] = v.clone();
    }
    c.ok("page.save", json!({ "target": target, "changes": changes })).await["page"]["resourceId"].as_str().unwrap().to_string()
}

/// `x` imports `y`'s card and checks it: the contact's id.
async fn know(x: &W, y: &W) -> String {
    let card = y.out.join("card.odid");
    y.c.ok("app.identityExportCard", json!({ "path": card.display().to_string() })).await;
    let id = x.c.ok("contact.importCard", json!({ "path": card.display().to_string() })).await["id"].as_str().unwrap().to_string();
    x.c.ok("contact.setChecked", json!({ "id": id, "checked": true })).await;
    id
}

fn ok(v: Value) -> Value {
    assert!(v.get("error").is_none(), "{v}");
    v["ok"].clone()
}

fn reason(v: &Value) -> String {
    format!("{}/{}", v["error"].as_str().unwrap_or_default(), v["params"]["reason"].as_str().unwrap_or_default())
}

/// A volume over one stamped page: `(volume id, the original's digest, the volume as its page shows it)`.
async fn volume(w: &W) -> (String, String, Value) {
    let p = make(&w.c, "test.reg:page", None, "Receipt", json!({ "text": "paid" })).await;
    ok(w.c.probe("test.reg", "resources.stamp", json!([p, { "label": "Checked", "signer": "Clerk" }])).await);
    let list = ok(w.c.probe("test.reg", "evidence.originals", json!([{ "unproven": true }])).await);
    let digest = list.as_array().unwrap().iter().find(|o| o["what"] == "stamp").unwrap()["digest"].as_str().unwrap().to_string();
    let vol = ok(w.c.probe("test.reg", "evidence.volume", json!([{ "digests": [digest] }])).await);
    let id = vol["id"].as_str().unwrap().to_string();
    let info = ok(w.c.probe("test.reg", "evidence.status", json!([{ "volume": id }])).await);
    (id, digest, info)
}

fn digest_of(info: &Value) -> [u8; 32] {
    keys::unhex(info["statementSha256"].as_str().unwrap()).unwrap().try_into().unwrap()
}

/// §8.7 items 1, 2 and 5 (the kernel's part): the register's list grants the service; the request goes out as bytes and
/// the answer comes back as bytes; the token witnesses the volume, the service is on the person's list from then on, and
/// the original is proven by the service's time. Written out, the token checks against the statement alone. Taken off
/// the list, the service proves nothing; a token over something else is refused.
#[tokio::test(flavor = "multi_thread")]
async fn a_time_stamp_token_from_a_listed_service_proves_a_volume_and_checks_alone() {
    let at = now_ms() - 60_000;
    let port = server(at).await;
    let ptmp = tempfile::tempdir().unwrap();
    let a = side(&plugins(ptmp.path()), "Clerk", None).await;
    let url = format!("http://127.0.0.1:{port}/tsr");
    let (id, digest, info) = volume(&a).await;
    assert_eq!(info["statement"], proof::statement(info["hash"].as_str().unwrap(), info["root"].as_str().unwrap()));
    let req = hex(&tsa::request(&digest_of(&info), 42));
    let send = json!([{ "url": url, "method": "POST", "headers": { "Content-Type": "application/timestamp-query" }, "bodyHex": req, "binary": true }]);
    // Not on any register's list yet: not reachable.
    assert_eq!(reason(&a.c.probe("test.reg", "network.request", send.clone()).await), "denied/hostNotAllowed");
    make(&a.c, "test.reg:reg", None, "Evidence", json!({ "services": [{ "name": "Test TSA", "url": url }] })).await;
    let answer = ok(a.c.probe("test.reg", "network.request", send.clone()).await);
    assert_eq!((answer["status"].as_u64(), answer["body"].as_str()), (Some(200), Some("")), "{answer}");
    let token = tsa::token_of_response(&keys::unhex(answer["bodyHex"].as_str().unwrap()).unwrap()).unwrap();
    // A plain answer comes back as bytes too, every one of them.
    let raw = ok(a.c.probe("test.reg", "network.request", json!([{ "url": format!("http://127.0.0.1:{port}/raw"), "binary": true }])).await);
    assert_eq!(keys::unhex(raw["bodyHex"].as_str().unwrap()).unwrap(), (0..=255u8).collect::<Vec<_>>());
    assert_eq!(reason(&a.c.probe("test.reg", "network.request", json!([{ "url": url, "method": "POST", "bodyHex": "zz" }])).await), "invalid/badBodyHex");

    // The token witnesses the volume; the service goes on the person's list.
    let v = ok(a.c.probe("test.reg", "evidence.witness", json!([id, { "kind": "rfc3161", "token": hex(&token), "service": url, "name": "Test TSA" }])).await);
    let w = &v["witnesses"][0];
    let cert = keys::sha256_hex(&tsa_cert());
    assert_eq!((w["kind"].as_str(), w["valid"].as_bool(), w["taken"].as_bool(), w["key"].as_str(), w["name"].as_str(), w["at"].as_i64()), (Some("rfc3161"), Some(true), Some(true), Some(cert.as_str()), Some("Test TSA"), Some(at)), "{v}");
    let list = ok(a.c.probe("test.reg", "evidence.trusted", json!([])).await);
    assert!(list.as_array().unwrap().iter().any(|t| t["key"] == cert && t["source"] == "added" && t["trusted"] == true && t["kind"] == "rfc3161"), "{list}");
    assert!(list.as_array().unwrap().iter().any(|t| t["source"] == "self"), "{list}");
    let check = a.c.ok("original.check", json!({ "digest": digest })).await;
    assert_eq!((check["signing"]["proof"]["notAfter"].as_i64(), check["signing"]["proof"]["by"][0].as_str()), (Some(at), Some("Test TSA")), "{check}");

    // Written out: the token and the statement it stamps, beside the original and its proof.
    let stem = a.out.join("receipt").display().to_string();
    let ex = ok(a.c.probe("test.reg", "evidence.export", json!([digest, stem])).await);
    let tst = std::fs::read(ex["tokens"][0].as_str().unwrap()).unwrap();
    let statement = std::fs::read(ex["statements"][0].as_str().unwrap()).unwrap();
    let sha: [u8; 32] = keys::unhex(&keys::sha256_hex(&statement)).unwrap().try_into().unwrap();
    assert_eq!(tsa::check(&tst, &sha).unwrap().at, at);
    let proof_bytes = std::fs::read(ex["proofs"][0].as_str().unwrap()).unwrap();
    let original = std::fs::read(ex["original"].as_str().unwrap()).unwrap();
    let c = proof::check_item(&proof_bytes, &original, &|_: &str| None).unwrap();
    assert_eq!((c.layers[0].witnesses[0].at, c.layers[0].witnesses[0].key.as_deref()), (Some(at), Some(cert.as_str())));

    // Taken off the list: it proves nothing here; put back, it does again.
    ok(a.c.probe("test.reg", "evidence.distrust", json!([{ "key": cert, "kind": "rfc3161", "name": "Test TSA" }])).await);
    assert!(a.c.ok("original.check", json!({ "digest": digest })).await["signing"]["proof"].is_null());
    assert_eq!(ok(a.c.probe("test.reg", "evidence.status", json!([{ "volume": id }])).await)["witnesses"][0]["taken"], false);
    ok(a.c.probe("test.reg", "evidence.trust", json!([{ "key": cert, "kind": "rfc3161", "name": "Test TSA" }])).await);
    assert_eq!(ok(a.c.probe("test.reg", "evidence.status", json!([{ "volume": id }])).await)["witnesses"][0]["taken"], true);

    // A token over another statement is refused.
    let other = tsa::testing::sign(&tsa_key(), &tsa_cert(), &[9; 32], at, 7, None).unwrap();
    assert_eq!(reason(&a.c.probe("test.reg", "evidence.witness", json!([id, { "kind": "rfc3161", "token": hex(&other) }])).await), "invalid/badWitness");
    // A plugin whose resources list no service reaches none.
    assert_eq!(reason(&a.c.probe("test.plain", "network.request", send).await), "denied/notRequested");
    let _ = &a.env;
}

/// §8.7 items 3 and 4 (the kernel's part): the registry's address is for the plugins that ask for it; a postmark that
/// checks out witnesses a volume (the registry goes on the list); one whose time was changed is refused.
#[tokio::test(flavor = "multi_thread")]
async fn a_registry_postmark_witnesses_a_volume_and_a_changed_one_is_refused() {
    let port = server(0).await;
    let registry = format!("http://127.0.0.1:{port}");
    let ptmp = tempfile::tempdir().unwrap();
    let a = side(&plugins(ptmp.path()), "Clerk", Some(registry.clone())).await;
    assert_eq!(ok(a.c.probe("test.reg", "network.registry", json!([])).await)["url"], registry);
    assert_eq!(reason(&a.c.probe("test.plain", "network.registry", json!([])).await), "denied/notRequested");
    // The registry is reachable for the plugin that asked (local, named exactly).
    ok(a.c.probe("test.reg", "network.request", json!([{ "url": format!("{registry}/v1/log/head") }])).await);
    // A plugin that asked for the registry alone reaches it, and nothing else.
    ok(a.c.probe("test.post", "network.request", json!([{ "url": format!("{registry}/v1/log/head") }])).await);
    assert!(reason(&a.c.probe("test.post", "network.request", json!([{ "url": "http://127.0.0.2:9/x" }])).await).starts_with("denied/"));

    let (id, digest, info) = volume(&a).await;
    let key = SigningKey::from_bytes(&[3; 32]);
    let registry_key = hex(key.verifying_key().as_bytes());
    let (hash, root) = (info["hash"].as_str().unwrap(), info["root"].as_str().unwrap());
    let at = now_ms() - 5_000;
    let slip = |at: i64| postmark::Slip { format: 1, registry: registry_key.clone(), hash: hash.into(), root: root.into(), at, index: 4, signature: hex(&key.sign(postmark::slip_text(&registry_key, hash, root, at, 4).as_bytes()).to_bytes()) };
    let mut changed = slip(at);
    changed.at = at - 86_400_000;
    assert_eq!(reason(&a.c.probe("test.reg", "evidence.witness", json!([id, { "kind": "postmark", "slip": changed }])).await), "invalid/badWitness");
    let v = ok(a.c.probe("test.reg", "evidence.witness", json!([id, { "kind": "postmark", "slip": slip(at), "name": "OneDesk registry" }])).await);
    let w = &v["witnesses"][0];
    assert_eq!((w["kind"].as_str(), w["taken"].as_bool(), w["key"].as_str(), w["name"].as_str()), (Some("postmark"), Some(true), Some(registry_key.as_str()), Some("OneDesk registry")), "{v}");
    assert_eq!(a.c.ok("original.check", json!({ "digest": digest })).await["signing"]["proof"]["notAfter"].as_i64(), Some(at));
    // Taken off the list, a later postmark of the same registry does not put it back.
    ok(a.c.probe("test.reg", "evidence.distrust", json!([{ "key": registry_key, "kind": "postmark" }])).await);
    let (id2, _, _) = volume(&a).await;
    let info2 = ok(a.c.probe("test.reg", "evidence.status", json!([{ "volume": id2 }])).await);
    let (h2, r2) = (info2["hash"].as_str().unwrap(), info2["root"].as_str().unwrap());
    let s2 = postmark::Slip { format: 1, registry: registry_key.clone(), hash: h2.into(), root: r2.into(), at, index: 5, signature: hex(&key.sign(postmark::slip_text(&registry_key, h2, r2, at, 5).as_bytes()).to_bytes()) };
    let v2 = ok(a.c.probe("test.reg", "evidence.witness", json!([id2, { "kind": "postmark", "slip": s2 }])).await);
    assert_eq!(v2["witnesses"][0]["taken"], false, "{v2}");
    let _ = &a.env;
}

/// §8.7 item 6 (the kernel's part): a colleague's computer signs a root it is sent (nothing else of the volume); the
/// clerk, who checked the colleague's card, takes it; taken off the list, the colleague's witness no longer counts. A
/// request for a witness goes to the register that takes its own letters; the inbox keeps the others.
#[tokio::test(flavor = "multi_thread")]
async fn a_colleague_witnesses_a_root_and_requests_go_to_the_register_not_the_inbox() {
    let ptmp = tempfile::tempdir().unwrap();
    let root = plugins(ptmp.path());
    let a = side(&root, "Clerk", None).await;
    let b = side(&root, "Colleague", None).await;
    let to_b = know(&a, &b).await;
    let _ = know(&b, &a).await;

    // A request: a letter whose root is the register's kind; it goes under the colleague's register, not the inbox.
    make(&b.c, "test.mail:box", None, "Inbox", json!({})).await;
    let reg_b = make(&b.c, "test.reg:reg", None, "Evidence", json!({})).await;
    let (id, _, info) = volume(&a).await;
    let ask = make(&a.c, "test.reg:ask", None, "Please witness", json!({ "hash": info["hash"], "root": info["root"] })).await;
    let path = a.out.join("ask.odletter").display().to_string();
    ok(a.c.probe("test.reg", "letters.write", json!([ask, { "pages": [ask], "to": [to_b], "subject": "Witness", "path": path }])).await);
    let got = b.c.ok("letter.receive", json!({ "path": path })).await;
    let placed = b.c.ok("resource.get", json!({ "id": got["resource"] })).await;
    assert_eq!(placed["parentId"].as_str(), Some(reg_b.as_str()), "{placed}");
    // An ordinary letter still goes to the inbox.
    let sent = make(&a.c, "test.mail:sent", None, "Hello", json!({})).await;
    let page = make(&a.c, "test.mail:page", None, "Note", json!({ "text": "hi" })).await;
    let p2 = a.out.join("hello.odletter").display().to_string();
    ok(a.c.probe("test.mail", "letters.write", json!([sent, { "pages": [page], "to": [to_b], "subject": "Hello", "path": p2 }])).await);
    let got2 = b.c.ok("letter.receive", json!({ "path": p2 })).await;
    let placed2 = b.c.ok("resource.get", json!({ "id": got2["resource"] })).await;
    assert_ne!(placed2["parentId"].as_str(), Some(reg_b.as_str()), "{placed2}");

    // The colleague signs the root; nothing but the statement.
    assert_eq!(reason(&b.c.probe("test.reg", "evidence.attestFor", json!([{ "root": "not hex" }])).await), "invalidParams/");
    let w = ok(b.c.probe("test.reg", "evidence.attestFor", json!([{ "hash": info["hash"], "root": info["root"] }])).await);
    let v = ok(a.c.probe("test.reg", "evidence.witness", json!([id, w])).await);
    let got = &v["witnesses"][0];
    assert_eq!((got["kind"].as_str(), got["taken"].as_bool(), got["self"].as_bool(), got["name"].as_str()), (Some("sig"), Some(true), Some(false), Some("Colleague")), "{v}");
    let list = ok(a.c.probe("test.reg", "evidence.trusted", json!([])).await);
    let fp = got["key"].as_str().unwrap().to_string();
    assert!(list.as_array().unwrap().iter().any(|t| t["key"] == fp.as_str() && t["source"] == "contact" && t["trusted"] == true), "{list}");
    ok(a.c.probe("test.reg", "evidence.distrust", json!([{ "key": fp, "kind": "sig", "name": "Colleague" }])).await);
    assert_eq!(ok(a.c.probe("test.reg", "evidence.status", json!([{ "volume": id }])).await)["witnesses"][0]["taken"], false);
    let _ = (&a.env, &b.env);
}

/// D770: `host.util.verify(key, text, signature)` — any plugin, no permission: a registry's log head as §27.2 writes it,
/// signed by its key, is `valid`; changed, `bad`; a key of an algorithm not known here, `tooNew`; too long, refused; once
/// the table in force retires the algorithm, `retired`.
#[tokio::test(flavor = "multi_thread")]
async fn any_plugin_checks_whether_a_key_signed_a_text() {
    let ptmp = tempfile::tempdir().unwrap();
    let a = side(&plugins(ptmp.path()), "Clerk", None).await;
    let key = SigningKey::from_bytes(&[5; 32]);
    let registry = hex(key.verifying_key().as_bytes());
    let root = keys::sha256_hex(b"");
    let text = postmark::head_text(&registry, 0, &root, 1_800_000_000_000);
    let sig = hex(&key.sign(text.as_bytes()).to_bytes());
    // The plugin without any permission asks too.
    for p in ["test.plain", "test.reg"] {
        assert_eq!(ok(a.c.probe(p, "util.verify", json!([registry, text, sig])).await), "valid");
    }
    let changed = postmark::head_text(&registry, 1, &root, 1_800_000_000_000);
    assert_eq!(ok(a.c.probe("test.plain", "util.verify", json!([registry, changed, sig])).await), "bad");
    let other = hex(SigningKey::from_bytes(&[6; 32]).verifying_key().as_bytes());
    assert_eq!(ok(a.c.probe("test.plain", "util.verify", json!([other, text, sig])).await), "bad");
    assert_eq!(ok(a.c.probe("test.plain", "util.verify", json!(["not a key", text, sig])).await), "bad");
    assert_eq!(ok(a.c.probe("test.plain", "util.verify", json!(["future-lock:AAAA", text, "future-lock:AAAA"])).await), "tooNew");
    assert_eq!(reason(&a.c.probe("test.plain", "util.verify", json!([registry, "x".repeat(64 * 1024 + 1), sig])).await), "invalidParams/");
    assert_eq!(reason(&a.c.probe("test.plain", "util.verify", json!([registry, 3, sig])).await), "invalidParams/");
    // The table in force here retires the first generation: a signature that checks is `retired`, a wrong one `bad`.
    a.c.ok("app.algorithmsTighten", json!({ "name": "ed25519", "status": "retired" })).await;
    tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    assert_eq!(ok(a.c.probe("test.plain", "util.verify", json!([registry, text, sig])).await), "retired");
    assert_eq!(ok(a.c.probe("test.plain", "util.verify", json!([registry, changed, sig])).await), "bad");
    let _ = &a.env;
}
