//! Stage 2 (design §8.6, §9): the main process and the identity registry. The worker makes, keeps and uses the keys
//! (one program for the keychain, design §21); the main process alone talks to the registry (服-5: no server code in
//! the kernel). Here: registering a card and sending it again when it changed, logging a new device in, the requests
//! of new devices for a device that can agree, and looking people up. Every failure to reach the registry is “no
//! network”: OneDesk goes on, and what waits is sent later (design §0.3).

use std::time::Duration;

use onedesk_protocol::{method_id, ErrorCode, EventMessage, LoginRequest, ProtocolError};
use serde_json::{json, Value};

use crate::{Host, HostEvent};

/// The registry when nothing else is set: the one run on this Mac for trying it (design §8.5, stage 2).
pub const DEFAULT_REGISTRY: &str = "http://127.0.0.1:47830";
const TIMEOUT: Duration = Duration::from_secs(5);
pub const POLL: Duration = Duration::from_secs(60);

fn invalid(reason: &str) -> ProtocolError {
    ProtocolError { code: ErrorCode::Invalid, params: [("reason".to_string(), reason.to_string())].into(), detail: None }
}

fn unreachable(detail: impl Into<String>) -> ProtocolError {
    ProtocolError { code: ErrorCode::Invalid, params: [("reason".to_string(), "registryUnreachable".to_string())].into(), detail: Some(detail.into()) }
}

/// Plain http only to this machine (design §8.5).
pub fn usable_address(a: &str) -> bool {
    a.starts_with("https://") || a.starts_with("http://127.0.0.1") || a.starts_with("http://localhost") || a.starts_with("http://[::1]")
}

/// What the registry answered.
struct Answer {
    status: u16,
    body: Value,
}

/// The registry this computer uses: the setting, else `ONEDESK_REGISTRY`, else the local one (the official address comes in
/// stage 8). The worker gets it too (D630): plugins that ask (`requires.network.registry`) may reach it.
pub(crate) fn registry_of(cfg: &crate::HostConfig) -> String {
    if let Some(r) = &cfg.registry {
        return r.clone();
    }
    std::env::var("ONEDESK_REGISTRY").ok().filter(|v| !v.is_empty()).unwrap_or_else(|| DEFAULT_REGISTRY.to_string())
}

impl Host {
    pub(crate) fn registry_address(&self) -> String {
        registry_of(&self.cfg)
    }

    fn registry_file(&self) -> onedesk_kernel::person::RegistryFile {
        self.person_store().registry()
    }

    fn person_store(&self) -> onedesk_kernel::person::Store {
        onedesk_kernel::person::Store::new(self.data_dir.join(onedesk_kernel::person::FOLDER), self.secrets.clone())
    }

    /// The main process writes `registry.json` (the worker writes the rest of the folder).
    fn save_registry(&self, f: &onedesk_kernel::person::RegistryFile) {
        if let Err(e) = self.person_store().save_registry(f) {
            eprintln!("onedesk-host: could not write identity/registry.json: {e:?}");
        }
    }

    async fn call(&self, method: reqwest::Method, path: &str, body: Option<Vec<u8>>, signed: Option<Option<&str>>) -> Result<Answer, ProtocolError> {
        let base = self.registry_address();
        if !usable_address(&base) {
            return Err(unreachable("the registry's address must be https (or this machine)"));
        }
        let url = format!("{}{}", base.trim_end_matches('/'), path);
        let client = onedesk_kernel::tls::http_client().timeout(TIMEOUT).build().map_err(|e| unreachable(e.to_string()))?;
        let bytes = body.unwrap_or_default();
        let mut rb = client.request(method.clone(), &url).header("content-type", "application/json");
        if let Some(client_id) = signed {
            let at = onedesk_registry_time();
            let message = format!("onedesk-registry/1\n{} {}\n{at}\n{}", method.as_str(), path, onedesk_formats::keys::sha256_hex(&bytes));
            let s = self.forward(client_id, "app.identitySignRegistry", json!({ "message": message })).await?;
            let header = format!("{} {at} {}", onedesk_formats::identity::compact(s["device"].as_str().unwrap_or_default()), s["signature"].as_str().unwrap_or_default());
            rb = rb.header("onedesk-sig", header);
        }
        let resp = rb.body(bytes).send().await.map_err(|e| unreachable(e.to_string()))?;
        let status = resp.status().as_u16();
        let body = resp.json::<Value>().await.unwrap_or(Value::Null);
        Ok(Answer { status, body })
    }

    /// Sends the person's card: registers it (an identity number) or sends it again. A card the registry has newer
    /// notes for is merged here first (it answers `stale` with its own). Quiet when the registry cannot be reached.
    pub(crate) async fn identity_sync(&self, client: Option<&str>) -> Result<(), ProtocolError> {
        let mut reg = self.registry_file();
        let card = match self.forward(client, "app.identityCard", json!({})).await {
            Ok(c) => c,
            Err(e) => {
                eprintln!("onedesk-host: no card to send to the registry: {e:?}");
                return Ok(());
            }
        };
        let text = card["card"].as_str().unwrap_or_default().to_string();
        reg.format = 1;
        reg.server = self.registry_address();
        let result = match reg.number.clone() {
            None => {
                let a = self.call(reqwest::Method::POST, "/v1/register", Some(text.into_bytes()), Some(client)).await;
                match a {
                    Ok(a) if a.status < 300 => {
                        reg.number = a.body["number"].as_str().map(str::to_string);
                        reg.registered_at = Some(now());
                        reg.pending_upload = false;
                        Ok(())
                    }
                    Ok(a) => Err(invalid(a.body["error"].as_str().unwrap_or("registry"))),
                    Err(e) => Err(e),
                }
            }
            Some(n) => {
                let path = format!("/v1/card/{n}");
                let mut a = self.call(reqwest::Method::PUT, &path, Some(text.clone().into_bytes()), Some(client)).await;
                if let Ok(x) = &a {
                    if x.status == 409 {
                        let theirs = x.body["card"].as_str().unwrap_or_default().to_string();
                        self.forward(client, "app.identityMergeCard", json!({ "card": theirs })).await?;
                        let again = self.forward(client, "app.identityCard", json!({})).await?;
                        a = self.call(reqwest::Method::PUT, &path, Some(again["card"].as_str().unwrap_or_default().as_bytes().to_vec()), Some(client)).await;
                    }
                }
                match a {
                    Ok(a) if a.status < 300 => {
                        reg.pending_upload = false;
                        Ok(())
                    }
                    Ok(a) => Err(invalid(a.body["error"].as_str().unwrap_or("registry"))),
                    Err(e) => Err(e),
                }
            }
        };
        if let Err(e) = &result {
            eprintln!("onedesk-host: the identity registry: {} {}", e.params.get("reason").map(String::as_str).unwrap_or(""), e.detail.as_deref().unwrap_or(""));
            reg.pending_upload = true;
        }
        self.save_registry(&reg);
        match result {
            // No network: it waits; nothing to tell the user beyond the mark on the identity page.
            Err(e) if e.params.get("reason").map(String::as_str) == Some("registryUnreachable") => Ok(()),
            other => other,
        }
    }

    /// `app.identityLookup`: a card by identity number.
    async fn lookup(&self, number: &str) -> Result<Value, ProtocolError> {
        let n = canonical(number).ok_or_else(|| invalid("unknownNumber"))?;
        let a = self.call(reqwest::Method::GET, &format!("/v1/card/{n}"), None, None).await?;
        if a.status == 404 {
            return Err(invalid("unknownNumber"));
        }
        if a.status >= 300 {
            return Err(invalid(a.body["error"].as_str().unwrap_or("registry")));
        }
        let card = a.body["card"].as_str().unwrap_or_default().to_string();
        let (name, fingerprint) = match onedesk_formats::card2::read_any(card.as_bytes()) {
            Ok(onedesk_formats::card2::AnyCard::V2(p)) => (p.name, p.root),
            _ => return Err(invalid("badCard")),
        };
        Ok(json!({ "number": n, "card": card, "name": name, "fingerprint": fingerprint }))
    }

    /// The identity methods: what needs the registry is done here, the rest by the worker (design §13.1).
    pub(crate) async fn identity_request(&self, client: Option<&str>, method: &str, params: Value) -> Option<Result<Value, ProtocolError>> {
        let after_sync = matches!(
            method,
            method_id::CREATE | method_id::UPGRADE | method_id::RECOVERY_JOIN | method_id::RENAME | method_id::DEVICE_REVOKE | method_id::DEVICE_RENAME | method_id::ROTATE | method_id::ORG_CREATE
        );
        let r = match method {
            method_id::IDENTITY => self.forward(client, method, params).await.map(|mut v| {
                v["registry"] = json!(self.registry_address());
                v
            }),
            method_id::LOOKUP => self.lookup(params["number"].as_str().unwrap_or_default()).await,
            method_id::SYNC => self.identity_sync(client).await.map(|_| Value::Null),
            method_id::LOGIN_START => self.login_start(client, params).await,
            method_id::LOGIN_POLL => self.login_poll(client).await,
            method_id::LOGIN_CANCEL => {
                *self.login.lock().unwrap() = None;
                Ok(Value::Null)
            }
            method_id::LOGIN_REQUESTS => self.login_requests(client).await.map(|v| json!(v)),
            method_id::LOGIN_APPROVE => self.login_approve(client, params).await,
            method_id::LOGIN_REJECT => self.login_reject(client, params).await,
            method_id::RECOVERY_JOIN => {
                // The latest card from the registry, when it can be reached, so nothing other devices did is lost.
                let mut p = params;
                if let Some(n) = p["number"].as_str().map(str::to_string) {
                    if let Ok(found) = self.lookup(&n).await {
                        let path = self.data_dir.join(onedesk_kernel::person::FOLDER).join(".join-card.odid");
                        let _ = std::fs::create_dir_all(path.parent().expect("parent"));
                        if std::fs::write(&path, found["card"].as_str().unwrap_or_default()).is_ok() {
                            p["path"] = json!(path.display().to_string());
                        }
                        let mut reg = self.registry_file();
                        reg.format = 1;
                        reg.server = self.registry_address();
                        reg.number = found["number"].as_str().map(str::to_string);
                        self.save_registry(&reg);
                    }
                }
                self.forward(client, method, p).await
            }
            _ if after_sync => self.forward(client, method, params).await,
            _ => return None,
        };
        if after_sync && r.is_ok() {
            let _ = self.identity_sync(client).await;
            // The answer after the sync says whether it is registered.
            return Some(self.forward(client, method_id::IDENTITY, json!({})).await.map(|mut v| {
                v["registry"] = json!(self.registry_address());
                v
            }));
        }
        Some(r)
    }

    async fn login_start(&self, client: Option<&str>, params: Value) -> Result<Value, ProtocolError> {
        let number = params["number"].as_str().unwrap_or_default();
        let found = self.lookup(number).await?;
        let n = found["number"].as_str().unwrap_or_default().to_string();
        let device_name = params["deviceName"].as_str().unwrap_or("Mac");
        let r = self.forward(client, "app.identityPairRequest", json!({ "number": n, "deviceName": device_name })).await?;
        let body = serde_json::to_vec(&r["request"]).unwrap_or_default();
        let a = self.call(reqwest::Method::POST, &format!("/v1/pair/{n}"), Some(body), None).await?;
        if a.status >= 300 {
            return Err(invalid(a.body["error"].as_str().unwrap_or("registry")));
        }
        *self.login.lock().unwrap() = Some((n.clone(), now()));
        let mut reg = self.registry_file();
        reg.format = 1;
        reg.server = self.registry_address();
        reg.number = Some(n);
        self.save_registry(&reg);
        Ok(json!({ "check": r["check"], "name": found["name"], "fingerprint": found["fingerprint"] }))
    }

    async fn login_poll(&self, client: Option<&str>) -> Result<Value, ProtocolError> {
        let pending = self.login.lock().unwrap().clone();
        let Some((n, since)) = pending else { return self.forward(client, method_id::IDENTITY, json!({})).await };
        if now() - since > 10 * 60 * 1000 {
            *self.login.lock().unwrap() = None;
            return Err(invalid("loginExpired"));
        }
        let found = self.lookup(&n).await?;
        // Admitted when the card holds this device: the worker checks that (`notMine` otherwise).
        match self.forward(client, "app.identityJoinCard", json!({ "card": found["card"] })).await {
            Ok(v) => {
                *self.login.lock().unwrap() = None;
                Ok(v)
            }
            Err(e) if e.params.get("reason").map(String::as_str) == Some("notMine") => self.forward(client, method_id::IDENTITY, json!({})).await,
            Err(e) => Err(e),
        }
    }

    async fn pairs(&self, client: Option<&str>) -> Result<Vec<Value>, ProtocolError> {
        let Some(n) = self.registry_file().number else { return Ok(vec![]) };
        let a = self.call(reqwest::Method::GET, &format!("/v1/pair/{n}"), None, Some(client)).await?;
        if a.status >= 300 {
            return Err(invalid(a.body["error"].as_str().unwrap_or("registry")));
        }
        Ok(a.body["requests"].as_array().cloned().unwrap_or_default())
    }

    pub(crate) async fn login_requests(&self, client: Option<&str>) -> Result<Vec<LoginRequest>, ProtocolError> {
        let mut out = Vec::new();
        for r in self.pairs(client).await? {
            let Ok(doc) = serde_json::from_value::<onedesk_formats::doc::Doc>(r) else { continue };
            let Ok(p) = onedesk_formats::identity::open_pair(&doc) else { continue };
            let device = p.device();
            out.push(LoginRequest { check: onedesk_formats::identity::check_code(&device), device, name: p.name, at: p.at });
        }
        Ok(out)
    }

    async fn login_approve(&self, client: Option<&str>, params: Value) -> Result<Value, ProtocolError> {
        let device = params["device"].as_str().unwrap_or_default().to_string();
        let check = params["check"].as_str().unwrap_or_default().to_string();
        let doc = self
            .pairs(client)
            .await?
            .into_iter()
            .find(|r| serde_json::from_value::<onedesk_formats::doc::Doc>(r.clone()).ok().and_then(|d| onedesk_formats::identity::open_pair(&d).ok()).is_some_and(|p| onedesk_formats::identity::compact(&p.device()) == onedesk_formats::identity::compact(&device)))
            .ok_or_else(|| invalid("notFound"))?;
        self.forward(client, "app.identityAdmit", json!({ "request": doc, "check": check })).await?;
        self.identity_sync(client).await?;
        let _ = self.login_reject(client, json!({ "device": device })).await;
        self.forward(client, method_id::IDENTITY, json!({})).await
    }

    async fn login_reject(&self, client: Option<&str>, params: Value) -> Result<Value, ProtocolError> {
        let Some(n) = self.registry_file().number else { return Ok(Value::Null) };
        let device = onedesk_formats::identity::compact(params["device"].as_str().unwrap_or_default());
        self.call(reqwest::Method::DELETE, &format!("/v1/pair/{n}/{device}"), None, Some(client)).await?;
        Ok(Value::Null)
    }

    /// Every minute (design §8.2): what waits is sent; on a device that can agree, new login requests are announced;
    /// this person's card at the registry is taken in (another device revoked this one, say).
    pub(crate) async fn identity_tick(&self) {
        // What the worker says (the main process never reads the keychain: its items are the worker's).
        let Ok(me) = self.forward(None, method_id::IDENTITY, json!({})).await else { return };
        if me["person"].is_null() {
            return;
        }
        let custodian = me["person"]["custodian"] == json!(true);
        let reg = self.registry_file();
        if reg.number.is_none() || reg.pending_upload {
            let _ = self.identity_sync(None).await;
        }
        let Some(n) = self.registry_file().number else { return };
        if let Ok(found) = self.lookup(&n).await {
            let _ = self.forward(None, "app.identityMergeCard", json!({ "card": found["card"] })).await;
        }
        if custodian {
            if let Ok(list) = self.login_requests(None).await {
                let mut seen = self.login_seen.lock().unwrap();
                for r in list {
                    if seen.insert(r.device.clone()) {
                        let event = EventMessage { topic: method_id::LOGIN_REQUESTED.into(), payload: serde_json::to_value(&r).ok(), client: None };
                        let _ = self.events.send(HostEvent { workspace: None, event });
                    }
                }
            }
        }
    }
}

fn canonical(n: &str) -> Option<String> {
    onedesk_formats::b32::normalize(n).filter(|s| s.len() == 8)
}

fn now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

/// The time a registry request is signed with: never the same twice in this process (two requests in one millisecond
/// would sign the same message, and the registry takes each signature once).
fn onedesk_registry_time() -> i64 {
    static LAST: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(0);
    let t = now();
    let mut prev = LAST.load(std::sync::atomic::Ordering::SeqCst);
    loop {
        let next = t.max(prev + 1);
        match LAST.compare_exchange(prev, next, std::sync::atomic::Ordering::SeqCst, std::sync::atomic::Ordering::SeqCst) {
            Ok(_) => return next,
            Err(p) => prev = p,
        }
    }
}
