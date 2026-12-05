//! `onedesk-fake-tsa --listen <address:port> --key <hex file> --cert <DER file>`: a time-stamp service for tests only
//! (7-0 §8.7, D628). It answers each RFC 3161 request (`POST`, any path) with a token signed by the test key, so the
//! interface tests never reach a real service. It takes nothing else; `GET` answers 404.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::time::{SystemTime, UNIX_EPOCH};

fn main() -> std::process::ExitCode {
    let mut listen = None;
    let mut key = None;
    let mut cert = None;
    let mut it = std::env::args().skip(1);
    while let Some(a) = it.next() {
        match a.as_str() {
            "--listen" => listen = it.next(),
            "--key" => key = it.next(),
            "--cert" => cert = it.next(),
            other => {
                eprintln!("onedesk-fake-tsa: unknown argument {other}");
                return std::process::ExitCode::from(2);
            }
        }
    }
    let (Some(listen), Some(key), Some(cert)) = (listen, key, cert) else {
        eprintln!("usage: onedesk-fake-tsa --listen <address:port> --key <hex file> --cert <DER file>");
        return std::process::ExitCode::from(2);
    };
    let key = std::fs::read_to_string(&key).ok().and_then(|t| onedesk_formats::keys::unhex(t.trim()));
    let cert = std::fs::read(&cert).ok();
    let (Some(key), Some(cert)) = (key, cert) else {
        eprintln!("onedesk-fake-tsa: cannot read the key or the certificate");
        return std::process::ExitCode::from(1);
    };
    let l = match TcpListener::bind(&listen) {
        Ok(l) => l,
        Err(e) => {
            eprintln!("onedesk-fake-tsa: {e}");
            return std::process::ExitCode::from(1);
        }
    };
    eprintln!("onedesk-fake-tsa: listening on {}", l.local_addr().map(|a| a.to_string()).unwrap_or(listen));
    let mut serial = 1000u64;
    for s in l.incoming().flatten() {
        serial += 1;
        let (key, cert) = (key.clone(), cert.clone());
        std::thread::spawn(move || answer(s, &key, &cert, serial));
    }
    std::process::ExitCode::SUCCESS
}

fn answer(mut s: TcpStream, key: &[u8], cert: &[u8], serial: u64) {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 4096];
    let (head_end, len) = loop {
        let Ok(n) = s.read(&mut chunk) else { return };
        if n == 0 {
            return;
        }
        buf.extend_from_slice(&chunk[..n]);
        if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            let head = String::from_utf8_lossy(&buf[..i]).to_ascii_lowercase();
            let len = head.lines().find_map(|l| l.strip_prefix("content-length:").and_then(|v| v.trim().parse::<usize>().ok())).unwrap_or(0);
            break (i + 4, len);
        }
        if buf.len() > 64 * 1024 {
            return;
        }
    };
    while buf.len() < head_end + len.min(64 * 1024) {
        let Ok(n) = s.read(&mut chunk) else { return };
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&chunk[..n]);
    }
    let post = buf.starts_with(b"POST ");
    let at = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0);
    let body = if post { onedesk_formats::tsa::testing::answer(key, cert, &buf[head_end..(head_end + len).min(buf.len())], at, serial).ok() } else { None };
    let out = match body {
        Some(b) => {
            let mut o = format!("HTTP/1.1 200 OK\r\nContent-Type: application/timestamp-reply\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", b.len()).into_bytes();
            o.extend(b);
            o
        }
        None => b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_vec(),
    };
    let _ = s.write_all(&out);
}
