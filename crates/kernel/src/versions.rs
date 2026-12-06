//! Plugin installation (worker side), permission confirmation and versions (kernel-design §7.1,
//! §7.6, D298–D304): inspect, rescan, confirm, the active version, takeover with `migrate`,
//! pinning, undo; secrets methods (D305).

use std::collections::BTreeSet;

use onedesk_protocol::method4 as M;
use onedesk_protocol::*;
use serde_json::{json, Value};

use crate::kernel::{parse, Inner};
use crate::manifest::{atom_id, atoms_fingerprint, load_package_opts, perm_fingerprint, Plugin};
use crate::pipeline::{Actor, Command, UpgradeItem};
use crate::sandbox::{CallInfo, SandboxError};
use crate::store::{self, Row};
use crate::util::*;

/// Plugin state parameter holding the last failed automatic switch (JSON of `SwitchFailure`, D337).
pub const SWITCH_FAILURE: &str = "switchFailure";
/// Stage 1 (D-6, design §5.4): plugin state parameter saying the confirmations were brought to the rules of stage 1
/// (`2`): the version in use when they changed was recorded as confirmed, once.
pub const CONFIRM_RULE: &str = "confirmRule";

pub const METHODS: &[&str] = &[
    M::PLUGIN_INSPECT,
    M::PLUGIN_RESCAN,
    M::PLUGIN_ACTIVATE_VERSION,
    M::PLUGIN_SET_PINNED,
    M::PLUGIN_UNDO_UPGRADE,
    M::PLUGIN_CONFIRM_PERMISSIONS,
    M::SECRETS_LIST,
    M::SECRETS_SET,
    M::SECRETS_DELETE,
];

impl Inner {
    pub async fn handle4(&self, m: &str, params: Value) -> Option<KResult<Value>> {
        Some(match m {
            M::PLUGIN_INSPECT => parse::<PluginFolderRef>(params).and_then(|p| to_value(self.inspect_for(&p.folder, p.request.as_deref()))),
            M::PLUGIN_RESCAN => match parse::<PluginRescanParams>(params) {
                Ok(p) => self.rescan(&p.builtin).await.map(|_| Value::Null),
                Err(e) => Err(e),
            },
            M::PLUGIN_ACTIVATE_VERSION => match parse::<PluginVersionParams>(params) {
                Ok(p) => self.activate_version(&p.plugin, &p.version).await.and_then(to_value),
                Err(e) => Err(e),
            },
            M::PLUGIN_SET_PINNED => match parse::<PluginPinParams>(params) {
                Ok(p) => self.set_pinned(&p.plugin, &p.version, p.pinned).await.map(|_| Value::Null),
                Err(e) => Err(e),
            },
            M::PLUGIN_UNDO_UPGRADE => match parse::<UndoUpgradeParams>(params) {
                Ok(p) => self.undo_upgrade(&p.batch, p.also).await.and_then(to_value),
                Err(e) => Err(e),
            },
            M::PLUGIN_CONFIRM_PERMISSIONS => match parse::<PluginConfirmParams>(params) {
                Ok(p) => self.confirm_permissions(&p.plugin, &p.version, &p.fingerprint).await.map(|_| Value::Null),
                Err(e) => Err(e),
            },
            M::SECRETS_LIST => self.secrets_list().and_then(to_value),
            M::SECRETS_SET => match parse::<SecretSetParams>(params) {
                Ok(p) => self.secret_set(&p.name, &p.value, true).await.map(|_| Value::Null),
                Err(e) => Err(e),
            },
            M::SECRETS_DELETE => match parse::<SecretNameParams>(params) {
                Ok(p) => {
                    let known = self.read(|c| {
                        c.query_row("SELECT EXISTS(SELECT 1 FROM secret_names WHERE name = ?1)", [&p.name], |r| r.get::<_, bool>(0))
                    });
                    match known {
                        Ok(true) => self.secret_delete(&p.name, true).await.map(|_| Value::Null),
                        Ok(false) => Err(not_found("secret")),
                        Err(e) => Err(e),
                    }
                }
                Err(e) => Err(e),
            },
            _ => return None,
        })
    }

    /* ---------------------------------------------------------------- confirmation (D299) */

    /// Permission sets the user confirmed for this plugin (one per confirmed version).
    fn confirmed_sets(&self, plugin: &str) -> Vec<BTreeSet<String>> {
        let Some(row) = self.plugin_state_row(plugin) else { return vec![] };
        crate::params::params_of(&row)
            .into_iter()
            .filter(|(k, _)| k.starts_with("confirmed."))
            .map(|(_, p)| p.value.lines().filter(|l| !l.is_empty()).map(String::from).collect())
            .collect()
    }

    /// Stage 1 (D-6, design §5.3): this workspace confirmed this very version, for all it asks now.
    pub fn explicitly_confirmed(&self, p: &Plugin) -> bool {
        let Some(set) = self.plugin_param(&p.id, &format!("confirmed.{}", p.version)) else { return false };
        let set: BTreeSet<String> = set.lines().filter(|l| !l.is_empty()).map(String::from).collect();
        p.permissions().is_subset(&set)
    }

    /// Stage 1 (D-6, design §5.3): a new version may be taken on without asking: validly signed, by the publisher on
    /// record, asking for no more than a confirmed version did (or nothing), and running no program on this computer.
    pub fn auto_acceptable(&self, p: &Plugin) -> bool {
        let onedesk_formats::Signing::Valid { fingerprint, by, .. } = &p.signing else { return false };
        // Stage 2: the same root (a key change is confirmed in the install dialog, never taken on by itself), and not
        // signed by a device revoked since (design §0.5).
        if self.registry.publisher(&p.id).is_none_or(|r| !crate::identity::same(&r.fingerprint, fingerprint)) || p.runs_programs() || by.as_ref().is_some_and(|b| b.revoked_later) {
            return false;
        }
        let atoms = p.permissions();
        atoms.is_empty() || self.confirmed_sets(&p.id).iter().any(|set| atoms.is_subset(set))
    }

    /// Usable (D299, stage 1 §5.3): confirmed for this version, or acceptable without asking. (A plugin seen for the
    /// first time gets its usable version recorded as confirmed then: `first_sight_blocking`.)
    pub fn version_confirmed(&self, p: &Plugin) -> bool {
        self.explicitly_confirmed(p) || self.auto_acceptable(p)
    }

    /// Before stage 1, a version asking for nothing, or for a subset of what a confirmed version asked for (without the
    /// search folders, which were not permissions then), was usable (D303).
    fn confirmed_by_old_rule(&self, p: &Plugin) -> bool {
        let atoms: BTreeSet<String> = p.permissions().into_iter().filter(|a| !(a.starts_with("programs:") && a.contains(" in "))).collect();
        atoms.is_empty() || self.confirmed_sets(&p.id).iter().any(|set| atoms.is_subset(set))
    }

    /// Picks each plugin's active version: the stored one if usable, else the newest confirmed.
    pub fn refresh_active(&self) {
        for id in self.registry.ids() {
            let versions = self.registry.versions(&id);
            // A pinned version first (stage 1 §5.3: pinned plugins never switch; a pin made while no `active` was stored
            // used to be passed over here), then the stored one.
            let stored = self.plugin_param(&id, "pinned").or_else(|| self.plugin_param(&id, "active"));
            let pick = stored
                .and_then(|s| versions.iter().copied().find(|p| p.version == s && self.version_confirmed(p)))
                .or_else(|| versions.iter().rev().copied().find(|p| self.version_confirmed(p)));
            self.registry.set_active(&id, pick.map(|p| p.version.as_str()));
        }
    }

    /// D313: only the built-in packages the main process names are confirmed without asking
    /// (they ship with the application). Every other version is "installed, not confirmed".
    /// The first time a workspace sees a plugin, its newest usable version becomes active.
    /// All changes are written in one transaction (one per plugin was too slow with thousands).
    pub fn first_sight_blocking(&self) {
        let builtin = self.cfg.builtin.clone();
        let mut batch = Vec::new();
        for id in self.registry.ids() {
            let mut set = self.builtin_confirmations(&id, &builtin);
            let first = self.plugin_param(&id, "seen").is_none();
            if first {
                set.push(("seen".to_string(), Some("1".to_string())));
                let usable = self.registry.versions(&id).into_iter().rev().find(|p| {
                    p.permissions().is_empty() || builtin.contains(&format!("{}@{}", p.id, p.version)) || self.version_confirmed(p)
                });
                if let Some(v) = usable {
                    set.push(("active".to_string(), Some(v.version.clone())));
                    // Taken on at first sight (it asks for nothing): that is its confirmation (stage 1 §5.3).
                    if v.permissions().is_empty() && !self.explicitly_confirmed(v) && !set.iter().any(|(k, _)| *k == format!("confirmed.{}", v.version)) {
                        set.push((format!("confirmed.{}", v.version), Some(String::new())));
                    }
                }
            }
            // Stage 1 (D-6, design §5.4), once per plugin: the version in use, usable by the rules before stage 1, is
            // recorded as confirmed, so that what works today works tomorrow; the stricter rules apply to new versions.
            if self.plugin_param(&id, CONFIRM_RULE).as_deref() != Some("2") {
                if !first {
                    let in_use = self.plugin_param(&id, "active").and_then(|v| self.registry.version(&id, &v));
                    if let Some(p) = in_use.filter(|p| self.confirmed_by_old_rule(p) && !self.explicitly_confirmed(p)) {
                        let key = format!("confirmed.{}", p.version);
                        set.retain(|(k, _)| *k != key);
                        set.push((key, Some(atoms_fingerprint(&p.permissions()))));
                    }
                }
                set.push((CONFIRM_RULE.to_string(), Some("2".to_string())));
            }
            if !set.is_empty() {
                batch.push((id, set));
            }
        }
        if batch.is_empty() {
            return;
        }
        if let Err(e) = self.pipeline.execute_blocking(Actor::Core, Command::PluginStates(batch)) {
            eprintln!("onedesk: could not record plugins: {e:?}");
        }
    }

    /// `confirmed.<version>` entries for built-in versions of `id` not confirmed yet.
    fn builtin_confirmations(&self, id: &str, builtin: &[String]) -> Vec<(String, Option<String>)> {
        self.registry
            .versions(id)
            .into_iter()
            .filter(|p| builtin.contains(&format!("{}@{}", p.id, p.version)) && !self.version_confirmed(p))
            .map(|p| (format!("confirmed.{}", p.version), Some(atoms_fingerprint(&p.permissions()))))
            .collect()
    }

    pub async fn confirm_permissions(&self, plugin: &str, version: &str, fingerprint: &str) -> KResult<()> {
        let p = self.registry.version(plugin, version).ok_or_else(|| not_found("plugin"))?;
        // D312: the user confirms exactly the permissions they were shown.
        if perm_fingerprint(&p.permissions()) != fingerprint {
            return Err(invalid("fingerprintMismatch"));
        }
        let set = vec![
            ("seen".to_string(), Some("1".to_string())),
            (format!("confirmed.{version}"), Some(atoms_fingerprint(&p.permissions()))),
        ];
        self.execute(Actor::User, Command::PluginState { plugin: plugin.into(), set }).await?;
        self.refresh_active();
        let switched = self.auto_switch(plugin).await;
        self.settle_dependents().await;
        switched?;
        self.plugins_changed(plugin);
        Ok(())
    }

    fn plugins_changed(&self, plugin: &str) {
        self.emit(topic::PLUGINS, None, None);
        for t in [store::TREE_PLUGINS, store::TREE_RESOURCES] {
            self.emit(format!("{}{t}", topic::TREE), None, None);
        }
        if let Some(p) = self.registry.plugin(plugin) {
            for t in &p.manifest.contributes.trees {
                self.emit(format!("{}{}", topic::TREE, p.full(&t.id)), None, None);
            }
        }
    }

    /* ---------------------------------------------------------------- inspect, rescan (D298) */

    /// Stage 1 (D-5): whether `id` is the id of a plugin that comes with OneDesk.
    pub fn builtin_id(&self, id: &str) -> bool {
        self.cfg.builtin.iter().any(|b| b.split_once('@').is_some_and(|(i, _)| i == id))
    }

    /// Stage 1 (D-5): where an install comes from: the request it is for (another plugin asked) or the user.
    pub fn install_source(&self, request: Option<&str>) -> crate::publishers::Source {
        let requester = request.and_then(|r| self.install_requests().into_iter().find(|q| q.id == r)).map(|q| q.plugin);
        match requester {
            Some(p) => crate::publishers::Source::Request { builtin: self.builtin_id(&p) },
            None => crate::publishers::Source::Local,
        }
    }

    /// Reads and checks a package folder; changes nothing (the main process copies). `request`: the install request it
    /// is for when another plugin asked (stage 1: its package must be signed).
    pub fn inspect_for(&self, folder: &str, request: Option<&str>) -> InstallPreview {
        let mut pv = InstallPreview {
            valid: false,
            problem: None,
            id: String::new(),
            version: String::new(),
            name: Label::Text(String::new()),
            description: Label::Text(String::new()),
            icon: String::new(),
            author: String::new(),
            permissions: vec![],
            installed: vec![],
            added_permissions: vec![],
            provides: PluginProvides::default(),
            fingerprint: String::new(),
            signing: None,
            publisher: None,
            programs: None,
        };
        let dir = std::path::Path::new(folder);
        if !dir.is_absolute() || !dir.is_dir() {
            pv.problem = Some(err_p(ErrorCode::Invalid, &[("reason", "notFolder")]));
            return pv;
        }
        let p = match load_package_opts(dir, false) {
            Ok(p) => p,
            Err(r) => {
                pv.problem = Some(ProtocolError {
                    code: ErrorCode::Invalid,
                    params: [("reason".to_string(), r.reason.clone())].into(),
                    detail: Some(r.detail),
                });
                return pv;
            }
        };
        let m = &p.manifest;
        let confirmed: BTreeSet<String> = self.confirmed_sets(&p.id).into_iter().flatten().collect();
        let atoms = p.permissions();
        let mut added: Vec<String> = atoms.difference(&confirmed).map(|a| atom_id(a).to_string()).collect();
        added.dedup();
        pv.installed = self.registry.versions(&p.id).iter().map(|v| v.version.clone()).collect();
        pv.valid = !pv.installed.contains(&p.version);
        if !pv.valid {
            pv.problem = Some(err_p(ErrorCode::Invalid, &[("reason", "alreadyInstalled")]));
        }
        pv.permissions = p.permission_list(|id| !added.iter().any(|a| a == id) && !confirmed.is_empty());
        pv.fingerprint = perm_fingerprint(&atoms);
        pv.added_permissions = added;
        pv.name = p.label(&m.name);
        pv.description = m.description.as_deref().map(|d| p.label(d)).unwrap_or(Label::Text(String::new()));
        pv.icon = m.icon.clone();
        pv.author = m.author.clone();
        pv.provides = PluginProvides {
            kinds: m.contributes.kinds.iter().map(|k| p.label(&k.label)).collect(),
            actions: m.contributes.actions.iter().map(|a| p.label(&a.label)).collect(),
            trees: m.contributes.trees.iter().map(|t| p.label(&t.label)).collect(),
            result_tabs: m.contributes.pages.iter().flat_map(|pg| pg.result_tabs.iter().map(|t| p.label(&t.label))).collect(),
            other: m.contributes.commands.iter().map(|c| p.label(&c.label)).collect(),
        };
        pv.programs = Some(p.program_list()).filter(|l| !l.is_empty());
        // Stage 1 (D-5, design §4.5): the signature and the rules of the publisher recorded for this plugin.
        pv.signing = Some(self.plugin_signing(&p.signing));
        let record = crate::publishers::read(self.registry.root()).and_then(|r| r.plugins.get(&p.id).cloned());
        let unsigned_installed = self.registry.versions(&p.id).iter().any(|v| v.signing == onedesk_formats::Signing::Unsigned);
        let mine = self.my_roots();
        let checks = crate::publishers::Checks { builtin_id: self.builtin_id(&p.id), record: record.as_ref(), prefix_owner: self.prefix_owner(&p.id), unsigned_installed, accept_root: None, mine: &mine };
        match crate::publishers::decide(&p.signing, self.install_source(request), &checks, &p.id) {
            Ok(relation) => pv.publisher = Some(relation.to_string()),
            // Stage 2 (身-14): a key change with a proof is installed once the user ticks that they know.
            Err(r) if r.reason == "rotated" => pv.publisher = Some("rotated".into()),
            Err(r) if pv.valid => {
                pv.valid = false;
                pv.problem = Some(r.to_error());
            }
            Err(_) => {}
        }
        pv.id = p.id;
        pv.version = p.version;
        pv
    }

    /// Reads the plugins folder again: audits what appeared and went, switches versions (D303).
    pub async fn rescan(&self, builtin: &[String]) -> KResult<()> {
        let diff = self.registry.rescan();
        *self.rules.write().unwrap() = self.registry.rules();
        // Review #7: a version that declares other reference fields — the references follow.
        self.execute(Actor::Core, Command::SyncRefDecls).await?;
        // D313: built-in packages the main process just copied are confirmed by it.
        for id in self.registry.ids() {
            let set = self.builtin_confirmations(&id, builtin);
            if !set.is_empty() {
                self.execute(Actor::Core, Command::PluginState { plugin: id.clone(), set }).await?;
            }
        }
        for (id, v) in &diff.added {
            let _ = self
                .execute(Actor::User, Command::Audit { op: "plugin.install".into(), object: format!("{id}@{v}"), summary: json!({}) })
                .await;
        }
        for (id, v) in &diff.removed {
            self.drop_runtime(id).await;
            let _ = self
                .execute(Actor::User, Command::Audit { op: "plugin.remove".into(), object: format!("{id}@{v}"), summary: json!({}) })
                .await;
        }
        self.refresh_active();
        for id in self.registry.ids() {
            if let Err(e) = self.auto_switch(&id).await {
                eprintln!("onedesk: automatic switch of {id} failed: {e:?}");
            }
        }
        for (id, _) in &diff.removed {
            if self.registry.active_version(id).is_none() {
                self.drop_install_request(id, crate::install_requests::GONE_DISABLED);
            }
        }
        self.settle_dependents().await;
        for id in diff.added.iter().chain(diff.removed.iter()).map(|(i, _)| i.clone()).collect::<BTreeSet<_>>() {
            self.plugins_changed(&id);
        }
        self.emit(topic::PLUGINS, None, None);
        Ok(())
    }

    /* ---------------------------------------------------------------- versions (§7.6) */

    /// D303, stage 1 §5.3: a newer version takes over unless the plugin is pinned — one this workspace confirmed, or
    /// one that meets the four conditions of `auto_acceptable`.
    pub async fn auto_switch(&self, plugin: &str) -> KResult<Option<UpgradeResult>> {
        if self.plugin_param(plugin, "pinned").is_some() {
            return Ok(None);
        }
        let Some(active) = self.registry.plugin(plugin) else { return Ok(None) };
        let newest = self.registry.versions(plugin).into_iter().rev().find(|p| self.version_confirmed(p));
        match newest {
            Some(n) if n.semver() > active.semver() => {
                // Review #15: not to a version that would itself not work (its `depends` unmet);
                // a switch by hand stays allowed.
                let w = crate::deps::WhatIf { plugin: plugin.into(), active: Some(Some(n)), on: None };
                let res = match self.unmet_after(&w) {
                    Some((dep, range)) if self.plugin_enabled(plugin) => {
                        Err(err_p(ErrorCode::Conflict, &[("reason", "dependsUnmet"), ("plugin", &dep), ("range", &range)]))
                    }
                    _ => self.activate_version(plugin, &n.version.clone()).await,
                };
                if let Err(e) = &res {
                    // D337: recorded on the plugin, shown until the next success or the user's choice.
                    let reason = e.params.get("reason").cloned().unwrap_or_else(|| {
                        serde_json::to_value(e.code).ok().and_then(|v| v.as_str().map(String::from)).unwrap_or_default()
                    });
                    let f = SwitchFailure { version: n.version.clone(), reason, at: now_ms() };
                    let set = vec![(SWITCH_FAILURE.to_string(), Some(json!(f).to_string()))];
                    let _ = self.execute(Actor::Core, Command::PluginState { plugin: plugin.into(), set }).await;
                    self.plugins_changed(plugin);
                }
                res.map(Some)
            }
            _ => Ok(None),
        }
    }

    /// D337: the last failed automatic switch, if not cleared since.
    pub fn switch_failure(&self, plugin: &str) -> Option<SwitchFailure> {
        self.plugin_param(plugin, SWITCH_FAILURE).and_then(|v| serde_json::from_str(&v).ok())
    }

    async fn clear_switch_failure(&self, plugin: &str) {
        if self.plugin_param(plugin, SWITCH_FAILURE).is_some() {
            let set = vec![(SWITCH_FAILURE.to_string(), None)];
            let _ = self.execute(Actor::Core, Command::PluginState { plugin: plugin.into(), set }).await;
        }
    }

    pub async fn set_pinned(&self, plugin: &str, version: &str, pinned: bool) -> KResult<()> {
        self.registry.version(plugin, version).ok_or_else(|| not_found("plugin"))?;
        // The user dealt with the plugin's versions (D337).
        self.clear_switch_failure(plugin).await;
        if pinned {
            if self.registry.active_version(plugin).as_deref() != Some(version) {
                self.activate_version(plugin, version).await?;
            }
            let set = vec![("pinned".to_string(), Some(version.to_string()))];
            self.execute(Actor::User, Command::PluginState { plugin: plugin.into(), set }).await?;
        } else {
            self.execute(Actor::User, Command::PluginState { plugin: plugin.into(), set: vec![("pinned".into(), None)] }).await?;
            self.auto_switch(plugin).await?;
        }
        self.plugins_changed(plugin);
        Ok(())
    }

    /// Computes the takeover of `rows` by `to` outside any transaction (D301); any failure stops all.
    pub(crate) async fn migrate_rows(&self, to: &'static Plugin, rows: &[Row]) -> KResult<Vec<UpgradeItem>> {
        let mut items = Vec::new();
        for r in rows {
            let from = r.plugin_version.clone().unwrap_or_default();
            let short = r.kind.split_once(':').map(|(_, k)| k).unwrap_or_default();
            let ctx = json!({ "resource": self.resource(r)?, "fromVersion": from });
            let info = CallInfo { pure: true, ..Default::default() };
            let out = self
                .call_version(to, "kinds", short, "migrate", json!([ctx, r.body, from]), info, None, None)
                .await
                .map_err(|e| {
                    let mut pe = match e {
                        SandboxError::Host(pe) => pe,
                        other => other.to_protocol(),
                    };
                    pe.params.insert("reason".into(), "migrateFailed".into());
                    pe.params.insert("resource".into(), r.id.clone());
                    pe.code = ErrorCode::PluginError;
                    pe
                })?;
            let body = match out {
                Value::Null => r.body.clone(),
                Value::Object(o) => o.into_iter().collect(),
                _ => {
                    return Err(err_p(ErrorCode::PluginError, &[("reason", "migrateFailed"), ("resource", &r.id)]));
                }
            };
            // D311/D318: a takeover may not touch what only the user grants. Text fields that may
            // hold secret references may change, but not the set of names in them.
            let new_kind = to.kind(short);
            let old_kind = self.registry.kind_at(&r.kind, r.plugin_version.as_deref()).map(|(_, k)| k);
            let mut keys = new_kind.map(|k| k.protected_fields()).unwrap_or_default();
            if let Some(old) = old_kind {
                keys.extend(old.protected_fields());
            }
            let refs_only = |k: &str| [new_kind, old_kind].iter().flatten().any(|d| d.fields.get(k).is_some_and(|f| f.secrets));
            let names = |b: &JsonMap, k: &str| b.get(k).and_then(Value::as_str).map(crate::secrets::references).unwrap_or_default();
            let changed = |k: &String| {
                if refs_only(k) {
                    let (a, b): (BTreeSet<String>, BTreeSet<String>) = (names(&r.body, k).into_iter().collect(), names(&body, k).into_iter().collect());
                    a != b
                } else {
                    r.body.get(k.as_str()) != body.get(k.as_str())
                }
            };
            if let Some(k) = keys.iter().find(|k| changed(k)) {
                return Err(err_p(ErrorCode::Denied, &[("reason", "grantField"), ("field", k), ("resource", &r.id)]));
            }
            items.push(UpgradeItem { id: r.id.clone(), rev: r.rev, body });
        }
        Ok(items)
    }

    /// Makes `version` the one used for new resources, and lets it take over the resources of
    /// older versions it `upgradesFrom` (one batch, all or nothing). Others stay where they are.
    pub async fn activate_version(&self, plugin: &str, version: &str) -> KResult<UpgradeResult> {
        let to = self.registry.version(plugin, version).ok_or_else(|| not_found("plugin"))?;
        if !self.version_confirmed(to) {
            return Err(denied("notConfirmed"));
        }
        // D344: not to a version that enabled dependents do not accept (an automatic switch
        // records this as its failure).
        let w = crate::deps::WhatIf { plugin: plugin.into(), active: Some(Some(to)), on: None };
        self.refuse_if_dependents("plugin.upgrade", plugin, &w).await?;
        let mut take = Vec::new();
        let mut kept = 0u32;
        for k in to.manifest.contributes.kinds.iter().map(|k| to.full(&k.id)).collect::<BTreeSet<_>>() {
            for r in self.read(|c| store::of_kind(c, &k))? {
                match r.plugin_version.as_deref() {
                    Some(v) if v == version => {}
                    Some(v) if to.upgrades_from(v) => take.push(r),
                    _ => kept += 1,
                }
            }
        }
        // Kinds the new version no longer has stay on their versions too.
        let prefix = format!("{plugin}:");
        let all_kinds: i64 = self.read(|c| {
            c.query_row(
                "SELECT count(*) FROM resources WHERE substr(kind, 1, length(?1)) = ?1 AND deleted_at IS NULL AND plugin_version IS NOT ?2",
                rusqlite::params![prefix, version],
                |r| r.get(0),
            )
        })?;
        kept = kept.max((all_kinds as u32).saturating_sub(take.len() as u32));
        let items = match self.migrate_rows(to, &take).await {
            Ok(i) => i,
            Err(e) => {
                let _ = self
                    .pipeline
                    .execute(Actor::User, Command::Refused { op: "plugin.upgrade".into(), object: plugin.into(), error: e.clone() })
                    .await;
                return Err(e);
            }
        };
        let upgraded = items.len() as u32;
        let prev_active = self.registry.active_version(plugin);
        let out = self
            .execute(Actor::User, Command::Upgrade { plugin: plugin.into(), to: version.into(), items, set_active: true, prev_active: prev_active.clone() })
            .await?;
        // D314: going back to an older version by hand pins it (no automatic upgrade on the next scan).
        let older = prev_active
            .and_then(|v| semver::Version::parse(&v).ok())
            .is_some_and(|v| to.semver() < v);
        if older {
            let set = vec![("pinned".to_string(), Some(version.to_string()))];
            self.execute(Actor::User, Command::PluginState { plugin: plugin.into(), set }).await?;
        }
        self.registry.set_active(plugin, Some(version));
        self.clear_switch_failure(plugin).await;
        self.settle_dependents().await;
        self.plugins_changed(plugin);
        Ok(UpgradeResult { batch: out.id, upgraded, kept })
    }

    pub async fn undo_upgrade(&self, batch: &str, also: Vec<String>) -> KResult<UndoUpgradeResult> {
        // Review #2 (D344): the version the undo goes back to must keep enabled dependents working.
        let info: Option<(String, String, Option<i64>, Option<String>)> = self
            .read(|c| {
                c.query_row("SELECT plugin, from_version, undone_at, prev_active FROM upgrade_batches WHERE id = ?1", [batch], |r| {
                    Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
                })
                .map(Some)
                .or_else(|e| if e == rusqlite::Error::QueryReturnedNoRows { Ok(None) } else { Err(e) })
            })?;
        if let Some((plugin, from, None, prev_active)) = info {
            let lowest = from.split(',').filter(|v| !v.is_empty()).min_by_key(|v| semver::Version::parse(v).unwrap_or(semver::Version::new(0, 0, 0)));
            let back = prev_active.as_deref().or(lowest).map(String::from);
            // As `refresh_active` will pick: that version if usable, else the newest confirmed one.
            let next = back
                .as_deref()
                .and_then(|v| self.registry.version(&plugin, v))
                .filter(|p| self.version_confirmed(p))
                .or_else(|| self.registry.versions(&plugin).into_iter().rev().find(|p| self.version_confirmed(p)));
            if back.is_some() {
                let w = crate::deps::WhatIf { plugin: plugin.clone(), active: Some(next), on: None };
                self.refuse_if_dependents("plugin.undoUpgrade", &plugin, &w).await?;
            }
        }
        let out = self.execute(Actor::User, Command::UndoUpgrade { batch: batch.into(), also }).await?;
        let modified: Vec<NamedRef> = out.id.as_deref().and_then(|s| serde_json::from_str(s).ok()).unwrap_or_default();
        self.refresh_active();
        self.settle_dependents().await;
        let plugin: Option<String> =
            self.read(|c| c.query_row("SELECT plugin FROM upgrade_batches WHERE id = ?1", [batch], |r| r.get(0))).ok();
        if let Some(p) = plugin {
            self.plugins_changed(&p);
        }
        Ok(UndoUpgradeResult { restored: out.rows.len() as u32, modified })
    }

    /// §7.6 “其他情形”: rows coming back (undelete) bound to a version that is gone are taken over by
    /// the active version when it can, else refused.
    pub async fn rebind_missing(&self, rows: &[Row]) -> KResult<()> {
        let mut by_plugin: std::collections::BTreeMap<String, Vec<Row>> = Default::default();
        for r in rows {
            let (Some(v), Some((pid, _))) = (r.plugin_version.as_deref(), crate::manifest::Registry::split(&r.kind)) else { continue };
            if self.registry.version(pid, v).is_none() {
                by_plugin.entry(pid.to_string()).or_default().push(r.clone());
            }
        }
        for (pid, rows) in by_plugin {
            let to = self.registry.plugin(&pid).ok_or_else(|| invalid("needsVersion"))?;
            if rows.iter().any(|r| !r.plugin_version.as_deref().is_some_and(|v| to.upgrades_from(v))) {
                return Err(invalid("needsVersion"));
            }
            let items = self.migrate_rows(to, &rows).await?;
            self.execute(Actor::User, Command::Upgrade { plugin: pid.clone(), to: to.version.clone(), items, set_active: false, prev_active: None })
                .await?;
        }
        Ok(())
    }

    /// The version table of the plugin page.
    pub fn version_rows(&self, plugin: &str) -> KResult<Vec<PluginVersion>> {
        let active = self.registry.active_version(plugin);
        let pinned = self.plugin_param(plugin, "pinned");
        self.registry
            .versions(plugin)
            .into_iter()
            .rev()
            .map(|p| {
                let n: i64 = self.read(|c| {
                    c.query_row(
                        "SELECT count(*) FROM resources WHERE substr(kind, 1, length(?1)) = ?1 AND plugin_version = ?2 AND deleted_at IS NULL",
                        rusqlite::params![format!("{plugin}:"), p.version],
                        |r| r.get(0),
                    )
                })?;
                let installed_at = std::fs::metadata(&p.dir)
                    .and_then(|m| m.modified())
                    .ok()
                    .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                    .map(|d| d.as_millis() as i64)
                    .unwrap_or(0);
                Ok(PluginVersion {
                    version: p.version.clone(),
                    installed_at,
                    active: active.as_deref() == Some(p.version.as_str()),
                    pinned: pinned.as_deref() == Some(p.version.as_str()),
                    notes: String::new(),
                    confirmed: Some(self.version_confirmed(p)),
                    resource_count: Some(n as u64),
                    // D312: each version's own permissions, and the fingerprint to confirm them.
                    permissions: p.permission_list(|_| self.version_confirmed(p)),
                    fingerprint: perm_fingerprint(&p.permissions()),
                    signing: Some(self.plugin_signing(&p.signing)),
                    programs: Some(p.runs_programs()),
                })
            })
            .collect()
    }

    pub fn last_upgrade(&self, plugin: &str) -> KResult<Option<UpgradeBatchInfo>> {
        self.read(|c| {
            c.query_row(
                "SELECT b.id, b.from_version, b.to_version, b.at, b.undone_at, (SELECT count(*) FROM upgrade_items i WHERE i.batch = b.id)
                 FROM upgrade_batches b WHERE b.plugin = ?1 ORDER BY b.at DESC, b.rowid DESC LIMIT 1",
                [plugin],
                |r| {
                    Ok(UpgradeBatchInfo {
                        batch: r.get(0)?,
                        from: r.get(1)?,
                        to: r.get(2)?,
                        at: r.get(3)?,
                        undone: r.get::<_, Option<i64>>(4)?.is_some(),
                        count: r.get::<_, i64>(5)? as u64,
                    })
                },
            )
            .map(Some)
            .or_else(|e| if e == rusqlite::Error::QueryReturnedNoRows { Ok(None) } else { Err(e) })
        })
    }
}
