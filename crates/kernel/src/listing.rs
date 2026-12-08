//! Stage 3 (§6, §8.4; 插-27, 插-31 to 插-34): release lists — `host.listing.write` and `host.listing.read`.
//!
//! - `write({ folder, title, description, as, withdrawn, app })`: the kernel itself looks at the folder, reads every
//!   resource package and plugin package there, keeps those signed in the name of `as` (the user, or one of their
//!   organisations), and has this device sign `releases.json` for them. A plugin never hands the user's identity a list
//!   to sign. Only where the user acted (`packages.listing`).
//! - `read({ path, root })`: a list already on this computer, checked (L1–L3), with how its signer stands to `root`,
//!   the publisher a subscription had confirmed: `same`, `rotated` (a key change with a proof), `other`.
//!
//! Knows no plugin and no book: packages and plugin packages as files.

use std::path::{Path, PathBuf};

use onedesk_formats::releases::{self, AppItem, Dependency, Item, PackageItem, PluginItem, ReleaseList, Withdrawn};
use onedesk_formats::Signing;
use serde_json::{json, Value};

use crate::kernel::Inner;
use crate::manifest::Plugin;
use crate::packages::user_acting_through;
use crate::pipeline::Command;
use crate::sandbox::CallInfo;
use crate::util::*;
use onedesk_protocol::ErrorCode;

/// One file of the folder that is not in the list, and why: `unsigned`, `otherSigner`, `badPackage`, `withdrawn`.
#[derive(Debug, Clone, serde::Serialize)]
pub struct Skipped {
    pub file: String,
    pub reason: String,
}

fn file_of(path: &Path) -> String {
    path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

/// The signer's root of a valid signing.
fn root_of(s: &Signing) -> Option<&str> {
    match s {
        Signing::Valid { fingerprint, .. } => Some(fingerprint),
        _ => None,
    }
}

/// How a signing's root stands to `old` (a root fingerprint the reader confirmed before): `same`, `rotated` (the card
/// it carries says it changed keys from `old`), or `other`.
/// D811: a chain counts only as `counts` says (the later root keys pinned for `old` signed it, not only retired locks).
pub(crate) fn relation_to(s: &Signing, old: &str, counts: impl Fn(&onedesk_formats::card2::Person, &str) -> bool) -> &'static str {
    let Signing::Valid { fingerprint, by, .. } = s else { return "other" };
    if crate::identity::same(fingerprint, old) {
        return "same";
    }
    let card = by.as_ref().and_then(|b| if b.org.is_some() { b.org_card.as_ref() } else { b.card.as_ref() });
    match card.and_then(|c| onedesk_formats::card2::Person::open(c).ok()) {
        Some(p) if p.relation(old) == onedesk_formats::card2::Relation::Rotated && counts(&p, old) => "rotated",
        _ => "other",
    }
}

/// A plugin package file unpacked into `dest` and read as a plugin folder (its signature checked over its files).
fn read_plugin_file(file: &Path, dest: &Path) -> Option<Plugin> {
    let bytes = std::fs::read(file).ok()?;
    let entries = onedesk_formats::zip::read(&bytes, &onedesk_formats::zip::Limits::plugin(MAX_PLUGIN_PACKAGE_BYTES)).ok()?;
    // `manifest.json` at the top, or inside the one folder there is (what "Compress" in Finder makes).
    let prefix = if entries.iter().any(|e| e.name == "manifest.json") {
        String::new()
    } else {
        let first = entries.first()?.name.split('/').next()?.to_string();
        if !entries.iter().all(|e| e.name.starts_with(&format!("{first}/"))) {
            return None;
        }
        format!("{first}/")
    };
    for e in &entries {
        let name = e.name.strip_prefix(&prefix)?;
        let path = name.split('/').fold(dest.to_path_buf(), |p, s| p.join(s));
        std::fs::create_dir_all(path.parent()?).ok()?;
        std::fs::write(&path, &e.data).ok()?;
    }
    crate::manifest::load_package_opts(dest, false).ok()
}

impl Inner {
    /// `host.listing.*`.
    pub(crate) async fn host_listing(&self, plugin: &'static Plugin, info: &CallInfo, op: &str, args: &Value) -> KResult<Value> {
        match op {
            "write" => self.listing_write(plugin, info, args).await,
            "read" => self.listing_read(plugin, args).await,
            // Who a list may be signed in the name of: the user, and each organisation they may publish for.
            "identities" => Ok(self.listing_identities()),
            // Stage 3 (§8.6): the official release place and publisher (both may be absent).
            "official" => Ok(json!({ "url": self.cfg.official_listing, "root": self.cfg.official, "appVersion": env!("CARGO_PKG_VERSION") })),
            _ => Err(err_p(ErrorCode::UnknownMethod, &[("method", &format!("listing.{op}"))])),
        }
    }

    async fn listing_write(&self, plugin: &'static Plugin, info: &CallInfo, args: &Value) -> KResult<Value> {
        if !plugin.manifest.requires.packages_listing() {
            return Err(denied("notRequested"));
        }
        // D714: also when the user's click reached here through another plugin (inbox → release `refresh`).
        if !user_acting_through(info) {
            return Err(denied("notInteractive"));
        }
        let o = args.get(0).cloned().unwrap_or(Value::Null);
        let raw = o.get("folder").and_then(Value::as_str).ok_or_else(|| invalid_params("folder"))?.to_string();
        let title = o.get("title").and_then(Value::as_str).unwrap_or_default().chars().take(200).collect::<String>();
        let description = o.get("description").and_then(Value::as_str).unwrap_or_default().chars().take(4000).collect::<String>();
        let as_org = o.get("as").and_then(Value::as_str).filter(|s| !s.is_empty()).map(String::from);
        let withdrawn: Vec<Withdrawn> = serde_json::from_value(o.get("withdrawn").cloned().unwrap_or(json!([]))).map_err(|_| invalid_params("withdrawn"))?;
        let app: Option<AppItem> = match o.get("app") {
            None | Some(Value::Null) => None,
            Some(v) => Some(serde_json::from_value(v.clone()).map_err(|_| invalid_params("app"))?),
        };
        let (grants, raw) = self.files_scope_pub(plugin, &raw)?;
        let folder = crate::files::resolve(&grants, &raw)?;
        if !folder.is_dir() {
            return Err(invalid("notFolder"));
        }
        let sealer = self.sealer(as_org.as_deref(), "publish")?;
        let block_root = match &as_org {
            Some(org) => org.clone(),
            None => self.person().map(|p| p.root).ok_or_else(|| invalid("noIdentity"))?,
        };
        let publisher_name = onedesk_formats::seal::Sealer::name(&sealer);
        // What is in the folder, signed in that name.
        let gone: std::collections::HashSet<String> = withdrawn.iter().map(|w| w.file.clone()).collect();
        let mut files: Vec<PathBuf> = std::fs::read_dir(&folder)
            .map_err(internal)?
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| p.is_file() && !file_of(p).starts_with('.'))
            .collect();
        files.sort();
        let mut items = Vec::new();
        let mut skipped = Vec::new();
        let scratch = self.ws.dir.join("tmp").join(format!("listing-{}", new_id()));
        for path in files {
            let file = file_of(&path);
            let ext = path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
            if ext != "odpack" && ext != "odplugin" && ext != "odletter" {
                continue;
            }
            if gone.contains(&file) {
                skipped.push(Skipped { file, reason: "withdrawn".into() });
                continue;
            }
            if !releases::file_name_ok(&file) {
                skipped.push(Skipped { file, reason: "badName".into() });
                continue;
            }
            let Ok(bytes) = std::fs::read(&path) else { continue };
            let sha256 = sha256_hex(&bytes);
            let size = bytes.len() as u64;
            // Stage 6.5 §6.4 (D697): a call — a letter to anyone with a call, signed in the list's name; its call is
            // copied from the letter (a plugin cannot have this identity sign a description it wrote), without its
            // ballot key.
            if ext == "odletter" {
                match self.listed_letter(&bytes, &block_root) {
                    Ok((id, subject, due, published_at, mut call)) => {
                        if let Some(m) = call.as_object_mut() {
                            m.remove("ballotKey");
                        }
                        items.push(Item::Letter(releases::LetterItem { file, bytes: size, sha256, id, subject, due, published_at, call }));
                    }
                    Err(reason) => skipped.push(Skipped { file, reason: reason.into() }),
                }
                continue;
            }
            let item = if ext == "odpack" {
                let Ok(read) = crate::packages::read_package(&bytes) else {
                    skipped.push(Skipped { file, reason: "badPackage".into() });
                    continue;
                };
                let signing = self.recheck(&read.signing);
                match root_of(&signing) {
                    Some(r) if crate::identity::same(r, &block_root) => {}
                    Some(_) => {
                        skipped.push(Skipped { file, reason: "otherSigner".into() });
                        continue;
                    }
                    None => {
                        skipped.push(Skipped { file, reason: if matches!(signing, Signing::Unsigned) { "unsigned" } else { "badSignature" }.into() });
                        continue;
                    }
                }
                let p = read.pkg;
                if p.variant == "archive" || p.letter.is_some() {
                    skipped.push(Skipped { file, reason: "badPackage".into() });
                    continue;
                }
                let it = PackageItem { file, bytes: size, sha256, root: p.root, title: p.title, edition: p.edition, printing: p.printing, variant: p.variant, published_at: p.published_at, requires: p.requires, changed: p.changed };
                if p.starter {
                    Item::Starter(it)
                } else {
                    Item::Copy(it)
                }
            } else {
                let dest = scratch.join(new_id());
                let Some(pl) = read_plugin_file(&path, &dest) else {
                    skipped.push(Skipped { file, reason: "badPackage".into() });
                    continue;
                };
                let signing = self.recheck(&pl.signing);
                match root_of(&signing) {
                    Some(r) if crate::identity::same(r, &block_root) => {}
                    Some(_) => {
                        skipped.push(Skipped { file, reason: "otherSigner".into() });
                        continue;
                    }
                    None => {
                        skipped.push(Skipped { file, reason: if matches!(signing, Signing::Unsigned) { "unsigned" } else { "badSignature" }.into() });
                        continue;
                    }
                }
                let name = pl.locales.iter().filter_map(|(loc, t)| t.get(&pl.manifest.name).map(|v| (loc.clone(), v.clone()))).collect();
                Item::Plugin(PluginItem {
                    file,
                    bytes: size,
                    sha256,
                    id: pl.id.clone(),
                    version: pl.version.clone(),
                    name,
                    depends: serde_json::from_value::<Vec<Dependency>>(pl.manifest.depends_raw.clone().unwrap_or(json!([]))).unwrap_or_default(),
                    permissions: crate::manifest::permission_atoms(&pl.manifest).into_iter().collect(),
                    programs: !pl.manifest.requires.programs.is_empty(),
                })
            };
            items.push(item);
        }
        let _ = std::fs::remove_dir_all(&scratch);
        // 7-5 §8.2 (D660): an algorithm status table in the folder, signed in the same name, is listed too.
        if let Ok(bytes) = std::fs::read(folder.join(onedesk_formats::algorithms::FILE)) {
            if let Ok(read) = onedesk_formats::algorithms::read(&bytes, &|r: &str| self.known_person(r)) {
                if root_of(&self.recheck(&read.signing)) == Some(block_root.as_str()) {
                    items.push(Item::Algorithms(releases::AlgorithmsItem { file: onedesk_formats::algorithms::FILE.into(), bytes: bytes.len() as u64, sha256: sha256_hex(&bytes) }));
                }
            }
        }
        if let Some(a) = app {
            items.push(Item::App(a));
        }
        // The serial only grows: past whatever list is there now and what the caller last wrote (插-31).
        let target = folder.join(releases::FILE);
        let there: u64 = std::fs::read(&target)
            .ok()
            .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
            .and_then(|v| v.get("signed").and_then(Value::as_str).and_then(|s| serde_json::from_str::<Value>(s).ok()))
            .and_then(|v| v.get("serial").and_then(Value::as_u64))
            .unwrap_or(0);
        let last = o.get("serial").and_then(Value::as_u64).unwrap_or(0);
        let list = ReleaseList {
            title,
            description,
            publisher: releases::Publisher { name: publisher_name, root: block_root },
            serial: there.max(last) + 1,
            updated_at: now_ms(),
            items,
            withdrawn,
        };
        let data = releases::write(&sealer, &list).map_err(format_error)?;
        let out_raw = format!("{}/{}", raw.trim_end_matches('/'), releases::FILE);
        let shown = tokio::task::spawn_blocking(move || -> KResult<String> {
            let mut part = crate::files::part_file(&grants, &out_raw, true)?;
            let shown = crate::files::resolve(&grants, &out_raw)?.display().to_string();
            let mut f = part.take_file();
            std::io::Write::write_all(&mut f, &data).map_err(internal)?;
            f.sync_all().map_err(internal)?;
            drop(f);
            part.commit(true)?;
            Ok(shown)
        })
        .await
        .map_err(internal)??;
        self.execute(plugin.actor(), Command::Audit { op: "listing.write".into(), object: shown.clone(), summary: json!({ "serial": list.serial, "items": list.items.len(), "skipped": skipped.len() }) })
            .await?;
        Ok(json!({ "path": shown, "serial": list.serial, "items": list.items.len(), "skipped": skipped }))
    }

    /// A letter file in a release place, as its list names it: `(id, subject, due, publishedAt, call)`, or why not.
    fn listed_letter(&self, bytes: &[u8], block_root: &str) -> Result<(String, String, Option<String>, i64, Value), &'static str> {
        if onedesk_formats::envelope::header(bytes).is_ok() {
            return Err("notACall");
        }
        let read = crate::packages::read_package(bytes).map_err(|_| "badPackage")?;
        let signing = self.recheck(&read.signing);
        match root_of(&signing) {
            Some(r) if crate::identity::same(r, block_root) => {}
            Some(_) => return Err("otherSigner"),
            None => return Err(if matches!(signing, Signing::Unsigned) { "unsigned" } else { "badSignature" }),
        }
        let m = read.pkg.letter.clone().unwrap_or_default();
        let call = m.call.clone().filter(|_| read.pkg.variant == "letter" && m.to.is_empty()).ok_or("notACall")?;
        let ok = onedesk_formats::call::read_call(&call).ok().is_some_and(|c| onedesk_formats::call::check_call(&c, true).is_ok());
        if !ok {
            return Err("badCall");
        }
        Ok((m.id, m.subject, m.due, read.pkg.published_at, call))
    }

    fn listing_identities(&self) -> Value {
        let mut out = Vec::new();
        if let Some(p) = self.person() {
            out.push(json!({ "root": p.root, "name": p.name, "kind": "person" }));
            if let Some(store) = self.person_store() {
                for (m, _) in store.memberships() {
                    if crate::identity::same(&m.member, &p.root) && m.allows("publish", now_ms()).is_ok() {
                        out.push(json!({ "root": m.org, "name": m.org_name, "kind": "org" }));
                    }
                }
            }
        }
        Value::Array(out)
    }

    /// 7-5 §8.2 (D660): the `algorithms.json` the list names, brought here by the plugin (`path`), offered to this
    /// computer's table: it must be the file the list names (size and SHA-256), and only the official publisher's table
    /// counts. Says what happened: `taken`, `waiting` (a loosening waits for the user), `stale`, or why not.
    async fn listing_offer_algorithms(&self, plugin: &'static Plugin, list: &releases::ReleaseList, raw: &str) -> KResult<&'static str> {
        let Some(item) = list.items.iter().find_map(|i| if let Item::Algorithms(a) = i { Some(a) } else { None }) else { return Ok("none") };
        let (grants, raw) = self.files_scope_pub(plugin, raw)?;
        let path = crate::files::resolve(&grants, &raw)?;
        let meta = std::fs::metadata(&path).map_err(|_| not_found("file"))?;
        if meta.len() != item.bytes || meta.len() > onedesk_formats::algorithms::MAX_BYTES as u64 {
            return Ok("mismatch");
        }
        let bytes = std::fs::read(&path).map_err(|_| not_found("file"))?;
        if onedesk_formats::keys::sha256_hex(&bytes) != item.sha256.to_lowercase() {
            return Ok("mismatch");
        }
        let Some(store) = self.person_store() else { return Ok("noIdentity") };
        let out = {
            let _l = crate::person_rpc::lock(&store)?;
            match self.algorithms_offer(&store, &bytes) {
                Ok(o) => o,
                Err(e) => return Ok(if e.params.get("reason").map(String::as_str) == Some("notOfficial") { "notOfficial" } else { "bad" }),
            }
        };
        if out != crate::algorithms::Offered::Stale {
            let _ = self.algorithms_changed(&store).await;
        }
        Ok(match out {
            crate::algorithms::Offered::Taken => "taken",
            crate::algorithms::Offered::Waiting(_) => "waiting",
            crate::algorithms::Offered::Stale => "stale",
        })
    }

    async fn listing_read(&self, plugin: &'static Plugin, args: &Value) -> KResult<Value> {
        let o = args.get(0).cloned().unwrap_or(Value::Null);
        let raw = o.get("path").and_then(Value::as_str).ok_or_else(|| invalid_params("path"))?;
        let (grants, raw) = self.files_scope_pub(plugin, raw)?;
        let path = crate::files::resolve(&grants, &raw)?;
        let bytes = std::fs::read(&path).map_err(|_| not_found("file"))?;
        if bytes.len() > releases::MAX_BYTES {
            return Err(invalid("tooBig"));
        }
        let read = releases::read(&bytes, &|root: &str| self.known_person(root)).map_err(format_error)?;
        let signing = self.recheck(&read.signing);
        if let Signing::Invalid { why } = &signing {
            return Err(format_error(why.clone().into()));
        }
        let relation = o.get("root").and_then(Value::as_str).filter(|r| !r.is_empty()).map(|r| relation_to(&signing, r, |p, o| self.chain_from(p, o) == crate::identity::Chain::Counts));
        let signer = self.signed_by_signing(&signing, &read.list.publisher.name);
        let mut out = json!({ "list": read.list, "signer": signer, "relation": relation });
        if let Some(a) = o.get("algorithms").and_then(Value::as_str).filter(|a| !a.is_empty()) {
            out["algorithms"] = json!(self.listing_offer_algorithms(plugin, &read.list, a).await?);
        }
        Ok(out)
    }
}
