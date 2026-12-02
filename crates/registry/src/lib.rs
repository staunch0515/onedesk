//! `onedesk-registry`: the identity registry, smallest form (stage 2, design §8; 服-6a). A post office notice board, not a
//! brain (原-28): it hands out identity numbers, finds a person's card by number or fingerprint, passes a new device's
//! login request on to the person's devices and the signed answer back, and keeps the latest card (so revocations are
//! seen). It keeps no private key, no password, no e-mail address; it vouches for nobody and searches no names.
//!
//! Why it need not be trusted: everything it keeps was signed by the person's root, and it cannot change a word of it.
//! It could hide a revocation (the card travels with every signature, so the next one shows it) or point a number at
//! another card (clients remember which fingerprint a number had and warn).
//!
//! Requests that write are signed by a device of the identity (服-8): header `OneDesk-Sig: <device> <time> <signature>`
//! over `onedesk-registry/1\n<METHOD> <path>\n<time>\n<SHA-256 of the body>`; the time within five minutes, each
//! signature taken once. A login request is signed by the new device itself (the request is a note it signed).
//!
//! Knows no plugin (rule 1), only the format library's cards and notes.

// A refusal is the answer itself (a small HTTP response), returned up the handlers as `Err`; boxing it buys nothing here.
#![allow(clippy::result_large_err)]

use std::collections::HashMap;
use std::net::SocketAddr;
use std::path::Path;
use std::sync::{Arc, Mutex};

use http_body_util::{BodyExt, Full};
use hyper::body::{Bytes, Incoming};
use hyper::{Method, Request, Response, StatusCode};
use onedesk_formats::card2::{self, AnyCard, Person};
use onedesk_formats::doc::Doc;
use onedesk_formats::identity::{self as notes, compact};
use onedesk_formats::keys;
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};

pub const DOMAIN: &str = "onedesk-registry/1";
/// How far a request's time may be from the registry's (ms).
pub const SKEW_MS: i64 = 5 * 60 * 1000;
/// How long a login request waits (ms).
pub const PAIR_TTL_MS: i64 = 10 * 60 * 1000;
pub const MAX_PAIRS: usize = 3;
pub const MAX_BODY: usize = card2::MAX_CARD2_BYTES as usize + 4096;
/// Per network address and hour.
pub const MAX_REGISTER_PER_HOUR: u32 = 10;
pub const MAX_PAIR_PER_HOUR: u32 = 30;

/// The bytes a request signature covers.
pub fn signed_message(method: &str, path: &str, at: i64, body: &[u8]) -> String {
    format!("{DOMAIN}\n{method} {path}\n{at}\n{}", keys::sha256_hex(body))
}

pub fn now_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

/// A new identity number: 8 Crockford Base32 characters, random.
fn new_number() -> String {
    let mut b = [0u8; 5];
    getrandom::fill(&mut b).expect("system random source");
    onedesk_formats::b32::encode_bits(&b, 8)
}

/// An identity number as typed (dashes, case, look-alikes), made canonical.
pub fn canonical_number(n: &str) -> Option<String> {
    onedesk_formats::b32::normalize(n).filter(|s| s.len() == 8)
}

struct State {
    db: Mutex<Connection>,
    seen: Mutex<HashMap<String, i64>>,
    counts: Mutex<HashMap<(String, &'static str, i64), u32>>,
}

pub struct Registry {
    state: Arc<State>,
}

type Resp = Response<Full<Bytes>>;

fn reply(status: StatusCode, v: Value) -> Resp {
    Response::builder().status(status).header("content-type", "application/json").body(Full::new(Bytes::from(v.to_string()))).expect("response")
}

fn refuse(status: StatusCode, reason: &str) -> Resp {
    reply(status, json!({ "error": reason }))
}

impl Registry {
    /// The registry kept in `dir` (one SQLite file).
    pub fn open(dir: &Path) -> rusqlite::Result<Registry> {
        std::fs::create_dir_all(dir).map_err(|e| rusqlite::Error::ToSqlConversionFailure(Box::new(e)))?;
        let db = Connection::open(dir.join("registry.db"))?;
        db.execute_batch(
            "PRAGMA journal_mode = WAL;
             CREATE TABLE IF NOT EXISTS cards (number TEXT PRIMARY KEY, root TEXT NOT NULL, card TEXT NOT NULL, updated_at INTEGER NOT NULL);
             CREATE TABLE IF NOT EXISTS roots (root TEXT PRIMARY KEY, number TEXT NOT NULL);
             CREATE TABLE IF NOT EXISTS pairs (number TEXT NOT NULL, device TEXT NOT NULL, request TEXT NOT NULL, at INTEGER NOT NULL, PRIMARY KEY (number, device));",
        )?;
        Ok(Registry { state: Arc::new(State { db: Mutex::new(db), seen: Mutex::new(HashMap::new()), counts: Mutex::new(HashMap::new()) }) })
    }

    /// Serves on `addr` until the process ends; the bound address is sent once listening.
    pub async fn serve(self, addr: SocketAddr, bound: Option<tokio::sync::oneshot::Sender<SocketAddr>>) -> std::io::Result<()> {
        let listener = tokio::net::TcpListener::bind(addr).await?;
        if let Some(tx) = bound {
            let _ = tx.send(listener.local_addr()?);
        }
        loop {
            let (stream, peer) = listener.accept().await?;
            let state = self.state.clone();
            tokio::spawn(async move {
                let io = hyper_util::rt::TokioIo::new(stream);
                let svc = hyper::service::service_fn(move |req| {
                    let state = state.clone();
                    async move { Ok::<_, std::convert::Infallible>(handle(&state, peer, req).await) }
                });
                let _ = hyper::server::conn::http1::Builder::new().serve_connection(io, svc).await;
            });
        }
    }
}

async fn handle(state: &State, peer: SocketAddr, req: Request<Incoming>) -> Resp {
    let method = req.method().clone();
    let path = req.uri().path().to_string();
    let query = req.uri().query().unwrap_or("").to_string();
    let sig = req.headers().get("onedesk-sig").and_then(|v| v.to_str().ok()).map(str::to_string);
    let body = match req.into_body().collect().await {
        Ok(b) => b.to_bytes(),
        Err(_) => return refuse(StatusCode::BAD_REQUEST, "body"),
    };
    if body.len() > MAX_BODY {
        return refuse(StatusCode::PAYLOAD_TOO_LARGE, "tooBig");
    }
    let parts: Vec<&str> = path.trim_matches('/').split('/').collect();
    let ip = peer.ip().to_string();
    let r = match (method.clone(), parts.as_slice()) {
        (Method::POST, ["v1", "register"]) => register(state, &ip, &path, sig.as_deref(), &body),
        (Method::GET, ["v1", "card"]) => card_by_fp(state, &query),
        (Method::GET, ["v1", "card", n]) => card_by_number(state, n),
        (Method::PUT, ["v1", "card", n]) => put_card(state, n, &path, sig.as_deref(), &body),
        (Method::POST, ["v1", "pair", n]) => post_pair(state, &ip, n, &body),
        (Method::GET, ["v1", "pair", n]) => list_pairs(state, n, &path, sig.as_deref()),
        (Method::DELETE, ["v1", "pair", n, d]) => delete_pair(state, n, d, &path, sig.as_deref()),
        _ => Err(refuse(StatusCode::NOT_FOUND, "notFound")),
    };
    r.unwrap_or_else(|e| e)
}

type R = Result<Resp, Resp>;

fn db_err(_: rusqlite::Error) -> Resp {
    refuse(StatusCode::INTERNAL_SERVER_ERROR, "internal")
}

fn limit(state: &State, ip: &str, what: &'static str, max: u32) -> Result<(), Resp> {
    let hour = now_ms() / 3_600_000;
    let mut c = state.counts.lock().unwrap();
    c.retain(|k, _| k.2 == hour);
    let n = c.entry((ip.to_string(), what, hour)).or_insert(0);
    *n += 1;
    if *n > max {
        return Err(refuse(StatusCode::TOO_MANY_REQUESTS, "tooMany"));
    }
    Ok(())
}

fn read_card(body: &[u8]) -> Result<Person, Resp> {
    match card2::read_any(body) {
        Ok(AnyCard::V2(p)) => Ok(p),
        _ => Err(refuse(StatusCode::BAD_REQUEST, "badCard")),
    }
}

/// Checks a request's signature: by a device of `person`, not revoked, in time, never seen before.
fn check_sig(state: &State, person: &Person, method: &str, path: &str, header: Option<&str>, body: &[u8]) -> Result<(), Resp> {
    let denied = || refuse(StatusCode::FORBIDDEN, "denied");
    let h = header.ok_or_else(denied)?;
    let mut it = h.split_whitespace();
    let (Some(device), Some(at), Some(sig)) = (it.next(), it.next(), it.next()) else { return Err(denied()) };
    let at: i64 = at.parse().map_err(|_| denied())?;
    if (now_ms() - at).abs() > SKEW_MS {
        return Err(refuse(StatusCode::FORBIDDEN, "clock"));
    }
    let (cert, _) = person.devices.values().find(|(c, _)| compact(&c.device) == compact(device)).ok_or_else(denied)?;
    if person.revoked_at("device", &cert.device).is_some_and(|r| r <= now_ms()) {
        return Err(denied());
    }
    if !keys::verify(&cert.sign_key, signed_message(method, path, at, body).as_bytes(), sig) {
        return Err(denied());
    }
    let mut seen = state.seen.lock().unwrap();
    seen.retain(|_, t| now_ms() - *t < 2 * SKEW_MS);
    if seen.insert(sig.to_string(), at).is_some() {
        return Err(refuse(StatusCode::FORBIDDEN, "replayed"));
    }
    Ok(())
}

fn stored(state: &State, number: &str) -> Result<Option<Person>, Resp> {
    let text: Option<String> = state.db.lock().unwrap().query_row("SELECT card FROM cards WHERE number = ?1", [number], |r| r.get(0)).optional().map_err(db_err)?;
    Ok(text.and_then(|t| read_card(t.as_bytes()).ok()))
}

fn number_of(n: &str) -> Result<String, Resp> {
    canonical_number(n).ok_or_else(|| refuse(StatusCode::NOT_FOUND, "unknownNumber"))
}

fn register(state: &State, ip: &str, path: &str, sig: Option<&str>, body: &[u8]) -> R {
    let p = read_card(body)?;
    check_sig(state, &p, "POST", path, sig, body)?;
    limit(state, ip, "register", MAX_REGISTER_PER_HOUR)?;
    let db = state.db.lock().unwrap();
    if let Some(n) = db.query_row("SELECT number FROM roots WHERE root = ?1", [&p.root], |r| r.get::<_, String>(0)).optional().map_err(db_err)? {
        // Registered already (a retry): the same number.
        return Ok(reply(StatusCode::OK, json!({ "number": n })));
    }
    let number = loop {
        let n = new_number();
        if db.query_row("SELECT 1 FROM cards WHERE number = ?1", [&n], |_| Ok(())).optional().map_err(db_err)?.is_none() {
            break n;
        }
    };
    db.execute("INSERT INTO cards (number, root, card, updated_at) VALUES (?1, ?2, ?3, ?4)", params![number, p.root, String::from_utf8_lossy(body), now_ms()]).map_err(db_err)?;
    db.execute("INSERT INTO roots (root, number) VALUES (?1, ?2)", params![p.root, number]).map_err(db_err)?;
    Ok(reply(StatusCode::CREATED, json!({ "number": number })))
}

fn card_json(state: &State, number: &str) -> R {
    let row: Option<String> = state.db.lock().unwrap().query_row("SELECT card FROM cards WHERE number = ?1", [number], |r| r.get(0)).optional().map_err(db_err)?;
    match row {
        Some(c) => Ok(reply(StatusCode::OK, json!({ "number": number, "card": c }))),
        None => Err(refuse(StatusCode::NOT_FOUND, "unknownNumber")),
    }
}

fn card_by_number(state: &State, n: &str) -> R {
    card_json(state, &number_of(n)?)
}

fn card_by_fp(state: &State, query: &str) -> R {
    let fp = query.split('&').find_map(|kv| kv.strip_prefix("fp=")).unwrap_or("");
    let want = compact(&fp.replace("%20", "").replace('+', ""));
    let db = state.db.lock().unwrap();
    let mut st = db.prepare("SELECT root, number FROM roots").map_err(db_err)?;
    let found = st.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))).map_err(db_err)?.flatten().find(|(r, _)| compact(r) == want).map(|(_, n)| n);
    drop(st);
    drop(db);
    match found {
        Some(n) => card_json(state, &n),
        None => Err(refuse(StatusCode::NOT_FOUND, "unknownNumber")),
    }
}

/// A newer card of the identity: it must keep every note of the stored one (an older card cannot take a revocation
/// away), or be a key change from the stored root.
fn put_card(state: &State, n: &str, path: &str, sig: Option<&str>, body: &[u8]) -> R {
    let number = number_of(n)?;
    let new = read_card(body)?;
    let old = stored(state, &number)?.ok_or_else(|| refuse(StatusCode::NOT_FOUND, "unknownNumber"))?;
    // Signed by a device of the stored card, or of the new one when the new one is the same root's or a key change
    // from it: the root signed the new card and every device on it, so its devices speak for it. A device added
    // without another device of the person at hand (a browser that used the recovery card, stage 4.5 §8.2) brings
    // its card in this way.
    if check_sig(state, &old, "PUT", path, sig, body).is_err() {
        if !new.is_or_was(&old.root) {
            return Err(refuse(StatusCode::FORBIDDEN, "denied"));
        }
        check_sig(state, &new, "PUT", path, sig, body)?;
    }
    if new.root == old.root {
        let keeps = old.devices.keys().all(|k| new.devices.contains_key(k)) && old.revoked.keys().all(|k| new.revoked.contains_key(k)) && old.previous.keys().all(|k| new.previous.contains_key(k));
        if !keeps || new.serial < old.serial {
            // Behind: the client merges with what is here and signs again.
            return Ok(reply(StatusCode::CONFLICT, json!({ "error": "stale", "card": String::from_utf8_lossy(&card2::to_bytes(&old.card)) })));
        }
    } else if !new.is_or_was(&old.root) {
        return Err(refuse(StatusCode::FORBIDDEN, "otherRoot"));
    }
    let db = state.db.lock().unwrap();
    db.execute("UPDATE cards SET root = ?2, card = ?3, updated_at = ?4 WHERE number = ?1", params![number, new.root, String::from_utf8_lossy(body), now_ms()]).map_err(db_err)?;
    db.execute("INSERT OR REPLACE INTO roots (root, number) VALUES (?1, ?2)", params![new.root, number]).map_err(db_err)?;
    Ok(reply(StatusCode::OK, json!({ "number": number })))
}

fn post_pair(state: &State, ip: &str, n: &str, body: &[u8]) -> R {
    let number = number_of(n)?;
    if stored(state, &number)?.is_none() {
        return Err(refuse(StatusCode::NOT_FOUND, "unknownNumber"));
    }
    let doc: Doc = serde_json::from_slice(body).map_err(|_| refuse(StatusCode::BAD_REQUEST, "badRequest"))?;
    let req = notes::open_pair(&doc).map_err(|_| refuse(StatusCode::BAD_REQUEST, "badRequest"))?;
    if canonical_number(&req.number).as_deref() != Some(number.as_str()) || (now_ms() - req.at).abs() > SKEW_MS {
        return Err(refuse(StatusCode::BAD_REQUEST, "badRequest"));
    }
    limit(state, ip, "pair", MAX_PAIR_PER_HOUR)?;
    let db = state.db.lock().unwrap();
    db.execute("DELETE FROM pairs WHERE at < ?1", [now_ms() - PAIR_TTL_MS]).map_err(db_err)?;
    let device = req.device();
    let waiting: i64 = db.query_row("SELECT COUNT(*) FROM pairs WHERE number = ?1 AND device != ?2", params![number, device], |r| r.get(0)).map_err(db_err)?;
    if waiting as usize >= MAX_PAIRS {
        return Err(refuse(StatusCode::TOO_MANY_REQUESTS, "tooMany"));
    }
    db.execute("INSERT OR REPLACE INTO pairs (number, device, request, at) VALUES (?1, ?2, ?3, ?4)", params![number, device, String::from_utf8_lossy(body), now_ms()]).map_err(db_err)?;
    Ok(reply(StatusCode::CREATED, json!({ "device": device })))
}

fn list_pairs(state: &State, n: &str, path: &str, sig: Option<&str>) -> R {
    let number = number_of(n)?;
    let person = stored(state, &number)?.ok_or_else(|| refuse(StatusCode::NOT_FOUND, "unknownNumber"))?;
    check_sig(state, &person, "GET", path, sig, b"")?;
    let db = state.db.lock().unwrap();
    db.execute("DELETE FROM pairs WHERE at < ?1", [now_ms() - PAIR_TTL_MS]).map_err(db_err)?;
    let mut st = db.prepare("SELECT request FROM pairs WHERE number = ?1 ORDER BY at").map_err(db_err)?;
    let list: Vec<Value> = st.query_map([&number], |r| r.get::<_, String>(0)).map_err(db_err)?.flatten().filter_map(|t| serde_json::from_str(&t).ok()).collect();
    Ok(reply(StatusCode::OK, json!({ "requests": list })))
}

fn delete_pair(state: &State, n: &str, device: &str, path: &str, sig: Option<&str>) -> R {
    let number = number_of(n)?;
    let person = stored(state, &number)?.ok_or_else(|| refuse(StatusCode::NOT_FOUND, "unknownNumber"))?;
    check_sig(state, &person, "DELETE", path, sig, b"")?;
    let db = state.db.lock().unwrap();
    let mut st = db.prepare("SELECT device FROM pairs WHERE number = ?1").map_err(db_err)?;
    let devices: Vec<String> = st.query_map([&number], |r| r.get(0)).map_err(db_err)?.flatten().collect();
    drop(st);
    for d in devices.iter().filter(|d| compact(d) == compact(&device.replace("%20", " "))) {
        db.execute("DELETE FROM pairs WHERE number = ?1 AND device = ?2", params![number, d]).map_err(db_err)?;
    }
    Ok(reply(StatusCode::OK, json!({})))
}
