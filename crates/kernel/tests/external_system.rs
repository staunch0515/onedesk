#![cfg_attr(not(feature = "desktop"), allow(dead_code, unused_imports, unused_variables))]
//! Stage 4.5b (docs/blueprint/stages/4-5-web.md §10, §11, §16; D562): a plugin works with an external system — a fake
//! one served here — without ever holding a token or a password: signing in with a password typed once, the token
//! kept by the host, a second verification and the request again with the same idempotency key, `Retry-After`, the
//! browser's real address, signing out when the worker stops, signing in through the other system's own page (PKCE).
//! At the end nothing of it is anywhere in the data folder.

mod common;

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use common::*;
use onedesk_protocol::{Request, PROTOCOL_VERSION};
use serde_json::{json, Value};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

const PASSWORD: &str = "pa\"ss-7Q";
const TOKEN: &str = "TOK-a1b2c3d4e5";
const STEPPED: &str = "TOK2-f6g7h8i9";
const CODE: &str = "908172";
const REFRESH: &str = "REF-n5o6p7q8";
const OAUTH_TOKEN: &str = "OAUTH-j1k2l3m4";

/* ------------------------------------------------------------------ the external system */

#[derive(Clone, Debug)]
struct Seen {
    path: String,
    headers: HashMap<String, String>,
    body: String,
}

#[derive(Clone, Default)]
struct Fake {
    seen: Arc<Mutex<Vec<Seen>>>,
    busy: Arc<Mutex<u32>>,
}

impl Fake {
    fn seen(&self, path: &str) -> Vec<Seen> {
        self.seen.lock().unwrap().iter().filter(|s| s.path.split('?').next() == Some(path)).cloned().collect()
    }
}

fn reply(status: &str, extra: &str, body: &str) -> Vec<u8> {
    format!("HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n{extra}\r\n{body}", body.len()).into_bytes()
}

async fn fake_system() -> (u16, Fake) {
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = l.local_addr().unwrap().port();
    let fake = Fake::default();
    let f2 = fake.clone();
    tokio::spawn(async move {
        loop {
            let Ok((mut s, _)) = l.accept().await else { break };
            let fake = f2.clone();
            tokio::spawn(async move {
                let mut req = Vec::new();
                let mut buf = vec![0u8; 4096];
                let head_end = loop {
                    if let Some(i) = req.windows(4).position(|w| w == b"\r\n\r\n") {
                        break i + 4;
                    }
                    let n = s.read(&mut buf).await.unwrap_or(0);
                    if n == 0 {
                        return;
                    }
                    req.extend_from_slice(&buf[..n]);
                };
                let head = String::from_utf8_lossy(&req[..head_end]).to_string();
                let mut lines = head.lines();
                let first: Vec<String> = lines.next().unwrap_or("").split_whitespace().map(String::from).collect();
                let headers: HashMap<String, String> =
                    lines.filter_map(|l| l.split_once(':')).map(|(k, v)| (k.trim().to_ascii_lowercase(), v.trim().to_string())).collect();
                let len: usize = headers.get("content-length").and_then(|v| v.parse().ok()).unwrap_or(0);
                while req.len() < head_end + len {
                    let n = s.read(&mut buf).await.unwrap_or(0);
                    if n == 0 {
                        break;
                    }
                    req.extend_from_slice(&buf[..n]);
                }
                let body = String::from_utf8_lossy(&req[head_end..]).to_string();
                let seen = Seen { path: first[1].clone(), headers: headers.clone(), body: body.clone() };
                fake.seen.lock().unwrap().push(seen);
                let auth = headers.get("authorization").cloned().unwrap_or_default();
                let path = first[1].split('?').next().unwrap_or("/").to_string();
                let out = match path.as_str() {
                    "/login" => {
                        let v: Value = serde_json::from_str(&body).unwrap_or(Value::Null);
                        if v["password"] == PASSWORD && v["user"] == "ann" {
                            reply("200 OK", "", &json!({ "accessToken": TOKEN, "refreshToken": REFRESH, "expiresIn": 3600 }).to_string())
                        } else {
                            reply("401 Unauthorized", "", r#"{"error":{"code":"BAD_LOGIN"}}"#)
                        }
                    }
                    // Echoes the token back: the plugin must see `***` there.
                    "/me" if auth == format!("Bearer {TOKEN}") || auth == format!("Bearer {STEPPED}") => {
                        reply("200 OK", "", &json!({ "name": "Ann", "echo": auth }).to_string())
                    }
                    "/approve" if auth == format!("Bearer {STEPPED}") => reply("200 OK", "", r#"{"approved":true}"#),
                    "/approve" if auth == format!("Bearer {TOKEN}") => reply("403 Forbidden", "", r#"{"error":{"code":"MFA_REQUIRED"}}"#),
                    "/mfa" if auth == format!("Bearer {TOKEN}") && body.contains(CODE) => {
                        reply("200 OK", "", &json!({ "accessToken": STEPPED }).to_string())
                    }
                    "/busy" | "/busy-post" => {
                        let mut n = fake.busy.lock().unwrap();
                        *n += 1;
                        if *n % 3 != 0 {
                            reply(if path == "/busy" { "429 Too Many Requests" } else { "503 Service Unavailable" }, "Retry-After: 1\r\n", "{}")
                        } else {
                            reply("200 OK", "", r#"{"ok":true}"#)
                        }
                    }
                    "/logout" => reply("200 OK", "", "{}"),
                    "/oauth/token" if body.contains("code=C0DE") => {
                        reply("200 OK", "", &json!({ "access_token": OAUTH_TOKEN, "expires_in": 60 }).to_string())
                    }
                    _ => reply("401 Unauthorized", "", r#"{"error":{"code":"NO"}}"#),
                };
                let _ = s.write_all(&out).await;
                let _ = s.flush().await;
            });
        }
    });
    (port, fake)
}

/* ------------------------------------------------------------------ the plugin */

const MAIN: &str = r#"
export default { activate(host) {
  host.pages.handle("p", { async render() { return { view: [] }; } });
  // Whatever the test asks: `ctx.host.<cap>.<op>(...args)` → its answer (or its error) as text.
  host.actions.handle("call", async (ctx, input) => {
    const [cap, op] = String(input.method).split(".");
    let out;
    try { const r = await ctx.host[cap][op](...(input.args || [])); out = { ok: r === undefined ? null : r }; }
    catch (e) { out = { error: e.code || String(e), params: e.params || {} }; }
    return { output: { type: "text", text: JSON.stringify(out) } };
  });
  // Signing in with a form: the person types the user name and the password once; the password never comes here.
  host.actions.handle("login", async (ctx, input) => {
    const a = await ctx.host.ui.ask({ title: "Sign in", fields: [
      { name: "user", label: "User name" },
      { name: "password", label: "Password", secret: true, kind: "password" } ] });
    const r = await ctx.host.network.request({
      method: "POST", url: input.base + "/login", headers: { "content-type": "application/json" },
      body: '{"user":' + JSON.stringify(a.values.user) + ',"password":"{{once:password|json}}"}',
      captureSession: { name: "jb", from: "json:/accessToken", expiresIn: "json:/expiresIn",
        also: { refresh: "json:/refreshToken" },
        logout: { method: "POST", url: input.base + "/logout", headers: { authorization: "Bearer {{session:jb}}" },
          body: '{"refreshToken":"{{session:jb.refresh|json}}"}' } } });
    return { output: { type: "text", text: JSON.stringify({ asked: a, answer: r }) } };
  });
} };
"#;

fn package(root: &Path, port: u16) {
    let dir = root.join("test.ext").join("0.1.0");
    std::fs::create_dir_all(&dir).unwrap();
    let m = json!({ "id": "test.ext", "version": "0.1.0", "apiVersion": "2", "name": "Ext", "icon": "box", "main": "main.js",
        "requires": { "network": { "hosts": [format!("127.0.0.1:{port}")], "sessionStorage": "memory" } },
        "contributes": {
            "kinds": [{ "id": "k", "label": "k", "icon": "box", "tree": "resources", "page": "p", "newName": "k" }],
            "pages": [{ "id": "p" }],
            "actions": [{ "id": "call", "label": "a", "output": "text" }, { "id": "login", "label": "l", "output": "text" }]
        } });
    std::fs::write(dir.join("manifest.json"), serde_json::to_vec_pretty(&m).unwrap()).unwrap();
    std::fs::write(dir.join("main.js"), MAIN).unwrap();
}

/* ------------------------------------------------------------------ helpers */

const WINDOW: &str = "w1";
const BROWSER: &str = "203.0.113.9";

/// A request from the window, stamped by the main process with the browser's address.
async fn from_window(c: &Client, method: &str, params: Value) -> Result<Value, onedesk_protocol::ProtocolError> {
    static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1_000_000);
    let id = N.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    let req = Request { id, method: method.into(), params, client: Some(WINDOW.into()), actor: None, address: Some(BROWSER.into()) };
    let r = c.raw(serde_json::to_string(&req).unwrap(), id).await;
    match r.error {
        Some(e) => Err(e),
        None => Ok(r.result.unwrap_or(Value::Null)),
    }
}

async fn start(c: &Client, action: &str, input: Value) -> String {
    let id = from_window(c, "run.start", json!({ "action": format!("test.ext:{action}"), "target": "core:none", "tabId": "t", "input": input })).await.unwrap();
    id.as_str().unwrap().to_string()
}

async fn finish(c: &Client, id: &str) -> Value {
    for _ in 0..1500 {
        let r = c.ok("run.get", json!({ "id": id })).await;
        if r["status"] != "running" {
            assert_eq!(r["status"], "success", "{r}");
            return serde_json::from_str(r["output"]["text"].as_str().unwrap()).unwrap();
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("run did not end");
}

async fn call(c: &Client, method: &str, args: Value) -> Value {
    let id = start(c, "call", json!({ "method": method, "args": args })).await;
    finish(c, &id).await
}

/// The question a run put to the window.
async fn asked(c: &Client) -> Value {
    c.event(|e| e.topic == "run.ask").await.payload.unwrap()
}

fn files_containing(root: &Path, needles: &[&str]) -> Vec<String> {
    let mut hits = Vec::new();
    for e in walk(root) {
        let Ok(bytes) = std::fs::read(&e) else { continue };
        let text = String::from_utf8_lossy(&bytes);
        for n in needles {
            if text.contains(n) {
                hits.push(format!("{} has {n}", e.display()));
            }
        }
    }
    hits
}

fn walk(dir: &Path) -> Vec<std::path::PathBuf> {
    let mut out = Vec::new();
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let p = e.path();
        if p.is_dir() {
            out.extend(walk(&p));
        } else {
            out.push(p);
        }
    }
    out
}

/* ------------------------------------------------------------------ the test */

#[cfg(feature = "network")]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_plugin_works_with_an_external_system_without_holding_its_secrets() {
    let (port, fake) = fake_system().await;
    let base = format!("http://127.0.0.1:{port}");
    let tmp = tempfile::tempdir().unwrap();
    let plugins = tmp.path().join("plugins");
    package(&plugins, port);
    let mut cfg = test_config();
    cfg.action_timeout = Duration::from_secs(20);
    cfg.policy.oauth_callback = Some("https://desk.example/oauth/callback".into());
    let env = open_with(tmp, &plugins, cfg);
    let c = Client::in_proc(env.kernel.clone());
    c.ok("hello", json!({ "protocol": PROTOCOL_VERSION })).await;

    // 1. Sign in with a form: the person types the password once; it goes out, never to the plugin.
    let run = start(&c, "login", json!({ "base": base })).await;
    let ask = asked(&c).await;
    assert_eq!(ask["run"], run.as_str());
    assert_eq!(ask["fields"][1]["secret"], true);
    from_window(&c, "run.answer", json!({ "ask": ask["id"], "values": { "user": "ann", "password": PASSWORD } })).await.unwrap();
    let out = finish(&c, &run).await;
    assert_eq!(out["asked"]["values"], json!({ "user": "ann" }), "the password does not come back");
    assert_eq!(out["answer"]["status"], 200, "{out}");
    assert_eq!(out["answer"]["session"], json!({ "name": "jb", "captured": true }));
    let text = out.to_string();
    assert!(!text.contains(TOKEN) && !text.contains(REFRESH) && !text.contains("pa\\\"ss"), "the plugin sees neither: {text}");
    assert!(out["answer"]["body"].as_str().unwrap().contains("***"));
    let login: Value = serde_json::from_str(&fake.seen("/login")[0].body).unwrap();
    assert_eq!(login["password"], PASSWORD, "sent as typed (JSON-escaped in the body)");
    // A password belongs to its run: another run cannot use it.
    let r = call(&c, "network.request", json!([{ "method": "POST", "url": format!("{base}/login"), "body": "{{once:password}}" }])).await;
    assert_eq!(r["params"]["reason"], "noOnceValue", "{r}");

    // 2. The session in a request; the real address of the browser comes along when asked for.
    assert_eq!(call(&c, "network.hasSession", json!(["jb"])).await["ok"], true);
    assert_eq!(call(&c, "network.hasSession", json!(["jb.refresh"])).await["ok"], true, "the extra value of the same answer");
    let r = call(&c, "network.request", json!([{ "url": format!("{base}/me"), "headers": { "authorization": "Bearer {{session:jb}}" }, "realAddress": true }])).await;
    assert_eq!(r["ok"]["status"], 200, "{r}");
    assert!(!r.to_string().contains(TOKEN), "the echoed token is scrubbed: {r}");
    assert_eq!(fake.seen("/me").last().unwrap().headers.get("x-forwarded-for").map(String::as_str), Some(BROWSER));
    let r = call(&c, "network.request", json!([{ "url": format!("{base}/me"), "headers": { "authorization": "Bearer {{session:jb}}" } }])).await;
    assert!(!fake.seen("/me").last().unwrap().headers.contains_key("x-forwarded-for"), "only when asked: {r}");
    let r = call(&c, "network.request", json!([{ "url": format!("{base}/me"), "headers": { "x-forwarded-for": "1.2.3.4" } }])).await;
    assert_eq!((r["error"].as_str(), r["params"]["reason"].as_str()), (Some("invalid"), Some("forbiddenHeader")), "a plugin cannot write it: {r}");
    let r = call(&c, "network.request", json!([{ "url": format!("{base}/me"), "headers": { "authorization": "Bearer {{session:other}}" } }])).await;
    assert_eq!((r["error"].as_str(), r["params"]["reason"].as_str(), r["params"]["session"].as_str()), (Some("denied"), Some("noSession"), Some("other")), "{r}");

    // 3. A second verification: asked, verified, the new token kept, the request sent again with the same key.
    let step = json!([{ "method": "POST", "url": format!("{base}/approve"), "headers": { "authorization": "Bearer {{session:jb}}" }, "idempotent": true,
        "stepUp": {
            "when": { "status": 403, "json": "/error/code", "equals": "MFA_REQUIRED" },
            "ask": { "title": "Verification code", "fields": [{ "name": "code", "label": "Code", "secret": true, "kind": "code" }] },
            "request": { "method": "POST", "url": format!("{base}/mfa"), "headers": { "authorization": "Bearer {{session:jb}}" }, "body": "{\"code\":\"{{once:code}}\"}" },
            "captureSession": { "name": "jb", "from": "json:/accessToken" } } }]);
    let run = start(&c, "call", json!({ "method": "network.request", "args": step })).await;
    let ask = asked(&c).await;
    assert_eq!(ask["fields"][0]["kind"], "code");
    // Only the window that was asked may answer.
    let other = c.call_as(Some("w2"), "run.answer", json!({ "ask": ask["id"], "values": { "code": "1" } })).await.unwrap_err();
    assert_eq!(other.params.get("reason").map(String::as_str), Some("notYourAsk"));
    from_window(&c, "run.answer", json!({ "ask": ask["id"], "values": { "code": CODE } })).await.unwrap();
    let r = finish(&c, &run).await;
    assert_eq!((r["ok"]["status"].as_u64(), r["ok"]["steppedUp"].as_bool()), (Some(200), Some(true)), "{r}");
    let tries = fake.seen("/approve");
    assert_eq!(tries.len(), 2);
    let key = tries[0].headers.get("idempotency-key").cloned().unwrap();
    assert_eq!(tries[1].headers.get("idempotency-key"), Some(&key), "the same operation, the same key");
    assert_eq!(tries[1].headers.get("authorization").map(String::as_str), Some(format!("Bearer {STEPPED}").as_str()));

    // 4. Retry-After: a GET waits and tries again; a POST only with an idempotency key.
    let r = call(&c, "network.request", json!([{ "url": format!("{base}/busy") }])).await;
    assert_eq!(r["ok"]["status"], 200, "two waits of a second: {r}");
    let r = call(&c, "network.request", json!([{ "method": "POST", "url": format!("{base}/busy-post"), "body": "{}" }])).await;
    assert_eq!(r["ok"]["status"], 503, "a POST without a key is not sent again: {r}");
    let r = call(&c, "network.request", json!([{ "method": "POST", "url": format!("{base}/busy-post"), "body": "{}", "idempotent": true }])).await;
    assert_eq!(r["ok"]["status"], 200, "{r}");
    let posts = fake.seen("/busy-post");
    assert_eq!(posts.len(), 3);
    assert!(posts[1].headers.contains_key("idempotency-key") && posts[1].headers.get("idempotency-key") == posts[2].headers.get("idempotency-key"));

    // 5. Signing in through the external system's own page: state and PKCE, the code exchanged here.
    let run = start(&c, "call", json!({ "method": "network.oauth", "args": [{ "authorizeUrl": format!("{base}/authorize"), "tokenUrl": format!("{base}/oauth/token"),
        "clientId": "onedesk", "scope": "read", "redirectKey": "c1", "captureSession": { "name": "oa", "from": "json:/access_token", "expiresIn": "json:/expires_in" } }] })).await;
    let ask = asked(&c).await;
    let url = reqwest_url(ask["url"].as_str().unwrap());
    assert_eq!(url.get("redirect_uri").map(String::as_str), Some("https://desk.example/oauth/callback/c1"));
    assert_eq!(url.get("code_challenge_method").map(String::as_str), Some("S256"));
    let wrong = c.call("oauth.callback", json!({ "state": "0".repeat(32), "code": "C0DE" })).await.unwrap_err();
    assert_eq!(wrong.params.get("what").map(String::as_str), Some("oauthState"));
    c.ok("oauth.callback", json!({ "state": url["state"], "code": "C0DE" })).await;
    let r = finish(&c, &run).await;
    assert_eq!(r["ok"], json!({ "ok": true, "status": 200 }), "{r}");
    let form = &fake.seen("/oauth/token")[0].body;
    let verifier = form.split('&').find_map(|kv| kv.strip_prefix("code_verifier=")).unwrap();
    assert_eq!(s256(verifier), url["code_challenge"], "PKCE: the verifier matches the challenge");
    assert_eq!(call(&c, "network.hasSession", json!(["oa"])).await["ok"], true);

    // 6. The worker stops: sessions in memory are signed out at the other side and forgotten.
    env.kernel.end_sessions().await;
    let out = fake.seen("/logout");
    assert_eq!(out.len(), 1);
    assert_eq!(out[0].headers.get("authorization").map(String::as_str), Some(format!("Bearer {STEPPED}").as_str()), "the session as it was last");
    // D566: the refresh token the sign-in answer gave (kept through the second verification) goes with the sign-out.
    assert_eq!(serde_json::from_str::<Value>(&out[0].body).unwrap()["refreshToken"], REFRESH, "{}", out[0].body);
    assert_eq!(call(&c, "network.hasSession", json!(["jb.refresh"])).await["ok"], false, "ended with its session");
    assert_eq!(call(&c, "network.hasSession", json!(["jb"])).await["ok"], false);

    // 7. Nothing of it anywhere in the data folder (交接 A3.5).
    env.kernel.shutdown();
    let hits = files_containing(&env.path(), &[TOKEN, STEPPED, REFRESH, OAUTH_TOKEN, "pa\"ss-7Q", "pa\\\"ss-7Q", CODE, "C0DE"]);
    assert!(hits.is_empty(), "{hits:?}");
}

fn reqwest_url(u: &str) -> HashMap<String, String> {
    let q = u.split_once('?').map(|x| x.1).unwrap_or("");
    q.split('&').filter_map(|kv| kv.split_once('=')).map(|(k, v)| (k.to_string(), unpercent(v))).collect()
}

fn unpercent(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            out.push(u8::from_str_radix(&s[i + 1..i + 3], 16).unwrap());
            i += 3;
        } else {
            out.push(if b[i] == b'+' { b' ' } else { b[i] });
            i += 1;
        }
    }
    String::from_utf8(out).unwrap()
}

fn s256(verifier: &str) -> String {
    use sha2::Digest;
    let d = sha2::Sha256::digest(verifier.as_bytes());
    onedesk_kernel::secrets::base64(&d).trim_end_matches('=').replace('+', "-").replace('/', "_")
}
