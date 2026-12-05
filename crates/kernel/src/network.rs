//! `ctx.host.network.request` (kernel-design §7.5, D307–D309): http/https only; hosts from the
//! manifest or from the plugin's own resources, intersected with every `network.allow` layer;
//! redirects followed by hand (≤ 5, each hop checked); no loopback or link-local address unless
//! written out explicitly; every call audited, repeated ones per run counted.

use std::net::{IpAddr, SocketAddr};
use std::time::Duration;

use onedesk_protocol::*;
use serde_json::{json, Map, Value};

use crate::kernel::Inner;
use crate::manifest::Plugin;
use crate::pipeline::Command;
use crate::sandbox::CallInfo;
use crate::store;
use crate::util::*;

pub const MAX_BODY: usize = 8 * 1024 * 1024;
pub const MAX_REDIRECTS: usize = 5;
pub const DEFAULT_TIMEOUT_MS: u64 = 30_000;
pub const MAX_TIMEOUT_MS: u64 = 60_000;
/// Round 18 (X16): the longest `timeoutMs` while an action runs.
pub const RUN_MAX_TIMEOUT_MS: u64 = 600_000;
/// Round 18 (X16): default and longest gap between two chunks of a streamed response.
pub const DEFAULT_IDLE_MS: u64 = 120_000;
pub const MAX_IDLE_MS: u64 = 600_000;
/// Round 18 (X16): `maxBytes` of a streamed response (default / largest).
pub const STREAM_DEFAULT_BYTES: usize = MAX_BODY;
pub const STREAM_MAX_BYTES: usize = 64 * 1024 * 1024;
/// Round 18 (X16): how much of an error response a streamed `request` keeps as `body`.
pub const STREAM_KEEP: usize = 8 * 1024;
/// The configuration / environment parameter that narrows network access (§6.3).
pub const ALLOW_PARAM: &str = crate::policy::NETWORK_ALLOW;
/// D316: the methods a plugin may use.
pub const METHODS: &[&str] = &["GET", "HEAD", "POST", "PUT", "PATCH", "DELETE", "OPTIONS", "PROPFIND", "MKCOL"];
/// D316: connection-level headers the host sets, never the plugin.
/// Stage 4.5 §11.1: `x-forwarded-for` is the host's to write (the browser's real address), never a plugin's.
const FORBIDDEN_HEADERS: &[&str] = &["host", "content-length", "transfer-encoding", "connection", "x-forwarded-for"];
/// D316: dropped on a redirect to another host (with headers that carried a substituted secret).
const CREDENTIAL_HEADERS: &[&str] = &["authorization", "cookie", "proxy-authorization"];

/// The host of a URL (lower case), if it has one.
pub fn host_of(url: &str) -> Option<String> {
    reqwest::Url::parse(url.trim()).ok().and_then(|u| u.host_str().map(|h| h.trim_matches(['[', ']']).to_ascii_lowercase()))
}

/// A host pattern: `host`, `host:port`, `*.domain`.
struct Pattern {
    host: String,
    port: Option<u16>,
    wildcard: bool,
}

fn pattern(p: &str) -> Option<Pattern> {
    let p = p.trim().to_ascii_lowercase();
    if p.is_empty() {
        return None;
    }
    let (h, port) = match p.rsplit_once(':') {
        Some((h, port)) if !h.contains(':') => (h.to_string(), Some(port.parse().ok()?)),
        _ => (p.clone(), None),
    };
    match h.strip_prefix("*.") {
        Some(d) => Some(Pattern { host: d.to_string(), port, wildcard: true }),
        None => Some(Pattern { host: h, port, wildcard: false }),
    }
}

impl Pattern {
    /// D317: without a port an entry means the web ports (80, 443) only; with one, exactly it.
    fn matches(&self, host: &str, port: u16) -> bool {
        let host_ok = if self.wildcard { host.ends_with(&format!(".{}", self.host)) } else { host == self.host };
        host_ok && self.port.map_or(port == 80 || port == 443, |p| p == port)
    }
}

/// `host:port` of a URL (port: the given one, or the scheme's default) — what a granting field grants.
pub use crate::policy::host_port_of;

/// Whether some pattern of `list` matches; `explicit` = an exact (non-wildcard) entry names it.
fn match_list(list: &[String], host: &str, port: u16) -> (bool, bool) {
    let ps: Vec<Pattern> = list.iter().filter_map(|p| pattern(p)).collect();
    let any = ps.iter().any(|p| p.matches(host, port));
    let explicit = ps.iter().any(|p| !p.wildcard && p.matches(host, port));
    (any, explicit)
}

/// A `network.allow` value: one pattern per line (commas also separate).
pub use crate::policy::allow_list;

fn local_address(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v) => v.is_loopback() || v.is_link_local() || v.is_unspecified(),
        IpAddr::V6(v) => {
            v.is_loopback() || v.is_unspecified() || (v.segments()[0] & 0xffc0) == 0xfe80 || v.to_ipv4_mapped().is_some_and(|m| m.is_loopback() || m.is_link_local())
        }
    }
}

/// What `http_open` sends besides the plugin's options.
pub(crate) struct Request<'a> {
    pub default_method: &'a str,
    pub methods: &'a [&'a str],
    /// The whole call's end (name resolution, every hop, and the caller's reading of the body).
    pub deadline: tokio::time::Instant,
    /// A file sent as the request body (`transfer.upload`), instead of the options' `body`.
    pub file: Option<FileBody>,
    /// Stage 4.5 §11 (D562): headers the host adds — `Idempotency-Key`, `X-Forwarded-For`; they replace a plugin's
    /// header of the same name.
    pub added: Vec<(String, String)>,
}

/// A file sent as a request body in chunks of at most `CHUNK` bytes, counting what went out.
pub(crate) struct FileBody {
    /// Opened (and checked) once; every hop reads it again from the start (review #3).
    pub file: std::fs::File,
    pub size: u64,
    pub sent: std::sync::Arc<std::sync::atomic::AtomicU64>,
}

/// Bytes moved per read or write by `transfer` (round 8 §3: never more than 64 KB at a time).
pub const CHUNK: usize = 64 * 1024;

impl FileBody {
    async fn body(&self) -> KResult<reqwest::Body> {
        use std::io::Seek;
        let mut f = self.file.try_clone().map_err(internal)?;
        f.seek(std::io::SeekFrom::Start(0)).map_err(internal)?;
        let f = tokio::fs::File::from_std(f);
        self.sent.store(0, std::sync::atomic::Ordering::SeqCst);
        Ok(reqwest::Body::wrap(FileStream { f, sent: self.sent.clone(), buf: vec![0u8; CHUNK] }))
    }
}

/// A file as an HTTP body: one read of at most `CHUNK` bytes per frame.
struct FileStream {
    f: tokio::fs::File,
    sent: std::sync::Arc<std::sync::atomic::AtomicU64>,
    buf: Vec<u8>,
}

impl http_body::Body for FileStream {
    type Data = bytes::Bytes;
    type Error = std::io::Error;

    fn poll_frame(
        self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Option<Result<http_body::Frame<bytes::Bytes>, std::io::Error>>> {
        use std::task::Poll;
        let me = self.get_mut();
        let mut rb = tokio::io::ReadBuf::new(&mut me.buf);
        match tokio::io::AsyncRead::poll_read(std::pin::Pin::new(&mut me.f), cx, &mut rb) {
            Poll::Pending => Poll::Pending,
            Poll::Ready(Err(e)) => Poll::Ready(Some(Err(e))),
            Poll::Ready(Ok(())) if rb.filled().is_empty() => Poll::Ready(None),
            Poll::Ready(Ok(())) => {
                let chunk = bytes::Bytes::copy_from_slice(rb.filled());
                me.sent.fetch_add(chunk.len() as u64, std::sync::atomic::Ordering::SeqCst);
                Poll::Ready(Some(Ok(http_body::Frame::data(chunk))))
            }
        }
    }
}

/// The final response of `http_open`, and what the caller needs to finish the call.
pub(crate) struct Sent {
    pub resp: reqwest::Response,
    /// The host answered (for the audit).
    pub host: String,
    pub method: String,
    pub url: reqwest::Url,
    /// Secret values substituted (scrubbed from whatever goes back to the plugin).
    pub used: Vec<String>,
}

impl Sent {
    pub fn headers(&self) -> Map<String, Value> {
        headers_of(&self.resp)
    }
}

fn headers_of(resp: &reqwest::Response) -> Map<String, Value> {
    let mut out = Map::new();
    for (k, v) in resp.headers() {
        out.insert(k.as_str().to_string(), json!(String::from_utf8_lossy(v.as_bytes())));
    }
    out
}

/// An error while reading a response body: the client's own time limit is `invalid/timeout` too.
pub(crate) fn read_error(e: reqwest::Error) -> ProtocolError {
    http_error(e, None)
}

/// D368: a failed request's detail names the host at most — never the URL (path, query).
pub(crate) fn http_error(e: reqwest::Error, host: Option<&str>) -> ProtocolError {
    if e.is_timeout() {
        return err_p(ErrorCode::Invalid, &[("reason", "timeout")]);
    }
    let e = e.without_url();
    let mut text = e.to_string();
    let mut src = std::error::Error::source(&e);
    while let Some(s) = src {
        text.push_str(": ");
        text.push_str(&s.to_string());
        src = s.source();
    }
    err_d(ErrorCode::Invalid, match host {
        Some(h) => format!("{h}: {text}"),
        None => text,
    })
}

/// A refused address (round 8): `denied` with `host` = `<host>:<port>` — never the path or query.
fn refused_host(reason: &str, host: &str, port: u16) -> ProtocolError {
    err_p(ErrorCode::Denied, &[("reason", reason), ("host", &format!("{host}:{port}"))])
}

/// A response body as text, kept up to `MAX_BODY` bytes (and whether more came).
pub(crate) async fn read_text_body(mut resp: reqwest::Response, deadline: tokio::time::Instant) -> KResult<(Vec<u8>, bool)> {
    let mut bytes: Vec<u8> = Vec::new();
    loop {
        let chunk = tokio::time::timeout(deadline.saturating_duration_since(tokio::time::Instant::now()), resp.chunk())
            .await
            .map_err(|_| err_p(ErrorCode::Invalid, &[("reason", "timeout")]))?
            .map_err(read_error)?;
        let Some(c) = chunk else { break };
        let room = MAX_BODY - bytes.len();
        if c.len() > room {
            bytes.extend_from_slice(&c[..room]);
            return Ok((bytes, true));
        }
        bytes.extend_from_slice(&c);
    }
    Ok((bytes, false))
}

/// The total time limit of a request, ms (X16): up to 10 minutes while an action runs, 60 seconds
/// elsewhere; a stream defaults to the longest, anything else to 30 seconds.
pub fn request_timeout(in_run: bool, stream: bool, asked: Option<u64>) -> u64 {
    let max = if in_run { RUN_MAX_TIMEOUT_MS } else { MAX_TIMEOUT_MS };
    asked.unwrap_or(if stream { max } else { DEFAULT_TIMEOUT_MS }).clamp(1, max)
}

/// What a streamed response left: the first `STREAM_KEEP` bytes, the total, whether `maxBytes` stopped it.
pub(crate) struct Streamed {
    /// The first `STREAM_KEEP` bytes of the text, already scrubbed (review #13).
    pub head: String,
    pub total: u64,
    pub truncated: bool,
}

/// Bytes to text without ever splitting a character: an incomplete tail waits for the next block.
#[derive(Default)]
pub(crate) struct Utf8Chunks {
    tail: Vec<u8>,
}

impl Utf8Chunks {
    pub fn push(&mut self, bytes: &[u8]) -> String {
        self.tail.extend_from_slice(bytes);
        let mut out = String::new();
        let mut rest: &[u8] = &self.tail;
        loop {
            match std::str::from_utf8(rest) {
                Ok(s) => {
                    out.push_str(s);
                    rest = &[];
                    break;
                }
                Err(e) => {
                    let (good, bad) = rest.split_at(e.valid_up_to());
                    out.push_str(std::str::from_utf8(good).unwrap_or_default());
                    match e.error_len() {
                        // Only the start of a character: wait for the rest.
                        None => {
                            rest = bad;
                            break;
                        }
                        Some(n) => {
                            out.push('\u{FFFD}');
                            rest = &bad[n..];
                        }
                    }
                }
            }
        }
        self.tail = rest.to_vec();
        out
    }

    /// The end of the body: what is left is not a character.
    pub fn finish(&mut self) -> String {
        let s = String::from_utf8_lossy(&self.tail).into_owned();
        self.tail.clear();
        s
    }
}

/// Reads a response block by block (X16): each block goes to `sink` as text with the secrets of
/// this request scrubbed (a secret cut between two blocks is held back until it can be);
/// `idle` bounds the wait for each block, `deadline` the whole body, `max_bytes` its size.
pub(crate) async fn read_stream_body(
    mut resp: reqwest::Response,
    deadline: tokio::time::Instant,
    idle: Duration,
    max_bytes: usize,
    sink: Option<std::sync::Arc<crate::process::Stream>>,
    secrets: &[String],
) -> KResult<Streamed> {
    // The stream is closed however this ends, so the plugin's pump finishes.
    struct CloseOnDrop(Option<std::sync::Arc<crate::process::Stream>>);
    impl Drop for CloseOnDrop {
        fn drop(&mut self) {
            if let Some(s) = &self.0 {
                s.close();
            }
        }
    }
    let _close = CloseOnDrop(sink.clone());
    let keep = secrets.iter().filter(|s| s.len() >= 3).map(|s| s.chars().count()).max().map_or(0, |n| n - 1);
    let (mut head, mut total, mut truncated) = (String::new(), 0u64, false);
    let (mut dec, mut pending) = (Utf8Chunks::default(), String::new());
    let emit = |text: String, last: bool, pending: &mut String, head: &mut String| {
        pending.push_str(&text);
        let mut v = Value::String(std::mem::take(pending));
        crate::secrets::scrub(&mut v, secrets);
        let mut all = v.as_str().unwrap_or_default().to_string();
        let n = all.chars().count();
        // Keep the last `keep` characters back (a secret may go on in the next block).
        let cut = if last || keep == 0 {
            all.len()
        } else if n <= keep {
            0
        } else {
            all.char_indices().nth(n - keep).map_or(all.len(), |(i, _)| i)
        };
        *pending = all.split_off(cut);
        if head.len() < STREAM_KEEP {
            let mut n = (STREAM_KEEP - head.len()).min(all.len());
            while !all.is_char_boundary(n) {
                n -= 1;
            }
            head.push_str(&all[..n]);
        }
        if !all.is_empty() {
            if let Some(s) = &sink {
                s.push(Value::String(all));
            }
        }
    };
    loop {
        let left = deadline.saturating_duration_since(tokio::time::Instant::now());
        let wait = left.min(idle);
        let next = tokio::select! {
            r = tokio::time::timeout(wait, resp.chunk()) => r.map_err(|_| err_p(ErrorCode::Invalid, &[("reason", "timeout")]))?.map_err(read_error)?,
            _ = async { match &sink { Some(s) => s.stopped().await, None => std::future::pending().await } } => {
                return Err(invalid("stopped"));
            }
        };
        let Some(c) = next else { break };
        let room = max_bytes.saturating_sub(total as usize);
        let c = if c.len() > room {
            truncated = true;
            c.slice(..room)
        } else {
            c
        };
        total += c.len() as u64;
        let text = dec.push(&c);
        if !text.is_empty() {
            emit(text, false, &mut pending, &mut head);
        }
        if truncated {
            break;
        }
    }
    let rest = dec.finish();
    emit(rest, true, &mut pending, &mut head);
    Ok(Streamed { head, total, truncated })
}

impl Inner {
    /// Hosts the plugin may reach: its manifest's, and (with `fromResources`) the hosts of the
    /// granting fields of its own live resources.
    pub fn granted_hosts(&self, p: &Plugin) -> KResult<Vec<String>> {
        let Some(n) = &p.manifest.requires.network else { return Ok(vec![]) };
        let mut out = n.hosts.clone();
        // Stage 3 (§8.6): the official release place, for the plugins that fetch packages for the user to import.
        if p.manifest.requires.packages_import() {
            out.extend(self.cfg.official_listing.as_deref().and_then(host_port_of));
        }
        // 7-0 §8.3 (D630): the registry, for the plugins that ask it for a postmark.
        if n.registry {
            out.extend(self.cfg.registry.as_deref().and_then(host_port_of));
        }
        if n.from_resources {
            for k in &p.manifest.contributes.kinds {
                let fields: Vec<&String> = k.fields.iter().filter(|(_, f)| f.grants.as_deref() == Some("network")).map(|(n, _)| n).collect();
                if fields.is_empty() {
                    continue;
                }
                for r in self.read(|c| store::of_kind(c, &p.full(&k.id)))? {
                    for f in &fields {
                        if let Some(v) = r.body.get(f.as_str()) {
                            out.extend(crate::policy::granted_in(v));
                        }
                    }
                }
            }
        }
        Ok(out)
    }

    /// The `network.allow` layers in force: configuration nodes, then the call's environment chain.
    /// Each is (node id, node name, list) — D368: a refusal names the layer.
    fn allow_layers(&self, env: Option<&str>) -> KResult<Vec<(String, String, Vec<String>)>> {
        let mut layers = Vec::new();
        for r in self.read(|c| store::of_kind(c, store::KIND_CONFIG))? {
            if let Some(p) = crate::params::get(&r, ALLOW_PARAM) {
                layers.push((r.id.clone(), r.name.clone(), allow_list(&p.value)));
            }
        }
        if let Some(e) = env.and_then(|e| self.read(|c| store::get(c, e)).ok().flatten()).filter(|r| r.kind == store::KIND_ENV) {
            let mut chain = self.read(|c| store::ancestors(c, &e))?;
            chain.push(e);
            for r in chain {
                if let Some(p) = crate::params::get(&r, ALLOW_PARAM) {
                    layers.push((r.id.clone(), r.name.clone(), allow_list(&p.value)));
                }
            }
        }
        Ok(layers)
    }

    /// One hop's checks; returns the address to connect to (pinned: no second DNS answer).
    async fn check_hop(&self, granted: &[String], layers: &[(String, String, Vec<String>)], url: &reqwest::Url) -> KResult<(String, SocketAddr)> {
        if !matches!(url.scheme(), "http" | "https") {
            return Err(invalid("badScheme"));
        }
        let host = url.host_str().map(|h| h.trim_matches(['[', ']']).to_ascii_lowercase()).ok_or_else(|| invalid("badUrl"))?;
        let port = url.port_or_known_default().ok_or_else(|| invalid("badUrl"))?;
        let (ok, explicit) = match_list(granted, &host, port);
        if !ok {
            return Err(refused_host("hostNotAllowed", &host, port));
        }
        // §6.3: every layer that defines a list must contain the host; an empty list allows nothing.
        for (id, name, l) in layers {
            if !match_list(l, &host, port).0 {
                let mut e = refused_host("blockedByPolicy", &host, port);
                e.params.insert("layer".into(), id.clone());
                e.params.insert("layerName".into(), name.clone());
                return Err(e);
            }
        }
        let addrs: Vec<SocketAddr> = tokio::net::lookup_host((host.as_str(), port))
            .await
            .map_err(|_| err_p(ErrorCode::NotFound, &[("what", "host")]))?
            .collect();
        let addr = *addrs.first().ok_or_else(|| err_p(ErrorCode::NotFound, &[("what", "host")]))?;
        // D308: no loopback / link-local unless the allow list names exactly this host (or IP).
        if addrs.iter().any(|a| local_address(a.ip())) && !explicit {
            return Err(refused_host("localAddress", &host, port));
        }
        Ok((host, addr))
    }

    pub async fn host_network(&self, p: &'static Plugin, info: &CallInfo, args: &Value) -> KResult<Value> {
        let o = args.get(0).and_then(Value::as_object).ok_or_else(|| invalid_params("request"))?;
        let stream = o.get("stream").and_then(Value::as_bool).unwrap_or(false);
        // Round 18 (X16): the long limits are for actions (a run); a stream is only read in one.
        let in_run = info.run_id.is_some();
        if stream && !in_run {
            return Err(denied("notInRun"));
        }
        let timeout = request_timeout(in_run, stream, o.get("timeoutMs").and_then(Value::as_u64));
        // The action's own time budget does not run while a long request waits (as for programs).
        let _hold = (stream || timeout > MAX_TIMEOUT_MS).then(|| info.hold.enter_wait());
        let deadline = tokio::time::Instant::now() + Duration::from_millis(timeout);
        // D446: the plugin's pump waits on this stream; it is closed however the request ends
        // (also when it fails before any answer: refused, reset, closed at once).
        let sink = if stream {
            o.get("streamId").and_then(Value::as_str).map(|sid| self.procs.stream(info.run_id.as_deref().unwrap_or_default(), &p.id, sid))
        } else {
            None
        };
        struct CloseOnDrop(Option<std::sync::Arc<crate::process::Stream>>);
        impl Drop for CloseOnDrop {
            fn drop(&mut self) {
                if let Some(s) = &self.0 {
                    s.close();
                }
            }
        }
        let _close = CloseOnDrop(sink.clone());
        // Stage 4.5b (D562): a token is taken from, and a second verification read in, a whole answer only.
        if stream && (o.contains_key("captureSession") || o.contains_key("stepUp")) {
            return Err(invalid("notWithStream"));
        }
        // §11.2: one key for every try of this operation, the one after a second verification too.
        let key = (o.get("idempotent").and_then(Value::as_bool) == Some(true)).then(new_id);
        let added = self.added_headers(info, o, key.as_deref());
        let Sent { resp, mut host, mut method, mut url, mut used } = self.http_open_retrying(p, info, o, deadline, &added).await?;
        let (mut status, mut out_headers, mut raw_headers) = (resp.status().as_u16(), headers_of(&resp), resp.headers().clone());
        let mut streamed = None;
        // Review #13: what is scrubbed — the secrets as sent and in their usual encodings.
        let scrub_values = crate::secrets::with_variants(&used);
        let (mut bytes, mut truncated) = if stream {
            let idle = Duration::from_millis(o.get("idleTimeoutMs").and_then(Value::as_u64).unwrap_or(DEFAULT_IDLE_MS).clamp(1, MAX_IDLE_MS));
            let max_bytes = o.get("maxBytes").and_then(Value::as_u64).map_or(STREAM_DEFAULT_BYTES, |m| (m as usize).clamp(1, STREAM_MAX_BYTES));
            let r = read_stream_body(resp, deadline, idle, max_bytes, sink, &scrub_values).await?;
            streamed = Some(r.total);
            (r.head.into_bytes(), r.truncated)
        } else {
            read_text_body(resp, deadline).await?
        };
        // §10.4: the other side wants a second verification — do it, then this request again.
        let mut stepped = false;
        if let Some(su) = o.get("stepUp").filter(|su| Self::step_up_needed(su, status, &bytes)) {
            used.extend(self.step_up(p, info, su, deadline).await?);
            let again = self.http_open_retrying(p, info, o, deadline, &added).await?;
            (status, out_headers, raw_headers) = (again.resp.status().as_u16(), headers_of(&again.resp), again.resp.headers().clone());
            (host, method, url) = (again.host, again.method, again.url);
            used.extend(again.used);
            (bytes, truncated) = read_text_body(again.resp, deadline).await?;
            stepped = true;
        }
        // §10.1: the token goes into the host's keeping; the plugin sees `***` where it was.
        let mut session = None;
        if let Some(cs) = o.get("captureSession").filter(|_| (200..300).contains(&status)) {
            session = Some(self.capture_session(p, cs, &raw_headers, &bytes, &mut used)?);
        }
        let mut summary = json!({ "method": method, "pathLength": url.path().len() + url.query().map_or(0, |q| q.len() + 1), "status": status });
        if stream {
            summary["stream"] = json!(true);
        }
        if stepped {
            summary["stepUp"] = json!(true);
        }
        let _ = self
            .pipeline
            .execute(p.actor(), Command::CountedAudit { run: info.run_id.clone(), op: "network.request".into(), object: host, summary, failed: status >= 400, error: None })
            .await;
        self.emit(onedesk_protocol::topic2::AUDIT, None, None);
        let mut out = json!({
            "status": status,
            "headers": out_headers,
            "body": String::from_utf8_lossy(&bytes),
            "truncated": truncated,
        });
        // D629: `binary: true` — the bytes as they came, written as hex (a timestamp answer).
        if !stream && o.get("binary").and_then(Value::as_bool) == Some(true) {
            out["body"] = json!("");
            out["bodyHex"] = json!(onedesk_formats::keys::hex(&bytes));
        }
        if stepped {
            out["steppedUp"] = json!(true);
        }
        if let Some((name, captured)) = session {
            out["session"] = json!({ "name": name, "captured": captured });
        }
        if let Some(total) = streamed {
            // X16: the body went to `onChunk`; an error response keeps its first 8 KB here.
            let kept = if (200..300).contains(&status) { String::new() } else { String::from_utf8_lossy(&bytes).into_owned() };
            out["body"] = json!(kept);
            out["text"] = json!(kept);
            out["bytes"] = json!(total);
            out["streamed"] = json!(true);
        }
        // §7.5: the original value of a substituted secret (and a captured token) never reaches the plugin.
        crate::secrets::scrub(&mut out, &crate::secrets::with_variants(&used));
        Ok(out)
    }

    /// Everything `network.request` checks and does up to the final response (round 8: shared
    /// with `transfer.download` / `transfer.upload`): the plugin's network permission, method,
    /// secret substitution in the address, headers and text body, hosts and `network.allow` on
    /// every hop, redirects by hand.
    pub(crate) async fn http_open(&self, p: &'static Plugin, info: &CallInfo, o: &Map<String, Value>, r: Request<'_>) -> KResult<Sent> {
        // 7-0 §8.3 (D630): asking for the registry alone is a network permission too (only its host is granted).
        let has_network = p.manifest.requires.network.as_ref().is_some_and(|n| !n.hosts.is_empty() || n.from_resources || n.registry);
        if !has_network {
            return Err(denied("notRequested"));
        }
        let mut method = o.get("method").and_then(Value::as_str).unwrap_or(r.default_method).to_ascii_uppercase();
        if !r.methods.contains(&method.as_str()) {
            return Err(invalid("badMethod"));
        }
        let raw_url = o.get("url").and_then(Value::as_str).ok_or_else(|| invalid_params("url"))?;
        let deadline = r.deadline;
        let allowed_secrets = self.plugin_secret_names(p, info.resource_id.as_deref())?;
        let mut used = Vec::new();
        // Secrets first, then the external sessions and the values typed for this run (stage 4.5b).
        let sub = |t: &str, used: &mut Vec<String>| -> KResult<String> {
            let t = self.substitute(p, t, &allowed_secrets, used)?;
            self.substitute_ext(p, info, &t, used)
        };
        let url_text = sub(raw_url, &mut used)?;
        // (name, value, carries a substituted secret)
        let mut headers: Vec<(String, String, bool)> = Vec::new();
        if let Some(h) = o.get("headers").and_then(Value::as_object) {
            for (k, v) in h {
                if FORBIDDEN_HEADERS.contains(&k.to_ascii_lowercase().as_str()) {
                    return Err(err_p(ErrorCode::Invalid, &[("reason", "forbiddenHeader"), ("header", k)]));
                }
                let v = v.as_str().map(String::from).unwrap_or_else(|| v.to_string());
                let secret = !crate::secrets::references(&v).is_empty() || crate::ext_session::has_tokens(&v);
                headers.push((k.clone(), sub(&v, &mut used)?, secret));
            }
        }
        for (k, v) in &r.added {
            headers.retain(|(h, _, _)| !h.eq_ignore_ascii_case(k));
            headers.push((k.clone(), v.clone(), true));
        }
        let mut body = match (o.get("body"), o.get("bodyHex")) {
            _ if r.file.is_some() => None,
            // D629: bytes, written as hex (a timestamp request); nothing is substituted in them.
            (None | Some(Value::Null), Some(Value::String(h))) => Some(onedesk_formats::keys::unhex(h).ok_or_else(|| invalid("badBodyHex"))?),
            (_, Some(v)) if !v.is_null() => return Err(invalid("badBodyHex")),
            (None | Some(Value::Null), _) => None,
            (Some(Value::String(s)), _) => Some(sub(s, &mut used)?.into_bytes()),
            (Some(other), _) => Some(sub(&other.to_string(), &mut used)?.into_bytes()),
        };
        let mut file = r.file;
        let granted = self.granted_hosts(p)?;
        let layers = self.allow_layers(info.env_id.as_deref())?;
        let mut url = reqwest::Url::parse(&url_text).map_err(|_| invalid("badUrl"))?;
        let left = || deadline.saturating_duration_since(tokio::time::Instant::now());
        let mut hops = 0;
        let mut origin: Option<(String, u16)> = None;
        loop {
            // D316: name resolution counts against the same time budget.
            let (host, addr) = tokio::time::timeout(left(), self.check_hop(&granted, &layers, &url))
                .await
                .map_err(|_| err_p(ErrorCode::Invalid, &[("reason", "timeout")]))??;
            // D316: on a hop to another host (or port), credentials and substituted secrets stay behind.
            let here = (host.clone(), addr.port());
            if origin.as_ref().is_some_and(|o| o != &here) {
                headers.retain(|(k, _, secret)| !secret && !CREDENTIAL_HEADERS.contains(&k.to_ascii_lowercase().as_str()));
            }
            origin = Some(here);
            let client = reqwest::Client::builder()
                // No proxy from the environment: it would bypass the pinned address and loopback check.
                .no_proxy()
                .redirect(reqwest::redirect::Policy::none())
                .resolve(&host, addr)
                .timeout(left().max(Duration::from_millis(1)))
                .build()
                .map_err(internal)?;
            let m = reqwest::Method::from_bytes(method.as_bytes()).map_err(|_| invalid("badMethod"))?;
            let mut req = client.request(m, url.clone());
            for (k, v, _) in &headers {
                req = req.header(k, v);
            }
            if let Some(b) = &body {
                req = req.body(b.clone());
            }
            if let Some(f) = &file {
                // Opened again for every hop (a 307/308 sends the content again).
                req = req.header(reqwest::header::CONTENT_LENGTH, f.size).body(f.body().await?);
            }
            let resp = req.send().await.map_err(|e| http_error(e, Some(&host)))?;
            let status = resp.status();
            let location = resp.headers().get(reqwest::header::LOCATION).and_then(|l| l.to_str().ok()).map(String::from);
            match location {
                Some(loc) if status.is_redirection() => {
                    hops += 1;
                    if hops > MAX_REDIRECTS {
                        return Err(invalid("tooManyRedirects"));
                    }
                    url = url.join(&loc).map_err(|_| invalid("badUrl"))?;
                    if status == reqwest::StatusCode::SEE_OTHER
                        || ((status == reqwest::StatusCode::MOVED_PERMANENTLY || status == reqwest::StatusCode::FOUND) && method == "POST")
                    {
                        method = "GET".into();
                        body = None;
                        file = None;
                    }
                }
                _ => return Ok(Sent { resp, host, method, url, used }),
            }
        }
    }

    /// `EnvParam.restricted` for `network.allow`: entries an upper layer does not allow (§6.3).
    pub fn allow_restricted(&self, env: &crate::store::Row, ancestors: &[crate::store::Row]) -> bool {
        let Some(own) = crate::params::get(env, ALLOW_PARAM) else { return false };
        let mut uppers: Vec<Vec<String>> = Vec::new();
        for r in self.read(|c| store::of_kind(c, store::KIND_CONFIG)).unwrap_or_default() {
            if let Some(p) = crate::params::get(&r, ALLOW_PARAM) {
                uppers.push(allow_list(&p.value));
            }
        }
        for a in ancestors {
            if let Some(p) = crate::params::get(a, ALLOW_PARAM) {
                uppers.push(allow_list(&p.value));
            }
        }
        allow_list(&own.value).iter().any(|entry| {
            let Some(pt) = pattern(entry) else { return false };
            let probe = if pt.wildcard { format!("x.{}", pt.host) } else { pt.host.clone() };
            uppers.iter().any(|u| !match_list(u, &probe, pt.port.unwrap_or(443)).0)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_ten_minute_limit_is_for_actions_only() {
        assert_eq!(request_timeout(true, false, Some(900_000)), 600_000);
        assert_eq!(request_timeout(true, false, Some(120_000)), 120_000);
        assert_eq!(request_timeout(false, false, Some(900_000)), 60_000, "outside a run: as before");
        assert_eq!(request_timeout(false, false, Some(120_000)), 60_000);
        assert_eq!(request_timeout(true, false, None), 30_000);
        assert_eq!(request_timeout(true, true, None), 600_000, "a stream defaults to the longest");
        assert_eq!(request_timeout(true, false, Some(0)), 1);
    }

    #[test]
    fn text_is_never_cut_inside_a_character() {
        let mut d = Utf8Chunks::default();
        let bytes = "a€b".as_bytes(); // € = e2 82 ac
        assert_eq!(d.push(&bytes[..2]), "a");
        assert_eq!(d.push(&bytes[2..3]), "");
        assert_eq!(d.push(&bytes[3..]), "€b");
        assert_eq!(d.push(&[0xff, b'x']), "\u{FFFD}x", "an invalid byte is replaced");
        assert_eq!(d.push(&[0xe2, 0x82]), "");
        assert_eq!(d.finish(), "\u{FFFD}", "a half character at the end of the body");
    }

    #[test]
    fn patterns_match_hosts_ports_and_subdomains() {
        let l = vec!["api.example.com".to_string(), "*.example.org".into(), "localhost:8080".into()];
        assert_eq!(match_list(&l, "api.example.com", 443), (true, true));
        assert!(match_list(&l, "api.example.com", 80).0);
        assert!(!match_list(&l, "api.example.com", 8443).0, "no port written = 80 and 443 only (D317)");
        assert_eq!(host_port_of("http://127.0.0.1:18941/x"), Some("127.0.0.1:18941".into()));
        assert_eq!(host_port_of("https://a.example/x"), Some("a.example:443".into()));
        assert_eq!(match_list(&l, "x.example.org", 443), (true, false));
        assert!(!match_list(&l, "example.org", 443).0, "wildcard is subdomains only");
        assert_eq!(match_list(&l, "localhost", 8080), (true, true));
        assert!(!match_list(&l, "localhost", 8081).0);
        assert!(!match_list(&l, "evil.com", 443).0);
        assert_eq!(allow_list("a.com, b.com\nc.com\n"), vec!["a.com", "b.com", "c.com"]);
        assert_eq!(host_of("https://User@Api.Example.com:8443/x?y"), Some("api.example.com".into()));
        assert!(local_address("127.0.0.1".parse().unwrap()) && local_address("169.254.1.1".parse().unwrap()));
        assert!(local_address("::1".parse().unwrap()) && local_address("fe80::1".parse().unwrap()));
        assert!(!local_address("93.184.216.34".parse().unwrap()));
    }
}
