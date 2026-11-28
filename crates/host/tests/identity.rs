//! Stage 2, end to end (design §1, §9): two “computers” (two data folders, each with the real worker and an in-memory
//! keychain) and a registry run in the test. A person is made on the first and registered; the second logs in with
//! the identity number, the first agrees after comparing the check code; the first revokes the second, which then
//! signs nothing more.

use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use onedesk_host::{Host, HostConfig};
use serde_json::{json, Value};

fn real_worker() -> PathBuf {
    let exe = std::env::current_exe().unwrap();
    let mut dirs: Vec<PathBuf> = exe.ancestors().map(Path::to_path_buf).collect();
    if let Some(t) = std::env::var_os("CARGO_TARGET_DIR") {
        dirs.push(PathBuf::from(t).join("debug"));
    }
    dirs.iter().map(|d| d.join("onedesk-worker")).find(|p| p.is_file()).expect("onedesk-worker is built (cargo build --workspace)")
}

async fn registry(dir: &Path) -> String {
    let reg = onedesk_registry::Registry::open(dir).unwrap();
    let (tx, rx) = tokio::sync::oneshot::channel();
    tokio::spawn(reg.serve("127.0.0.1:0".parse::<SocketAddr>().unwrap(), Some(tx)));
    format!("http://{}", rx.await.unwrap())
}

async fn computer(tmp: &Path, name: &str, reg: &str) -> Arc<Host> {
    let data = tmp.join(name);
    std::fs::create_dir_all(data.join("plugins")).unwrap();
    Host::start(HostConfig {
        data_dir: data,
        worker_bin: real_worker(),
        builtin_plugins: None,
        secrets: Some(onedesk_kernel::secrets::SecretStoreHandle::memory().0),
        official: Some(onedesk_host::official::NONE.into()),
        // Not "off": the test drives the steps itself, the minute's tick would only repeat them.
        registry: Some(reg.to_string()),
    })
    .await
    .unwrap()
}

async fn ok(h: &Host, method: &str, params: Value) -> Value {
    h.request(Some("win"), method, params.clone()).await.unwrap_or_else(|e| panic!("{method} {params}: {e:?}"))
}

fn reason(e: onedesk_protocol::ProtocolError) -> String {
    e.params.get("reason").cloned().unwrap_or_default()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_person_is_registered_a_second_computer_logs_in_and_is_revoked() {
    // The workers keep their keys in memory (each its own); never the real keychain.
    std::env::set_var("ONEDESK_SECRET_STORE", "memory");
    let tmp = tempfile::tempdir().unwrap();
    let reg = registry(&tmp.path().join("registry")).await;
    let a = computer(tmp.path(), "a", &reg).await;
    let b = computer(tmp.path(), "b", &reg).await;

    // A: a new person, registered: an identity number.
    let me = ok(&a, "app.identityCreate", json!({ "name": "Zhang", "deviceName": "Mac A" })).await;
    let number = me["person"]["number"].as_str().expect("registered").to_string();
    assert_eq!(number.len(), 8);
    let fingerprint = me["person"]["fingerprint"].as_str().unwrap().to_string();

    // B: looks the number up (it is Zhang), asks to log in, shows a check code.
    let found = ok(&b, "app.identityLookup", json!({ "number": number.to_lowercase() })).await;
    assert_eq!((found["name"].as_str(), found["fingerprint"].as_str()), (Some("Zhang"), Some(fingerprint.as_str())));
    assert_eq!(reason(b.request(Some("win"), "app.identityLookup", json!({ "number": "ZZZZZZZZ" })).await.unwrap_err()), "unknownNumber");
    let start = ok(&b, "app.loginStart", json!({ "number": number, "deviceName": "Mac B" })).await;
    let check = start["check"].as_str().unwrap().to_string();
    assert_eq!(ok(&b, "app.loginPoll", json!({})).await["waiting"], true);

    // A sees the request with the same check code; a wrong code is refused; the right one admits B.
    let list = ok(&a, "app.loginRequests", json!({})).await;
    assert_eq!(list.as_array().unwrap().len(), 1);
    assert_eq!(list[0]["check"].as_str(), Some(check.as_str()));
    let device_b = list[0]["device"].as_str().unwrap().to_string();
    assert_eq!(reason(a.request(Some("win"), "app.loginApprove", json!({ "device": device_b, "check": "0000-0000-0000" })).await.unwrap_err()), "changedSinceInspect");
    let after = ok(&a, "app.loginApprove", json!({ "device": device_b, "check": check })).await;
    assert_eq!(after["person"]["devices"].as_array().unwrap().len(), 2);
    assert_eq!(ok(&a, "app.loginRequests", json!({})).await.as_array().unwrap().len(), 0);

    // B: logged in, the same person, not one that can agree; it can sign (a workspace's identity says so).
    let joined = ok(&b, "app.loginPoll", json!({})).await;
    assert_eq!((joined["person"]["fingerprint"].as_str(), joined["person"]["custodian"].clone(), joined["waiting"].clone()), (Some(fingerprint.as_str()), json!(false), json!(false)), "{joined}");
    assert_eq!(ok(&b, "identity.get", json!({})).await["person"]["fingerprint"].as_str(), Some(fingerprint.as_str()));

    // A revokes B; the card goes up; B takes it in from the registry and is revoked.
    ok(&a, "app.deviceRevoke", json!({ "device": device_b, "reason": "lost" })).await;
    let found = ok(&b, "app.identityLookup", json!({ "number": number })).await;
    let r = b.request(Some("win"), "app.identityMergeCard", json!({ "card": found["card"] })).await.unwrap();
    assert_eq!(r["revoked"], true, "{r}");
    // B cannot be the one to revoke A (it does not hold the root).
    let device_a = me["person"]["devices"][0]["id"].as_str().unwrap().to_string();
    assert_eq!(reason(b.request(Some("win"), "app.deviceRevoke", json!({ "device": device_a })).await.unwrap_err()), "notCustodian");

    a.shutdown().await;
    b.shutdown().await;
}

/// 插-16 (design §12.4): `onedesk-plugin sign` — a package signed by this device for its person, or in the official
/// organisation's name for the prefix of the plugins that come with OneDesk.
#[test]
fn a_plugin_package_is_signed_for_the_person_or_in_the_official_name() {
    use onedesk_formats::zip::{self, Entry};
    let tmp = tempfile::tempdir().unwrap();
    let store = onedesk_kernel::person::Store::new(tmp.path().join("identity"), onedesk_kernel::secrets::SecretStoreHandle::memory().0);
    let pkg = |id: &str| zip::write_stored(&[Entry::new("manifest.json", serde_json::to_vec(&json!({ "id": id, "version": "0.1.0" })).unwrap()), Entry::new("main.js", b"export default {}".to_vec())]);
    // No identity: refused, with the reason.
    assert_eq!(onedesk_host::sign::sign_package(&pkg("com.me.todo"), &store, None).unwrap_err(), "noIdentity");
    let me = store.create("Zhang", "", "Mac", None, &[]).unwrap();
    let org = store.create_org("OneDesk").unwrap();
    let files = |b: &[u8]| -> Vec<(String, Vec<u8>)> { zip::read(b, &zip::Limits::plugin(1 << 20)).unwrap().into_iter().map(|e| (e.name, e.data)).collect() };
    // For the person.
    let signed = onedesk_host::sign::sign_package(&pkg("com.me.todo"), &store, None).unwrap();
    let s = onedesk_formats::plugin::verify_files(&files(&signed));
    assert!(matches!(&s, onedesk_formats::Signing::Valid { fingerprint, .. } if *fingerprint == me.root), "{s:?}");
    // The official prefix: in the organisation's name, with who did it.
    let builtin = vec!["org.example.book".to_string()];
    assert_eq!(onedesk_host::sign::org_for("org.example.sample", &builtin, &store, Some(&org.root)), Some(org.root.clone()));
    assert_eq!(onedesk_host::sign::org_for("com.me.todo", &builtin, &store, Some(&org.root)), None);
    let official = onedesk_host::sign::sign_package(&pkg("org.example.sample"), &store, Some(&org.root)).unwrap();
    let s = onedesk_formats::plugin::verify_files(&files(&official));
    let onedesk_formats::Signing::Valid { fingerprint, name, by: Some(by), .. } = s else { panic!("{s:?}") };
    assert_eq!((fingerprint, name, by.person_name), (org.root.clone(), "OneDesk".to_string(), "Zhang".to_string()));
}
