//! A plugin's switch and settings: turning it on and off, its setting values, and what the
//! plugin page shows of it (`plugin.get`).

use onedesk_protocol::*;

use crate::kernel::Inner;
use crate::manifest::{Plugin, SettingType};
use crate::pipeline::{Actor, Command};
use crate::store;
use crate::util::*;

/// D295: a setting value.
pub const MAX_SETTING_BYTES: usize = 4 * 1024;

impl Inner {
    /// Round 18: the full kinds a `resource` setting may name (`@implements:` expanded).
    pub(crate) fn setting_kinds(&self, p: &Plugin, decl: &crate::manifest::SettingDecl) -> Vec<String> {
        let ks = decl.kinds.clone().unwrap_or_default();
        self.expand_implements(p, &ks).iter().map(|k| p.kind_ref(k)).collect()
    }

    fn setting_options(&self, p: &Plugin, decl: &crate::manifest::SettingDecl) -> Vec<FieldOption> {
        let mut opts: Vec<(String, String)> = Vec::new();
        for k in self.setting_kinds(p, decl) {
            for r in self.read(|c| store::of_kind(c, &k)).unwrap_or_default() {
                opts.push((r.name, r.id));
            }
        }
        opts.sort();
        opts.truncate(crate::pages::MAX_REF_OPTIONS);
        opts.into_iter().map(|(name, id)| FieldOption { value: id, label: Label::Text(name) }).collect()
    }

    pub fn setting_value(&self, plugin: &Plugin, name: &str) -> Option<String> {
        let decl = plugin.setting(name)?;
        Some(self.plugin_param(&plugin.id, &format!("settings.{name}")).unwrap_or_else(|| decl.default.clone()))
    }

    /// Trees a plugin's state shows in: its kinds' trees, its provided trees, the plugins tree.
    pub(crate) fn plugin_trees(&self, p: &Plugin) -> Vec<String> {
        let mut trees: Vec<String> = p.manifest.contributes.kinds.iter().filter_map(|k| k.tree.as_deref().map(|t| p.tree_ref(t))).collect();
        trees.extend(p.manifest.contributes.trees.iter().map(|t| p.full(&t.id)));
        trees.push(store::TREE_PLUGINS.into());
        trees.sort();
        trees.dedup();
        trees
    }

    pub async fn set_enabled(&self, plugin: &str, enabled: bool) -> KResult<()> {
        let p = self.registry.plugin(plugin).ok_or_else(|| not_found("plugin"))?;
        if !enabled {
            // D344: not while enabled plugins depend on it.
            let w = crate::deps::WhatIf { plugin: plugin.into(), on: Some(false), ..Default::default() };
            self.refuse_if_dependents("plugin.state", plugin, &w).await?;
        }
        let value = (!enabled).then(|| "false".to_string());
        self.execute(Actor::User, Command::PluginState { plugin: plugin.into(), set: vec![("enabled".into(), value)] }).await?;
        if !enabled {
            self.stop_runs_of(plugin);
            self.drop_runtime(plugin).await;
            self.drop_install_request(plugin, crate::install_requests::GONE_DISABLED);
        }
        self.settle_dependents().await;
        self.emit(topic::PLUGINS, None, None);
        for t in self.plugin_trees(p) {
            self.emit(format!("{}{t}", topic::TREE), None, None);
        }
        Ok(())
    }

    pub(crate) async fn set_setting(&self, p: PluginSetSettingParams) -> KResult<()> {
        let plugin = self.registry.plugin(&p.plugin).ok_or_else(|| not_found("plugin"))?;
        let decl = plugin.setting(&p.name).ok_or_else(|| err_p(ErrorCode::Invalid, &[("reason", "unknownSetting")]))?;
        let value = if decl.ty == SettingType::Number { p.value.trim().to_string() } else { p.value.clone() };
        if value.len() > MAX_SETTING_BYTES {
            return Err(err_p(ErrorCode::Invalid, &[("reason", "tooLarge")]));
        }
        if !decl.accepts(&value) {
            return Err(err_p(ErrorCode::Invalid, &[("reason", "badValue")]));
        }
        // Round 18: a `resource` setting names a live resource of one of its kinds.
        if decl.ty == SettingType::Resource && !value.is_empty() {
            let kinds = self.setting_kinds(plugin, decl);
            let ok = self.read(|c| store::get(c, &value))?.is_some_and(|r| r.deleted_at.is_none() && kinds.contains(&r.kind));
            if !ok {
                return Err(err_p(ErrorCode::Invalid, &[("reason", "badValue")]));
            }
        }
        let set = vec![(format!("settings.{}", p.name), Some(value))];
        self.execute(Actor::User, Command::PluginState { plugin: p.plugin.clone(), set }).await?;
        self.emit(topic::PLUGINS, None, None);
        Ok(())
    }

    pub fn plugin_detail(&self, id: &str) -> KResult<Option<PluginDetail>> {
        let Some(p) = self.registry.plugin(id) else {
            // A package whose manifest was refused still has a page that says why.
            let Some(rej) = self.rejected_for(id) else { return Ok(None) };
            return Ok(Some(PluginDetail {
                id: id.into(),
                name: Label::Text(id.into()),
                icon: "puzzle".into(),
                description: Label::Text(String::new()),
                author: String::new(),
                license: String::new(),
                homepage: String::new(),
                enabled: false,
                builtin: false,
                versions: vec![],
                settings: vec![],
                permissions: vec![],
                provides: PluginProvides::default(),
                load: PluginLoad { state: PluginLoadState::Error, message: Some(rej.reason.clone()), at: None, ms: None, params: None },
                resource_count: 0,
                folders: vec![],
                last_upgrade: None,
                unconfirmed: vec![],
                switch_failure: None,
                depends: Some(vec![]),
                dependents: Some(vec![]),
                unmet_exports: Some(vec![]),
                runtime: Some(PluginRuntime::Idle),
            }));
        };
        let m = &p.manifest;
        let working = self.plugin_enabled(id);
        // `enabled` is the user's switch; `load` says whether it works and, if not, why (round 7).
        let enabled = self.plugin_switched_on(id);
        let load_message = if self.unmet_dependency(id).is_some() {
            Some("dependsUnmet".to_string())
        } else if working && !self.unexported_kinds(p).is_empty() {
            Some("notExported".to_string())
        } else {
            None
        };
        let settings = m
            .contributes
            .settings
            .iter()
            .map(|s| PluginSetting {
                name: s.name.clone(),
                label: p.label(&s.label),
                kind: match s.ty {
                    SettingType::Text => FieldKind::Text,
                    SettingType::Number => FieldKind::Number,
                    SettingType::Boolean => FieldKind::Boolean,
                    SettingType::Enum => FieldKind::Enum,
                    SettingType::Resource => FieldKind::Ref,
                },
                value: self.setting_value(p, &s.name).unwrap_or_default(),
                options: match s.ty {
                    // The resources it may name, by name (the shell shows a picker, as for a `ref` field).
                    SettingType::Resource => Some(self.setting_options(p, s)),
                    _ => s.options.as_ref().map(|o| o.iter().map(|x| FieldOption { value: x.value.clone(), label: p.label(&x.label) }).collect()),
                },
                hint: s.hint.as_ref().map(|h| p.label(h)),
            })
            .collect();
        let folders = self.folder_grants(id)?;
        let confirmed = self.version_confirmed(p);
        let permissions = p.permission_list(|pid| if pid == "files" { !folders.is_empty() } else { confirmed });
        let kinds: Vec<String> = m.contributes.kinds.iter().map(|k| p.full(&k.id)).collect();
        let resource_count: u64 = self.read(|c| {
            kinds.iter().try_fold(0u64, |n, k| {
                c.query_row("SELECT count(*) FROM resources WHERE kind = ?1 AND deleted_at IS NULL", [k], |r| r.get::<_, i64>(0))
                    .map(|x| n + x as u64)
            })
        })?;
        Ok(Some(PluginDetail {
            id: id.into(),
            name: p.label(&m.name),
            icon: m.icon.clone(),
            description: m.description.as_deref().map(|d| p.label(d)).unwrap_or(Label::Text(String::new())),
            author: m.author.clone(),
            license: m.license.clone(),
            homepage: m.homepage.clone(),
            enabled,
            builtin: false,
            versions: self.version_rows(id)?,
            settings,
            permissions,
            provides: PluginProvides {
                kinds: m.contributes.kinds.iter().map(|k| p.label(&k.label)).collect(),
                actions: m.contributes.actions.iter().map(|a| p.label(&a.label)).collect(),
                trees: m.contributes.trees.iter().map(|t| p.label(&t.label)).collect(),
                result_tabs: m.contributes.pages.iter().flat_map(|pg| pg.result_tabs.iter().map(|t| p.label(&t.label))).collect(),
                other: m.contributes.commands.iter().map(|c| p.label(&c.label)).collect(),
            },
            load: PluginLoad {
                state: if working { PluginLoadState::Loaded } else { PluginLoadState::Disabled },
                message: load_message,
                at: None,
                ms: None,
                params: self
                    .unmet_dependency(id)
                    .map(|(plugin, range)| [("plugin".to_string(), plugin), ("range".to_string(), range)].into()),
            },
            resource_count,
            folders,
            last_upgrade: self.last_upgrade(id)?,
            unconfirmed: self.registry.versions(id).into_iter().filter(|v| !self.version_confirmed(v)).map(|v| v.version.clone()).collect(),
            switch_failure: self.switch_failure(id),
            depends: Some(self.dependency_rows(p)),
            dependents: Some(self.dependents_of(id)),
            unmet_exports: Some(self.unmet_exports(p)),
            runtime: Some(if self.runtime_live(id) { PluginRuntime::Live } else { PluginRuntime::Idle }),
        }))
    }

    pub fn rejected_for(&self, id: &str) -> Option<crate::manifest::Rejection> {
        self.registry
            .rejected()
            .into_iter()
            .find(|r| r.path.parent().and_then(|p| p.file_name()).is_some_and(|n| n.to_string_lossy() == id))
    }
}
