//! `onedesk-registry --data <dir> --listen <address:port>`: the identity registry (stage 2, design §8.5). It does not do
//! HTTPS itself: on the network it sits behind a proxy that holds the certificate; at home it listens on 127.0.0.1.

use std::path::PathBuf;

#[tokio::main]
async fn main() -> std::process::ExitCode {
    let mut data = None;
    let mut listen = None;
    let mut it = std::env::args().skip(1);
    while let Some(a) = it.next() {
        match a.as_str() {
            "--data" => data = it.next().map(PathBuf::from),
            "--listen" => listen = it.next(),
            other => {
                eprintln!("onedesk-registry: unknown argument {other}");
                return std::process::ExitCode::from(2);
            }
        }
    }
    let (Some(data), Some(listen)) = (data, listen) else {
        eprintln!("usage: onedesk-registry --data <dir> --listen <address:port>");
        return std::process::ExitCode::from(2);
    };
    let Ok(addr) = listen.parse() else {
        eprintln!("onedesk-registry: not an address: {listen}");
        return std::process::ExitCode::from(2);
    };
    let reg = match onedesk_registry::Registry::open(&data) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("onedesk-registry: {e}");
            return std::process::ExitCode::from(1);
        }
    };
    let (tx, rx) = tokio::sync::oneshot::channel();
    tokio::spawn(async move {
        if let Ok(a) = rx.await {
            eprintln!("onedesk-registry: listening on {a}");
        }
    });
    match reg.serve(addr, Some(tx)).await {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("onedesk-registry: {e}");
            std::process::ExitCode::from(1)
        }
    }
}
