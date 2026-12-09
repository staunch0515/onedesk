//! The host (stage 7 §9, attachment B §8; K10, D734–D736, D842): `onedesk-server` keeps one workspace of its own — a
//! device of a person (or of an organisation), with its device key in a key file — that keeps master copies, posts
//! what members hand in, and is always on. It has no window and is never stopped for being idle.
//!
//! ```text
//! <data>/host/
//!   host.json                 what `host init` set up (name, where the key file's passphrase comes from)
//!   secrets.odkeys            the key file (as the web version's, D556)
//!   secrets.keys.json         its wraps: one for the passphrase source
//!   workspaces/, plugins/     the workspace (one worker), as on a desktop
//!   host.sock                 the running host's status socket (0600)
//! ```
//!
//! `host init` makes the workspace a device of its owner the way another computer joins (stage 5 §27): it asks
//! through the owner's own sync box and the owner agrees on their computer (“A new computer wants to log in”). The
//! kinds of box are given on the command line: nothing here knows a plugin.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use onedesk_formats::keyfile::{self, Key32, Wraps};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt};

use crate::{Host, HostConfig, WorkerExtras};

use super::{now_ms, people, write_private};

pub const DIR: &str = "host";
pub const SETUP: &str = "host.json";
pub const SOCKET: &str = "host.sock";
/// The keychain service of the passphrase (D305: debug builds keep their own).
pub const KEYCHAIN_SERVICE: &str = if cfg!(debug_assertions) { "onedesk-host-dev" } else { "onedesk-host" };
/// The systemd credential's name (`LoadCredentialEncrypted=onedesk-host:…`).
pub const CREDENTIAL: &str = "onedesk-host";
/// For tests and containers: the passphrase in the environment (`--unlock env`).
pub const PASSPHRASE_ENV: &str = "ONEDESK_HOST_PASSPHRASE";
/// How long `host init` waits for the owner to agree.
const PAIR_WAIT: Duration = Duration::from_secs(15 * 60);

/// Where the key file's passphrase comes from (attachment B §8.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Unlock {
    /// A random key in the Mac's keychain (service [`KEYCHAIN_SERVICE`], account: the host folder).
    Keychain,
    /// A random key as a systemd credential (`$CREDENTIALS_DIRECTORY/onedesk-host`).
    SystemdCreds,
    /// A passphrase typed when the host starts (Argon2id).
    Prompt,
    /// A passphrase in [`PASSPHRASE_ENV`] (tests, containers).
    Env,
}

impl Unlock {
    pub fn parse(s: &str) -> Option<Unlock> {
        match s {
            "keychain" => Some(Unlock::Keychain),
            "systemd-creds" => Some(Unlock::SystemdCreds),
            "prompt" => Some(Unlock::Prompt),
            "env" => Some(Unlock::Env),
            _ => None,
        }
    }
    fn wrap_id(self) -> &'static str {
        match self {
            Unlock::Keychain => "keychain",
            Unlock::SystemdCreds => "systemd-creds",
            Unlock::Prompt | Unlock::Env => people::PASSPHRASE,
        }
    }
}

/// `host.json`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Setup {
    /// This device's name (the owner sees it when agreeing).
    pub name: String,
    pub unlock: Unlock,
    pub created: i64,
    /// The owner's sync box this host joined through: its kind (a store plugin's) and folder, if a folder.
    pub box_kind: String,
    #[serde(default)]
    pub box_folder: Option<String>,
    /// Folders the store plugins may use here (the shared boxes that are shared folders, attachment B §8.6).
    #[serde(default)]
    pub folders: Vec<String>,
}

pub fn dir(data: &Path) -> PathBuf {
    data.join(DIR)
}

pub fn read_setup(data: &Path) -> Result<Setup, String> {
    let b = std::fs::read(dir(data).join(SETUP)).map_err(|_| "noHost".to_string())?;
    serde_json::from_slice(&b).map_err(|e| format!("host.json: {e}"))
}

fn write_setup(data: &Path, s: &Setup) -> Result<(), String> {
    write_private(&dir(data).join(SETUP), &serde_json::to_vec_pretty(s).map_err(|e| e.to_string())?).map_err(|e| e.to_string())
}

/// The keychain account of a host folder (one host per folder).
fn keychain_account(data: &Path) -> String {
    let full = std::fs::canonicalize(data).unwrap_or_else(|_| data.to_path_buf());
    format!("host:{}", full.display())
}

/// Where the passphrase or key comes from, at `init` (`new`) or when starting. `passphrase`: one already typed.
pub trait Secrets {
    /// The key kept in the keychain (`None`: none there).
    fn keychain_get(&self, account: &str) -> Result<Option<String>, String>;
    fn keychain_set(&self, account: &str, value: &str) -> Result<(), String>;
    /// A passphrase typed on the terminal.
    fn prompt(&self, question: &str) -> Result<String, String>;
}

/// The real sources: the keychain and the terminal.
pub struct System;

impl Secrets for System {
    fn keychain_get(&self, account: &str) -> Result<Option<String>, String> {
        onedesk_kernel::secrets::SecretStoreHandle::system(KEYCHAIN_SERVICE).0.get(account)
    }
    fn keychain_set(&self, account: &str, value: &str) -> Result<(), String> {
        if !cfg!(target_os = "macos") {
            return Err("noKeychain".into());
        }
        onedesk_kernel::secrets::SecretStoreHandle::system(KEYCHAIN_SERVICE).0.set(account, value)
    }
    fn prompt(&self, question: &str) -> Result<String, String> {
        use std::io::{BufRead, IsTerminal, Write};
        let tty = std::io::stdin().is_terminal();
        eprint!("{question}");
        let _ = std::io::stderr().flush();
        // No echo while typing (stty is there on the Mac and on Linux).
        if tty {
            let _ = std::process::Command::new("stty").arg("-echo").stdin(std::process::Stdio::inherit()).status();
        }
        let mut line = String::new();
        let r = std::io::stdin().lock().read_line(&mut line);
        if tty {
            let _ = std::process::Command::new("stty").arg("echo").stdin(std::process::Stdio::inherit()).status();
            eprintln!();
        }
        r.map_err(|e| e.to_string())?;
        Ok(line.trim_end_matches(['\r', '\n']).to_string())
    }
}

fn credential_key() -> Result<Key32, String> {
    let dir = std::env::var("CREDENTIALS_DIRECTORY").map_err(|_| "noCredential".to_string())?;
    let text = std::fs::read_to_string(Path::new(&dir).join(CREDENTIAL)).map_err(|_| "noCredential".to_string())?;
    Key32::from_hex(text.trim()).ok_or_else(|| "badCredential".to_string())
}

/// The key that opens the wrap, from the source `u` (at `init`: made and put there).
fn kek_for(u: Unlock, data: &Path, w: Option<&keyfile::Wrap>, src: &dyn Secrets) -> Result<Key32, String> {
    match u {
        Unlock::Keychain => {
            let account = keychain_account(data);
            match src.keychain_get(&account)? {
                Some(hex) => Key32::from_hex(&hex).ok_or_else(|| "badKeychainEntry".to_string()),
                None if w.is_none() => {
                    let k = Key32::random();
                    src.keychain_set(&account, &k.to_hex())?;
                    Ok(k)
                }
                None => Err("noKeychainEntry".into()),
            }
        }
        Unlock::SystemdCreds => credential_key(),
        Unlock::Prompt | Unlock::Env => Err("passphrase".into()),
    }
}

fn passphrase(u: Unlock, src: &dyn Secrets, twice: bool) -> Result<String, String> {
    let p = match u {
        Unlock::Env => std::env::var(PASSPHRASE_ENV).map_err(|_| format!("{PASSPHRASE_ENV} is not set"))?,
        _ => {
            let p = src.prompt("Passphrase of the host's key file: ")?;
            if twice && src.prompt("Again: ")? != p {
                return Err("passphrasesDiffer".into());
            }
            p
        }
    };
    if p.chars().count() < 8 {
        return Err("passphraseTooShort".into());
    }
    Ok(p)
}

/// Makes the key file's vault and its one wrap (at `init`).
pub fn new_vault(data: &Path, u: Unlock, src: &dyn Secrets) -> Result<Key32, String> {
    let d = dir(data);
    let vault = Key32::random();
    let wrap = match u {
        Unlock::Prompt | Unlock::Env => people::passphrase_wrap(&vault, &passphrase(u, src, true)?, now_ms())?,
        _ => {
            let kek = kek_for(u, data, None, src)?;
            keyfile::wrap(&vault, &kek, u.wrap_id(), u.wrap_id(), &keyfile::new_salt(), None, now_ms())
        }
    };
    let mut w = Wraps::default();
    w.put(wrap);
    people::write_wraps(&d, &w).map_err(|e| e.to_string())?;
    Ok(vault)
}

/// Opens the key file's vault with the source in `host.json`.
pub fn open_vault(data: &Path, setup: &Setup, src: &dyn Secrets) -> Result<Key32, String> {
    let w = people::read_wraps(&dir(data))?;
    let wrap = w.get(setup.unlock.wrap_id()).ok_or_else(|| "noWrap".to_string())?;
    match setup.unlock {
        Unlock::Prompt | Unlock::Env => people::open_with_passphrase(wrap, &passphrase(setup.unlock, src, false)?),
        u => keyfile::unwrap(wrap, &kek_for(u, data, Some(wrap), src)?).map_err(|_| "wrongKey".to_string()),
    }
}

/// The systemd credential for `--unlock systemd-creds`: a random key, encrypted by `systemd-creds` into `out`.
pub fn make_credential(out: &Path) -> Result<Key32, String> {
    use std::io::Write;
    let k = Key32::random();
    let mut child = std::process::Command::new("systemd-creds")
        .args(["encrypt", &format!("--name={CREDENTIAL}"), "-", &out.display().to_string()])
        .stdin(std::process::Stdio::piped())
        .spawn()
        .map_err(|e| format!("systemd-creds: {e}"))?;
    child.stdin.take().ok_or("systemd-creds")?.write_all(k.to_hex().as_bytes()).map_err(|e| e.to_string())?;
    let st = child.wait().map_err(|e| e.to_string())?;
    if !st.success() {
        return Err(format!("systemd-creds encrypt failed ({st})"));
    }
    Ok(k)
}

/// The host's workspace: one `Host` in `<data>/host` with the key file, never the root's methods (as the web
/// version's people, stage 4.5 §8.4).
pub async fn start(data: &Path, vault: Key32, plugins: Option<PathBuf>, worker: Option<PathBuf>) -> Result<Arc<Host>, String> {
    let d = dir(data);
    use onedesk_protocol::method_id as id;
    let refuse = [id::CREATE, id::UPGRADE, id::RECOVERY_JOIN, id::RECOVERY_CODE, id::RECOVERY_EXPORT, id::CUSTODIAN_JOIN, id::ROTATE_PREPARE, id::ROTATE, id::ORG_CREATE, id::ORG_MEMBER_ISSUE, id::ORG_MEMBER_REVOKE, id::DEVICE_REVOKE, id::LOGIN_APPROVE]
        .iter()
        .map(|m| m.to_string())
        .collect();
    let program_dir = std::env::current_exe().ok().and_then(|p| p.parent().map(Path::to_path_buf));
    let builtin = plugins.or_else(|| program_dir.as_ref().map(|p| p.join("plugins")).filter(|p| p.is_dir()));
    let cfg = HostConfig { data_dir: d.clone(), worker_bin: worker.unwrap_or_else(crate::resolve_worker_bin), builtin_plugins: builtin, secrets: None, official: None, registry: Some("off".into()) };
    let extras = WorkerExtras { vault: Some((d, vault)), args: vec![], env: vec![], refuse };
    Host::start_with(cfg, extras).await.map_err(|e| e.0)
}

async fn call(host: &Host, method: &str, params: Value) -> Result<Value, String> {
    host.request(None, method, params).await.map_err(|e| format!("{method}: {:?} {:?}", e.code, e.params))
}

/// What `host init` was asked.
pub struct InitOptions {
    pub name: String,
    pub unlock: Unlock,
    pub box_kind: String,
    pub box_folder: Option<String>,
    pub folders: Vec<String>,
    pub plugins: Option<PathBuf>,
    pub worker: Option<PathBuf>,
}

/// `host init`: the folder, the key file, the workspace waiting to join; then asks through the owner's sync box and
/// waits for them to agree (`say` tells the person at the terminal what to do).
pub async fn init(data: &Path, o: InitOptions, src: &dyn Secrets, say: &dyn Fn(&str)) -> Result<Value, String> {
    let d = dir(data);
    if d.join(SETUP).exists() {
        return Err(format!("{} exists", d.join(SETUP).display()));
    }
    let plugin = o.box_kind.split(':').next().filter(|p| !p.is_empty() && o.box_kind.contains(':')).ok_or("--box-kind <plugin>:<kind>")?.to_string();
    people::prepare(&d).map_err(|e| e.to_string())?;
    let setup = Setup { name: o.name.clone(), unlock: o.unlock, created: now_ms(), box_kind: o.box_kind.clone(), box_folder: o.box_folder.clone(), folders: o.folders.clone() };
    let vault = new_vault(data, o.unlock, src)?;
    write_setup(data, &setup)?;
    // A workspace waiting to join (stage 5 §11.2), made before the host opens it.
    if crate::workspaces::scan(&d).is_empty() {
        crate::workspaces::create_as(&d, &o.name, None, true)?;
    }
    let host = start(data, vault, o.plugins, o.worker).await?;
    let out = pair(&host, &setup, &plugin, say).await;
    host.shutdown().await;
    out
}

async fn grant(host: &Host, setup: &Setup, plugin: &str) -> Result<(), String> {
    if let Some(f) = &setup.box_folder {
        call(host, onedesk_protocol::method::PLUGIN_GRANT_FOLDER, json!({ "plugin": plugin, "path": f })).await?;
    }
    for f in &setup.folders {
        call(host, onedesk_protocol::method::PLUGIN_GRANT_FOLDER, json!({ "plugin": plugin, "path": f })).await?;
    }
    Ok(())
}

async fn pair(host: &Host, setup: &Setup, plugin: &str, say: &dyn Fn(&str)) -> Result<Value, String> {
    use onedesk_protocol::method_s5 as m;
    grant(host, setup, plugin).await?;
    let kind = &setup.box_kind;
    let started = call(host, m::SYNC_PAIR_START, json!({ "kind": kind, "deviceName": setup.name })).await?;
    let check = started["check"].as_str().unwrap_or_default();
    say(&format!(
        "Asked through the sync box. On your own computer, sync, then agree to “{}” in Settings → Identity, checking the code is {check}.",
        setup.name
    ));
    let until = std::time::Instant::now() + PAIR_WAIT;
    loop {
        let r = call(host, m::SYNC_PAIR_POLL, json!({ "kind": kind })).await?;
        if r["joined"].as_bool() == Some(true) {
            break;
        }
        if std::time::Instant::now() > until {
            return Err("noAnswer".into());
        }
        tokio::time::sleep(Duration::from_secs(2)).await;
    }
    say("Agreed. Taking the workspace from the sync box…");
    let until = std::time::Instant::now() + PAIR_WAIT;
    loop {
        let r = call(host, m::SYNC_JOIN, json!({ "kind": kind })).await?;
        if r["reopen"].as_bool() == Some(true) {
            call(host, onedesk_protocol::APP_REOPEN_WORKSPACE, json!({})).await?;
            grant(host, setup, plugin).await?;
            continue;
        }
        if r["joined"].as_bool() == Some(true) {
            break;
        }
        if std::time::Instant::now() > until {
            return Err("noKeys".into());
        }
        tokio::time::sleep(Duration::from_secs(2)).await;
    }
    let me = call(host, onedesk_protocol::method_id::IDENTITY, json!({})).await.unwrap_or(Value::Null);
    Ok(json!({ "joined": true, "person": me["person"]["name"], "device": me["thisDevice"]["name"], "deviceId": me["thisDevice"]["id"] }))
}

/// `host serve`: opens the key file, starts the workspace and keeps it running; answers `host status` on
/// `host.sock`. Prints `READY` when up. Ends on SIGTERM or Ctrl-C.
pub async fn serve(data: &Path, src: &dyn Secrets, plugins: Option<PathBuf>, worker: Option<PathBuf>) -> Result<(), String> {
    let setup = read_setup(data)?;
    let vault = open_vault(data, &setup, src)?;
    let host = start(data, vault, plugins, worker).await?;
    let plugin = setup.box_kind.split(':').next().unwrap_or_default().to_string();
    grant(&host, &setup, &plugin).await?;
    let sock = socket(data, host.clone()).map_err(|e| format!("host.sock: {e}"))?;
    super::admin::audit(data, "host", "host.start", &setup.name, json!({}));
    println!("READY");
    let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()).map_err(|e| e.to_string())?;
    tokio::select! {
        _ = tokio::signal::ctrl_c() => {}
        _ = term.recv() => {}
    }
    sock.abort();
    let _ = std::fs::remove_file(dir(data).join(SOCKET));
    host.shutdown().await;
    super::admin::audit(data, "host", "host.stop", &setup.name, json!({}));
    Ok(())
}

/// What `host status` shows: who this host is, its sync, its shared books.
async fn status_of(host: &Host) -> Value {
    let me = call(host, onedesk_protocol::method_id::IDENTITY, json!({})).await.unwrap_or(Value::Null);
    let sync = call(host, onedesk_protocol::method_s5::SYNC_STATUS, json!({})).await.unwrap_or(Value::Null);
    let books = call(host, onedesk_protocol::method_s5::SHARE_LIST, json!({})).await.unwrap_or(Value::Null);
    json!({ "person": me["person"]["name"], "device": me["thisDevice"]["name"], "deviceId": me["thisDevice"]["id"], "sync": sync, "books": books })
}

fn socket(data: &Path, host: Arc<Host>) -> std::io::Result<tokio::task::JoinHandle<()>> {
    use std::os::unix::fs::PermissionsExt;
    let path = dir(data).join(SOCKET);
    let _ = std::fs::remove_file(&path);
    let l = tokio::net::UnixListener::bind(&path)?;
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))?;
    Ok(tokio::spawn(async move {
        while let Ok((stream, _)) = l.accept().await {
            let h = host.clone();
            tokio::spawn(async move {
                let (r, mut w) = stream.into_split();
                let mut lines = tokio::io::BufReader::new(r).lines();
                while let Ok(Some(line)) = lines.next_line().await {
                    let v: Value = serde_json::from_str(&line).unwrap_or(Value::Null);
                    let answer = match v["op"].as_str() {
                        Some("status") => status_of(&h).await,
                        // A round now (sync box and shared books), then the status.
                        Some("now") => {
                            let r = call(&h, onedesk_protocol::method_s5::SYNC_NOW, json!({})).await;
                            let mut v = status_of(&h).await;
                            if let Err(e) = r {
                                v["nowError"] = json!(e);
                            }
                            v
                        }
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

/// `host status`: asks the running host (not running: says so).
pub fn status(data: &Path, op: &str) -> Result<Value, String> {
    use std::io::{BufRead, BufReader, Write};
    let path = dir(data).join(SOCKET);
    let mut s = std::os::unix::net::UnixStream::connect(&path).map_err(|_| "notRunning".to_string())?;
    s.set_read_timeout(Some(Duration::from_secs(60))).map_err(|e| e.to_string())?;
    writeln!(s, "{}", json!({ "op": op })).map_err(|e| e.to_string())?;
    let mut line = String::new();
    BufReader::new(s).read_line(&mut line).map_err(|e| e.to_string())?;
    serde_json::from_str(&line).map_err(|e| e.to_string())
}

/// Plain words for `host status`.
pub fn status_text(v: &Value) -> String {
    let mut out = format!("Host of {} (device {})\n", v["person"].as_str().unwrap_or("?"), v["device"].as_str().unwrap_or("?"));
    let s = &v["sync"];
    if let Some(at) = s["lastAt"].as_f64().map(|t| t as i64) {
        out.push_str(&format!("Own sync box: last round {}\n", ago(at)));
    }
    match v["books"].as_array() {
        Some(books) if !books.is_empty() => {
            for b in books {
                out.push_str(&format!(
                    "- {}: shared box {}{}; last round {}; {} waiting to be posted, {} posted{}\n",
                    b["name"].as_str().unwrap_or("?"),
                    b["label"].as_str().unwrap_or("?"),
                    if b["masterHere"].as_bool() == Some(true) { " (master copy here)" } else { "" },
                    b["lastRound"].as_i64().map(ago).unwrap_or_else(|| "never".into()),
                    b["waiting"].as_i64().unwrap_or(0),
                    b["posted"].as_i64().unwrap_or(0),
                    b["lastPosted"].as_i64().map(|t| format!(", last {}", ago(t))).unwrap_or_default(),
                ));
            }
        }
        _ => out.push_str("No shared books yet.\n"),
    }
    out
}

fn ago(at: i64) -> String {
    let s = ((now_ms() - at) / 1000).max(0);
    if s < 120 {
        format!("{s} s ago")
    } else if s < 7200 {
        format!("{} min ago", s / 60)
    } else {
        format!("{} h ago", s / 3600)
    }
}

/// What starts the host when the computer does (attachment B §8.2): a launchd agent on the Mac, a systemd service
/// on Linux. `into`: where it goes (tests); `None`: the usual place.
pub fn service_file(data: &Path, exe: &Path) -> (String, String) {
    let data = std::fs::canonicalize(data).unwrap_or_else(|_| data.to_path_buf());
    if cfg!(target_os = "macos") {
        let log = data.join(DIR).join("host.log");
        let plist = format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key><string>{label}</string>
  <key>ProgramArguments</key>
  <array><string>{exe}</string><string>host</string><string>serve</string><string>--data</string><string>{data}</string></array>
  <key>RunAtLoad</key><true/>
  <key>KeepAlive</key><true/>
  <key>StandardOutPath</key><string>{log}</string>
  <key>StandardErrorPath</key><string>{log}</string>
</dict>
</plist>
"#,
            label = service_label(),
            exe = xml(&exe.display().to_string()),
            data = xml(&data.display().to_string()),
            log = xml(&log.display().to_string()),
        );
        (format!("{}.plist", service_label()), plist)
    } else {
        let unit = format!(
            "[Unit]\nDescription=OneDesk host\nAfter=network-online.target\n\n[Service]\nExecStart={exe} host serve --data {data}\nLoadCredentialEncrypted={CREDENTIAL}:/etc/credstore.encrypted/{CREDENTIAL}\nRestart=on-failure\n\n[Install]\nWantedBy=multi-user.target\n",
            exe = exe.display(),
            data = data.display(),
        );
        ("onedesk-host.service".to_string(), unit)
    }
}

/// D305: debug builds use their own name.
pub fn service_label() -> &'static str {
    if cfg!(debug_assertions) {
        "org.onedesk.host-dev"
    } else {
        "org.onedesk.host"
    }
}

fn xml(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

/// The usual folder of the service file: `~/Library/LaunchAgents` (Mac), `/etc/systemd/system` (Linux).
pub fn service_dir() -> PathBuf {
    if cfg!(target_os = "macos") {
        PathBuf::from(std::env::var("HOME").unwrap_or_default()).join("Library/LaunchAgents")
    } else {
        PathBuf::from("/etc/systemd/system")
    }
}

/// `host install`: writes the service file into `into` and (when `load`) starts it.
pub fn install(data: &Path, exe: &Path, into: &Path, load: bool) -> Result<PathBuf, String> {
    read_setup(data)?;
    let (name, text) = service_file(data, exe);
    std::fs::create_dir_all(into).map_err(|e| e.to_string())?;
    let path = into.join(name);
    std::fs::write(&path, text).map_err(|e| e.to_string())?;
    if load {
        let st = if cfg!(target_os = "macos") {
            std::process::Command::new("launchctl").args(["load", "-w"]).arg(&path).status()
        } else {
            std::process::Command::new("systemctl").args(["enable", "--now", "onedesk-host.service"]).status()
        };
        if !st.map(|s| s.success()).unwrap_or(false) {
            return Err("could not start the service".into());
        }
    }
    super::admin::audit(data, "host", "host.install", &path.display().to_string(), json!({}));
    Ok(path)
}

/// `host uninstall`: stops it (when `load`) and removes the service file.
pub fn uninstall(data: &Path, into: &Path, load: bool) -> Result<PathBuf, String> {
    let (name, _) = service_file(data, Path::new(""));
    let path = into.join(name);
    if load {
        let _ = if cfg!(target_os = "macos") {
            std::process::Command::new("launchctl").args(["unload", "-w"]).arg(&path).status()
        } else {
            std::process::Command::new("systemctl").args(["disable", "--now", "onedesk-host.service"]).status()
        };
    }
    let _ = std::fs::remove_file(&path);
    super::admin::audit(data, "host", "host.uninstall", &path.display().to_string(), json!({}));
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::sync::Mutex;

    /// The keychain and the terminal, in memory.
    #[derive(Default)]
    struct Fake {
        chain: Mutex<HashMap<String, String>>,
        typed: Mutex<Vec<String>>,
    }
    impl Secrets for Fake {
        fn keychain_get(&self, a: &str) -> Result<Option<String>, String> {
            Ok(self.chain.lock().unwrap().get(a).cloned())
        }
        fn keychain_set(&self, a: &str, v: &str) -> Result<(), String> {
            self.chain.lock().unwrap().insert(a.into(), v.into());
            Ok(())
        }
        fn prompt(&self, _q: &str) -> Result<String, String> {
            Ok(self.typed.lock().unwrap().remove(0))
        }
    }

    fn setup(u: Unlock) -> Setup {
        Setup { name: "Office host".into(), unlock: u, created: 0, box_kind: "x.store:box".into(), box_folder: None, folders: vec![] }
    }

    #[test]
    fn host_keyfile_opens_from_the_keychain_a_typed_passphrase_and_a_credential_and_holds_no_key_in_the_clear() {
        let tmp = tempfile::tempdir().unwrap();
        // The keychain: a random key there, the wrap in the folder; another keychain opens nothing.
        let data = tmp.path().join("k");
        std::fs::create_dir_all(dir(&data)).unwrap();
        let src = Fake::default();
        let vault = new_vault(&data, Unlock::Keychain, &src).unwrap();
        assert_eq!(open_vault(&data, &setup(Unlock::Keychain), &src).unwrap(), vault);
        assert_eq!(open_vault(&data, &setup(Unlock::Keychain), &Fake::default()).unwrap_err(), "noKeychainEntry");
        let kek = src.chain.lock().unwrap().values().next().cloned().unwrap();
        // A passphrase typed twice; a wrong one opens nothing.
        let data2 = tmp.path().join("p");
        std::fs::create_dir_all(dir(&data2)).unwrap();
        let typed = Fake { typed: Mutex::new(vec!["correct horse".into(), "correct horse".into()]), ..Default::default() };
        let vault2 = new_vault(&data2, Unlock::Prompt, &typed).unwrap();
        typed.typed.lock().unwrap().push("correct horse".into());
        assert_eq!(open_vault(&data2, &setup(Unlock::Prompt), &typed).unwrap(), vault2);
        typed.typed.lock().unwrap().push("wrong one!".into());
        assert_eq!(open_vault(&data2, &setup(Unlock::Prompt), &typed).unwrap_err(), "wrongPassphrase");
        let short = Fake { typed: Mutex::new(vec!["short".into(), "short".into()]), ..Default::default() };
        assert_eq!(new_vault(&tmp.path().join("s"), Unlock::Prompt, &short).unwrap_err(), "passphraseTooShort");
        // The systemd credential (as systemd hands it over: a file in $CREDENTIALS_DIRECTORY).
        let data3 = tmp.path().join("c");
        std::fs::create_dir_all(dir(&data3)).unwrap();
        let creds = tmp.path().join("creds");
        std::fs::create_dir_all(&creds).unwrap();
        let k = Key32::random();
        std::fs::write(creds.join(CREDENTIAL), k.to_hex()).unwrap();
        std::env::set_var("CREDENTIALS_DIRECTORY", &creds);
        let vault3 = new_vault(&data3, Unlock::SystemdCreds, &Fake::default()).unwrap();
        assert_eq!(open_vault(&data3, &setup(Unlock::SystemdCreds), &Fake::default()).unwrap(), vault3);
        std::env::remove_var("CREDENTIALS_DIRECTORY");
        // Nothing in the folders holds a key in the clear.
        for (d, secret) in [(&data, kek), (&data, vault.to_hex()), (&data2, vault2.to_hex()), (&data3, vault3.to_hex()), (&data3, k.to_hex())] {
            for e in walk(&dir(d)) {
                let text = String::from_utf8_lossy(&std::fs::read(&e).unwrap()).to_string();
                assert!(!text.contains(&secret), "{} holds a key in the clear", e.display());
            }
        }
    }

    fn walk(d: &Path) -> Vec<PathBuf> {
        let mut out = vec![];
        for e in std::fs::read_dir(d).unwrap().flatten() {
            let p = e.path();
            if p.is_dir() {
                out.extend(walk(&p));
            } else {
                out.push(p);
            }
        }
        out
    }

    #[test]
    fn the_service_file_runs_host_serve_on_this_folder() {
        let tmp = tempfile::tempdir().unwrap();
        let data = tmp.path().join("h");
        std::fs::create_dir_all(dir(&data)).unwrap();
        write_setup(&data, &setup(Unlock::Keychain)).unwrap();
        let into = tmp.path().join("agents");
        let path = install(&data, Path::new("/Applications/OneDesk.app/Contents/MacOS/onedesk-server"), &into, false).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("onedesk-server"));
        assert!(text.contains("serve"));
        assert!(text.contains(&std::fs::canonicalize(&data).unwrap().display().to_string()));
        uninstall(&data, &into, false).unwrap();
        assert!(!path.exists());
    }
}
