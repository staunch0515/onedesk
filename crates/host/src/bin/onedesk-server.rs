//! `onedesk-server` — the web version's host (stage 4.5, 网-3): many people's OneDesk on one Linux machine, used with
//! a browser.
//!
//! - `onedesk-server init --data <dir> --origin https://desk.example.com [--name …] [--admin …] [--listen …]
//!   [--registry …]`: a `server.json` (`web`, `plugins` and `worker` left empty: next to the program);
//! - `onedesk-server serve --data <dir>`: runs it (prints `READY` when it accepts connections);
//! - `onedesk-server admin <command> --data <dir>`: the administrator's commands (`admin help`);
//! - `onedesk-server host <command> --data <dir>`: the host (stage 7 §9): `init`, `serve`, `status`, `now`,
//!   `install`, `uninstall` (`host help`).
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
        eprintln!("usage: onedesk-server (init | serve | admin <command> | host <command>) --data <dir>");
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
        "host" => host_command(&data, args),
        "admin" => match admin::command(&data, &args) {
            Ok(out) => println!("{out}"),
            Err(e) => {
                eprintln!("onedesk-server: {e}");
                std::process::exit(1);
            }
        },
        _ => {
            eprintln!("usage: onedesk-server (init | serve | admin <command> | host <command>) --data <dir>");
            std::process::exit(2);
        }
    }
}

const HOST_HELP: &str = "onedesk-server host <command> --data <dir>
  init --name <this device's name> --box-kind <the owner's sync box kind> [--box-folder <its folder>]
       [--unlock keychain|systemd-creds|prompt|env] [--folder <a shared box folder>]... [--plugins <dir>] [--worker <path>]
       makes this host a device of its owner: they agree on their computer (A new computer wants to log in)
  serve [--plugins <dir>] [--worker <path>]   runs it (prints READY)
  status                                      what the running host is doing
  now                                         a round with every box now, then the status
  install [--into <dir>] [--no-load]          starts it by itself (launchd on a Mac, systemd on Linux)
  uninstall [--into <dir>] [--no-load]";

fn fail(e: impl std::fmt::Display) -> ! {
    eprintln!("onedesk-server: {e}");
    std::process::exit(1);
}

fn host_command(data: &std::path::Path, mut args: Vec<String>) {
    use onedesk_host::server::host;
    let sub = if args.is_empty() { String::new() } else { args.remove(0) };
    let plugins = take(&mut args, "--plugins").map(PathBuf::from);
    let worker = take(&mut args, "--worker").map(PathBuf::from);
    let rt = || tokio::runtime::Builder::new_multi_thread().enable_all().build().expect("runtime");
    match sub.as_str() {
        "init" => {
            let name = take(&mut args, "--name").unwrap_or_else(|| fail("--name is needed"));
            let box_kind = take(&mut args, "--box-kind").unwrap_or_else(|| fail("--box-kind is needed"));
            let box_folder = take(&mut args, "--box-folder");
            let default = if cfg!(target_os = "macos") { "keychain" } else { "prompt" };
            let unlock = take(&mut args, "--unlock").unwrap_or_else(|| default.into());
            let unlock = host::Unlock::parse(&unlock).unwrap_or_else(|| fail(format!("--unlock {unlock}: keychain, systemd-creds, prompt or env")));
            let mut folders = Vec::new();
            while let Some(f) = take(&mut args, "--folder") {
                folders.push(f);
            }
            if let Some(a) = args.first() {
                fail(format!("unknown argument {a}"));
            }
            let o = host::InitOptions { name, unlock, box_kind, box_folder, folders, plugins, worker };
            match rt().block_on(host::init(data, o, &host::System, &|line| println!("{line}"))) {
                Ok(v) => println!("{}", serde_json::to_string_pretty(&v).unwrap_or_default()),
                Err(e) => fail(e),
            }
        }
        "serve" => {
            if let Err(e) = rt().block_on(host::serve(data, &host::System, plugins, worker)) {
                fail(e);
            }
        }
        "status" | "now" => match host::status(data, &sub) {
            Ok(v) if args.iter().any(|a| a == "--json") => println!("{v}"),
            Ok(v) => print!("{}", host::status_text(&v)),
            Err(e) if e == "notRunning" => fail("the host is not running (onedesk-server host serve, or host install)"),
            Err(e) => fail(e),
        },
        "install" | "uninstall" => {
            let into = take(&mut args, "--into").map(PathBuf::from).unwrap_or_else(host::service_dir);
            let load = !args.iter().any(|a| a == "--no-load");
            let r = if sub == "install" {
                let exe = std::env::current_exe().unwrap_or_else(|e| fail(e));
                host::install(data, &exe, &into, load)
            } else {
                host::uninstall(data, &into, load)
            };
            match r {
                Ok(p) => println!("{} {}", if sub == "install" { "wrote" } else { "removed" }, p.display()),
                Err(e) => fail(e),
            }
        }
        _ => println!("{HOST_HELP}"),
    }
}
