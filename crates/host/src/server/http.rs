//! The little HTTP/1.1 the host program needs (stage 4.5 §8.1): one request per connection (`Connection: close`),
//! bodies only with `Content-Length`, and the WebSocket upgrade handed to tungstenite. The reverse proxy in front
//! (§0.5) speaks the full protocol to browsers; behind it this is enough, and it adds no dependency.

use std::collections::HashMap;

use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

/// Largest request head.
const MAX_HEAD: usize = 32 * 1024;

#[derive(Debug, Clone)]
pub struct Request {
    pub method: String,
    /// The path without the query.
    pub path: String,
    pub query: HashMap<String, String>,
    /// Lower-case names.
    pub headers: HashMap<String, String>,
    pub body: Vec<u8>,
}

impl Request {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.get(name).map(String::as_str)
    }

    pub fn cookie(&self, name: &str) -> Option<String> {
        self.header("cookie")?.split(';').filter_map(|kv| kv.trim().split_once('=')).find(|(k, _)| *k == name).map(|(_, v)| v.to_string())
    }

    pub fn json(&self) -> Option<serde_json::Value> {
        serde_json::from_slice(&self.body).ok()
    }

    pub fn is_websocket(&self) -> bool {
        self.header("upgrade").is_some_and(|u| u.eq_ignore_ascii_case("websocket"))
    }
}

/// Decodes `%XX` and `+`.
pub fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'%' if bytes.get(i + 1..i + 3).is_some_and(|h| h.iter().all(u8::is_ascii_hexdigit)) => {
                out.push(u8::from_str_radix(std::str::from_utf8(&bytes[i + 1..i + 3]).expect("ascii"), 16).expect("hex"));
                i += 3;
            }
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            b => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[derive(Debug)]
pub enum ReadError {
    Closed,
    Bad(&'static str),
    TooBig,
}

/// Reads one request; the body up to `max_body` bytes.
pub async fn read_request<S: AsyncRead + Unpin>(stream: &mut S, max_body: usize) -> Result<Request, ReadError> {
    let mut buf = Vec::with_capacity(2048);
    let mut chunk = [0u8; 4096];
    let head_end = loop {
        if let Some(p) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break p;
        }
        if buf.len() > MAX_HEAD {
            return Err(ReadError::TooBig);
        }
        let n = stream.read(&mut chunk).await.map_err(|_| ReadError::Closed)?;
        if n == 0 {
            return Err(ReadError::Closed);
        }
        buf.extend_from_slice(&chunk[..n]);
    };
    let head = std::str::from_utf8(&buf[..head_end]).map_err(|_| ReadError::Bad("head"))?;
    let mut lines = head.split("\r\n");
    let mut first = lines.next().unwrap_or_default().split(' ');
    let (Some(method), Some(target)) = (first.next(), first.next()) else { return Err(ReadError::Bad("line")) };
    let mut headers = HashMap::new();
    for l in lines {
        let Some((k, v)) = l.split_once(':') else { return Err(ReadError::Bad("header")) };
        headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
    }
    if headers.get("transfer-encoding").is_some_and(|t| !t.eq_ignore_ascii_case("identity")) {
        return Err(ReadError::Bad("chunked"));
    }
    let len: usize = match headers.get("content-length") {
        Some(l) => l.parse().map_err(|_| ReadError::Bad("length"))?,
        None => 0,
    };
    if len > max_body {
        return Err(ReadError::TooBig);
    }
    let mut body = buf[head_end + 4..].to_vec();
    while body.len() < len {
        let n = stream.read(&mut chunk).await.map_err(|_| ReadError::Closed)?;
        if n == 0 {
            return Err(ReadError::Closed);
        }
        body.extend_from_slice(&chunk[..n]);
    }
    body.truncate(len);
    let (path, q) = target.split_once('?').unwrap_or((target, ""));
    let query = q.split('&').filter(|kv| !kv.is_empty()).map(|kv| {
        let (k, v) = kv.split_once('=').unwrap_or((kv, ""));
        (percent_decode(k), percent_decode(v))
    });
    Ok(Request { method: method.to_string(), path: percent_decode(path), query: query.collect(), headers, body })
}

/// An answer: status, headers, body.
pub struct Response {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl Response {
    pub fn new(status: u16, content_type: &str, body: Vec<u8>) -> Response {
        Response { status, headers: vec![("content-type".into(), content_type.into())], body }
    }

    pub fn json(status: u16, v: &serde_json::Value) -> Response {
        Response::new(status, "application/json; charset=utf-8", serde_json::to_vec(v).expect("json"))
    }

    /// `{ "error": code }`: the shell words the code (D219).
    pub fn error(status: u16, code: &str) -> Response {
        Response::json(status, &serde_json::json!({ "error": code }))
    }

    pub fn with(mut self, name: &str, value: impl Into<String>) -> Response {
        self.headers.push((name.to_string(), value.into()));
        self
    }
}

fn reason(status: u16) -> &'static str {
    match status {
        101 => "Switching Protocols",
        200 => "OK",
        204 => "No Content",
        302 => "Found",
        304 => "Not Modified",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        409 => "Conflict",
        413 => "Payload Too Large",
        429 => "Too Many Requests",
        500 => "Internal Server Error",
        503 => "Service Unavailable",
        _ => "Status",
    }
}

/// Headers every answer carries (the page and its API are one origin; nothing may frame it).
const SAFETY: &[(&str, &str)] = &[
    ("x-content-type-options", "nosniff"),
    ("x-frame-options", "DENY"),
    ("referrer-policy", "no-referrer"),
    ("cache-control", "no-store"),
];

pub async fn write_response<S: AsyncWrite + Unpin>(stream: &mut S, r: Response) -> std::io::Result<()> {
    let mut head = format!("HTTP/1.1 {} {}\r\ncontent-length: {}\r\nconnection: close\r\n", r.status, reason(r.status), r.body.len());
    for (k, v) in SAFETY {
        if !r.headers.iter().any(|(n, _)| n.eq_ignore_ascii_case(k)) {
            head.push_str(&format!("{k}: {v}\r\n"));
        }
    }
    for (k, v) in &r.headers {
        if v.contains(['\r', '\n']) {
            continue;
        }
        head.push_str(&format!("{k}: {v}\r\n"));
    }
    head.push_str("\r\n");
    stream.write_all(head.as_bytes()).await?;
    stream.write_all(&r.body).await?;
    stream.flush().await
}

/// The `101` answer that accepts a WebSocket; `None` when the request is not a valid upgrade.
pub fn websocket_accept(req: &Request) -> Option<Response> {
    let key = req.header("sec-websocket-key")?;
    if req.header("sec-websocket-version") != Some("13") {
        return None;
    }
    let accept = tokio_tungstenite::tungstenite::handshake::derive_accept_key(key.as_bytes());
    Some(Response { status: 101, headers: vec![("upgrade".into(), "websocket".into()), ("connection".into(), "Upgrade".into()), ("sec-websocket-accept".into(), accept)], body: vec![] })
}

/// Writes the 101 without `connection: close`.
pub async fn write_upgrade<S: AsyncWrite + Unpin>(stream: &mut S, r: Response) -> std::io::Result<()> {
    let mut head = format!("HTTP/1.1 101 {}\r\n", reason(101));
    for (k, v) in &r.headers {
        head.push_str(&format!("{k}: {v}\r\n"));
    }
    head.push_str("\r\n");
    stream.write_all(head.as_bytes()).await?;
    stream.flush().await
}

/// The content type of a static file by its extension.
pub fn content_type(path: &str) -> &'static str {
    match path.rsplit('.').next().unwrap_or_default() {
        "html" => "text/html; charset=utf-8",
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "json" => "application/json; charset=utf-8",
        "webmanifest" => "application/manifest+json; charset=utf-8",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "ico" => "image/x-icon",
        "woff2" => "font/woff2",
        "woff" => "font/woff",
        "ttf" => "font/ttf",
        "wasm" => "application/wasm",
        "txt" => "text/plain; charset=utf-8",
        _ => "application/octet-stream",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn site_icons_get_their_types() {
        assert_eq!(content_type("site.webmanifest"), "application/manifest+json; charset=utf-8");
        assert_eq!(content_type("favicon.ico"), "image/x-icon");
        assert_eq!(content_type("favicon.svg"), "image/svg+xml");
    }

    #[tokio::test]
    async fn reads_a_request_with_query_cookies_and_body() {
        let raw = b"POST /api/x%20y?a=1&b=c%2Fd HTTP/1.1\r\nHost: h\r\nCookie: od_session=abc; other=2\r\nContent-Length: 5\r\n\r\nhello";
        let mut s: &[u8] = raw;
        let r = read_request(&mut s, 100).await.unwrap();
        assert_eq!((r.method.as_str(), r.path.as_str()), ("POST", "/api/x y"));
        assert_eq!(r.query["b"], "c/d");
        assert_eq!(r.cookie("od_session").as_deref(), Some("abc"));
        assert_eq!(r.body, b"hello");
        let mut s: &[u8] = raw;
        assert!(matches!(read_request(&mut s, 2).await, Err(ReadError::TooBig)));
        let mut s: &[u8] = b"POST / HTTP/1.1\r\nTransfer-Encoding: chunked\r\n\r\n";
        assert!(matches!(read_request(&mut s, 100).await, Err(ReadError::Bad("chunked"))));
    }

    #[tokio::test]
    async fn answers_carry_the_safety_headers_and_drop_broken_ones() {
        let mut out = Vec::new();
        write_response(&mut out, Response::error(403, "denied").with("x-bad", "a\r\nset-cookie: x")).await.unwrap();
        let text = String::from_utf8(out).unwrap();
        assert!(text.starts_with("HTTP/1.1 403 Forbidden\r\n"));
        assert!(text.contains("x-frame-options: DENY") && text.contains("cache-control: no-store"));
        assert!(!text.contains("set-cookie"), "{text}");
        assert!(text.ends_with("{\"error\":\"denied\"}"));
    }
}
