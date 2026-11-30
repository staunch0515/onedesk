//! `onedesk-plugin check <package folder | .odplugin file>` (D456): the kernel's own strict manifest check
//! for plugin authors (scripts/plugin-tool.mjs runs it). Prints one JSON line:
//! `{"ok":true,"id":…,"version":…,"signing":{"status":…}}` (exit 0; stage 1: the signature's state, as installing
//! would check it) or `{"ok":false,"reason":…,"detail":…}` (exit 1).
//! A package file is unpacked into a temporary folder first, exactly as the app does before installing.
//!
//! Stage 2 (插-16, design §12.4): `onedesk-plugin sign <.odplugin> [--as <organisation fingerprint>]
//! [--builtin-dir <plugins folder>] [--dev] [--identity <folder>]` signs the package again with this computer's key:
//! by default with the identity of the installed (release) OneDesk (`~/Library/Application Support/onedesk/identity`,
//! keychain service `onedesk`); `--dev` with the development build's. With `--builtin-dir`, an id whose prefix is one of
//! the plugins that come with OneDesk is signed in the official organisation's name (when this person is a member).
//! macOS asks once to let `onedesk-plugin` use the keychain item (the worker made it): “Always Allow”.

use std::path::{Path, PathBuf};

use onedesk_host::{install, unpack};
use serde_json::json;

fn report(v: serde_json::Value, ok: bool) -> ! {
    println!("{v}");
    std::process::exit(if ok { 0 } else { 1 });
}

fn check_folder(dir: &Path) -> ! {
    if let Err(p) = install::check_package(dir, install::MAX_PACKAGE_BYTES) {
        report(json!({ "ok": false, "reason": p.reason() }), false);
    }
    match onedesk_kernel::manifest::load_package_opts(dir, false) {
        Ok(p) => report(json!({ "ok": true, "id": p.id, "version": p.version, "signing": onedesk_kernel::publishers::StoredSigning::from(&p.signing) }), true),
        Err(r) => report(json!({ "ok": false, "reason": r.reason, "detail": r.detail }), false),
    }
}

fn opt(args: &[String], name: &str) -> Option<String> {
    args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).cloned()
}

fn sign(args: &[String]) -> ! {
    let Some(file) = args.get(2).map(PathBuf::from) else {
        eprintln!("usage: onedesk-plugin sign <.odplugin> [--as <fingerprint>] [--builtin-dir <dir>] [--dev] [--identity <dir>]");
        std::process::exit(2);
    };
    let dev = args.iter().any(|a| a == "--dev");
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
    let dir = opt(args, "--identity").map(PathBuf::from).unwrap_or_else(|| home.join("Library").join("Application Support").join(if dev { "onedesk-dev" } else { "onedesk" }).join(onedesk_kernel::person::FOLDER));
    let secrets = identity_secrets(dev);
    let store = onedesk_kernel::person::Store::new(dir, secrets);
    let bytes = std::fs::read(&file).unwrap_or_else(|e| report(json!({ "ok": false, "reason": "notFound", "detail": e.to_string() }), false));
    let id = onedesk_formats::zip::read(&bytes, &onedesk_formats::zip::Limits::plugin(install::MAX_PACKAGE_BYTES))
        .ok()
        .and_then(|e| e.into_iter().find(|x| x.name == "manifest.json"))
        .and_then(|m| serde_json::from_slice::<serde_json::Value>(&m.data).ok())
        .and_then(|v| v["id"].as_str().map(str::to_string))
        .unwrap_or_default();
    let builtin: Vec<String> = opt(args, "--builtin-dir").map(|d| std::fs::read_dir(d).into_iter().flatten().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).filter(|n| !n.starts_with('.') && !n.starts_with('_')).collect()).unwrap_or_default();
    let org = opt(args, "--as").or_else(|| onedesk_host::sign::org_for(&id, &builtin, &store, onedesk_host::official::root(None).as_deref()));
    match onedesk_host::sign::sign_package(&bytes, &store, org.as_deref()) {
        Ok(out) => {
            let tmp = file.with_extension("odplugin.tmp");
            if let Err(e) = std::fs::write(&tmp, &out).and_then(|_| std::fs::rename(&tmp, &file)) {
                report(json!({ "ok": false, "reason": "internal", "detail": e.to_string() }), false);
            }
            report(json!({ "ok": true, "id": id, "as": org }), true)
        }
        Err(reason) => report(json!({ "ok": false, "reason": reason }), false),
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).map(String::as_str) == Some("sign") {
        sign(&args);
    }
    let (Some("check"), Some(target)) = (args.get(1).map(String::as_str), args.get(2)) else {
        eprintln!("usage: onedesk-plugin check <package folder | .odplugin file>");
        std::process::exit(2);
    };
    let target = std::fs::canonicalize(target).unwrap_or_else(|_| PathBuf::from(target));
    if !unpack::is_package_file(&target) {
        check_folder(&target);
    }
    let tmp = std::env::temp_dir().join(format!("onedesk-plugin-check-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    let root = match unpack::unpack(&target, &tmp, install::MAX_PACKAGE_BYTES) {
        Ok(r) => r,
        Err(p) => report(json!({ "ok": false, "reason": p.reason() }), false),
    };
    // check_folder exits; clean up through a guard that runs first.
    struct Cleanup(PathBuf);
    impl Drop for Cleanup {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    let result = {
        let _guard = Cleanup(tmp.clone());
        install::check_package(&root, install::MAX_PACKAGE_BYTES)
            .map_err(|p| json!({ "ok": false, "reason": p.reason() }))
            .and_then(|_| onedesk_kernel::manifest::load_package_opts(&root, false).map_err(|r| json!({ "ok": false, "reason": r.reason, "detail": r.detail })))
            .map(|p| json!({ "ok": true, "id": p.id, "version": p.version, "signing": onedesk_kernel::publishers::StoredSigning::from(&p.signing) }))
    };
    match result {
        Ok(v) => report(v, true),
        Err(v) => report(v, false),
    }
}

/// The identity's keys are in the macOS keychain.
#[cfg(target_os = "macos")]
fn identity_secrets(dev: bool) -> onedesk_kernel::secrets::SecretStoreHandle {
    let service = if dev { "onedesk-dev" } else { "onedesk" };
    onedesk_kernel::secrets::SecretStoreHandle(std::sync::Arc::new(onedesk_kernel::secrets::KeychainStore { service: service.into() }))
}

/// Other platforms have no persistent key store yet: signing would need an identity that outlives the process.
#[cfg(not(target_os = "macos"))]
fn identity_secrets(_dev: bool) -> onedesk_kernel::secrets::SecretStoreHandle {
    report(json!({ "ok": false, "reason": "unsupported", "detail": "signing needs the macOS keychain" }), false)
}
