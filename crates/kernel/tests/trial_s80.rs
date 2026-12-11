//! 8-0 §16 (“用过”): the files the trial hands the person trying it — two books published by other people whose
//! computers are not all updated. 丙 (Bing) has an updated Mac and an “old laptop” logged in with a OneDesk from before
//! 8-0; 丁 (Ding) has only an old computer (the other one was lost and revoked). Made with in-memory keychains and
//! temporary folders only; nothing here touches the user's keychain or data folder.
//!
//! `ONEDESK_TRIAL_DIR=<folder> cargo test -p onedesk-kernel --test trial_s80 -- --ignored` writes `bing.odpack`,
//! `ding.odpack` and their cards `bing.odid`, `ding.odid` there.

mod common;

use std::path::Path;

use common::*;
use onedesk_formats::doc::Doc;
use onedesk_formats::identity::{PairRequest, PAIR};
use onedesk_kernel::person::Store as People;
use serde_json::{json, Value};

fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap().flatten() {
        let name = e.file_name();
        if name.to_string_lossy().starts_with("._") {
            continue;
        }
        if e.path().is_dir() {
            copy_dir(&e.path(), &to.join(&name));
        } else {
            std::fs::copy(e.path(), to.join(&name)).unwrap();
        }
    }
}

/// The app's book plugin in a test plugins folder (id/version).
fn plugins(dir: &Path) {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../plugins");
    for e in std::fs::read_dir(&src).unwrap().flatten() {
        let Ok(m) = std::fs::read(e.path().join("manifest.json")) else { continue };
        let m: Value = serde_json::from_slice(&m).unwrap();
        if m["contributes"]["kinds"].as_array().is_some_and(|k| k.iter().any(|x| x["id"] == "colophon")) {
            copy_dir(&e.path(), &dir.join(m["id"].as_str().unwrap()).join(m["version"].as_str().unwrap()));
            return;
        }
    }
    panic!("no book plugin");
}

/// A person's workspace publishing a small book into `out`; `old_only`: this workspace's computer is the old one and
/// the person's other computer is revoked, else the workspace is the updated Mac and an old laptop is on the card.
async fn publish(root: &Path, out: &Path, name: &str, file: &str, old_only: bool) {
    let env = open_with(tempfile::tempdir().unwrap(), root, config_for(root));
    let c = Client::in_proc(env.kernel.clone());
    c.hello().await;
    let here = People::new(env.tmp.path().join("identity"), env.kernel.secrets_for_test());
    let other_dir = tempfile::tempdir().unwrap();
    let other = People::new(other_dir.path().join("identity"), onedesk_kernel::secrets::SecretStoreHandle::memory().0);
    let strip = |s: &People, device: &str| {
        let (req, check) = s.pair_request("K7Q2M4XH", device).unwrap();
        let mut r: PairRequest = req.body().unwrap();
        r.box_keys.clear();
        (Doc::make(&r, PAIR, &s.device_signer().unwrap()).unwrap(), check)
    };
    if old_only {
        other.create(name, "", "台式机", None, &[]).unwrap();
        let (req, check) = strip(&here, "旧电脑");
        here.join_with_card(&other.admit(&req, &check).unwrap()).unwrap();
        let code = other.recovery_code(None).unwrap().join(" ");
        here.revoke(&other.device_file().unwrap().device, 0, "lost", Some(&code)).unwrap();
    } else {
        c.ok("app.identityCreate", json!({ "name": name, "deviceName": "Mac" })).await;
        let (req, check) = strip(&other, "旧笔记本");
        other.join_with_card(&here.admit(&req, &check).unwrap()).unwrap();
    }
    let plugin = std::fs::read_dir(root).unwrap().flatten().next().unwrap().file_name().to_string_lossy().to_string();
    std::fs::create_dir_all(out).unwrap();
    let dir = tempfile::tempdir().unwrap();
    c.ok("plugin.grantFolder", json!({ "plugin": plugin, "path": dir.path().display().to_string() })).await;
    let make = |kind: &str, parent: Option<&str>, changes: Value| {
        let target = match parent {
            Some(p) => format!("new:{plugin}:{kind}?parent={p}"),
            None => format!("new:{plugin}:{kind}"),
        };
        let c = &c;
        async move { c.ok("page.save", json!({ "target": target, "changes": changes })).await["page"]["resourceId"].as_str().unwrap().to_string() }
    };
    let book = make("book", None, json!({ "name": format!("{name}的讲义") })).await;
    make("page", Some(&book), json!({ "name": format!("{name}的第一课"), "body.text": "鸟有羽毛。\n\n大多数鸟会飞。" })).await;
    let colophon = make("colophon", Some(&book), json!({ "name": "版权页", "body.publisher": name })).await;
    let run = c.ok("run.start", json!({ "action": format!("{plugin}:publish"), "resourceId": colophon, "target": format!("resource:{colophon}"), "tabId": "t1" })).await;
    let id = run.as_str().unwrap().to_string();
    for _ in 0..200 {
        if c.ok("run.get", json!({ "id": id })).await["status"] != "running" {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    let pack = std::fs::read_dir(dir.path()).unwrap().flatten().map(|e| e.path()).find(|p| p.extension().is_some_and(|x| x == "odpack")).expect("published");
    std::fs::copy(&pack, out.join(format!("{file}.odpack"))).unwrap();
    c.ok("app.identityExportCard", json!({ "path": out.join(format!("{file}.odid")).display().to_string() })).await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "writes the 8-0 trial's files into ONEDESK_TRIAL_DIR"]
async fn trial_files() {
    let Ok(out) = std::env::var("ONEDESK_TRIAL_DIR") else { return };
    let out = Path::new(&out);
    let ptmp = tempfile::tempdir().unwrap();
    plugins(ptmp.path());
    publish(ptmp.path(), out, "丙", "bing", false).await;
    publish(ptmp.path(), out, "丁", "ding", true).await;
}
