//! Stage 7 §9.8 (D842): the host program end to end, as its owner would use it — `onedesk-server host init` asks
//! through the owner's sync box (a shared folder) and the owner agrees on their computer; `host serve` opens the key
//! file by itself (here the passphrase is in the environment; on a Mac it is in the keychain), `host status` answers
//! through `host.sock`; stopped and started again it opens the same workspace. Real worker, real plugins.

use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};

use onedesk_host::{Host, HostConfig};
use serde_json::{json, Value};

/// A plugin id from `fixtures/host-plugins.json` (`folder`: the folder box, `book`: the book).
fn plugin_id(role: &str) -> String {
    let p = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/host-plugins.json");
    let v: Value = serde_json::from_str(&std::fs::read_to_string(p).unwrap()).unwrap();
    v[role].as_str().unwrap().to_string()
}
const PASSPHRASE: &str = "a long passphrase for the test host";

fn real_worker() -> PathBuf {
    let exe = std::env::current_exe().unwrap();
    let mut dirs: Vec<PathBuf> = exe.ancestors().map(Path::to_path_buf).collect();
    if let Some(t) = std::env::var_os("CARGO_TARGET_DIR") {
        dirs.push(PathBuf::from(t).join("debug"));
    }
    dirs.iter().map(|d| d.join("onedesk-worker")).find(|p| p.is_file()).expect("onedesk-worker is built (cargo build --workspace)")
}

fn plugins() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../plugins")
}

async fn ok(h: &Host, method: &str, params: Value) -> Value {
    if std::env::var("HOST_TEST_TRACE").is_ok() {
        eprintln!("-> {method}");
    }
    h.request(Some("win"), method, params.clone()).await.unwrap_or_else(|e| panic!("{method} {params}: {e:?}"))
}

fn server(data: &Path, args: &[&str]) -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_onedesk-server"));
    c.arg("host").args(args).arg("--data").arg(data).env("ONEDESK_HOST_PASSPHRASE", PASSPHRASE).env("ONEDESK_SECRET_STORE", "memory");
    c
}

/// A child process killed when the test ends, passed or not (a failing assertion must not leave a host running).
struct Kill(Option<Child>);

impl Drop for Kill {
    fn drop(&mut self) {
        if let Some(mut c) = self.0.take() {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
}

/// `host serve` until it says READY.
fn serve(data: &Path) -> Kill {
    let mut child = server(data, &["serve", "--plugins", &plugins().display().to_string(), "--worker", &real_worker().display().to_string()])
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut out = BufReader::new(child.stdout.take().unwrap());
    let mut line = String::new();
    loop {
        line.clear();
        assert!(out.read_line(&mut line).unwrap() > 0, "host serve ended before READY");
        if line.trim() == "READY" {
            break;
        }
    }
    std::thread::spawn(move || std::io::copy(&mut out, &mut std::io::sink()));
    Kill(Some(child))
}

fn stop(mut k: Kill) {
    let mut child = k.0.take().unwrap();
    let _ = Command::new("kill").arg("-TERM").arg(child.id().to_string()).status();
    let until = Instant::now() + Duration::from_secs(30);
    while Instant::now() < until {
        if child.try_wait().unwrap().is_some() {
            return;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    let _ = child.kill();
    let _ = child.wait();
    panic!("host serve did not stop on SIGTERM");
}

fn status(data: &Path, op: &str) -> Value {
    let out = server(data, &[op, "--json"]).output().unwrap();
    assert!(out.status.success(), "host {op}: {}", String::from_utf8_lossy(&out.stderr));
    serde_json::from_slice(&out.stdout).unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn host_init_pairs_through_the_owners_box_serves_and_answers_status() {
    // Never the keychain: every worker and program this test starts keeps its secrets in memory (rule 8).
    std::env::set_var("ONEDESK_SECRET_STORE", "memory");
    let tmp = tempfile::tempdir().unwrap();
    let root = std::fs::canonicalize(tmp.path()).unwrap();
    let shared = root.join("OneDesk box");
    std::fs::create_dir_all(&shared).unwrap();
    let folder = shared.display().to_string();
    let stock_box = root.join("Stock box");
    std::fs::create_dir_all(&stock_box).unwrap();
    let stock = stock_box.display().to_string();

    // The owner's computer: a person, a sync box in the shared folder, a page.
    let owner: Arc<Host> = Host::start(HostConfig {
        data_dir: root.join("owner"),
        worker_bin: real_worker(),
        builtin_plugins: Some(plugins()),
        secrets: Some(onedesk_kernel::secrets::SecretStoreHandle::memory().0),
        official: Some(onedesk_host::official::NONE.into()),
        registry: Some("off".into()),
    })
    .await
    .unwrap();
    ok(&owner, "app.identityCreate", json!({ "name": "Ann" })).await;
    ok(&owner, "plugin.grantFolder", json!({ "plugin": plugin_id("folder"), "path": folder })).await;
    let made = ok(&owner, "page.save", json!({ "target": format!("new:{}:box", plugin_id("folder")), "changes": { "name": "Ann's box", "body.folder": folder } })).await;
    let box_id = made["page"]["resourceId"].as_str().unwrap().to_string();
    ok(&owner, "sync.setup", json!({ "boxId": box_id })).await;
    ok(&owner, "sync.now", json!({})).await;

    // `host init`: asks through the box; the owner agrees, comparing the code it printed.
    let data = root.join("host-data");
    let mut init = server(
        &data,
        &["init", "--name", "Office host", "--box-kind", &format!("{}:box", plugin_id("folder")), "--box-folder", &folder, "--folder", &stock, "--unlock", "env", "--plugins", &plugins().display().to_string(), "--worker", &real_worker().display().to_string()],
    )
    .stdout(Stdio::piped())
    .stderr(Stdio::piped())
    .spawn()
    .unwrap();
    let out = BufReader::new(init.stdout.take().unwrap());
    let mut init = Kill(Some(init));
    let (tx, rx) = std::sync::mpsc::channel::<String>();
    std::thread::spawn(move || {
        for line in out.lines().map_while(Result::ok) {
            let _ = tx.send(line);
        }
    });
    let check = loop {
        let line = rx.recv_timeout(Duration::from_secs(120)).expect("host init asks through the box");
        if let Some(i) = line.find("the code is ") {
            break line[i + "the code is ".len()..].trim_end_matches('.').to_string();
        }
    };
    let until = Instant::now() + Duration::from_secs(60);
    let device = loop {
        ok(&owner, "sync.now", json!({})).await;
        let reqs = ok(&owner, "sync.pairRequests", json!({})).await;
        if let Some(d) = reqs[0]["device"].as_str() {
            assert_eq!(reqs[0]["name"].as_str().or(reqs[0]["deviceName"].as_str()), Some("Office host"), "{reqs}");
            break d.to_string();
        }
        assert!(Instant::now() < until, "the host's request never reached the owner");
        tokio::time::sleep(Duration::from_millis(500)).await;
    };
    ok(&owner, "sync.pairApprove", json!({ "device": device, "check": check })).await;
    // The host takes the workspace from the box: the owner's rounds put what it needs there.
    let until = Instant::now() + Duration::from_secs(180);
    loop {
        ok(&owner, "sync.now", json!({})).await;
        let child = init.0.as_mut().unwrap();
        if let Some(st) = child.try_wait().unwrap() {
            let mut err = String::new();
            let _ = std::io::Read::read_to_string(&mut child.stderr.take().unwrap(), &mut err);
            assert!(st.success(), "host init failed: {err}");
            break;
        }
        assert!(Instant::now() < until, "host init never joined");
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    let said: Vec<String> = rx.try_iter().collect();
    assert!(said.iter().any(|l| l.contains("\"joined\": true")), "{said:?}");

    // Nothing in the host's folder holds the key file's vault or the passphrase in the clear.
    let setup: Value = serde_json::from_slice(&std::fs::read(data.join("host/host.json")).unwrap()).unwrap();
    assert_eq!(setup["unlock"], "env");
    for e in walk(&data) {
        let bytes = std::fs::read(&e).unwrap();
        assert!(!bytes.windows(PASSPHRASE.len()).any(|w| w == PASSPHRASE.as_bytes()), "{} holds the passphrase", e.display());
    }

    // `host serve`, then `host status`: whose device it is; `host now` does a round.
    let child = serve(&data);
    let s = status(&data, "status");
    assert_eq!(s["person"], "Ann", "{s}");
    assert_eq!(s["device"], "Office host", "{s}");
    assert!(s["books"].is_array(), "{s}");
    let n = status(&data, "now");
    assert_eq!(n["person"], "Ann", "{n}");
    // The owner sees the host as one of their devices.
    let me = ok(&owner, "app.identity", json!({})).await;
    assert!(me.to_string().contains("Office host"), "{me}");
    stop(child);
    assert!(!data.join("host/host.sock").exists(), "the socket goes when the host stops");
    let gone = server(&data, &["status"]).output().unwrap();
    assert!(!gone.status.success());
    assert!(String::from_utf8_lossy(&gone.stderr).contains("not running"));

    // Started again: the same key file, the same workspace.
    let child = serve(&data);
    assert_eq!(status(&data, "status")["deviceId"], s["deviceId"]);

    // A master copy on the host (D843): Ann's book, its members page saying the master copy is the host, its shared
    // box a folder both reach. The book reaches the host through Ann's own sync box; the host connects it to its box
    // by itself and keeps it from then on.
    ok(&owner, "plugin.grantFolder", json!({ "plugin": plugin_id("folder"), "path": stock })).await;
    let place = ok(&owner, "page.save", json!({ "target": format!("new:{}:box", plugin_id("folder")), "changes": { "name": "Stock box", "body.folder": stock } })).await["page"]["resourceId"].as_str().unwrap().to_string();
    let book = ok(&owner, "page.save", json!({ "target": format!("new:{}:book", plugin_id("book")), "changes": { "name": "Stock" } })).await["page"]["resourceId"].as_str().unwrap().to_string();
    let members = ok(&owner, "page.save", json!({ "target": format!("new:{}:members?parent={book}", plugin_id("book")), "changes": { "name": "Members" } })).await["page"]["resourceId"].as_str().unwrap().to_string();
    ok(&owner, "page.save", json!({ "target": format!("resource:{members}"), "changes": { "body.people": [], "body.duties": [], "body.place": place, "body.host": s["deviceId"] } })).await;
    let applied = ok(&owner, "page.event", json!({ "target": format!("resource:{members}"), "event": "apply" })).await;
    assert!(stock_box.join(format!("{book}/share.json")).exists() || stock_box.join("share.json").exists() || walk(&stock_box).iter().any(|p| p.ends_with("share.json")), "{applied}");
    let until = Instant::now() + Duration::from_secs(120);
    let b = loop {
        ok(&owner, "sync.now", json!({})).await;
        let n = status(&data, "now");
        if let Some(b) = n["books"].as_array().and_then(|a| a.iter().find(|b| b["unit"] == book.as_str())) {
            break b.clone();
        }
        assert!(Instant::now() < until, "the book never connected on the host: {} {}", n["nowError"], n["books"]);
        tokio::time::sleep(Duration::from_millis(500)).await;
    };
    assert_eq!(b["name"], "Stock", "{b}");
    assert_eq!(b["masterHere"], true, "{b}");
    assert_eq!(b["label"], "Stock box", "{b}");
    stop(child);
    // The audit says when it started and stopped.
    let audit = std::fs::read_to_string(data.join("audit.jsonl")).unwrap_or_default();
    assert!(audit.matches("host.start").count() >= 2, "{audit}");
    owner.shutdown().await;
}

fn walk(d: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut stack = vec![d.to_path_buf()];
    while let Some(p) = stack.pop() {
        for e in std::fs::read_dir(&p).into_iter().flatten().flatten() {
            let path = e.path();
            if path.is_dir() {
                stack.push(path);
            } else if !path.extension().is_some_and(|x| x == "sock") {
                out.push(path);
            }
        }
    }
    out
}
