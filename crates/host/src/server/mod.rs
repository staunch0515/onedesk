//! `onedesk-server`, the web version's host (stage 4.5 §7, §8; 网-3 to 网-11): one program on a Linux machine that
//! serves the shell, logs people in with their OneDesk identity, and runs one `Host` per logged-in person in that
//! person's own folder. Each person's workers run with the host's policy (no programs, only their files folder,
//! shut into their folder by Landlock) and with their key file opened by the browser's unlock code.
//!
//! One listening socket (网-5): `/` the shell, `/api/login/*` logging in, `/api/session*` the session, `/ws` the
//! shell's WebSocket, `/api/files/*` uploads and downloads, `/healthz`. Nothing here knows any plugin.

pub mod admin;
pub mod config;
pub mod host;
pub mod http;
pub mod login;
pub mod people;

use std::collections::HashMap;
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use onedesk_formats::identity::compact;
use onedesk_formats::keyfile::{self, Key32};
use serde_json::{json, Value};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::sync::watch;

use config::{canonical_number, Access, ServerConfig};
use http::{Request, Response};
use login::{CardCache, Registry};
use people::{person_dir, PersonHost};

pub const SESSION_COOKIE: &str = "od_session";
/// Largest JSON body of the API.
const MAX_JSON: usize = 256 * 1024;
/// Login attempts per address and minute.
const LOGIN_PER_MINUTE: u32 = 30;

/// Writes a file only its owner may read (0600), whatever the umask (linux-trial).
pub fn write_private(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let tmp = path.with_extension("tmp-write");
    {
        let mut f = std::fs::OpenOptions::new().create(true).truncate(true).write(true).mode(0o600).open(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
    }
    std::fs::rename(&tmp, path)
}

pub fn now_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

fn random_hex() -> String {
    Key32::random().to_hex()
}

/// One logged-in browser.
struct Session {
    number: String,
    device: String,
    ip: String,
    created: i64,
    last: Instant,
    /// Turned true to close the session's WebSockets.
    stop: watch::Sender<bool>,
}

struct Challenge {
    number: String,
    device: String,
    at: Instant,
}

pub struct Server {
    pub data: PathBuf,
    pub cfg: ServerConfig,
    registry: Registry,
    web_dir: Option<PathBuf>,
    people: Mutex<HashMap<String, Arc<PersonHost>>>,
    /// One person's start, stop and key file changes at a time.
    person_lock: tokio::sync::Mutex<()>,
    sessions: Mutex<HashMap<String, Session>>,
    challenges: Mutex<HashMap<String, Challenge>>,
    cards: tokio::sync::Mutex<HashMap<String, CardCache>>,
    /// Open WebSockets per person (a person with one is never idle).
    live: Mutex<HashMap<String, usize>>,
    attempts: Mutex<HashMap<String, (Instant, u32)>>,
}

/// The address of the browser: the connection's, or the last hop the trusted proxy added (§8.1, 网-22).
pub fn real_address(cfg: &ServerConfig, peer: Option<IpAddr>, forwarded: Option<&str>) -> String {
    let from_proxy = match peer {
        Some(ip) => cfg.trusts(&ip),
        // A Unix socket: only the proxy can reach it.
        None => true,
    };
    if from_proxy {
        if let Some(last) = forwarded.and_then(|f| f.rsplit(',').next()).map(str::trim).filter(|s| s.parse::<IpAddr>().is_ok()) {
            return last.to_string();
        }
    }
    peer.map(|p| p.to_string()).unwrap_or_default()
}

impl Server {
    pub fn new(data: &Path, cfg: ServerConfig) -> Arc<Server> {
        let program_dir = std::env::current_exe().ok().and_then(|p| p.parent().map(Path::to_path_buf));
        let web_dir = if cfg.web.is_empty() { program_dir.map(|d| d.join("web")).filter(|d| d.is_dir()) } else { Some(PathBuf::from(&cfg.web)) };
        Arc::new(Server {
            data: data.to_path_buf(),
            registry: Registry::new(&cfg.registry),
            cfg,
            web_dir,
            people: Mutex::new(HashMap::new()),
            person_lock: tokio::sync::Mutex::new(()),
            sessions: Mutex::new(HashMap::new()),
            challenges: Mutex::new(HashMap::new()),
            cards: tokio::sync::Mutex::new(HashMap::new()),
            live: Mutex::new(HashMap::new()),
            attempts: Mutex::new(HashMap::new()),
        })
    }

    pub fn audit(&self, op: &str, target: &str, detail: Value) {
        admin::audit(&self.data, "host", op, target, detail);
    }

    /// The people with running workers.
    pub fn online(&self) -> Vec<Value> {
        let sessions = self.sessions.lock().unwrap();
        let mut out: Vec<Value> = self
            .people
            .lock()
            .unwrap()
            .values()
            .map(|p| {
                let browsers: Vec<Value> = sessions.values().filter(|s| s.number == p.number).map(|s| json!({ "device": s.device, "ip": s.ip, "since": s.created, "idleSeconds": s.last.elapsed().as_secs() })).collect();
                json!({ "number": p.number, "browsers": browsers, "idleSeconds": p.last_used.lock().unwrap().elapsed().as_secs(), "workspaces": p.host.running_workspaces() })
            })
            .collect();
        out.sort_by(|a, b| a["number"].as_str().cmp(&b["number"].as_str()));
        out
    }

    fn too_many(&self, ip: &str) -> bool {
        let mut a = self.attempts.lock().unwrap();
        a.retain(|_, (t, _)| t.elapsed() < Duration::from_secs(60));
        let e = a.entry(ip.to_string()).or_insert((Instant::now(), 0));
        e.1 += 1;
        e.1 > LOGIN_PER_MINUTE
    }

    async fn card(&self, number: &str, ttl: Duration) -> Result<onedesk_formats::card2::Person, String> {
        let mut cards = self.cards.lock().await;
        let cache = cards.entry(number.to_string()).or_insert(CardCache { fetched: None, card: None });
        login::latest_card(&self.registry, &person_dir(&self.data, number), cache, number, ttl).await
    }

    fn session_of(&self, req: &Request) -> Option<(String, String, String)> {
        let id = req.cookie(SESSION_COOKIE)?;
        let mut s = self.sessions.lock().unwrap();
        let sess = s.get_mut(&id)?;
        sess.last = Instant::now();
        Some((id, sess.number.clone(), sess.device.clone()))
    }

    fn person(&self, number: &str) -> Option<Arc<PersonHost>> {
        self.people.lock().unwrap().get(number).cloned()
    }

    /// Ends a session: its WebSockets close. The person's workers stop when it was their last one (登出, §8.2 step 5).
    pub async fn end_session(&self, id: &str) {
        let s = self.sessions.lock().unwrap().remove(id);
        if let Some(s) = s {
            s.stop.send_replace(true);
            let others = self.sessions.lock().unwrap().values().any(|o| o.number == s.number);
            if !others {
                self.stop_person(&s.number, "logout").await;
            }
        }
    }

    /// Stops a person's workers and forgets their vault key; their sessions end.
    pub async fn stop_person(&self, number: &str, why: &str) -> bool {
        let _one = self.person_lock.lock().await;
        let ids: Vec<String> = self.sessions.lock().unwrap().iter().filter(|(_, s)| s.number == number).map(|(id, _)| id.clone()).collect();
        for id in ids {
            if let Some(s) = self.sessions.lock().unwrap().remove(&id) {
                s.stop.send_replace(true);
            }
        }
        let p = self.people.lock().unwrap().remove(number);
        match p {
            Some(p) => {
                p.host.shutdown().await;
                self.audit("stop", number, json!({ "why": why }));
                true
            }
            None => false,
        }
    }

    /// Every half minute: idle people stop (网-4); every minute: sessions of revoked browsers end (§8.2 step 5).
    pub async fn tick(self: &Arc<Self>, check_cards: bool) {
        let idle = Duration::from_secs(self.cfg.idle_minutes.max(1) * 60);
        let idle_people: Vec<String> = {
            let live = self.live.lock().unwrap();
            self.people.lock().unwrap().values().filter(|p| live.get(&p.number).copied().unwrap_or(0) == 0 && p.last_used.lock().unwrap().elapsed() > idle).map(|p| p.number.clone()).collect()
        };
        for n in idle_people {
            self.stop_person(&n, "idle").await;
        }
        if !check_cards {
            return;
        }
        let sessions: Vec<(String, String, String)> = self.sessions.lock().unwrap().iter().map(|(id, s)| (id.clone(), s.number.clone(), s.device.clone())).collect();
        // Each logged-in person's card once a minute, fresh (a revocation reaches the host within a minute).
        let numbers: std::collections::BTreeSet<&String> = sessions.iter().map(|(_, n, _)| n).collect();
        for n in numbers {
            let _ = self.card(n, Duration::ZERO).await;
        }
        for (id, number, device) in sessions {
            let Ok(card) = self.card(&number, login::CARD_TTL).await else { continue };
            if login::active_key(&card, &device, now_ms()).is_none() {
                self.revoked_browser(&number, &device).await;
                self.end_session(&id).await;
            }
        }
    }

    /// A revoked browser's wrap of the key file goes (its unlock code opens nothing any more, §6.2).
    async fn revoked_browser(&self, number: &str, device: &str) {
        let _one = self.person_lock.lock().await;
        let dir = person_dir(&self.data, number);
        if let Ok(mut w) = people::read_wraps(&dir) {
            if w.remove(&compact(device)) {
                let _ = people::write_wraps(&dir, &w);
                self.audit("revokedBrowser", number, json!({ "device": compact(device) }));
            }
        }
    }

    /* ------------------------------------------------------------------ routes */

    /// Answers a request that is not a WebSocket.
    pub async fn handle(self: &Arc<Self>, req: Request, ip: String) -> Response {
        let path = req.path.clone();
        match (req.method.as_str(), path.as_str()) {
            ("GET", "/healthz") => Response::json(200, &json!({ "ok": true })),
            ("GET", "/api/login/info") => Response::json(200, &login::info(&self.cfg)),
            ("POST", "/api/login/challenge") => self.login_challenge(&req, &ip),
            ("POST", "/api/login/answer") => self.login_answer(&req, &ip).await,
            ("POST", "/api/login/pair") => self.login_pair(&req, &ip).await,
            ("POST", "/api/login/admitted") => self.login_admitted(&req).await,
            ("POST", "/api/login/card") => self.login_card(&req, &ip).await,
            ("POST", "/api/login/recovered") => self.login_recovered(&req, &ip).await,
            ("GET", "/api/session") => self.session_info(&req).await,
            ("POST", "/api/logout") => {
                if let Some((id, number, device)) = self.session_of(&req) {
                    self.end_session(&id).await;
                    self.audit("logout", &number, json!({ "device": compact(&device) }));
                }
                Response::json(200, &json!({})).with("set-cookie", self.cookie(""))
            }
            ("POST", "/api/session/passphrase") => self.set_passphrase(&req).await,
            ("GET", "/api/files/download") => self.download(&req),
            ("POST", "/api/files/upload") => self.upload(&req),
            ("GET", p) if p.starts_with("/oauth/callback/") => self.oauth_callback(&req).await,
            ("GET", _) => self.static_file(&path),
            _ => Response::error(404, "notFound"),
        }
    }

    /// Stage 4.5 §10.2 (D562): an external system's sign-in page sends the browser back here with `state` and `code`.
    /// The session cookie is `SameSite=Strict`, so it does not come along on this cross-site visit; the run's `state`
    /// (128 random bits, known only to the one worker waiting for it) finds the worker. The page closes itself (or goes
    /// to the shell when the browser will not let it).
    async fn oauth_callback(&self, req: &Request) -> Response {
        let state = req.query.get("state").cloned().unwrap_or_default();
        if state.len() != 32 || !state.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Response::error(400, "badState");
        }
        let params = json!({ "state": state, "code": req.query.get("code"), "error": req.query.get("error") });
        let people: Vec<Arc<PersonHost>> = self.people.lock().unwrap().values().cloned().collect();
        let mut taken = false;
        for p in people {
            if p.host.request_any(onedesk_protocol::method_s45::OAUTH_CALLBACK, params.clone()).await {
                taken = true;
                break;
            }
        }
        if !taken {
            return Response::error(404, "unknownState");
        }
        let page = "<!doctype html><meta charset=\"utf-8\"><meta http-equiv=\"refresh\" content=\"1;url=/\"><script>window.close()</script>";
        Response::new(200, "text/html; charset=utf-8", page.as_bytes().to_vec()).with("cache-control", "no-store").with("referrer-policy", "no-referrer")
    }

    fn cookie(&self, value: &str) -> String {
        let secure = if self.cfg.secure() { "; Secure" } else { "" };
        let expire = if value.is_empty() { "; Max-Age=0" } else { "" };
        format!("{SESSION_COOKIE}={value}; Path=/; HttpOnly; SameSite=Strict{secure}{expire}")
    }

    fn static_file(&self, path: &str) -> Response {
        let Some(root) = &self.web_dir else { return Response::error(404, "noShell") };
        let rel = if path == "/" { "workbench.html" } else { path.trim_start_matches('/') };
        if rel.split('/').any(|p| p.is_empty() || p == ".." || p.starts_with('.')) {
            return Response::error(404, "notFound");
        }
        let file = root.join(rel);
        match std::fs::read(&file) {
            // Built files have hashed names: they may be kept; pages are always asked for again.
            Ok(bytes) => {
                let cache = if rel.starts_with("assets/") { "public, max-age=31536000, immutable" } else { "no-cache" };
                Response::new(200, http::content_type(rel), bytes).with("cache-control", cache)
            }
            Err(_) => Response::error(404, "notFound"),
        }
    }

    fn login_challenge(&self, req: &Request, ip: &str) -> Response {
        if self.too_many(ip) {
            return Response::error(429, "tooMany");
        }
        let v = req.json().unwrap_or(Value::Null);
        let (Some(number), Some(device)) = (v["number"].as_str().and_then(canonical_number), v["device"].as_str().map(compact)) else {
            return Response::error(400, "badRequest");
        };
        let challenge = random_hex();
        let mut c = self.challenges.lock().unwrap();
        c.retain(|_, ch| ch.at.elapsed() < login::CHALLENGE_TTL);
        c.insert(challenge.clone(), Challenge { number, device, at: Instant::now() });
        Response::json(200, &json!({ "challenge": challenge, "origin": self.cfg.origin() }))
    }

    async fn login_answer(self: &Arc<Self>, req: &Request, ip: &str) -> Response {
        if self.too_many(ip) {
            return Response::error(429, "tooMany");
        }
        let v = req.json().unwrap_or(Value::Null);
        let challenge = v["challenge"].as_str().unwrap_or_default();
        let Some(ch) = self.challenges.lock().unwrap().remove(challenge) else { return Response::error(403, "challengeExpired") };
        if ch.at.elapsed() > login::CHALLENGE_TTL {
            return Response::error(403, "challengeExpired");
        }
        let number = ch.number.clone();
        if !Access::read(&self.data).allows(&number) {
            self.audit("refused", &number, json!({ "why": "notAdmitted", "ip": ip }));
            return Response::error(403, "notAdmitted");
        }
        // A login always looks at the latest card (a browser revoked a moment ago does not come in).
        let card = match self.card(&number, Duration::ZERO).await {
            Ok(c) => c,
            Err(e) if e == "unknownNumber" => return Response::error(404, "unknownNumber"),
            Err(e) => return Response::error(503, &e),
        };
        if let Err(e) = login::check_answer(&card, self.cfg.origin(), &ch.device, challenge, v["signature"].as_str().unwrap_or_default(), now_ms()) {
            self.audit("refused", &number, json!({ "why": e, "device": ch.device, "ip": ip }));
            return Response::error(403, e);
        }
        let Some(unlock) = v["unlock"].as_str().and_then(Key32::from_hex) else { return Response::error(400, "badRequest") };
        let person = match self.open_person(&number, &ch.device, &unlock, v["passphrase"].as_str(), v["reset"] == json!(true)).await {
            Ok(p) => p,
            Err(r) => return r,
        };
        person.touch();
        let id = random_hex();
        self.sessions.lock().unwrap().insert(id.clone(), Session { number: number.clone(), device: ch.device.clone(), ip: ip.to_string(), created: now_ms(), last: Instant::now(), stop: watch::channel(false).0 });
        self.audit("login", &number, json!({ "device": ch.device, "ip": ip }));
        Response::json(200, &json!({ "number": number, "name": card.name, "device": ch.device })).with("set-cookie", self.cookie(&id))
    }

    /// The person's running host, started with the vault their browser opens (§6.2).
    async fn open_person(self: &Arc<Self>, number: &str, device: &str, unlock: &Key32, passphrase: Option<&str>, reset: bool) -> Result<Arc<PersonHost>, Response> {
        let _one = self.person_lock.lock().await;
        let dir = person_dir(&self.data, number);
        people::prepare(&dir).map_err(|_| Response::error(500, "personFolder"))?;
        let mut wraps = people::read_wraps(&dir).map_err(|_| Response::error(500, "keyFile"))?;
        let running = self.person(number);
        let dev = compact(device);
        let vault = if let Some(w) = wraps.get(&dev) {
            keyfile::unwrap_browser(w, unlock).map_err(|_| Response::error(403, "badUnlock"))?
        } else {
            let vault = if let Some(p) = &running {
                p.vault.clone()
            } else if let (Some(pass), Some(w)) = (passphrase, wraps.get(people::PASSPHRASE)) {
                people::open_with_passphrase(w, pass).map_err(|e| Response::error(403, &e))?
            } else if wraps.wraps.is_empty() && !dir.join(keyfile::SECRETS_FILE).exists() {
                Key32::random()
            } else if reset {
                // All ways of opening it are gone (§6.2 “全丢了”): the old file is kept aside, a new one begins.
                let aside = dir.join(format!("{}.lost-{}", keyfile::SECRETS_FILE, now_ms()));
                let _ = std::fs::rename(dir.join(keyfile::SECRETS_FILE), aside);
                wraps.wraps.clear();
                self.audit("keyFileReset", number, json!({ "device": dev }));
                Key32::random()
            } else {
                let has_pass = wraps.get(people::PASSPHRASE).is_some();
                return Err(Response::json(409, &json!({ "error": "needUnlock", "passphrase": has_pass })));
            };
            wraps.put(keyfile::wrap_for_browser(&vault, unlock, &dev, now_ms()));
            people::write_wraps(&dir, &wraps).map_err(|_| Response::error(500, "keyFile"))?;
            vault
        };
        if let Some(p) = running {
            if p.vault != vault {
                return Err(Response::error(403, "badUnlock"));
            }
            return Ok(p);
        }
        let p = people::start(&self.cfg, &self.data, number, vault).await.map_err(|e| {
            eprintln!("onedesk-server: cannot start {number}: {e}");
            Response::error(500, "cannotStart")
        })?;
        self.people.lock().unwrap().insert(number.to_string(), p.clone());
        self.audit("start", number, json!({}));
        Ok(p)
    }

    async fn login_pair(&self, req: &Request, ip: &str) -> Response {
        if self.too_many(ip) {
            return Response::error(429, "tooMany");
        }
        let v = req.json().unwrap_or(Value::Null);
        let Ok(doc) = serde_json::from_value::<onedesk_formats::doc::Doc>(v["request"].clone()) else { return Response::error(400, "badRequest") };
        let Ok(pair) = onedesk_formats::identity::open_pair(&doc) else { return Response::error(400, "badRequest") };
        let Some(number) = canonical_number(&pair.number) else { return Response::error(400, "badRequest") };
        if !Access::read(&self.data).allows(&number) {
            return Response::error(403, "notAdmitted");
        }
        let card = match self.card(&number, Duration::ZERO).await {
            Ok(c) => c,
            Err(e) if e == "unknownNumber" => return Response::error(404, "unknownNumber"),
            Err(e) => return Response::error(503, &e),
        };
        if let Err(e) = self.registry.pair(&number, &v["request"]).await {
            return Response::error(if e == "registryUnreachable" { 503 } else { 400 }, &e);
        }
        self.audit("loginRequest", &number, json!({ "device": compact(&pair.device()), "ip": ip }));
        Response::json(200, &json!({ "number": number, "name": card.name, "check": onedesk_formats::identity::check_code(&pair.device()) }))
    }

    async fn login_admitted(&self, req: &Request) -> Response {
        let v = req.json().unwrap_or(Value::Null);
        let (Some(number), Some(device)) = (v["number"].as_str().and_then(canonical_number), v["device"].as_str()) else { return Response::error(400, "badRequest") };
        match self.card(&number, Duration::ZERO).await {
            Ok(card) => Response::json(200, &json!({ "admitted": login::active_key(&card, device, now_ms()).is_some() })),
            Err(e) => Response::error(503, &e),
        }
    }

    async fn login_card(&self, req: &Request, ip: &str) -> Response {
        if self.too_many(ip) {
            return Response::error(429, "tooMany");
        }
        let v = req.json().unwrap_or(Value::Null);
        let Some(number) = v["number"].as_str().and_then(canonical_number) else { return Response::error(400, "badRequest") };
        if !Access::read(&self.data).allows(&number) {
            return Response::error(403, "notAdmitted");
        }
        match self.card(&number, Duration::ZERO).await {
            Ok(card) => Response::json(200, &json!({ "number": number, "card": String::from_utf8_lossy(&onedesk_formats::card2::to_bytes(&card.card)) })),
            Err(e) if e == "unknownNumber" => Response::error(404, "unknownNumber"),
            Err(e) => Response::error(503, &e),
        }
    }

    /// A card the browser made with the recovery card: checked, kept, and taken to the registry signed by the
    /// browser (its `onedesk-sig` header comes along).
    async fn login_recovered(&self, req: &Request, ip: &str) -> Response {
        if self.too_many(ip) {
            return Response::error(429, "tooMany");
        }
        let v = req.json().unwrap_or(Value::Null);
        let (Some(number), Some(device), Some(text), Some(sig)) = (v["number"].as_str().and_then(canonical_number), v["device"].as_str(), v["card"].as_str(), v["registrySignature"].as_str()) else {
            return Response::error(400, "badRequest");
        };
        if !Access::read(&self.data).allows(&number) {
            return Response::error(403, "notAdmitted");
        }
        let current = self.card(&number, Duration::ZERO).await.ok();
        if let Err(e) = login::check_recovered(current.as_ref(), text, device, now_ms()) {
            return Response::error(403, e);
        }
        if let Err(e) = self.registry.put_card(&number, text, sig).await {
            return Response::error(if e == "registryUnreachable" { 503 } else { 403 }, &e);
        }
        self.cards.lock().await.remove(&number);
        self.audit("recovered", &number, json!({ "device": compact(device), "ip": ip }));
        Response::json(200, &json!({ "admitted": true }))
    }

    async fn session_info(&self, req: &Request) -> Response {
        let Some((_, number, device)) = self.session_of(req) else { return Response::error(401, "noSession") };
        if let Some(p) = self.person(&number) {
            p.touch();
        }
        let dir = person_dir(&self.data, &number);
        let wraps = people::read_wraps(&dir).unwrap_or_default();
        let browsers: Vec<Value> = wraps.wraps.iter().filter(|w| w.kind == "browser").map(|w| json!({ "device": w.id, "since": w.created, "this": w.id == compact(&device) })).collect();
        Response::json(200, &json!({ "number": number, "device": device, "passphrase": wraps.get(people::PASSPHRASE).is_some(), "browsers": browsers, "host": login::info(&self.cfg) }))
    }

    async fn set_passphrase(&self, req: &Request) -> Response {
        let Some((_, number, _)) = self.session_of(req) else { return Response::error(401, "noSession") };
        let Some(p) = self.person(&number) else { return Response::error(401, "noSession") };
        let v = req.json().unwrap_or(Value::Null);
        let _one = self.person_lock.lock().await;
        let dir = person_dir(&self.data, &number);
        let Ok(mut wraps) = people::read_wraps(&dir) else { return Response::error(500, "keyFile") };
        match v["passphrase"].as_str() {
            Some(pass) if pass.chars().count() >= 8 => match people::passphrase_wrap(&p.vault, pass, now_ms()) {
                Ok(w) => wraps.put(w),
                Err(_) => return Response::error(500, "keyFile"),
            },
            Some(_) => return Response::error(400, "passphraseTooShort"),
            None => {
                wraps.remove(people::PASSPHRASE);
            }
        }
        if people::write_wraps(&dir, &wraps).is_err() {
            return Response::error(500, "keyFile");
        }
        self.audit("passphrase", &number, json!({ "set": v["passphrase"].is_string() }));
        Response::json(200, &json!({}))
    }

    /// A path inside the person's files folder (no `..`, no hidden parts, no links on the way).
    fn files_path(&self, number: &str, rel: &str) -> Option<PathBuf> {
        let base = person_dir(&self.data, number).join(people::FILES);
        let rel = rel.trim_start_matches('/');
        if rel.is_empty() || rel.split('/').any(|p| p.is_empty() || p == "." || p == ".." || p.starts_with('.')) {
            return None;
        }
        let mut cur = base.clone();
        for part in rel.split('/') {
            cur = cur.join(part);
            if std::fs::symlink_metadata(&cur).is_ok_and(|m| m.file_type().is_symlink()) {
                return None;
            }
        }
        Some(cur)
    }

    fn download(&self, req: &Request) -> Response {
        let Some((_, number, _)) = self.session_of(req) else { return Response::error(401, "noSession") };
        let Some(path) = req.query.get("path").and_then(|p| self.files_path(&number, p)) else { return Response::error(400, "badPath") };
        match std::fs::read(&path) {
            Ok(bytes) => {
                let name = path.file_name().map(|n| n.to_string_lossy().replace('"', "")).unwrap_or_default();
                let encoded: String = name.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-._".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect();
                Response::new(200, "application/octet-stream", bytes).with("content-disposition", format!("attachment; filename*=UTF-8''{encoded}"))
            }
            Err(_) => Response::error(404, "notFound"),
        }
    }

    fn upload(&self, req: &Request) -> Response {
        let Some((_, number, _)) = self.session_of(req) else { return Response::error(401, "noSession") };
        if req.header("origin").is_some_and(|o| o != self.cfg.origin()) {
            return Response::error(403, "badOrigin");
        }
        let Some(path) = req.query.get("name").and_then(|p| self.files_path(&number, p)) else { return Response::error(400, "badPath") };
        if path.exists() && req.query.get("replace").map(String::as_str) != Some("1") {
            return Response::error(409, "exists");
        }
        if let Some(parent) = path.parent() {
            use std::os::unix::fs::DirBuilderExt;
            if std::fs::DirBuilder::new().recursive(true).mode(0o700).create(parent).is_err() {
                return Response::error(500, "cannotWrite");
            }
        }
        match write_private(&path, &req.body) {
            Ok(()) => Response::json(200, &json!({ "size": req.body.len() })),
            Err(_) => Response::error(500, "cannotWrite"),
        }
    }

    /* ------------------------------------------------------------------ connections */

    /// One connection: a request, or the shell's WebSocket for the rest of its life.
    pub async fn connection<S>(self: Arc<Self>, mut stream: S, peer: Option<IpAddr>)
    where
        S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
    {
        let max_body = (self.cfg.max_upload_mb.max(1) as usize) * 1024 * 1024;
        let req = match http::read_request(&mut stream, max_body.max(MAX_JSON)).await {
            Ok(r) => r,
            Err(http::ReadError::TooBig) => {
                let _ = http::write_response(&mut stream, Response::error(413, "tooBig")).await;
                return;
            }
            Err(http::ReadError::Bad(_)) => {
                let _ = http::write_response(&mut stream, Response::error(400, "badRequest")).await;
                return;
            }
            Err(http::ReadError::Closed) => return,
        };
        let ip = real_address(&self.cfg, peer, req.header("x-forwarded-for"));
        if req.path == "/ws" && req.is_websocket() {
            self.websocket(stream, req, ip).await;
            return;
        }
        if req.method == "POST" && req.path != "/api/files/upload" && req.body.len() > MAX_JSON {
            let _ = http::write_response(&mut stream, Response::error(413, "tooBig")).await;
            return;
        }
        let resp = self.handle(req, ip).await;
        let _ = http::write_response(&mut stream, resp).await;
    }

    async fn websocket<S>(self: Arc<Self>, mut stream: S, req: Request, ip: String)
    where
        S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
    {
        // Another site's page cannot use the person's cookie to connect (§8.1).
        if req.header("origin") != Some(self.cfg.origin()) {
            let _ = http::write_response(&mut stream, Response::error(403, "badOrigin")).await;
            return;
        }
        let Some((id, number, _)) = self.session_of(&req) else {
            let _ = http::write_response(&mut stream, Response::error(401, "noSession")).await;
            return;
        };
        let Some(person) = self.person(&number) else {
            let _ = http::write_response(&mut stream, Response::error(401, "noSession")).await;
            return;
        };
        let stop = match self.sessions.lock().unwrap().get(&id) {
            Some(s) => s.stop.subscribe(),
            None => return,
        };
        let client = req.query.get("client").filter(|c| !c.is_empty() && c.len() <= 64).cloned().unwrap_or_else(|| format!("web-{}", &random_hex()[..8]));
        if client.starts_with(crate::mcp_socket::CLIENT_PREFIX) {
            let _ = http::write_response(&mut stream, Response::error(403, "reservedClient")).await;
            return;
        }
        let Some(accept) = http::websocket_accept(&req) else {
            let _ = http::write_response(&mut stream, Response::error(400, "badRequest")).await;
            return;
        };
        if http::write_upgrade(&mut stream, accept).await.is_err() {
            return;
        }
        let ws = tokio_tungstenite::WebSocketStream::from_raw_socket(stream, tokio_tungstenite::tungstenite::protocol::Role::Server, None).await;
        if let Some(w) = req.query.get("workspace").filter(|w| !w.is_empty()) {
            let _ = person.host.bind_client(&client, w).await;
        }
        *self.live.lock().unwrap().entry(number.clone()).or_insert(0) += 1;
        person.host.set_client_address(&client, Some(ip));
        crate::ws::pump_until(person.host.clone(), ws, client.clone(), stop).await;
        person.host.set_client_address(&client, None);
        person.touch();
        if let Some(n) = self.live.lock().unwrap().get_mut(&number) {
            *n = n.saturating_sub(1);
        }
    }

    /// Stops everyone (the program is ending).
    pub async fn shutdown(&self) {
        let all: Vec<String> = self.people.lock().unwrap().keys().cloned().collect();
        for n in all {
            self.stop_person(&n, "shutdown").await;
        }
    }
}

/// Accepts connections on `l` until it fails (with HTTPS when `tls` is given).
pub async fn accept_tcp(server: Arc<Server>, l: tokio::net::TcpListener, tls: Option<tokio_rustls::TlsAcceptor>) {
    while let Ok((stream, peer)) = l.accept().await {
        let (s, tls) = (server.clone(), tls.clone());
        tokio::spawn(async move {
            match tls {
                Some(acc) => {
                    if let Ok(t) = acc.accept(stream).await {
                        s.connection(t, Some(peer.ip())).await;
                    }
                }
                None => s.connection(stream, Some(peer.ip())).await,
            }
        });
    }
}

/// Runs the host program until it is told to stop: listens (§8.1), the admin socket, the idle and revocation ticks.
pub async fn run(data: PathBuf, cfg: ServerConfig) -> Result<(), String> {
    cfg.check()?;
    std::fs::create_dir_all(data.join(config::PEOPLE)).map_err(|e| e.to_string())?;
    if cfg.allow_process || cfg.allow_folders {
        eprintln!("onedesk-server: WARNING: programs ({}) / folders on the server ({}) are allowed: every person's plugins can reach this machine", cfg.allow_process, cfg.allow_folders);
        admin::audit(&data, "host", "policyOpen", "", json!({ "process": cfg.allow_process, "folders": cfg.allow_folders }));
    }
    if cfg.isolation == "landlock" && !onedesk_kernel::platform::confine::supported() {
        return Err("this system has no Landlock (Linux 5.13 or later): set \"isolation\": \"none\" in server.json only if you accept workers that are not shut into their person's folder".into());
    }
    let server = Server::new(&data, cfg.clone());
    let admin = admin::serve_socket(server.clone()).map_err(|e| format!("admin socket: {e}"))?;
    let tls = match &cfg.tls {
        Some(t) => Some(tls::acceptor(t)?),
        None => None,
    };
    let accept: tokio::task::JoinHandle<()> = match cfg.listen()? {
        config::Listen::Tcp(addr) => {
            let l = tokio::net::TcpListener::bind(addr).await.map_err(|e| format!("cannot listen on {addr}: {e}"))?;
            eprintln!("onedesk-server: listening on {addr}");
            tokio::spawn(accept_tcp(server.clone(), l, tls))
        }
        config::Listen::Unix(path) => {
            let _ = std::fs::remove_file(&path);
            let l = tokio::net::UnixListener::bind(&path).map_err(|e| format!("cannot listen on {}: {e}", path.display()))?;
            eprintln!("onedesk-server: listening on unix:{}", path.display());
            let s = server.clone();
            tokio::spawn(async move {
                while let Ok((stream, _)) = l.accept().await {
                    let s = s.clone();
                    tokio::spawn(async move { s.connection(stream, None).await });
                }
            })
        }
    };
    println!("READY");
    let ticker = {
        let s = server.clone();
        tokio::spawn(async move {
            let mut n: u64 = 0;
            loop {
                tokio::time::sleep(Duration::from_secs(30)).await;
                n += 1;
                s.tick(n.is_multiple_of(2)).await;
            }
        })
    };
    let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()).map_err(|e| e.to_string())?;
    tokio::select! {
        _ = tokio::signal::ctrl_c() => {}
        _ = term.recv() => {}
    }
    accept.abort();
    ticker.abort();
    admin.abort();
    server.shutdown().await;
    Ok(())
}

pub mod tls {
    //! HTTPS done by the host program itself (§0.5's second way): rustls with `ring` (D538), PEM files.
    use std::sync::Arc;

    use rustls::pki_types::pem::PemObject;
    use rustls::pki_types::{CertificateDer, PrivateKeyDer};

    pub fn acceptor(files: &super::config::TlsFiles) -> Result<tokio_rustls::TlsAcceptor, String> {
        let certs: Vec<CertificateDer<'static>> = CertificateDer::pem_file_iter(&files.cert).map_err(|e| format!("tls cert: {e}"))?.collect::<Result<_, _>>().map_err(|e| format!("tls cert: {e}"))?;
        let key = PrivateKeyDer::from_pem_file(&files.key).map_err(|e| format!("tls key: {e}"))?;
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let cfg = rustls::ServerConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .map_err(|e| e.to_string())?
            .with_no_client_auth()
            .with_single_cert(certs, key)
            .map_err(|e| format!("tls: {e}"))?;
        Ok(tokio_rustls::TlsAcceptor::from(Arc::new(cfg)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_real_address_comes_from_the_trusted_proxy_only() {
        let cfg = ServerConfig::default();
        let proxy: IpAddr = "127.0.0.1".parse().unwrap();
        let stranger: IpAddr = "203.0.113.9".parse().unwrap();
        assert_eq!(real_address(&cfg, Some(proxy), Some("1.2.3.4, 198.51.100.7")), "198.51.100.7", "the last hop");
        assert_eq!(real_address(&cfg, Some(stranger), Some("1.2.3.4")), "203.0.113.9", "a browser cannot claim an address");
        assert_eq!(real_address(&cfg, Some(proxy), None), "127.0.0.1");
        assert_eq!(real_address(&cfg, Some(proxy), Some("not-an-address")), "127.0.0.1");
        assert_eq!(real_address(&cfg, None, Some("198.51.100.7")), "198.51.100.7", "a unix socket's peer is the proxy");
    }
}
