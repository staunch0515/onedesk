//! Stage 2 (插-16, design §12.4): signing a plugin package with this device's key — for its person, or in an
//! organisation's name (the official one for the official plugins). What `onedesk-plugin sign` does.

use onedesk_formats::zip::{self, Entry, Limits};

/// `bytes` (an `.odplugin`) signed again: its `signature.json` replaced by a signature block. `org`: sign in that
/// organisation's name (a membership held here must allow publishing).
pub fn sign_package(bytes: &[u8], store: &onedesk_kernel::person::Store, org: Option<&str>) -> Result<Vec<u8>, String> {
    let entries = zip::read(bytes, &Limits::plugin(crate::install::MAX_PACKAGE_BYTES)).map_err(|e| e.reason.code().to_string())?;
    let files: Vec<(String, Vec<u8>)> = entries.into_iter().filter(|e| e.name != onedesk_formats::sigfile::SIGFILE).map(|e| (e.name, e.data)).collect();
    let manifest = files.iter().find(|(n, _)| n == "manifest.json").ok_or("missing manifest.json")?;
    let m: serde_json::Value = serde_json::from_slice(&manifest.1).map_err(|_| "badManifest")?;
    let (Some(id), Some(version)) = (m["id"].as_str(), m["version"].as_str()) else { return Err("badManifest".into()) };
    let sealer = store.sealer(org, "publish").map_err(|e| e.reason().to_string())?;
    let sig = onedesk_formats::plugin::sign_files(id, version, &files, &sealer).map_err(|e| e.reason.code().to_string())?;
    let mut out: Vec<Entry> = files.into_iter().map(|(n, d)| Entry::new(n, d)).collect();
    out.push(Entry::new(onedesk_formats::sigfile::SIGFILE, sig));
    Ok(zip::write_stored(&out))
}

/// The organisation an id signs in the name of: the official one when the id's prefix is one of the plugins that come
/// with OneDesk (`builtin_ids`) and this person is a member that may publish.
pub fn org_for(id: &str, builtin_ids: &[String], store: &onedesk_kernel::person::Store, official: Option<&str>) -> Option<String> {
    let official = official?;
    let prefix = onedesk_kernel::publishers::prefix_of(id)?;
    let ours = builtin_ids.iter().any(|b| onedesk_kernel::publishers::prefix_of(b).as_deref() == Some(prefix.as_str()));
    let member = store.memberships().into_iter().any(|(m, _)| onedesk_formats::identity::same(&m.org, official) && m.may.iter().any(|x| x == "publish"));
    (ours && member).then(|| official.to_string())
}
