//! `command.execute` and folder grants (week1-protocol §4, §7).

/// Round 17 (D428): most answers a `confirm` effect may offer.
pub const MAX_CONFIRM_CHOICES: usize = 8;

use onedesk_protocol::*;
use serde_json::{json, Value};

use crate::kernel::{node_target, url_encode, Inner};
use crate::manifest::Registry;
use crate::pipeline::{Actor, Command};
use crate::store::{self, KIND_GROUP};
use crate::util::*;

fn bad_effects(detail: String) -> onedesk_protocol::ProtocolError {
    onedesk_protocol::ProtocolError {
        code: ErrorCode::PluginError,
        params: [("reason".to_string(), "badOutput".to_string())].into(),
        detail: Some(detail),
    }
}

pub const DEFAULT_ENV_NAME: &str = "New environment";
pub const DEFAULT_CONFIG_NAME: &str = "New configuration";
/// D473: the name of a new resource tree until its user names it.
pub const DEFAULT_TREE_NAME: &str = "New tree";

/// The resource a node command is about: `nodeKey`, or a `resource:` target.
fn node_resource(c: &CommandContext) -> KResult<String> {
    c.node_key
        .clone()
        .or_else(|| c.target.as_deref().and_then(|t| t.strip_prefix("resource:")).map(String::from))
        .ok_or_else(|| invalid_params("nodeKey"))
}

impl Inner {
    pub async fn command(&self, p: CommandExecuteParams, client: Option<String>) -> KResult<Vec<CommandEffect>> {
        let c = p.context;
        if let Some(r) = self.command3(&p.id, &c).await {
            return r;
        }
        let arg = |k: &str| c.args.as_ref().and_then(|a| a.get(k)).and_then(Value::as_str).map(String::from);
        match p.id.as_str() {
            "node.open" => {
                let target = match (&c.target, &c.tree, &c.node_key) {
                    (Some(t), _, _) => t.clone(),
                    (None, Some(tree), Some(key)) if self.stored_tree(tree).is_ok() => {
                        // D473: a group opens too: its page holds its information (default environment).
                        let r = self.row_in_tree(tree, key)?;
                        format!("resource:{}", r.id)
                    }
                    (None, Some(tree), Some(key)) => node_target(tree, key),
                    _ => return Err(invalid_params("node.open needs a target or a node")),
                };
                Ok(vec![CommandEffect::Open { target, params: None, env_id: None }])
            }
            "node.rename" => {
                let (tree, key) = c.tree.clone().zip(c.node_key.clone()).ok_or_else(|| invalid_params("node"))?;
                self.stored_tree(&tree)?;
                self.row_in_tree(&tree, &key)?;
                Ok(vec![CommandEffect::Rename { tree, key }])
            }
            "node.newGroup" => {
                let tree = c.tree.clone().unwrap_or_else(|| store::TREE_RESOURCES.into());
                let parent = match &c.node_key {
                    Some(k) => {
                        let r = self.row_in_tree(&tree, k)?;
                        // Inside the node when it is a group, otherwise next to it.
                        if r.kind == KIND_GROUP { Some(r.id) } else { r.parent_id }
                    }
                    None => None,
                };
                let id = self.create_group(&tree, parent, &arg("name").unwrap_or_default()).await?;
                Ok(vec![CommandEffect::Reveal { tree: tree.clone(), key: id.clone() }, CommandEffect::Rename { tree, key: id }])
            }
            "node.delete" => {
                let key = c.node_key.clone().ok_or_else(|| invalid_params("nodeKey"))?;
                let row = self.live_row(&key)?;
                if self.hidden_tree(&row) || c.tree.as_deref().is_some_and(|t| self.row_in_tree(t, &row.id).is_err()) {
                    return Err(not_found("node"));
                }
                let out = self.execute(Actor::User, Command::Delete { id: row.id }).await?;
                Ok(out
                    .rows
                    .iter()
                    .filter(|r| r.kind != KIND_GROUP)
                    .map(|r| CommandEffect::CloseTarget { target: format!("resource:{}", r.id) })
                    .collect())
            }
            "env.newChild" | "config.newChild" => {
                let env = p.id == "env.newChild";
                let (tree, kind, default) = if env {
                    (store::TREE_ENV, store::KIND_ENV, DEFAULT_ENV_NAME)
                } else {
                    (store::TREE_CONFIG, store::KIND_CONFIG, DEFAULT_CONFIG_NAME)
                };
                let parent = match &c.node_key {
                    Some(k) => Some(self.row_in_tree(tree, k)?.id),
                    None => None,
                };
                let sibs = self.read(|conn| store::children(conn, tree, parent.as_deref(), 0, u32::MAX))?;
                let mut name = arg("name").filter(|n| !n.trim().is_empty()).unwrap_or_else(|| default.to_string());
                let base = name.clone();
                let mut i = 2;
                while sibs.iter().any(|s| s.name == name) {
                    name = format!("{base} {i}");
                    i += 1;
                }
                let out = self
                    .execute(
                        Actor::User,
                        Command::Create(crate::pipeline::NewResource {
                            kind: kind.into(),
                            tree: None,
                            parent,
                            name,
                            description: String::new(),
                            tags: vec![],
                            body: JsonMap::new(),
                            plugin_version: None,
                        }),
                    )
                    .await?;
                let id = out.id.ok_or_else(|| internal("no id"))?;
                let tree = tree.to_string();
                Ok(vec![CommandEffect::Reveal { tree: tree.clone(), key: id.clone() }, CommandEffect::Rename { tree, key: id }])
            }
            // D473: resource trees of the user's own.
            "tree.new" => {
                let trees = self.read(store::resource_trees)?;
                let mut name = arg("name").filter(|n| !n.trim().is_empty()).unwrap_or_else(|| DEFAULT_TREE_NAME.to_string());
                let base = name.clone();
                let mut i = 2;
                while trees.iter().any(|t| t.name == name) {
                    name = format!("{base} {i}");
                    i += 1;
                }
                let out = self
                    .execute(
                        Actor::User,
                        Command::Create(crate::pipeline::NewResource {
                            kind: store::KIND_TREE.into(),
                            tree: None,
                            parent: None,
                            name,
                            description: String::new(),
                            tags: vec![],
                            body: JsonMap::new(),
                            plugin_version: None,
                        }),
                    )
                    .await?;
                let id = out.id.ok_or_else(|| internal("no id"))?;
                Ok(vec![CommandEffect::Open { target: format!("resource:{id}"), params: None, env_id: None }])
            }
            "tree.info" => {
                let view = c.tree.clone().ok_or_else(|| invalid_params("tree"))?;
                let root = match self.resource_view(&view).ok_or_else(|| not_found("tree"))? {
                    Some(id) => id,
                    None => self
                        .read(store::resource_trees)?
                        .into_iter()
                        .find(store::is_default_tree)
                        .map(|t| t.id)
                        .ok_or_else(|| not_found("tree"))?,
                };
                Ok(vec![CommandEffect::Open { target: format!("resource:{root}"), params: None, env_id: None }])
            }
            "node.moveToTree" => {
                let id = node_resource(&c)?;
                let row = self.live_row(&id)?;
                if row.tree.as_deref() != Some(store::TREE_RESOURCES) || row.kind == store::KIND_TREE {
                    return Err(not_found("node"));
                }
                let here = self.view_of_row(&row);
                let trees = self.read(store::resource_trees)?;
                if let Some(view) = arg("tree") {
                    let root = self.resource_view(&view).ok_or_else(|| not_found("tree"))?;
                    self.execute(Actor::User, Command::Move { id: row.id.clone(), dest: crate::pipeline::MoveDest::Inside(root) }).await?;
                    return Ok(vec![CommandEffect::Reveal { tree: view, key: row.id }]);
                }
                let choices: Vec<ConfirmChoice> = trees
                    .iter()
                    .map(|t| (store::view_of(t), t))
                    .filter(|(v, _)| Some(v) != here.as_ref())
                    .take(MAX_CONFIRM_CHOICES)
                    .map(|(v, t)| ConfirmChoice {
                        id: v,
                        label: Some(Label::Text(if t.name.trim().is_empty() { store::TREE_RESOURCES.into() } else { t.name.clone() })),
                        danger: None,
                    })
                    .collect();
                if choices.is_empty() {
                    return Ok(vec![]);
                }
                Ok(vec![CommandEffect::Confirm {
                    message: Label::Text("node.moveToTree.pick".into()),
                    command: "node.moveToTree".into(),
                    danger: None,
                    choices: Some(choices),
                    choice_arg: Some("tree".into()),
                    irreversible: None,
                }])
            }
            "node.favorite" | "node.unfavorite" => {
                let id = node_resource(&c)?;
                self.set_favorite(&id, p.id == "node.favorite").await?;
                Ok(vec![])
            }
            "deleted.restore" => {
                let id = c.node_key.clone().ok_or_else(|| invalid_params("nodeKey"))?;
                self.undelete(&id).await?;
                Ok(vec![])
            }
            "deleted.purge" => {
                let id = c.node_key.clone().ok_or_else(|| invalid_params("nodeKey"))?;
                let confirmed = c.args.as_ref().and_then(|a| a.get("confirmed")).and_then(Value::as_bool).unwrap_or(false);
                if !confirmed {
                    // Irreversible: ask first, then the shell runs the command again with `args.confirmed`.
                    return Ok(vec![CommandEffect::Confirm {
                        message: Label::Text("deleted.purge.confirm".into()),
                        command: "deleted.purge".into(),
                        danger: Some(true),
                            choices: None,
                            choice_arg: None,
                            irreversible: Some(true),
                    }]);
                }
                self.purge(&id).await?;
                Ok(vec![CommandEffect::CloseTarget { target: format!("resource:{id}") }])
            }
            "open.audit" => Ok(vec![CommandEffect::Open { target: "core:audit".into(), params: None, env_id: None }]),
            "open.deleted" => Ok(vec![CommandEffect::Open { target: "core:deleted".into(), params: None, env_id: None }]),
            "plugin.grantFolder" => {
                let plugin = arg("plugin")
                    .or_else(|| c.tree.as_deref().and_then(Registry::split).map(|(p, _)| p.to_string()))
                    .ok_or_else(|| invalid_params("plugin"))?;
                self.registry.plugin(&plugin).ok_or_else(|| not_found("plugin"))?;
                Ok(vec![CommandEffect::PickFolder { plugin, replace: None }])
            }
            id if id.starts_with("new:") => {
                let kind = &id[4..];
                let (owner, _) = self.registry.kind(kind).ok_or_else(|| not_found("kind"))?;
                if !self.plugin_enabled(&owner.id) {
                    return Err(denied("pluginDisabled"));
                }
                // D356: not while a tree or page the kind borrows is not exported.
                self.kind_usable(kind)?;
                // D473, widened in stage 0 (docs/blueprint/stages/0-check-and-tidy.md §5): inside the chosen node when
                // it takes this kind — a group, but also a book, a register, a box of letters — else inside the
                // nearest node above it that does, else at the top of the tree in view. A copy never takes anything
                // (the write would be refused), nor does a deleted node; a starter's pages are the reader's own and do (D591).
                let rules = self.registry.rules();
                let takes = |r: &store::Row| r.deleted_at.is_none() && r.origin != store::ORIGIN_COPY && rules.get(&r.kind).is_some_and(|x| x.accepts.iter().any(|a| a == "*" || a == kind));
                let parent = match &c.node_key {
                    Some(k) => self.read(|conn| {
                        let Some(row) = store::get(conn, k)? else { return Ok(None) };
                        if takes(&row) {
                            return Ok(Some(row.id));
                        }
                        Ok(store::ancestors(conn, &row)?.into_iter().rev().find(|a| takes(a)).map(|a| a.id))
                    })?,
                    None => None,
                }
                .or_else(|| c.tree.as_deref().and_then(|t| self.resource_view(t)).flatten());
                let target = match parent {
                    Some(p) => format!("new:{kind}?parent={}", url_encode(&p)),
                    None => format!("new:{kind}"),
                };
                Ok(vec![CommandEffect::Open { target, params: None, env_id: None }])
            }
            id => {
                let (pid, name) = Registry::split(id).ok_or_else(|| not_found("command"))?;
                let plugin = self.registry.plugin(pid).ok_or_else(|| not_found("command"))?;
                if plugin.command(name).is_none() {
                    if let Some(a) = plugin.action(name) {
                        return self.menu_run(plugin, a, &c).await;
                    }
                }
                plugin.command(name).ok_or_else(|| not_found("command"))?;
                if !self.plugin_enabled(pid) {
                    return Err(denied("pluginDisabled"));
                }
                let ctx = json!({ "target": c.target, "locale": c.locale });
                let context = serde_json::to_value(&c).map_err(internal)?;
                let out = self.call_plugin(pid, "commands", name, "", json!([ctx, context]), client).await?;
                let out = if out.is_null() { json!([]) } else { out };
                let effects: Vec<CommandEffect> = serde_json::from_value(out).map_err(|e| bad_effects(e.to_string()))?;
                // A plugin's command may not ask for consent dialogs (folder grants, confirmations)
                // on anyone's behalf, and may only open real targets.
                for e in &effects {
                    match e {
                        CommandEffect::Open { target, .. } if !crate::pages::is_target(target) => {
                            return Err(bad_effects(format!("bad open target {target}")))
                        }
                        // Round 17 (D428): a confirmation that runs one of its own commands again.
                        CommandEffect::Confirm { command, choices, choice_arg, .. } => {
                            let own = Registry::split(command).is_some_and(|(p, n)| p == pid && plugin.command(n).is_some());
                            if !own {
                                return Err(bad_effects(format!("confirm may only run the plugin's own commands, not {command}")));
                            }
                            let ok_id = |s: &str| !s.is_empty() && s.len() <= 64 && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
                            if choices.as_ref().is_some_and(|c| c.is_empty() || c.len() > MAX_CONFIRM_CHOICES || c.iter().any(|x| !ok_id(&x.id)))
                                || choice_arg.as_deref().is_some_and(|a| !ok_id(a) || a == "confirmed")
                            {
                                return Err(bad_effects("bad confirm choices".into()));
                            }
                        }
                        CommandEffect::PickFolder { .. } => return Err(bad_effects("effect not allowed from a plugin command".into())),
                        _ => {}
                    }
                }
                // Round 16 (X9): a command (a tree toolbar's "one level / two levels") may change
                // what its provided trees show: they are asked again.
                for t in plugin.manifest.contributes.trees.iter().filter(|t| t.source == onedesk_protocol::TreeSource::Provided) {
                    self.emit(format!("{}{}", onedesk_protocol::topic::TREE, plugin.full(&t.id)), None, None);
                }
                Ok(effects)
            }
        }
    }

    /// Review #6: a dependent's action from a resource's context menu — started like from the
    /// page (same checks in `run.start`), then its run is opened. `confirm` asks first.
    async fn menu_run(&self, plugin: &'static crate::manifest::Plugin, a: &crate::manifest::ActionDef, c: &CommandContext) -> KResult<Vec<CommandEffect>> {
        let id = node_resource(c)?;
        let row = self.live_row(&id)?;
        let applies = a.kinds.iter().flatten().any(|k| *k == row.kind) && self.export_allows(plugin, &row.kind, false);
        if !applies {
            return Err(not_found("command"));
        }
        let full = plugin.full(&a.id);
        let confirmed = c.args.as_ref().and_then(|x| x.get("confirmed")).and_then(Value::as_bool).unwrap_or(false);
        if let (Some(k), false) = (a.confirm.as_deref(), confirmed) {
            return Ok(vec![CommandEffect::Confirm {
                message: plugin.label(k),
                command: full,
                danger: None,
                choices: None,
                choice_arg: None,
                irreversible: None,
            }]);
        }
        let p = RunStartParams {
            result_run: None,
            action: full,
            resource_id: Some(id.clone()),
            target: format!("resource:{id}"),
            tab_id: c.tab_id.clone().unwrap_or_default(),
            env_id: None,
            input: JsonMap::new(),
            params: Default::default(),
            locale: c.locale.clone(),
        };
        let run = self.run_start(p, None).await?;
        Ok(vec![CommandEffect::Open { target: format!("run:{run}"), params: None, env_id: None }])
    }

    pub fn grants_of(&self, plugin: &str) -> KResult<PluginGrants> {
        self.registry.plugin(plugin).ok_or_else(|| not_found("plugin"))?;
        Ok(PluginGrants { plugin: plugin.into(), folders: self.folder_grants(plugin)? })
    }

    async fn set_grant(&self, plugin: &str, folder: String, add: bool) -> KResult<()> {
        self.set_grant_as(plugin, folder, add, None).await
    }

    async fn set_grant_as(&self, plugin: &str, folder: String, add: bool, replace: Option<String>) -> KResult<()> {
        let out = self.execute(Actor::User, Command::Grant { plugin: plugin.into(), folder, add, replace }).await?;
        if !out.changed {
            return Ok(());
        }
        // Trees the plugin provides may now show different roots.
        if let Some(p) = self.registry.plugin(plugin) {
            for t in p.manifest.contributes.trees.iter().filter(|t| t.source == TreeSource::Provided) {
                self.emit(format!("{}{}", topic::TREE, p.full(&t.id)), None, None);
            }
        }
        Ok(())
    }

    /// Round 17 (X18): `plugin.replaceFolder` — the new folder (checked as for `grantFolder`)
    /// takes the old one's place.
    pub async fn replace_folder(&self, p: PluginReplaceFolderParams) -> KResult<PluginGrants> {
        let canon = self.grantable(&p.plugin, &p.new_path)?;
        if !self.folder_grants(&p.plugin)?.contains(&p.path) {
            return Err(not_found("grant"));
        }
        self.set_grant_as(&p.plugin, canon, true, Some(p.path)).await?;
        self.grants_of(&p.plugin)
    }

    pub async fn grant_folder(&self, p: PluginFolderParams) -> KResult<PluginGrants> {
        if self.cfg.policy.files_only.is_some() {
            return Err(crate::util::denied("hostPolicy"));
        }
        let canon = self.grantable(&p.plugin, &p.path)?;
        self.set_grant(&p.plugin, canon, true).await?;
        self.grants_of(&p.plugin)
    }

    /// A folder the user may grant to `plugin`, canonicalized.
    fn grantable(&self, plugin: &str, path: &str) -> KResult<String> {
        let plugin = self.registry.plugin(plugin).ok_or_else(|| not_found("plugin"))?;
        if !plugin.manifest.requires.files {
            return Err(denied("notRequested"));
        }
        let path = std::path::Path::new(path);
        if !path.is_absolute() {
            return Err(invalid("notAbsolute"));
        }
        if !path.is_dir() {
            return Err(invalid("notFolder"));
        }
        let real = std::fs::canonicalize(path).map_err(internal)?;
        // Review #5: never the data folder, inside it, or a folder that contains it (another
        // plugin's programs live there).
        if self.data_roots().iter().any(|d| real.starts_with(d) || d.starts_with(&real)) {
            return Err(invalid("insideDataDir"));
        }
        Ok(real.display().to_string())
    }

    pub async fn revoke_folder(&self, p: PluginFolderParams) -> KResult<PluginGrants> {
        self.registry.plugin(&p.plugin).ok_or_else(|| not_found("plugin"))?;
        let canon = std::fs::canonicalize(&p.path).map(|c| c.display().to_string()).unwrap_or_else(|_| p.path.clone());
        self.set_grant(&p.plugin, canon.clone(), false).await?;
        if canon != p.path {
            self.set_grant(&p.plugin, p.path.clone(), false).await?;
        }
        self.grants_of(&p.plugin)
    }
}
