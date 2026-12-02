//! The administrator (stage 4.5 §7.4, 网-9): `onedesk-server admin …` on the server itself, as the service account.
//! They let people in and out, see who is on, stop someone's workers, back up and restore a person's folder. They
//! cannot log in as anyone, open anyone's key file (no vault key) or sign. Every operation goes into `audit.jsonl`
//! (append only).
//!
//! What needs the running program (who is on, stopping someone) goes through `admin.sock` in the host's data folder
//! (0600, only the service account).

use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt};

use super::config::{canonical_number, Access, Admitted, AUDIT_FILE};
use super::people::person_dir;
use super::{now_ms, Server};

pub const SOCKET: &str = "admin.sock";

/// Appends one line to the host's audit (who, what, on whom; never contents or secrets).
pub fn audit(data: &Path, by: &str, op: &str, target: &str, detail: Value) {
    use std::os::unix::fs::OpenOptionsExt;
    let line = json!({ "at": now_ms(), "by": by, "op": op, "target": target, "detail": detail });
    let f = std::fs::OpenOptions::new().create(true).append(true).mode(0o600).open(data.join(AUDIT_FILE));
    if let Ok(mut f) = f {
        let _ = writeln!(f, "{line}");
    }
}

/// The admin socket of the running program.
pub fn serve_socket(server: Arc<Server>) -> std::io::Result<tokio::task::JoinHandle<()>> {
    use std::os::unix::fs::PermissionsExt;
    let path = server.data.join(SOCKET);
    let _ = std::fs::remove_file(&path);
    let l = tokio::net::UnixListener::bind(&path)?;
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))?;
    Ok(tokio::spawn(async move {
        while let Ok((stream, _)) = l.accept().await {
            let s = server.clone();
            tokio::spawn(async move {
                let (r, mut w) = stream.into_split();
                let mut lines = tokio::io::BufReader::new(r).lines();
                while let Ok(Some(line)) = lines.next_line().await {
                    let v: Value = serde_json::from_str(&line).unwrap_or(Value::Null);
                    let answer = match v["op"].as_str() {
                        Some("online") => json!({ "online": s.online() }),
                        Some("stop") => {
                            let n = v["number"].as_str().and_then(canonical_number).unwrap_or_default();
                            let stopped = s.stop_person(&n, "admin").await;
                            json!({ "stopped": stopped })
                        }
                        Some("health") => json!({ "ok": true, "online": s.online().len() }),
                        _ => json!({ "error": "unknownOp" }),
                    };
                    if w.write_all(format!("{answer}\n").as_bytes()).await.is_err() {
                        break;
                    }
                }
            });
        }
    }))
}

/// Asks the running program (`None`: it is not running).
fn ask(data: &Path, msg: Value) -> Option<Value> {
    let mut s = std::os::unix::net::UnixStream::connect(data.join(SOCKET)).ok()?;
    writeln!(s, "{msg}").ok()?;
    let mut line = String::new();
    BufReader::new(s).read_line(&mut line).ok()?;
    serde_json::from_str(&line).ok()
}

fn copy_dir(from: &Path, to: &Path) -> std::io::Result<u64> {
    use std::os::unix::fs::DirBuilderExt;
    std::fs::DirBuilder::new().recursive(true).mode(0o700).create(to)?;
    let mut n = 0;
    for e in std::fs::read_dir(from)? {
        let e = e?;
        let name = e.file_name();
        // Sockets, locks of running processes and macOS's `._` files are not data.
        if name.to_string_lossy().starts_with("._") {
            continue;
        }
        let ft = e.file_type()?;
        let dst = to.join(&name);
        if ft.is_dir() {
            n += copy_dir(&e.path(), &dst)?;
        } else if ft.is_file() {
            std::fs::copy(e.path(), &dst)?;
            n += 1;
        }
    }
    Ok(n)
}

/// `onedesk-server admin <command> …`; what it prints is for the administrator.
pub fn command(data: &Path, args: &[String]) -> Result<String, String> {
    let arg = |i: usize| args.get(i).cloned().ok_or_else(|| format!("missing argument {}", i + 1));
    let number = |i: usize| arg(i).and_then(|n| canonical_number(&n).ok_or_else(|| format!("not an identity number: {n}")));
    let op = args.first().map(String::as_str).unwrap_or("help");
    match op {
        "add" => {
            let n = number(1)?;
            let mut a = Access::read(data);
            if a.allows(&n) {
                return Ok(format!("{n} is already let in"));
            }
            a.people.push(Admitted { number: n.clone(), label: args.get(2..).map(|r| r.join(" ")).unwrap_or_default(), added: now_ms() });
            a.write(data).map_err(|e| e.to_string())?;
            audit(data, "admin", "add", &n, json!({}));
            Ok(format!("let in {n}"))
        }
        "remove" => {
            let n = number(1)?;
            let mut a = Access::read(data);
            a.people.retain(|p| canonical_number(&p.number).as_deref() != Some(n.as_str()));
            a.write(data).map_err(|e| e.to_string())?;
            let stopped = ask(data, json!({ "op": "stop", "number": n })).is_some_and(|v| v["stopped"] == json!(true));
            audit(data, "admin", "remove", &n, json!({ "stopped": stopped }));
            Ok(format!("{n} can no longer log in{}; their folder is kept", if stopped { " (stopped)" } else { "" }))
        }
        "list" => {
            let a = Access::read(data);
            Ok(a.people.iter().map(|p| format!("{}  {}", p.number, p.label)).collect::<Vec<_>>().join("\n"))
        }
        "online" => match ask(data, json!({ "op": "online" })) {
            Some(v) => Ok(serde_json::to_string_pretty(&v["online"]).unwrap_or_default()),
            None => Err("the host program is not running".into()),
        },
        "health" => match ask(data, json!({ "op": "health" })) {
            Some(v) => Ok(v.to_string()),
            None => Err("the host program is not running".into()),
        },
        "stop" => {
            let n = number(1)?;
            match ask(data, json!({ "op": "stop", "number": n })) {
                Some(v) => {
                    audit(data, "admin", "stop", &n, json!({}));
                    Ok(if v["stopped"] == json!(true) { format!("stopped {n}") } else { format!("{n} was not running") })
                }
                None => Err("the host program is not running".into()),
            }
        }
        // A copy of the person's folder: their workspaces' databases, plugins, files, and the key file still encrypted.
        "backup" => {
            let n = number(1)?;
            let to = PathBuf::from(arg(2)?);
            if to.exists() {
                return Err(format!("{} exists", to.display()));
            }
            if ask(data, json!({ "op": "online" })).is_some_and(|v| v["online"].as_array().is_some_and(|a| a.iter().any(|p| p["number"] == json!(n)))) {
                return Err(format!("{n} is logged in: stop them first (admin stop {n})"));
            }
            let files = copy_dir(&person_dir(data, &n), &to).map_err(|e| e.to_string())?;
            audit(data, "admin", "backup", &n, json!({ "to": to.display().to_string(), "files": files }));
            Ok(format!("backed up {n}: {files} files in {}", to.display()))
        }
        "restore" => {
            let n = number(1)?;
            let from = PathBuf::from(arg(2)?);
            if !from.is_dir() {
                return Err(format!("{} is not a folder", from.display()));
            }
            if ask(data, json!({ "op": "stop", "number": n })).is_some_and(|v| v["stopped"] == json!(true)) {
                audit(data, "admin", "stop", &n, json!({ "for": "restore" }));
            }
            let dir = person_dir(data, &n);
            if dir.exists() {
                let aside = dir.with_file_name(format!("{n}.before-restore-{}", now_ms()));
                std::fs::rename(&dir, &aside).map_err(|e| e.to_string())?;
            }
            let files = copy_dir(&from, &dir).map_err(|e| e.to_string())?;
            audit(data, "admin", "restore", &n, json!({ "from": from.display().to_string(), "files": files }));
            Ok(format!("restored {n}: {files} files (the folder before is kept next to it)"))
        }
        _ => Ok("onedesk-server admin add <number> [label] | remove <number> | list | online | health | stop <number> | backup <number> <to> | restore <number> <from>".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn people_are_let_in_and_out_and_everything_is_in_the_audit() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        let s = |a: &[&str]| command(d, &a.iter().map(|x| x.to_string()).collect::<Vec<_>>());
        assert!(s(&["add", "abcd-2345", "Ann"]).unwrap().contains("ABCD2345"));
        assert!(Access::read(d).allows("ABCD2345"));
        assert!(s(&["add", "nope"]).is_err());
        assert!(s(&["list"]).unwrap().contains("ABCD2345  Ann"));
        // A person's folder is copied and put back.
        let p = person_dir(d, "ABCD2345");
        std::fs::create_dir_all(p.join("workspaces/default")).unwrap();
        std::fs::write(p.join("workspaces/default/workspace.db"), b"db").unwrap();
        std::fs::write(p.join("._junk"), b"x").unwrap();
        let backup = d.join("b1");
        assert!(s(&["backup", "ABCD2345", backup.to_str().unwrap()]).unwrap().contains("1 files"));
        std::fs::write(p.join("workspaces/default/workspace.db"), b"changed").unwrap();
        s(&["restore", "ABCD2345", backup.to_str().unwrap()]).unwrap();
        assert_eq!(std::fs::read(p.join("workspaces/default/workspace.db")).unwrap(), b"db");
        assert!(s(&["online"]).is_err(), "not running");
        s(&["remove", "ABCD2345"]).unwrap();
        assert!(!Access::read(d).allows("ABCD2345"));
        let audit = std::fs::read_to_string(d.join(AUDIT_FILE)).unwrap();
        for op in ["\"add\"", "\"backup\"", "\"restore\"", "\"remove\""] {
            assert!(audit.contains(op), "{op}");
        }
    }
}
