//! Stage 4.5a end to end (design §16 “隔离”, “钥匙”, “登录”): the host program with the real worker and a registry run
//! in the test. Two people, each with a computer (a desktop `Host`) and a browser (keys made here the way the shell
//! makes them in a browser). Each browser asks to log in, the person agrees on their computer, the browser logs in
//! with a signed challenge; both use their workspace over the WebSocket at once and do not see each other; a secret
//! is only in the encrypted key file; revoking a browser on the computer ends its session and keeps it out.

use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use futures_util::{SinkExt, StreamExt};
use onedesk_formats::doc::Doc;
use onedesk_formats::identity::{PairRequest, PAIR};
use onedesk_formats::keyfile::Key32;
use onedesk_formats::keys::{self, Signer};
use onedesk_host::server::{self, config::ServerConfig, Server};
use onedesk_host::{Host, HostConfig};
use serde_json::{json, Value};
use tokio_tungstenite::tungstenite::{client::IntoClientRequest, Message};

fn real_worker() -> PathBuf {
    let exe = std::env::current_exe().unwrap();
    let mut dirs: Vec<PathBuf> = exe.ancestors().map(Path::to_path_buf).collect();
    if let Some(t) = std::env::var_os("CARGO_TARGET_DIR") {
        dirs.push(PathBuf::from(t).join("debug"));
    }
    dirs.iter().map(|d| d.join("onedesk-worker")).find(|p| p.is_file()).expect("onedesk-worker is built (cargo build --workspace)")
}

async fn registry(dir: &Path) -> String {
    let reg = onedesk_registry::Registry::open(dir).unwrap();
    let (tx, rx) = tokio::sync::oneshot::channel();
    tokio::spawn(reg.serve("127.0.0.1:0".parse::<SocketAddr>().unwrap(), Some(tx)));
    format!("http://{}", rx.await.unwrap())
}

async fn computer(tmp: &Path, name: &str, reg: &str) -> Arc<Host> {
    let data = tmp.join(name);
    std::fs::create_dir_all(data.join("plugins")).unwrap();
    Host::start(HostConfig {
        data_dir: data,
        worker_bin: real_worker(),
        builtin_plugins: None,
        secrets: Some(onedesk_kernel::secrets::SecretStoreHandle::memory().0),
        official: Some(onedesk_host::official::NONE.into()),
        registry: Some(reg.to_string()),
    })
    .await
    .unwrap()
}

async fn ok(h: &Host, method: &str, params: Value) -> Value {
    h.request(Some("win"), method, params.clone()).await.unwrap_or_else(|e| panic!("{method} {params}: {e:?}"))
}

/// A browser: its device key (WebCrypto in the real shell), its unlock code, its session cookie.
struct Browser {
    key: ed25519_dalek::SigningKey,
    unlock: Key32,
    cookie: Option<String>,
    base: String,
    http: reqwest::Client,
}

impl Signer for Browser {
    fn public_key(&self) -> String {
        keys::hex(self.key.verifying_key().as_bytes())
    }
    fn name(&self) -> String {
        "Chrome".into()
    }
    fn sign(&self, message: &[u8]) -> Result<String, onedesk_formats::error::FormatError> {
        use ed25519_dalek::Signer as _;
        Ok(keys::hex(&self.key.sign(message).to_bytes()))
    }
}

impl Browser {
    fn new(seed: u8, base: &str) -> Browser {
        Browser { key: ed25519_dalek::SigningKey::from_bytes(&[seed; 32]), unlock: Key32::random(), cookie: None, base: base.to_string(), http: reqwest::Client::new() }
    }

    fn device(&self) -> String {
        keys::fingerprint(&self.public_key()).unwrap()
    }

    async fn post(&self, path: &str, body: Value) -> (u16, Value, Option<String>) {
        let mut rb = self.http.post(format!("{}{path}", self.base)).json(&body);
        if let Some(c) = &self.cookie {
            rb = rb.header("cookie", c.clone());
        }
        let r = rb.send().await.unwrap();
        let status = r.status().as_u16();
        let cookie = r.headers().get("set-cookie").and_then(|v| v.to_str().ok()).and_then(|c| c.split(';').next()).map(str::to_string);
        (status, r.json().await.unwrap_or(Value::Null), cookie)
    }

    async fn get(&self, path: &str) -> (u16, Vec<u8>) {
        let mut rb = self.http.get(format!("{}{path}", self.base));
        if let Some(c) = &self.cookie {
            rb = rb.header("cookie", c.clone());
        }
        let r = rb.send().await.unwrap();
        (r.status().as_u16(), r.bytes().await.unwrap().to_vec())
    }

    /// First time: the login request goes to the registry; the computer agrees with the check code. Like the real
    /// browser, it says it opens nothing (D920).
    async fn ask_to_log_in(&self, number: &str, computer: &Host) {
        let req = PairRequest { number: number.into(), name: "Chrome".into(), sign_key: self.public_key(), box_key: "07".repeat(32), at: server::now_ms(), box_keys: vec![], receives: Some(false) };
        let doc = Doc::make(&req, PAIR, self).unwrap();
        let (status, v, _) = self.post("/api/login/pair", json!({ "request": doc })).await;
        assert_eq!(status, 200, "{v}");
        let check = v["check"].as_str().unwrap().to_string();
        assert_eq!(self.post("/api/login/admitted", json!({ "number": number, "device": self.device() })).await.1["admitted"], false);
        let list = ok(computer, "app.loginRequests", json!({})).await;
        let mine = list.as_array().unwrap().iter().find(|r| r["check"] == json!(check)).expect("the computer sees the request");
        ok(computer, "app.loginApprove", json!({ "device": mine["device"], "check": check })).await;
        assert_eq!(self.post("/api/login/admitted", json!({ "number": number, "device": self.device() })).await.1["admitted"], true);
    }

    /// Every time: a challenge signed by the device key, and the unlock code.
    async fn log_in(&mut self, number: &str) -> (u16, Value) {
        let (s, v, _) = self.post("/api/login/challenge", json!({ "number": number, "device": self.device() })).await;
        assert_eq!(s, 200, "{v}");
        let challenge = v["challenge"].as_str().unwrap().to_string();
        let origin = v["origin"].as_str().unwrap().to_string();
        let signature = self.sign(server::login::login_message(&origin, &challenge).as_bytes()).unwrap();
        let (s, v, cookie) = self.post("/api/login/answer", json!({ "challenge": challenge, "signature": signature, "unlock": self.unlock.to_hex() })).await;
        if s == 200 {
            self.cookie = cookie;
        }
        (s, v)
    }

    async fn ws(&self) -> Ws {
        let mut req = format!("{}/ws?client=tab-1", self.base.replace("http://", "ws://")).into_client_request().unwrap();
        req.headers_mut().insert("origin", self.base.parse().unwrap());
        req.headers_mut().insert("cookie", self.cookie.clone().unwrap().parse().unwrap());
        let (ws, _) = tokio_tungstenite::connect_async(req).await.expect("ws connects");
        Ws { ws, next: 1 }
    }
}

struct Ws {
    ws: tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>,
    next: u64,
}

impl Ws {
    async fn call(&mut self, method: &str, params: Value) -> Result<Value, Value> {
        let id = self.next;
        self.next += 1;
        self.ws.send(Message::text(json!({ "id": id, "method": method, "params": params }).to_string())).await.map_err(|_| Value::Null)?;
        loop {
            let msg = tokio::time::timeout(std::time::Duration::from_secs(20), self.ws.next()).await.map_err(|_| json!("timeout"))?;
            let Some(Ok(Message::Text(t))) = msg else { return Err(json!("closed")) };
            let v: Value = serde_json::from_str(&t).unwrap();
            if v["id"] == json!(id) {
                return if v["error"].is_null() { Ok(v["result"].clone()) } else { Err(v["error"].clone()) };
            }
        }
    }

    async fn group_names(&mut self) -> Vec<String> {
        let top = self.call("tree.children", json!({ "tree": "resources" })).await.unwrap();
        let nodes = top["nodes"].as_array().or_else(|| top["items"].as_array()).or_else(|| top.as_array()).cloned().unwrap_or_default();
        assert!(!nodes.is_empty() || top.is_object(), "{top}");
        nodes.iter().filter_map(|n| n["label"].as_str().map(str::to_string)).collect()
    }
}

/// Every file under `dir`, read whole.
fn files_under(dir: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    let mut out = Vec::new();
    for e in std::fs::read_dir(dir).unwrap().flatten() {
        let p = e.path();
        if p.is_dir() {
            out.extend(files_under(&p));
        } else if let Ok(b) = std::fs::read(&p) {
            out.push((p, b));
        }
    }
    out
}

#[tokio::test(flavor = "multi_thread")]
async fn two_people_use_one_host_without_seeing_each_other_and_a_revoked_browser_stays_out() {
    std::env::set_var("ONEDESK_SECRET_STORE", "memory");
    let tmp = tempfile::tempdir().unwrap();
    let reg = registry(&tmp.path().join("registry")).await;
    // The workers started by the host, once shut in, probe the folder that holds every person's (Linux only, below).
    let data = tmp.path().join("host");
    if cfg!(target_os = "linux") {
        std::env::set_var("ONEDESK_TEST_HOOKS", "1");
        std::env::set_var("ONEDESK_TEST_CONFINE_PROBE", data.join("people").display().to_string());
    }
    let ann_mac = computer(tmp.path(), "ann-mac", &reg).await;
    let bob_mac = computer(tmp.path(), "bob-mac", &reg).await;
    let ann = ok(&ann_mac, "app.identityCreate", json!({ "name": "Ann", "deviceName": "Ann's Mac" })).await["person"]["number"].as_str().unwrap().to_string();
    let bob = ok(&bob_mac, "app.identityCreate", json!({ "name": "Bob", "deviceName": "Bob's Mac" })).await["person"]["number"].as_str().unwrap().to_string();

    // The host: on this machine, no Landlock on macOS (the Linux run checks it), Ann and Bob let in.
    std::fs::create_dir_all(&data).unwrap();
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", l.local_addr().unwrap());
    let cfg = ServerConfig { origin: base.clone(), listen: l.local_addr().unwrap().to_string(), registry: reg.clone(), worker: real_worker().display().to_string(), plugins: tmp.path().join("no-plugins").display().to_string(), isolation: if cfg!(target_os = "linux") { "landlock".into() } else { "none".into() }, ..ServerConfig::default() };
    std::fs::create_dir_all(tmp.path().join("no-plugins")).unwrap();
    cfg.check().unwrap();
    let srv = Server::new(&data, cfg);
    tokio::spawn(server::accept_tcp(srv.clone(), l, None));
    let admin = |a: &[&str]| server::admin::command(&data, &a.iter().map(|s| s.to_string()).collect::<Vec<_>>()).unwrap();
    admin(&["add", &ann, "Ann"]);

    // Health, and the login page's facts; nobody's data.
    let mut a = Browser::new(11, &base);
    assert_eq!(a.get("/healthz").await, (200, br#"{"ok":true}"#.to_vec()));
    // Stage 4.5b: the way back from an external sign-in page needs a run's state; nobody waits for this one.
    assert_eq!(a.get("/oauth/callback/c1?state=nothex&code=x").await.0, 400);
    assert_eq!(a.get(&format!("/oauth/callback/c1?state={}&code=x", "ab".repeat(16))).await.0, 404);
    // Bob is not let in yet: his browser cannot even ask.
    let mut b = Browser::new(22, &base);
    let req = PairRequest { number: bob.clone(), name: "Chrome".into(), sign_key: b.public_key(), box_key: "07".repeat(32), at: server::now_ms(), box_keys: vec![], receives: Some(false) };
    let (s, v, _) = b.post("/api/login/pair", json!({ "request": Doc::make(&req, PAIR, &b).unwrap() })).await;
    assert_eq!((s, v["error"].as_str()), (403, Some("notAdmitted")));
    admin(&["add", &bob, "Bob"]);

    // A browser that is not on the card cannot log in.
    assert_eq!(a.log_in(&ann).await.1["error"], "deviceNotOnCard");
    a.ask_to_log_in(&ann, &ann_mac).await;
    b.ask_to_log_in(&bob, &bob_mac).await;
    let (s, v) = a.log_in(&ann).await;
    assert_eq!(s, 200, "{v}");
    let (s, v) = b.log_in(&bob).await;
    assert_eq!(s, 200, "{v}");
    // Somebody else's browser key cannot answer Ann's challenge.
    let mut thief = Browser::new(33, &base);
    assert_eq!(thief.log_in(&ann).await.1["error"], "deviceNotOnCard");

    // Both at once, each in their own workspace.
    let (mut wa, mut wb) = (a.ws().await, b.ws().await);
    // On Linux every worker is shut into its person's folder (Landlock): Ann's worker, probing Bob's folder the way
    // code that broke out of the plugin sandbox would, cannot even list the people folder; it still works in its own.
    if cfg!(target_os = "linux") {
        let probe = server::people::person_dir(&data, &ann).join(".tmp/confine-probe.txt");
        assert_eq!(std::fs::read_to_string(&probe).unwrap(), "denied", "Landlock keeps Ann's worker out of the other people's folders");
    }
    wa.call("tree.createGroup", json!({ "tree": "resources", "name": "Ann-only-folder" })).await.unwrap();
    wb.call("tree.createGroup", json!({ "tree": "resources", "name": "Bob-only-folder" })).await.unwrap();
    let (na, nb) = (wa.group_names().await, wb.group_names().await);
    assert!(na.contains(&"Ann-only-folder".to_string()) && !na.contains(&"Bob-only-folder".to_string()), "{na:?}");
    assert!(nb.contains(&"Bob-only-folder".to_string()) && !nb.contains(&"Ann-only-folder".to_string()), "{nb:?}");
    // A secret: in Ann's key file only, encrypted.
    wa.call("secrets.set", json!({ "name": "api-token", "value": "ann-plain-secret-value" })).await.unwrap();
    let names = wa.call("secrets.list", json!({})).await.unwrap();
    assert!(names.to_string().contains("api-token"), "{names}");
    assert!(!wb.call("secrets.list", json!({})).await.unwrap().to_string().contains("api-token"));
    for (p, bytes) in files_under(&data) {
        assert!(!String::from_utf8_lossy(&bytes).contains("ann-plain-secret-value"), "{}", p.display());
        assert!(!String::from_utf8_lossy(&bytes).contains(&a.unlock.to_hex()), "the unlock code is never stored: {}", p.display());
    }
    // Uploads land in one's own files folder; another session cannot fetch them.
    let up = a.http.post(format!("{base}/api/files/upload?name=notes/a.txt")).header("cookie", a.cookie.clone().unwrap()).body("hello ann").send().await.unwrap();
    assert_eq!(up.status().as_u16(), 200);
    assert_eq!(a.get("/api/files/download?path=notes/a.txt").await, (200, b"hello ann".to_vec()));
    assert_eq!(b.get("/api/files/download?path=notes/a.txt").await.0, 404);
    assert_eq!(a.get("/api/files/download?path=../../ABCD/x").await.0, 400);
    let (s, _) = Browser::new(44, &base).get("/api/files/download?path=notes/a.txt").await;
    assert_eq!(s, 401, "no session");
    // Another site's page cannot open the WebSocket with Ann's cookie.
    let mut req = format!("{}/ws", base.replace("http://", "ws://")).into_client_request().unwrap();
    req.headers_mut().insert("origin", "https://evil.example".parse().unwrap());
    req.headers_mut().insert("cookie", a.cookie.clone().unwrap().parse().unwrap());
    assert!(tokio_tungstenite::connect_async(req).await.is_err());

    // Logging out stops Ann's workers; logging in again opens the same key file (the secret is still there).
    assert_eq!(a.post("/api/logout", json!({})).await.0, 200);
    assert!(wa.call("tree.children", json!({ "tree": "resources" })).await.is_err(), "the WebSocket closed");
    assert_eq!(srv.online().len(), 1);
    let (s, v) = a.log_in(&ann).await;
    assert_eq!(s, 200, "{v}");
    let mut wa = a.ws().await;
    assert!(wa.call("secrets.list", json!({})).await.unwrap().to_string().contains("api-token"));
    assert!(wa.group_names().await.contains(&"Ann-only-folder".to_string()));

    // The host as one of Ann's devices (4.5 §8.4): her computer approves it like a new computer. It gets the X-Wing
    // receiving key like any computer (8-0 §7.2 item 5) and counts as a recipient; her browser opens nothing (D920).
    let start = wa.call("app.loginStart", json!({ "number": ann, "deviceName": "Host: test" })).await.unwrap();
    let check = start["check"].as_str().unwrap().to_string();
    let list = ok(&ann_mac, "app.loginRequests", json!({})).await;
    let host_dev = list.as_array().unwrap().iter().find(|r| r["check"] == json!(check)).expect("the computer sees the host's request")["device"].as_str().unwrap().to_string();
    ok(&ann_mac, "app.loginApprove", json!({ "device": host_dev, "check": check })).await;
    let card = ok(&ann_mac, "app.identityCard", json!({})).await;
    let person = onedesk_formats::card2::Person::open(&serde_json::from_str(card["card"].as_str().unwrap()).unwrap()).unwrap();
    let cert_of = |d: &str| person.devices.values().find(|(c, _)| onedesk_formats::identity::same(&c.device, d)).map(|(c, _)| c.clone()).unwrap();
    let host_cert = cert_of(&host_dev);
    assert!(host_cert.receives(), "the host device opens and signs for the web version");
    assert!(host_cert.box_keys().unwrap().iter().any(|k| onedesk_formats::envelope::suite_of_key(k) == Some(onedesk_formats::envelope::XWING)), "the host device has the X-Wing lock");
    assert!(!cert_of(&a.device()).receives(), "the browser opens nothing");
    let picked: Vec<String> = onedesk_kernel::locks::devices_of(&person, &Default::default()).into_iter().map(|d| d.device).collect();
    assert!(picked.iter().any(|d| onedesk_formats::identity::same(d, &host_dev)) && !picked.iter().any(|d| onedesk_formats::identity::same(d, &a.device())), "{picked:?}");

    // A second browser of Ann's, while she is logged in: it gets its own wrap of the same key file.
    let mut a2 = Browser::new(12, &base);
    a2.ask_to_log_in(&ann, &ann_mac).await;
    assert_eq!(a2.log_in(&ann).await.0, 200);
    let wraps = server::people::read_wraps(&server::people::person_dir(&data, &ann)).unwrap();
    assert_eq!(wraps.wraps.iter().filter(|w| w.kind == "browser").count(), 2);

    // Ann revokes the second browser on her computer: within a minute its session ends and it stays out.
    let device_a2 = a2.device();
    ok(&ann_mac, "app.deviceRevoke", json!({ "device": device_a2, "reason": "lost" })).await;
    // (The host looks at cards every minute; the test makes it look now.)
    srv.tick(true).await;
    assert_eq!(a2.get("/api/session").await.0, 401, "its session ended");
    assert_eq!(a2.log_in(&ann).await.1["error"], "deviceNotOnCard");
    let wraps = server::people::read_wraps(&server::people::person_dir(&data, &ann)).unwrap();
    assert!(wraps.get(&onedesk_formats::identity::compact(&device_a2)).is_none(), "its wrap of the key file is gone");
    // Ann's first browser is not affected.
    assert_eq!(a.get("/api/session").await.0, 200);

    // Removed from the door list: Bob cannot log in any more.
    admin(&["remove", &bob]);
    assert_eq!(b.log_in(&bob).await.1["error"], "notAdmitted");
    let audit = std::fs::read_to_string(data.join("audit.jsonl")).unwrap();
    for op in ["\"login\"", "\"logout\"", "\"revokedBrowser\"", "\"refused\""] {
        assert!(audit.contains(op), "{op} in the audit");
    }
    assert!(!audit.contains("ann-plain-secret-value"));
    let _ = (&mut wb, &mut b);
    srv.shutdown().await;
    ann_mac.shutdown().await;
    bob_mac.shutdown().await;
}
