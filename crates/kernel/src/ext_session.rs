//! Stage 4.5b (docs/blueprint/stages/4-5-web.md §10, §11; D562): what the host adds to network requests for an
//! external system, so that a plugin never holds a token or a password itself.
//!
//! - **External sessions**: `captureSession` takes a token out of an answer and keeps it here (memory, or the person's
//!   key file when the manifest allows); requests write `{{session:<name>}}`. The plugin gets the answer with the
//!   token scrubbed. When the worker stops, every session kept in memory is signed out at the other side (the
//!   `logout` request given with it) and forgotten.
//! - **Asking once** (`ui.ask`): the person types values into the window that started the run; secret ones stay in
//!   the run (`{{once:<name>}}`) and never reach the plugin. A second verification step (`stepUp`) asks the same way.
//! - **Sign-in through the external system's own page** (`network.oauth`): state and PKCE, the browser comes back to
//!   the host's callback address, the code is exchanged here and the token captured.
//! - **Retry-After**, **Idempotency-Key** and **X-Forwarded-For** (the browser's address as the host saw it).

use std::collections::{BTreeMap, HashMap};
use std::sync::Mutex;
use std::time::Duration;

use onedesk_protocol::*;
use serde_json::{json, Map, Value};
use tokio::sync::oneshot;

use crate::kernel::Inner;
use crate::manifest::Plugin;
use crate::sandbox::CallInfo;
use crate::util::*;

/// How long the person has to answer a question or finish a sign-in page.
pub const ASK_WAIT: Duration = Duration::from_secs(300);
/// At most this many waits on `Retry-After` per request (§11.2).
pub const MAX_RETRIES: u32 = 3;
/// Fields of one question.
const MAX_FIELDS: usize = 8;
/// Signing out at the other side when the worker stops: all of it within this.
pub const LOGOUT_WAIT: Duration = Duration::from_secs(2);
const KEYCHAIN_PREFIX: &str = "#session/";

#[derive(Default)]
pub(crate) struct State {
    sessions: Mutex<HashMap<(String, String), Held>>,
    asks: Mutex<HashMap<String, Waiting>>,
    /// Sign-ins waiting for the browser to come back, by `state`.
    oauth: Mutex<HashMap<String, oneshot::Sender<Result<String, String>>>>,
    /// The browser behind each window, as the main process said (stage 4.5 §11.1).
    addresses: Mutex<HashMap<String, String>>,
}

#[derive(Clone)]
struct Held {
    value: String,
    expires_at: Option<i64>,
    /// Sent when the session ends (a request template; `{{session:<name>}}` still works in it).
    logout: Option<Map<String, Value>>,
    /// Stage 4.5c (D566): other values the same answer gave (`captureSession.also`, e.g. a refresh token), used as
    /// `{{session:<name>.<sub>}}`; they live and end with the session.
    extra: BTreeMap<String, String>,
}

/// Most extra values one session keeps (`captureSession.also`).
const MAX_EXTRA: usize = 4;

struct Waiting {
    client: Option<String>,
    tx: oneshot::Sender<Option<BTreeMap<String, String>>>,
}

fn name_ok(n: &str) -> bool {
    !n.is_empty() && n.len() <= 64 && n.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
}

fn json_escape(s: &str) -> String {
    let q = serde_json::to_string(s).unwrap_or_default();
    q[1..q.len() - 1].to_string()
}

fn base64url(bytes: &[u8]) -> String {
    crate::secrets::base64(bytes).trim_end_matches('=').replace('+', "-").replace('/', "_")
}

/// One `{{session:…}}` / `{{once:…}}` in a text.
struct Token {
    whole: String,
    kind: &'static str,
    name: String,
    encode: Option<String>,
}

fn tokens(text: &str) -> Vec<Token> {
    let mut out = Vec::new();
    for kind in ["session", "once"] {
        let open = format!("{{{{{kind}:");
        let mut rest = text;
        while let Some(i) = rest.find(&open) {
            let after = &rest[i + open.len()..];
            let Some(j) = after.find("}}") else { break };
            let inner = &after[..j];
            let (name, encode) = match inner.split_once('|') {
                Some((n, e)) => (n.trim().to_string(), Some(e.trim().to_string())),
                None => (inner.trim().to_string(), None),
            };
            out.push(Token { whole: format!("{open}{inner}}}}}"), kind, name, encode });
            rest = &after[j + 2..];
        }
    }
    out
}

/// Whether a text writes `{{session:…}}` or `{{once:…}}` (such a header does not follow a redirect to another host).
pub fn has_tokens(text: &str) -> bool {
    !tokens(text).is_empty()
}

/// What the person's answer looked like where `stepUp.when` points (status, and optionally a JSON value).
fn matches_when(when: &Value, status: u16, body: &[u8]) -> bool {
    if when.get("status").and_then(Value::as_u64).is_some_and(|s| s != u64::from(status)) {
        return false;
    }
    match when.get("json").and_then(Value::as_str) {
        None => true,
        Some(ptr) => {
            let Ok(v) = serde_json::from_slice::<Value>(body) else { return false };
            let got = v.pointer(ptr);
            match when.get("equals") {
                None => got.is_some(),
                Some(want) => got == Some(want),
            }
        }
    }
}

/// `Retry-After` in seconds (an HTTP date is not followed).
fn retry_after(headers: &reqwest::header::HeaderMap) -> Option<Duration> {
    headers.get(reqwest::header::RETRY_AFTER)?.to_str().ok()?.trim().parse::<u64>().ok().map(Duration::from_secs)
}

impl Inner {
    /// The main process said which browser a window is (stage 4.5 §11.1).
    pub(crate) fn note_address(&self, client: &str, address: &str) {
        self.ext.addresses.lock().unwrap().insert(client.to_string(), address.to_string());
    }

    fn address_of(&self, info: &CallInfo) -> Option<String> {
        info.client.as_ref().and_then(|c| self.ext.addresses.lock().unwrap().get(c).cloned())
    }

    fn keychain_account(&self, plugin: &str, name: &str) -> String {
        format!("{}/{KEYCHAIN_PREFIX}{plugin}/{name}", self.ws.id)
    }

    fn session_value(&self, plugin: &str, name: &str) -> Option<String> {
        if let Some(v) = self.held_value(plugin, name) {
            return Some(v);
        }
        // D566: `<name>.<sub>` is an extra value of the session `<name>`.
        let (main, sub) = name.rsplit_once('.')?;
        self.held_value(plugin, main)?;
        self.ext.sessions.lock().unwrap().get(&(plugin.to_string(), main.to_string())).and_then(|h| h.extra.get(sub).cloned())
    }

    fn held_value(&self, plugin: &str, name: &str) -> Option<String> {
        let key = (plugin.to_string(), name.to_string());
        let now = now_ms();
        {
            let mut m = self.ext.sessions.lock().unwrap();
            match m.get(&key) {
                Some(h) if h.expires_at.is_some_and(|e| e <= now) => {
                    m.remove(&key);
                }
                Some(h) => return Some(h.value.clone()),
                None => {}
            }
        }
        // Kept in the key file (`sessionStorage: "keychain"`).
        let raw = self.cfg.secrets.0.get(&self.keychain_account(plugin, name)).ok().flatten()?;
        let v: Value = serde_json::from_str(&raw).ok()?;
        let expires_at = v.get("expiresAt").and_then(Value::as_i64);
        if expires_at.is_some_and(|e| e <= now) {
            let _ = self.cfg.secrets.0.delete(&self.keychain_account(plugin, name));
            return None;
        }
        let value = v.get("value").and_then(Value::as_str)?.to_string();
        let extra: BTreeMap<String, String> = v
            .get("extra")
            .and_then(Value::as_object)
            .map(|m| m.iter().filter_map(|(k, v)| v.as_str().map(|s| (k.clone(), s.to_string()))).collect())
            .unwrap_or_default();
        self.ext.sessions.lock().unwrap().insert(key, Held { value: value.clone(), expires_at, logout: None, extra });
        Some(value)
    }

    /// Puts `{{session:…}}` and `{{once:…}}` into `text` (after the secrets); the values go to `used` (scrubbed).
    pub(crate) fn substitute_ext(&self, p: &Plugin, info: &CallInfo, text: &str, used: &mut Vec<String>) -> KResult<String> {
        let toks = tokens(text);
        if toks.is_empty() {
            return Ok(text.to_string());
        }
        // An AI's run never acts with the person's session at another system.
        if info.ai {
            return Err(err_p(ErrorCode::Denied, &[("reason", "aiRun"), ("method", "network.request")]));
        }
        let mut out = text.to_string();
        for t in toks {
            let v = match t.kind {
                "session" => self.session_value(&p.id, &t.name).ok_or_else(|| err_p(ErrorCode::Denied, &[("reason", "noSession"), ("session", &t.name)]))?,
                _ => info
                    .run_id
                    .as_ref()
                    .and_then(|r| self.runs_active.lock().unwrap().get(r).and_then(|a| a.once.get(&t.name).cloned()))
                    .ok_or_else(|| err_p(ErrorCode::Invalid, &[("reason", "noOnceValue"), ("name", &t.name)]))?,
            };
            let put = match t.encode.as_deref() {
                None => v.clone(),
                Some("json") => json_escape(&v),
                Some("url") => crate::secrets::percent(&v),
                Some("base64") => crate::secrets::base64(v.as_bytes()),
                Some(_) => return Err(invalid("badSecretFormat")),
            };
            out = out.replace(&t.whole, &put);
            if put != v {
                used.push(put);
            }
            used.push(v);
        }
        Ok(out)
    }

    /// Headers the host adds (and the plugin cannot write): `Idempotency-Key` for this operation, `X-Forwarded-For`.
    pub(crate) fn added_headers(&self, info: &CallInfo, o: &Map<String, Value>, key: Option<&str>) -> Vec<(String, String)> {
        let mut out = Vec::new();
        if let Some(k) = key {
            out.push(("Idempotency-Key".to_string(), k.to_string()));
        }
        if o.get("realAddress").and_then(Value::as_bool) == Some(true) {
            if let Some(a) = self.address_of(info) {
                out.push(("X-Forwarded-For".to_string(), a));
            }
        }
        out
    }

    /// `http_open` again while the other side answers 429 / 503 with `Retry-After` (GET, HEAD, or with an idempotency
    /// key; at most `MAX_RETRIES` waits, never past the deadline).
    pub(crate) async fn http_open_retrying(
        &self,
        p: &'static Plugin,
        info: &CallInfo,
        o: &Map<String, Value>,
        deadline: tokio::time::Instant,
        added: &[(String, String)],
    ) -> KResult<crate::network::Sent> {
        let method = o.get("method").and_then(Value::as_str).unwrap_or("GET").to_ascii_uppercase();
        let may_retry = matches!(method.as_str(), "GET" | "HEAD") || added.iter().any(|(k, _)| k == "Idempotency-Key");
        let mut waited = 0;
        loop {
            let req = crate::network::Request { default_method: "GET", methods: crate::network::METHODS, deadline, file: None, added: added.to_vec() };
            let sent = self.http_open(p, info, o, req).await?;
            let status = sent.resp.status().as_u16();
            if may_retry && waited < MAX_RETRIES && (status == 429 || status == 503) {
                if let Some(wait) = retry_after(sent.resp.headers()) {
                    if tokio::time::Instant::now() + wait < deadline {
                        drop(sent);
                        tokio::time::sleep(wait).await;
                        waited += 1;
                        continue;
                    }
                }
            }
            return Ok(sent);
        }
    }

    /// `captureSession` on an answer: the value goes into the store, and into `used` so the answer is scrubbed.
    /// Returns whether a value was found.
    pub(crate) fn capture_session(&self, p: &Plugin, spec: &Value, headers: &reqwest::header::HeaderMap, body: &[u8], used: &mut Vec<String>) -> KResult<(String, bool)> {
        let name = spec.get("name").and_then(Value::as_str).filter(|n| name_ok(n)).ok_or_else(|| invalid_params("captureSession.name"))?.to_string();
        let from = spec.get("from").and_then(Value::as_str).ok_or_else(|| invalid_params("captureSession.from"))?;
        let json_body = || serde_json::from_slice::<Value>(body).ok();
        let pick = |from: &str| -> KResult<Option<String>> {
            Ok(if let Some(ptr) = from.strip_prefix("json:") {
                json_body().and_then(|v| v.pointer(ptr).map(|x| x.as_str().map(String::from).unwrap_or_else(|| x.to_string())))
            } else if let Some(h) = from.strip_prefix("header:") {
                headers.get(h).and_then(|v| v.to_str().ok()).map(String::from)
            } else if let Some(c) = from.strip_prefix("cookie:") {
                headers.get_all(reqwest::header::SET_COOKIE).iter().filter_map(|v| v.to_str().ok()).find_map(|v| {
                    let first = v.split(';').next()?.trim();
                    let (k, val) = first.split_once('=')?;
                    (k.trim() == c).then(|| val.trim().to_string())
                })
            } else {
                return Err(invalid_params("captureSession.from"));
            })
        };
        let Some(value) = pick(from)?.filter(|v| !v.is_empty()) else { return Ok((name, false)) };
        let expires_at = match spec.get("expiresIn") {
            Some(Value::Number(n)) => n.as_i64(),
            Some(Value::String(f)) => pick(f)?.and_then(|s| s.parse::<i64>().ok()),
            _ => None,
        }
        .map(|s| now_ms() + s.max(0) * 1000);
        let logout = spec.get("logout").and_then(Value::as_object).cloned();
        // D566: other values of the same answer (`also: { sub: from }`), e.g. the refresh token a sign-out needs.
        let mut extra = BTreeMap::new();
        if let Some(also) = spec.get("also") {
            let also = also.as_object().filter(|m| m.len() <= MAX_EXTRA).ok_or_else(|| invalid_params("captureSession.also"))?;
            for (sub, from) in also {
                let ok = !sub.is_empty() && sub.len() <= 32 && sub.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
                let from = from.as_str().filter(|_| ok).ok_or_else(|| invalid_params("captureSession.also"))?;
                if let Some(v) = pick(from)?.filter(|v| !v.is_empty()) {
                    extra.insert(sub.clone(), v);
                }
            }
        }
        // The manifest says where sessions may be kept; the request can only choose stricter (memory).
        let allowed = p.manifest.requires.network.as_ref().and_then(|n| n.session_storage.clone()).unwrap_or_else(|| "memory".into());
        let keep = allowed == "keychain" && spec.get("storage").and_then(Value::as_str) != Some("memory");
        // A new token for the same session (after a second verification) keeps the extra values it does not bring.
        {
            let sessions = self.ext.sessions.lock().unwrap();
            if let Some(h) = sessions.get(&(p.id.clone(), name.clone())) {
                for (k, v) in &h.extra {
                    extra.entry(k.clone()).or_insert_with(|| v.clone());
                }
            }
        }
        if keep {
            let doc = json!({ "value": value, "expiresAt": expires_at, "extra": extra });
            self.cfg.secrets.0.set(&self.keychain_account(&p.id, &name), &doc.to_string()).map_err(|e| err_d(ErrorCode::Internal, e))?;
        }
        used.push(value.clone());
        used.extend(extra.values().cloned());
        let mut sessions = self.ext.sessions.lock().unwrap();
        let key = (p.id.clone(), name.clone());
        // A new token for the same session (after a second verification) keeps how it is signed out.
        let logout = if keep { None } else { logout.or_else(|| sessions.get(&key).and_then(|h| h.logout.clone())) };
        sessions.insert(key, Held { value, expires_at, logout, extra });
        Ok((name, true))
    }

    /// `network.hasSession(name)`: whether a value is kept (never the value).
    pub(crate) fn host_has_session(&self, p: &Plugin, args: &Value) -> KResult<Value> {
        let name = args.get(0).and_then(Value::as_str).ok_or_else(|| invalid_params("name"))?;
        Ok(json!(self.session_value(&p.id, name).is_some()))
    }

    /// `network.endSession(name)`: signs out at the other side (if a `logout` was given) and forgets the value.
    pub(crate) async fn host_end_session(&self, p: &'static Plugin, info: &CallInfo, args: &Value) -> KResult<Value> {
        let name = args.get(0).and_then(Value::as_str).ok_or_else(|| invalid_params("name"))?.to_string();
        self.end_session(p, info, &name).await;
        Ok(Value::Null)
    }

    async fn end_session(&self, p: &'static Plugin, info: &CallInfo, name: &str) {
        let key = (p.id.clone(), name.to_string());
        let logout = self.ext.sessions.lock().unwrap().get(&key).and_then(|h| h.logout.clone());
        if let Some(o) = logout {
            let deadline = tokio::time::Instant::now() + LOGOUT_WAIT;
            let req = crate::network::Request { default_method: "POST", methods: crate::network::METHODS, deadline, file: None, added: vec![] };
            let _ = tokio::time::timeout(LOGOUT_WAIT, self.http_open(p, info, &o, req)).await;
        }
        self.ext.sessions.lock().unwrap().remove(&key);
        let _ = self.cfg.secrets.0.delete(&self.keychain_account(&p.id, name));
    }

    /// The worker is stopping (signed out, idle, revoked browser): every session kept in memory is signed out at the
    /// other side and forgotten (§10.1).
    pub(crate) async fn end_sessions(&self) {
        let keys: Vec<(String, String)> = self.ext.sessions.lock().unwrap().keys().cloned().collect();
        let info = CallInfo::default();
        let all = async {
            for (plugin, name) in &keys {
                if let Some(p) = self.registry.plugin(plugin) {
                    let key = (plugin.clone(), name.clone());
                    let logout = self.ext.sessions.lock().unwrap().get(&key).and_then(|h| h.logout.clone());
                    if let Some(o) = logout {
                        let deadline = tokio::time::Instant::now() + LOGOUT_WAIT;
                        let req = crate::network::Request { default_method: "POST", methods: crate::network::METHODS, deadline, file: None, added: vec![] };
                        let _ = self.http_open(p, &info, &o, req).await;
                    }
                }
            }
        };
        let _ = tokio::time::timeout(LOGOUT_WAIT, all).await;
        self.ext.sessions.lock().unwrap().clear();
    }

    /// Asks the window that started the run; secret values go into the run (`{{once:…}}`), the others come back.
    async fn ask_person(&self, info: &CallInfo, title: Label, message: Option<Label>, fields: Vec<AskField>, url: Option<String>) -> KResult<(String, oneshot::Receiver<Option<BTreeMap<String, String>>>)> {
        let run = info.run_id.clone().ok_or_else(|| denied("notInRun"))?;
        if info.ai {
            return Err(err_p(ErrorCode::Denied, &[("reason", "aiRun"), ("method", "ui.ask")]));
        }
        let client = info.client.clone().ok_or_else(|| denied("noWindow"))?;
        if fields.len() > MAX_FIELDS || fields.iter().any(|f| !name_ok(&f.name)) {
            return Err(invalid_params("fields"));
        }
        let id = new_id();
        let (tx, rx) = oneshot::channel();
        self.ext.asks.lock().unwrap().insert(id.clone(), Waiting { client: Some(client.clone()), tx });
        let ask = RunAsk { id: id.clone(), run, title, message, fields, url };
        self.emit(topic_s45::RUN_ASK, Some(serde_json::to_value(ask).map_err(internal)?), Some(client));
        Ok((id, rx))
    }

    fn ask_closed(&self, id: &str) {
        self.ext.asks.lock().unwrap().remove(id);
        self.emit(topic_s45::RUN_ASK_CLOSED, Some(json!({ "id": id })), None);
    }

    /// Waits for the answer; on time-out, cancellation or the run going away, the question is closed.
    async fn wait_answer(&self, info: &CallInfo, id: &str, rx: oneshot::Receiver<Option<BTreeMap<String, String>>>) -> KResult<BTreeMap<String, String>> {
        struct Close<'a>(&'a Inner, &'a str);
        impl Drop for Close<'_> {
            fn drop(&mut self) {
                self.0.ask_closed(self.1);
            }
        }
        let _close = Close(self, id);
        let _hold = info.hold.enter_wait();
        match tokio::time::timeout(ASK_WAIT, rx).await {
            Ok(Ok(Some(v))) => Ok(v),
            Ok(Ok(None)) => Err(err_p(ErrorCode::Invalid, &[("reason", "cancelled")])),
            _ => Err(err_p(ErrorCode::Invalid, &[("reason", "timeout")])),
        }
    }

    /// `ui.ask({ title, message?, fields })` → `{ values }` (the fields that are not secret).
    pub(crate) async fn host_ask(&self, info: &CallInfo, args: &Value) -> KResult<Value> {
        let spec = args.get(0).ok_or_else(|| invalid_params("ask"))?;
        let (title, message, fields) = parse_ask(spec)?;
        let (id, rx) = self.ask_person(info, title, message, fields.clone(), None).await?;
        let values = self.wait_answer(info, &id, rx).await?;
        Ok(json!({ "values": self.keep_answer(info, &fields, values) }))
    }

    /// Secret values into the run (`{{once:…}}`, scrubbed from what the run shows); the rest back to the plugin.
    fn keep_answer(&self, info: &CallInfo, fields: &[AskField], mut values: BTreeMap<String, String>) -> Map<String, Value> {
        let mut back = Map::new();
        let mut runs = self.runs_active.lock().unwrap();
        let active = info.run_id.as_ref().and_then(|r| runs.get_mut(r));
        let mut once = Vec::new();
        for f in fields {
            let v = values.remove(&f.name).unwrap_or_default();
            if f.secret == Some(true) {
                once.push((f.name.clone(), v));
            } else {
                back.insert(f.name.clone(), json!(v));
            }
        }
        if let Some(a) = active {
            for (k, v) in once {
                if v.len() >= 3 {
                    a.secrets.push(v.clone());
                }
                a.once.insert(k, v);
            }
        }
        back
    }

    /// `run.answer`: from the window that was asked.
    pub(crate) fn run_answer(&self, client: Option<&str>, p: RunAnswerParams) -> KResult<Value> {
        let w = {
            let mut asks = self.ext.asks.lock().unwrap();
            match asks.get(&p.ask) {
                None => return Err(err_p(ErrorCode::NotFound, &[("what", "ask")])),
                Some(w) if w.client.is_some() && w.client.as_deref() != client => return Err(denied("notYourAsk")),
                Some(_) => asks.remove(&p.ask).expect("present"),
            }
        };
        let _ = w.tx.send(p.values);
        Ok(Value::Null)
    }

    /// `stepUp` (§10.4): the answer says a second verification is needed — ask the person, send the verification
    /// request (its `{{once:…}}` carries what they typed), keep the new token. The caller then sends the original
    /// request again with the same idempotency key.
    pub(crate) async fn step_up(&self, p: &'static Plugin, info: &CallInfo, su: &Value, deadline: tokio::time::Instant) -> KResult<Vec<String>> {
        let ask = su.get("ask").ok_or_else(|| invalid_params("stepUp.ask"))?;
        let (title, message, fields) = parse_ask(ask)?;
        let (id, rx) = self.ask_person(info, title, message, fields.clone(), None).await?;
        let values = self.wait_answer(info, &id, rx).await?;
        self.keep_answer(info, &fields, values);
        let req = su.get("request").and_then(Value::as_object).ok_or_else(|| invalid_params("stepUp.request"))?;
        let sent = self.http_open_retrying(p, info, req, deadline, &[]).await?;
        let status = sent.resp.status().as_u16();
        let headers = sent.resp.headers().clone();
        let mut used = sent.used.clone();
        let (bytes, _) = crate::network::read_text_body(sent.resp, deadline).await?;
        if !(200..300).contains(&status) {
            return Err(err_p(ErrorCode::Denied, &[("reason", "stepUpFailed"), ("status", &status.to_string())]));
        }
        if let Some(cs) = su.get("captureSession") {
            self.capture_session(p, cs, &headers, &bytes, &mut used)?;
        }
        Ok(used)
    }

    pub(crate) fn step_up_needed(su: &Value, status: u16, body: &[u8]) -> bool {
        su.get("when").is_some_and(|w| matches_when(w, status, body))
    }

    /// `network.oauth({ authorizeUrl, tokenUrl, clientId, scope?, params?, redirectKey?, captureSession })` (§10.2):
    /// the person opens the external system's sign-in page from the window, the browser comes back to the host with a
    /// code, the code is exchanged here (PKCE) and the token kept. → `{ ok, status }`.
    pub(crate) async fn host_oauth(&self, p: &'static Plugin, info: &CallInfo, args: &Value) -> KResult<Value> {
        let base = self.cfg.policy.oauth_callback.clone().ok_or_else(|| err_p(ErrorCode::Unsupported, &[("method", "network.oauth")]))?;
        let o = args.get(0).and_then(Value::as_object).ok_or_else(|| invalid_params("oauth"))?;
        let s = |k: &str| o.get(k).and_then(Value::as_str).map(String::from);
        let authorize = s("authorizeUrl").ok_or_else(|| invalid_params("authorizeUrl"))?;
        let token_url = s("tokenUrl").ok_or_else(|| invalid_params("tokenUrl"))?;
        let client_id = s("clientId").ok_or_else(|| invalid_params("clientId"))?;
        let capture = o.get("captureSession").cloned().ok_or_else(|| invalid_params("captureSession"))?;
        let key = s("redirectKey").or_else(|| info.resource_id.clone()).unwrap_or_else(|| "default".into());
        if !name_ok(&key) {
            return Err(invalid_params("redirectKey"));
        }
        let mut url = reqwest::Url::parse(&authorize).map_err(|_| invalid("badUrl"))?;
        if url.scheme() != "https" && !crate::network::host_of(&authorize).is_some_and(|h| h == "localhost" || h == "127.0.0.1") {
            return Err(invalid("badScheme"));
        }
        let redirect = format!("{}/{key}", base.trim_end_matches('/'));
        let state = new_id();
        let verifier = format!("{}{}", new_id(), new_id());
        let challenge = base64url(&sha2_digest(verifier.as_bytes()));
        {
            let mut q = url.query_pairs_mut();
            q.append_pair("response_type", "code").append_pair("client_id", &client_id).append_pair("redirect_uri", &redirect).append_pair("state", &state);
            q.append_pair("code_challenge", &challenge).append_pair("code_challenge_method", "S256");
            if let Some(scope) = s("scope") {
                q.append_pair("scope", &scope);
            }
            if let Some(extra) = o.get("params").and_then(Value::as_object) {
                for (k, v) in extra {
                    q.append_pair(k, v.as_str().unwrap_or_default());
                }
            }
        }
        let (tx, rx) = oneshot::channel();
        self.ext.oauth.lock().unwrap().insert(state.clone(), tx);
        let title = o.get("title").cloned().and_then(|t| serde_json::from_value::<Label>(t).ok()).unwrap_or_else(|| Label::Text(p.manifest.name.clone()));
        let (id, answer) = self.ask_person(info, title, None, vec![], Some(url.to_string())).await?;
        struct Forget<'a>(&'a Inner, String);
        impl Drop for Forget<'_> {
            fn drop(&mut self) {
                self.0.ext.oauth.lock().unwrap().remove(&self.1);
            }
        }
        let _forget = Forget(self, state.clone());
        let code = {
            struct Close<'a>(&'a Inner, &'a str);
            impl Drop for Close<'_> {
                fn drop(&mut self) {
                    self.0.ask_closed(self.1);
                }
            }
            let _close = Close(self, &id);
            let _hold = info.hold.enter_wait();
            tokio::select! {
                r = rx => match r {
                    Ok(Ok(code)) => code,
                    Ok(Err(e)) => return Err(err_p(ErrorCode::Denied, &[("reason", "oauthRefused"), ("error", &e)])),
                    Err(_) => return Err(err_p(ErrorCode::Invalid, &[("reason", "cancelled")])),
                },
                _ = answer => return Err(err_p(ErrorCode::Invalid, &[("reason", "cancelled")])),
                _ = tokio::time::sleep(ASK_WAIT) => return Err(err_p(ErrorCode::Invalid, &[("reason", "timeout")])),
            }
        };
        let form = [("grant_type", "authorization_code"), ("code", code.as_str()), ("redirect_uri", redirect.as_str()), ("client_id", client_id.as_str()), ("code_verifier", verifier.as_str())]
            .iter()
            .map(|(k, v)| format!("{k}={}", crate::secrets::percent(v)))
            .collect::<Vec<_>>()
            .join("&");
        let mut req = Map::new();
        req.insert("method".into(), json!("POST"));
        req.insert("url".into(), json!(token_url));
        req.insert("headers".into(), json!({ "content-type": "application/x-www-form-urlencoded", "accept": "application/json" }));
        req.insert("body".into(), json!(form));
        let deadline = tokio::time::Instant::now() + Duration::from_millis(crate::network::DEFAULT_TIMEOUT_MS);
        let sent = self.http_open_retrying(p, info, &req, deadline, &[]).await?;
        let status = sent.resp.status().as_u16();
        let headers = sent.resp.headers().clone();
        let (bytes, _) = crate::network::read_text_body(sent.resp, deadline).await?;
        let mut used = vec![code.clone()];
        let captured = (200..300).contains(&status) && self.capture_session(p, &capture, &headers, &bytes, &mut used)?.1;
        Ok(json!({ "ok": captured, "status": status }))
    }

    /// `oauth.callback`: what came back with the browser (from the main process's callback address).
    pub(crate) fn oauth_callback(&self, p: OauthCallbackParams) -> KResult<Value> {
        let tx = self.ext.oauth.lock().unwrap().remove(&p.state).ok_or_else(|| err_p(ErrorCode::NotFound, &[("what", "oauthState")]))?;
        let _ = tx.send(match (p.code, p.error) {
            (Some(c), _) if !c.is_empty() => Ok(c),
            (_, e) => Err(e.unwrap_or_else(|| "noCode".into())),
        });
        Ok(Value::Null)
    }
}

fn sha2_digest(b: &[u8]) -> Vec<u8> {
    use sha2::Digest;
    sha2::Sha256::digest(b).to_vec()
}

fn parse_ask(spec: &Value) -> KResult<(Label, Option<Label>, Vec<AskField>)> {
    let title: Label = serde_json::from_value(spec.get("title").cloned().unwrap_or(Value::Null)).map_err(|_| invalid_params("title"))?;
    let message: Option<Label> = match spec.get("message") {
        None | Some(Value::Null) => None,
        Some(m) => Some(serde_json::from_value(m.clone()).map_err(|_| invalid_params("message"))?),
    };
    let fields: Vec<AskField> = serde_json::from_value(spec.get("fields").cloned().unwrap_or(json!([]))).map_err(|_| invalid_params("fields"))?;
    if fields.is_empty() {
        return Err(invalid_params("fields"));
    }
    Ok((title, message, fields))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokens_are_found_with_their_encodings() {
        let t = tokens("Bearer {{session:jb}} &p={{once:password|url}} {{once:code}}");
        let got: Vec<(&str, &str, Option<&str>)> = t.iter().map(|t| (t.kind, t.name.as_str(), t.encode.as_deref())).collect();
        assert_eq!(got, vec![("session", "jb", None), ("once", "password", Some("url")), ("once", "code", None)]);
        assert!(has_tokens("{{session:a}}") && !has_tokens("{{secret:a}}"));
    }

    #[test]
    fn step_up_matches_status_and_json() {
        let body = br#"{"error":{"code":"MFA_REQUIRED"}}"#;
        let when = json!({ "status": 403, "json": "/error/code", "equals": "MFA_REQUIRED" });
        assert!(matches_when(&when, 403, body));
        assert!(!matches_when(&when, 401, body));
        assert!(!matches_when(&json!({ "status": 403, "json": "/error/code", "equals": "X" }), 403, body));
        assert!(matches_when(&json!({ "status": 403 }), 403, b"not json"));
    }

    #[test]
    fn json_escaping_keeps_a_password_inside_its_string() {
        assert_eq!(json_escape(r#"a"b\c"#), r#"a\"b\\c"#);
        assert_eq!(base64url(&[0xfb, 0xff]), "-_8");
    }
}
