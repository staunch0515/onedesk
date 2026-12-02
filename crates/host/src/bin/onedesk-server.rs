//! `onedesk-server` — the web version's host (stage 4.5, 网-3): many people's OneDesk on one Linux machine, used with
//! a browser.
//!
//! - `onedesk-server init --data <dir> --origin https://desk.example.com [--name …] [--admin …] [--listen …]
//!   [--registry …]`: a `server.json` (`web`, `plugins` and `worker` left empty: next to the program);
//! - `onedesk-server serve --data <dir>`: runs it (prints `READY` when it accepts connections);
//! - `onedesk-server admin <command> --data <dir>`: the administrator's commands (`admin help`).
//!
//! The data folder holds `server.json`, `access.json`, `audit.jsonl`, `admin.sock` and `people/<identity number>/`.

use std::path::PathBuf;

use onedesk_host::server::{self, admin, config::ServerConfig};

fn take(args: &mut Vec<String>, name: &str) -> Option<String> {
    let i = args.iter().position(|a| a == name)?;
    let v = args.get(i + 1).cloned();
    args.drain(i..(i + 2).min(args.len()));
    v
}

fn main() {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let data = take(&mut args, "--data").map(PathBuf::from);
    let cmd = if args.is_empty() { String::new() } else { args.remove(0) };
    let Some(data) = data else {
        eprintln!("usage: onedesk-server (init | serve | admin <command>) --data <dir>");
        std::process::exit(2);
    };
    match cmd.as_str() {
        "init" => {
            let path = data.join(server::config::CONFIG_FILE);
            if path.exists() {
                eprintln!("onedesk-server: {} exists", path.display());
                std::process::exit(1);
            }
            let mut cfg = ServerConfig::default();
            if let Some(o) = take(&mut args, "--origin") {
                cfg.origin = o;
            }
            if let Some(n) = take(&mut args, "--name") {
                cfg.name = n;
            }
            if let Some(a) = take(&mut args, "--admin") {
                cfg.admin = a;
            }
            if let Some(l) = take(&mut args, "--listen") {
                cfg.listen = l;
            }
            if let Some(r) = take(&mut args, "--registry") {
                cfg.registry = r;
            }
            if let Some(a) = args.first() {
                eprintln!("onedesk-server: unknown argument {a}");
                std::process::exit(2);
            }
            if let Err(e) = cfg.check() {
                eprintln!("onedesk-server: {e}");
                std::process::exit(1);
            }
            let write = std::fs::create_dir_all(&data).and_then(|_| server::write_private(&path, &serde_json::to_vec_pretty(&cfg).expect("json")));
            if let Err(e) = write {
                eprintln!("onedesk-server: {e}");
                std::process::exit(1);
            }
            println!("wrote {}", path.display());
        }
        "serve" => {
            let cfg = match ServerConfig::read(&data) {
                Ok(c) => c,
                Err(e) => {
                    eprintln!("onedesk-server: {e} (onedesk-server init first)");
                    std::process::exit(1);
                }
            };
            let rt = tokio::runtime::Builder::new_multi_thread().enable_all().build().expect("runtime");
            if let Err(e) = rt.block_on(server::run(data, cfg)) {
                eprintln!("onedesk-server: {e}");
                std::process::exit(1);
            }
        }
        "admin" => match admin::command(&data, &args) {
            Ok(out) => println!("{out}"),
            Err(e) => {
                eprintln!("onedesk-server: {e}");
                std::process::exit(1);
            }
        },
        _ => {
            eprintln!("usage: onedesk-server (init | serve | admin <command>) --data <dir>");
            std::process::exit(2);
        }
    }
}
