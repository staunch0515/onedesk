//! Shared test helpers: temporary workspaces, the fixture plugins, and one client type that talks
//! to the kernel either in-process or over a Unix socket (same JSON lines both ways).
#![allow(dead_code)]

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[cfg(feature = "socket")]
use onedesk_kernel::transport::serve_connection;
use onedesk_kernel::transport::InProc;
use onedesk_kernel::{Kernel, KernelConfig, SandboxConfig};
use onedesk_protocol::{EventMessage, ProtocolError, Request, Response, PROTOCOL_VERSION};
use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::unix::OwnedWriteHalf;
use tokio::net::UnixStream;
use tokio::sync::{mpsc, oneshot};

pub fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/plugins")
}

pub fn test_config() -> KernelConfig {
    KernelConfig {
        sandbox: SandboxConfig {
            memory_limit: 16 * 1024 * 1024,
            sync_slice: Duration::from_millis(300),
            activate_timeout: Duration::from_secs(5),
            call_timeout: Duration::from_secs(5),
            ..SandboxConfig::default()
        },
        action_timeout: Duration::from_secs(5),
        // Never the real keychain in tests.
        secrets: onedesk_kernel::secrets::SecretStoreHandle::memory().0,
        builtin: vec![],
        plugin_idle: onedesk_kernel::DEFAULT_PLUGIN_IDLE,
        // Never the real Trash, never Finder (tests that use them set their own).
        trash_dir: Some(std::env::temp_dir().join("onedesk-test-trash-unset")),
        opener: onedesk_kernel::Opener::none(),
        mcp_wait: Duration::from_secs(5),
        ai_only: None,
        identity_dir: None,
        official: None,
        official_listing: None,
        registry: None,
        policy: onedesk_kernel::HostPolicy::default(),
        clock: onedesk_kernel::wakes::Clock::default(),
    }
}

pub struct Env {
    pub tmp: tempfile::TempDir,
    pub kernel: Arc<Kernel>,
}

impl Env {
    pub fn path(&self) -> PathBuf {
        std::fs::canonicalize(self.tmp.path()).unwrap()
    }
}

/// A kernel on a fresh temporary workspace with the given plugins folder.
pub fn open(plugins: &Path) -> Env {
    open_in(tempfile::tempdir().unwrap(), plugins)
}

/// Like `open`, in a temporary folder the caller already filled (e.g. with a plugins folder).
pub fn open_in(tmp: tempfile::TempDir, plugins: &Path) -> Env {
    open_with(tmp, plugins, test_config())
}

/// `<id>@<version>` of every package in a plugins folder (what the main process would pass as
/// built-in for its own packages, D313).
pub fn all_builtin(plugins: &Path) -> Vec<String> {
    let mut out = Vec::new();
    for id in std::fs::read_dir(plugins).into_iter().flatten().flatten() {
        for v in std::fs::read_dir(id.path()).into_iter().flatten().flatten() {
            out.push(format!("{}@{}", id.file_name().to_string_lossy(), v.file_name().to_string_lossy()));
        }
    }
    out
}

/// `test_config` with the packages of `plugins` as built-in.
pub fn config_for(plugins: &Path) -> KernelConfig {
    KernelConfig { builtin: all_builtin(plugins), ..test_config() }
}

/// Opens with the packages already in `plugins` treated as built-in (like the main process does).
pub fn open_with(tmp: tempfile::TempDir, plugins: &Path, mut cfg: KernelConfig) -> Env {
    if cfg.builtin.is_empty() {
        cfg.builtin = all_builtin(plugins);
    }
    open_exact(tmp, plugins, cfg)
}

/// Opens with exactly the given configuration (no built-in list unless `cfg` has one).
pub fn open_exact(tmp: tempfile::TempDir, plugins: &Path, mut cfg: KernelConfig) -> Env {
    // Stage 2: each test workspace is a device of its own, with its own identity folder (empty until a test makes a
    // person with `app.identityCreate`).
    if cfg.identity_dir.is_none() {
        cfg.identity_dir = Some(tmp.path().join("identity"));
    }
    let kernel = Arc::new(Kernel::open(&tmp.path().join("ws"), plugins, cfg).unwrap());
    Env { tmp, kernel }
}

/// Copies the fixture plugins plus extra generated packages into a temporary plugins folder.
/// `extra`: (id, manifest contributes JSON, main.js source).
pub fn plugins_with(dir: &Path, extra: &[(&str, Value, &str)]) -> PathBuf {
    let root = dir.join("plugins");
    copy_dir(&fixtures(), &root);
    for (id, contributes, main) in extra {
        let pkg = root.join(id).join("0.1.0");
        std::fs::create_dir_all(&pkg).unwrap();
        let m = json!({ "id": id, "version": "0.1.0", "apiVersion": "2", "name": "n", "icon": "box",
                        "main": "main.js", "contributes": contributes });
        std::fs::write(pkg.join("manifest.json"), serde_json::to_vec_pretty(&m).unwrap()).unwrap();
        std::fs::write(pkg.join("main.js"), main).unwrap();
    }
    root
}

pub fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap() {
        let e = e.unwrap();
        // macOS's `._` files on the exFAT disk come and go by themselves; they are no one's.
        if e.file_name().to_string_lossy().starts_with("._") {
            continue;
        }
        let t = to.join(e.file_name());
        if e.file_type().unwrap().is_dir() {
            copy_dir(&e.path(), &t);
        } else {
            // A file that went in between (a database's journal while it is open) is not copied.
            match std::fs::copy(e.path(), &t) {
                Err(x) if x.kind() == std::io::ErrorKind::NotFound => {}
                r => {
                    r.unwrap();
                }
            }
        }
    }
}

/* ------------------------------------------------------------------ clients */

type Pending = Arc<Mutex<HashMap<u64, oneshot::Sender<Response>>>>;

pub enum Client {
    InProc { conn: InProc, events: tokio::sync::Mutex<mpsc::UnboundedReceiver<String>> },
    Socket { write: tokio::sync::Mutex<OwnedWriteHalf>, pending: Pending, events: tokio::sync::Mutex<mpsc::UnboundedReceiver<String>> },
}

static NEXT: AtomicU64 = AtomicU64::new(1);

impl Client {
    pub fn in_proc(kernel: Arc<Kernel>) -> Client {
        let conn = InProc::new(kernel);
        let events = tokio::sync::Mutex::new(conn.events());
        Client::InProc { conn, events }
    }

    /// Serves `kernel` on a socket in a temporary folder and connects to it.
    #[cfg(feature = "socket")]
    pub async fn socket(kernel: Arc<Kernel>, dir: &Path) -> Client {
        let path = dir.join("k.sock");
        let listener = tokio::net::UnixListener::bind(&path).unwrap();
        tokio::spawn(async move {
            let (s, _) = listener.accept().await.unwrap();
            serve_connection(kernel, s).await;
        });
        Client::connect(&path).await
    }

    pub async fn connect(path: &Path) -> Client {
        let stream = UnixStream::connect(path).await.unwrap();
        let (read, write) = stream.into_split();
        let pending: Pending = Default::default();
        let (etx, erx) = mpsc::unbounded_channel();
        let p2 = pending.clone();
        tokio::spawn(async move {
            let mut lines = BufReader::new(read).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                let v: Value = serde_json::from_str(&line).unwrap();
                if v.get("id").is_some() {
                    let r: Response = serde_json::from_value(v).unwrap();
                    if let Some(tx) = p2.lock().unwrap().remove(&r.id) {
                        let _ = tx.send(r);
                    }
                } else {
                    let _ = etx.send(line);
                }
            }
            p2.lock().unwrap().clear();
        });
        Client::Socket { write: tokio::sync::Mutex::new(write), pending, events: tokio::sync::Mutex::new(erx) }
    }

    pub async fn raw(&self, line: String, id: u64) -> Response {
        match self {
            Client::InProc { conn, .. } => serde_json::from_str(&conn.line(&line).await).unwrap(),
            Client::Socket { write, pending, .. } => {
                let (tx, rx) = oneshot::channel();
                pending.lock().unwrap().insert(id, tx);
                write.lock().await.write_all(format!("{line}\n").as_bytes()).await.unwrap();
                tokio::time::timeout(Duration::from_secs(20), rx).await.expect("answer in time").expect("connection open")
            }
        }
    }

    /// A request the main process stamps as an AI client's (`actor: ai:<name>`).
    pub async fn call_ai(&self, name: &str, method: &str, params: Value) -> Result<Value, ProtocolError> {
        let id = NEXT.fetch_add(1, Ordering::SeqCst);
        let req = Request { id, method: method.into(), params, client: None, actor: Some(format!("ai:{name}")), address: None };
        let r = self.raw(serde_json::to_string(&req).unwrap(), id).await;
        match r.error {
            Some(e) => Err(e),
            None => Ok(r.result.unwrap_or(Value::Null)),
        }
    }

    pub async fn call_as(&self, client: Option<&str>, method: &str, params: Value) -> Result<Value, ProtocolError> {
        let id = NEXT.fetch_add(1, Ordering::SeqCst);
        let req = Request { id, method: method.into(), params, client: client.map(String::from), actor: None, address: None };
        let r = self.raw(serde_json::to_string(&req).unwrap(), id).await;
        assert_eq!(r.id, id);
        match r.error {
            Some(e) => Err(e),
            None => Ok(r.result.unwrap_or(Value::Null)),
        }
    }

    pub async fn call(&self, method: &str, params: Value) -> Result<Value, ProtocolError> {
        self.call_as(None, method, params).await
    }

    pub async fn ok(&self, method: &str, params: Value) -> Value {
        match self.call(method, params.clone()).await {
            Ok(v) => v,
            Err(e) => panic!("{method} {params} failed: {e:?}"),
        }
    }

    pub async fn hello(&self) {
        self.ok("hello", json!({ "protocol": PROTOCOL_VERSION })).await;
    }

    /// Waits for an event whose topic satisfies `pred`, skipping others.
    pub async fn event(&self, pred: impl Fn(&EventMessage) -> bool) -> EventMessage {
        let rx = match self {
            Client::InProc { events, .. } | Client::Socket { events, .. } => events,
        };
        let mut rx = rx.lock().await;
        let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
        loop {
            let line = tokio::time::timeout_at(deadline, rx.recv()).await.expect("event in time").expect("events open");
            let e: EventMessage = serde_json::from_str(&line).unwrap();
            if pred(&e) {
                return e;
            }
        }
    }

    /// Runs a plugin's `probe` command: `ctx.host.<method>(...args)`; returns `{ok}` or `{error}`.
    pub async fn probe(&self, plugin: &str, method: &str, args: Value) -> Value {
        let effects = self
            .ok("command.execute", json!({ "id": format!("{plugin}:probe"), "context": { "args": { "method": method, "args": args } } }))
            .await;
        serde_json::from_str(effects[0]["text"].as_str().expect("copy effect")).unwrap()
    }
}

/* ------------------------------------------------------------------ stage 1: files of format 1 */

/// A kernel like `open_with(.., config_for(plugins))` whose in-memory keychain the test keeps (to read the workspace's
/// private key, e.g. to make a file of an older format signed by it).
pub fn open_keeping_keys(tmp: tempfile::TempDir, plugins: &Path) -> (Env, Arc<onedesk_kernel::secrets::MemoryStore>) {
    let (handle, store) = onedesk_kernel::secrets::SecretStoreHandle::memory();
    let cfg = KernelConfig { secrets: handle, ..config_for(plugins) };
    (open_with(tmp, plugins, cfg), store)
}

/// The identity's private key (its seed) in a memory keychain.
pub fn identity_seed(store: &onedesk_kernel::secrets::MemoryStore) -> [u8; 32] {
    use onedesk_kernel::secrets::SecretStore;
    let account = store.accounts().into_iter().find(|a| a == onedesk_kernel::person::ROOT_ACCOUNT || a.ends_with("/#identity")).expect("an identity");
    let hex = store.get(&account).unwrap().unwrap();
    onedesk_formats::keys::unhex(&hex).unwrap().try_into().unwrap()
}

/// A package of format 2 written again as format 1 (what OneDesk wrote before stage 1): `package.json` with the
/// publisher's key and signature in it, signed by `seed` the way format 1 was (`None`: unsigned).
pub fn as_format_1(bytes: &[u8], seed: Option<[u8; 32]>) -> Vec<u8> {
    use ed25519_dalek::Signer;
    use onedesk_formats::package::{self, v1};
    let r = package::read(bytes).unwrap();
    let mut p = v1::Package::from_current(&r.pkg).unwrap();
    p.publisher_key = None;
    p.signature = None;
    if let Some(seed) = seed {
        let key = ed25519_dalek::SigningKey::from_bytes(&seed);
        p.publisher_key = Some(onedesk_formats::keys::hex(key.verifying_key().as_bytes()));
        let names: Vec<String> = r.blobs.iter().map(|(h, _)| h.clone()).collect();
        p.signature = Some(onedesk_formats::keys::hex(&key.sign(v1::message(&p, &names).as_bytes()).to_bytes()));
    }
    // Format 1's writer put package.json first, then the images (not sorted); the order does not matter to readers.
    let mut entries = vec![onedesk_formats::zip::Entry::new("package.json", serde_json::to_vec(&p).unwrap())];
    entries.extend(r.blobs.into_iter().map(|(h, b)| onedesk_formats::zip::Entry::new(format!("blobs/{h}"), b)));
    onedesk_formats::zip::write_stored(&entries)
}
