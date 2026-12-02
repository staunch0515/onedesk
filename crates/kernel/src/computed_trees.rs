//! Trees the kernel computes instead of storing: the plugins and the runs.

use onedesk_protocol::*;

use crate::kernel::{kernel_cmd, Inner};
use crate::store;
use crate::util::*;

impl Inner {
    /// `plugins`: one node per package (refused ones as `broken`); `runs`: the latest 200 runs.
    /// `locale` (D367): the plugin names are given in it (falling back to English).
    /// One batch of the `plugins` tree and the total number of entries. Only the batch's nodes
    /// are built (§7 round 10: each node looks at the plugin's state, which with ten thousand
    /// packages made the first answer take many seconds).
    pub fn plugins_tree_page(&self, locale: Option<&str>, offset: usize, limit: usize) -> KResult<(Vec<TreeNode>, usize)> {
        enum Entry<'a> {
            Plugin(&'static crate::manifest::Plugin),
            Broken(String, &'a str),
        }
        let plugins = self.registry.plugins();
        let rejected = self.registry.rejected();
        let mut seen: std::collections::HashSet<String> = plugins.iter().map(|p| p.id.clone()).collect();
        let mut entries: Vec<Entry> = plugins.iter().map(|p| Entry::Plugin(p)).collect();
        for r in &rejected {
            let Some(id) = r.path.parent().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned()) else { continue };
            if seen.insert(id.clone()) {
                entries.push(Entry::Broken(id, &r.reason));
            }
        }
        let total = entries.len();
        let nodes = entries
            .into_iter()
            .skip(offset)
            .take(limit)
            .map(|e| match e {
                Entry::Plugin(p) => self.plugin_node(p, locale),
                Entry::Broken(id, reason) => TreeNode {
                    key: id.clone(),
                    tree: store::TREE_PLUGINS.into(),
                    parent_key: None,
                    label: id.clone(),
                    icon: "puzzle".into(),
                    kind: store::KIND_PLUGIN.into(),
                    expandable: false,
                    state: NodeState::Broken,
                    state_reason: Some(Label::Text(reason.to_string())),
                    badge: None,
                    target: Some(format!("plugin:{id}")),
                    menu: vec![kernel_cmd("node.open", "external-link")],
                    draggable: false,
                    accepts: vec![],
                    drop_any: None,
                    external: None,
                },
            })
            .collect();
        Ok((nodes, total))
    }

    fn plugin_node(&self, p: &crate::manifest::Plugin, locale: Option<&str>) -> TreeNode {
        let enabled = self.plugin_enabled(&p.id);
        // The switch follows the user's choice; the state says whether it works (round 7).
        let toggle = if self.plugin_switched_on(&p.id) { kernel_cmd("plugin.disable", "power-off") } else { kernel_cmd("plugin.enable", "power") };
        TreeNode {
            key: p.id.clone(),
            tree: store::TREE_PLUGINS.into(),
            parent_key: None,
            label: p.text(&p.manifest.name, locale),
            icon: p.manifest.icon.clone(),
            kind: store::KIND_PLUGIN.into(),
            expandable: false,
            state: if enabled { NodeState::Ok } else { NodeState::Disabled },
            // D337: a failed automatic switch first; then a newer version waiting for the user
            // to confirm its permissions (D299).
            state_reason: if self.unmet_dependency(&p.id).is_some() {
                Some(Label::Text("dependsUnmet".into()))
            } else if self.switch_failure(&p.id).is_some() {
                Some(Label::Text("switchFailed".into()))
            } else {
                self.registry.versions(&p.id).iter().any(|v| !self.version_confirmed(v)).then(|| Label::Text("unconfirmedVersion".into()))
            },
            badge: Some(p.version.clone()),
            target: Some(format!("plugin:{}", p.id)),
            menu: vec![kernel_cmd("node.open", "external-link"), toggle],
            draggable: false,
            accepts: vec![],
            drop_any: None,
            external: None,
        }
    }

    pub fn runs_tree(&self, parent: Option<&str>, locale: Option<&str>) -> KResult<Vec<TreeNode>> {
        let Some(parent) = parent else {
            let locale = crate::kernel::valid_locale(locale).unwrap_or("en-US");
            let (recent, saved) = if locale == "zh-CN" {
                ("最近运行", "已保留结果")
            } else if locale == "ja-JP" {
                ("最近の実行", "保存済みの結果")
            } else {
                ("Recent runs", "Saved results")
            };
            // D431: saved results first (few and important; recent runs can be 200 rows).
            return Ok([("@runs:saved", saved), ("@runs:recent", recent)]
                .into_iter()
                .map(|(key, label)| TreeNode {
                    key: key.into(),
                    tree: store::TREE_RUNS.into(),
                    parent_key: None,
                    label: label.into(),
                    icon: if key.ends_with("saved") { "bookmark" } else { "history" }.into(),
                    kind: store::KIND_RUN.into(),
                    expandable: true,
                    state: NodeState::Ok,
                    state_reason: None,
                    badge: None,
                    target: None,
                    menu: vec![],
                    draggable: false,
                    accepts: vec![],
                    drop_any: None,
                    external: None,
                })
                .collect());
        };
        let (condition, group) = match parent {
            "@runs:recent" => ("kept = 0 AND ?1 = ?1", parent),
            "@runs:saved" => ("kept = 1 AND ?1 = ?1", parent),
            _ => return Ok(vec![]),
        };
        Ok(self
            .read(|c| store::runs_where(c, condition, "", crate::pipeline::RUNS_KEPT))?
            .into_iter()
            .map(|r| {
                let mut menu = vec![kernel_cmd("node.open", "external-link")];
                if r.status == "running" {
                    menu.push(kernel_cmd("run.cancel", "square"));
                }
                menu.push(if r.kept { kernel_cmd("run.unkeep", "bookmark-minus") } else { kernel_cmd("run.keep", "bookmark") });
                if r.kept {
                    menu.push(kernel_cmd("run.delete", "trash-2"));
                }
                if r.resource_id.is_some() {
                    menu.push(kernel_cmd("run.openResource", "external-link"));
                    menu.push(kernel_cmd("run.reuse", "rotate-ccw"));
                } else if r.resource_kind.is_some() {
                    // Round 16 (E3): a run of a `new:` tab reopens one with the same values.
                    menu.push(kernel_cmd("run.reuse", "rotate-ccw"));
                }
                TreeNode {
                    key: r.id.clone(),
                    tree: store::TREE_RUNS.into(),
                    parent_key: Some(group.into()),
                    label: format!("#{} {}", r.seq, r.kept_name.clone().unwrap_or(r.title.clone())),
                    icon: r.icon.clone(),
                    kind: store::KIND_RUN.into(),
                    expandable: false,
                    state: if r.status == "error" { NodeState::Broken } else { NodeState::Ok },
                    state_reason: None,
                    badge: Some(r.status.clone()),
                    target: Some(format!("run:{}", r.id)),
                    menu,
                    draggable: false,
                    accepts: vec![],
                    drop_any: None,
                    external: None,
                }
            })
            .collect())
    }
}
