//! Round 10 (D375, §7.2/§7.5): a kind that supplies its own children. The manifest declares
//! `"children": true` on the kind; the code answers `kinds.handle(kind, { children(ctx, node, offset) })`.
//! Under such a resource `tree.children` gives the stored children first, then the plugin's
//! nodes. Plugin node keys carry a kernel prefix (`@<resource id>/<plugin key>`), so they never
//! collide with resource ids (32 hex digits); a failed call shows one `load-failed` node
//! (`!<resource id>/<plugin key>`) instead of failing the whole answer.

use onedesk_protocol::*;
use serde::Deserialize;
use serde_json::{json, Value};

use crate::kernel::{kernel_cmd, valid_locale, Inner, BATCH};
use crate::manifest::{Plugin, Registry};
use crate::sandbox::CallInfo;
use crate::store::{self, Row};
use crate::util::*;

/// Prefix of a plugin-supplied node key.
pub const CHILD_PREFIX: char = '@';
/// Prefix of the "failed to load" node's key.
pub const FAILED_PREFIX: char = '!';

/// `@<rid>/<plugin key>` → (rid, plugin key).
pub fn parse_child_key(key: &str) -> Option<(&str, &str)> {
    key.strip_prefix(CHILD_PREFIX)?.split_once('/').filter(|(rid, _)| !rid.is_empty())
}

impl Inner {
    /// The plugin version that supplies children for this resource: its kind declares
    /// `children`, the bound version runs normally, and the plugin is enabled.
    pub(crate) fn children_supplier(&self, r: &Row) -> Option<&'static Plugin> {
        let meta = self.row_meta(r);
        if meta.state != NodeState::Ok {
            return None;
        }
        let (p, k) = self.registry.kind_at(&r.kind, r.plugin_version.as_deref())?;
        (k.children && self.plugin_enabled(&p.id)).then_some(p)
    }

    /// One batch of children of a resource whose kind supplies them, or of one of the plugin's
    /// own nodes (`node` = its plugin key). `offset` counts the stored children first.
    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn supplied_children(
        &self,
        tree: &str,
        row: &Row,
        plugin: &'static Plugin,
        node: Option<&str>,
        offset: u32,
        locale: Option<&str>,
        client: Option<String>,
    ) -> KResult<TreePage> {
        let stored = if node.is_none() { self.stored_child_count(tree, &row.id)? } else { 0 };
        if offset < stored {
            let rows = self.read(|c| store::children(c, tree, Some(&row.id), offset, BATCH))?;
            let mut memo = crate::kernel::NodeMemo::default();
            let nodes = rows.iter().map(|r| self.node_memo(r, &mut memo)).collect::<KResult<Vec<_>>>()?;
            let end = offset + nodes.len() as u32;
            // The plugin's batches follow the stored ones.
            return Ok(TreePage { nodes, next: Some(end.max(offset + 1).min(stored)) });
        }
        let own = offset - stored;
        let short = Registry::split(&row.kind).map(|(_, k)| k.to_string()).unwrap_or_default();
        let resource = serde_json::to_value(self.resource(row)?).map_err(internal)?;
        let resource = crate::deps::without_secrets(resource, &self.secret_fields(&row.kind, row.plugin_version.as_deref()));
        let ctx = json!({ "tree": tree, "locale": valid_locale(locale), "resource": resource });
        let info = CallInfo { client, resource_id: Some(row.id.clone()), locale: valid_locale(locale).map(String::from), ..Default::default() };
        let parent_key = match node {
            Some(k) => format!("{CHILD_PREFIX}{}/{k}", row.id),
            None => row.id.clone(),
        };
        let out = self
            .call_version(plugin, "kinds", &short, "children", json!([ctx, node, own]), info, None, None)
            .await
            .map_err(|e| e.to_protocol())
            .and_then(|out| self.child_page(plugin, tree, row, &parent_key, own, out));
        match out {
            Ok(mut page) => {
                page.next = page.next.map(|n| n.saturating_add(stored));
                Ok(page)
            }
            Err(e) => {
                let mut n = blank_node(tree, &parent_key, format!("{FAILED_PREFIX}{}/{}", row.id, node.unwrap_or("")));
                n.state = NodeState::LoadFailed;
                n.icon = "triangle-alert".into();
                n.kind = row.kind.clone();
                // The error code; the shell puts its own words on the state.
                let code = serde_json::to_value(e.code).ok().and_then(|v| v.as_str().map(String::from)).unwrap_or_default();
                n.state_reason = Some(Label::Text(code));
                Ok(TreePage { nodes: vec![n], next: None })
            }
        }
    }

    fn stored_child_count(&self, tree: &str, id: &str) -> KResult<u32> {
        self.read(|c| {
            c.query_row(
                "SELECT count(*) FROM resources WHERE tree = ?1 AND parent_id = ?2 AND deleted_at IS NULL",
                rusqlite::params![tree, id],
                |r| r.get::<_, u32>(0),
            )
        })
    }

    fn child_page(&self, plugin: &Plugin, tree: &str, row: &Row, parent_key: &str, offset: u32, out: Value) -> KResult<TreePage> {
        let page = parse_batch(plugin, out, offset, parent_plugin_key(parent_key))?;
        let nodes = page
            .nodes
            .into_iter()
            .map(|n| {
                let target = n.target.filter(|t| self.plugin_target_ok(plugin, Some(&row.id), t));
                let mut node = blank_node(tree, parent_key, format!("{CHILD_PREFIX}{}/{}", row.id, n.key));
                if target.is_some() {
                    node.menu.push(kernel_cmd("node.open", "external-link"));
                }
                node.kind = row.kind.clone();
                node.label = n.label;
                node.icon = n.icon;
                node.expandable = n.expandable;
                node.badge = n.badge;
                node.target = target;
                node
            })
            .collect();
        Ok(TreePage { nodes, next: page.next })
    }

    /// What a plugin node (or a table row, D393) may open: what the plugin could open or read
    /// itself (§9.1 targets) — `own` (the resource it is drawing), a resource it may read (any
    /// live one in a stored tree with `requires.resources`, D389/D395), one of its own runs, its
    /// own trees or plugin page. Anything else is dropped (the node or row is then not openable).
    pub(crate) fn plugin_target_ok(&self, plugin: &Plugin, own: Option<&str>, target: &str) -> bool {
        use crate::pages::{parse_target, Target};
        if !crate::pages::is_target(target) {
            return false;
        }
        match parse_target(target) {
            Target::Resource(id) if Some(id.as_str()) == own => true,
            Target::Resource(id) => match self.read(|c| store::get(c, &id)) {
                // Round 12 (D389, D395): with `requires.resources` any live resource the user sees
                // in a stored tree.
                Ok(Some(r)) if plugin.manifest.requires.resources && self.in_stored_tree(&r) => true,
                // D565: a proposal waiting for review (a to-do list opens it).
                Ok(Some(r)) if plugin.manifest.requires.resources && r.kind == store::KIND_PROPOSAL => true,
                Ok(Some(r)) => {
                    Registry::split(&r.kind).is_some_and(|(p, _)| p == plugin.id) || self.export_allows(plugin, &r.kind, true)
                }
                _ => false,
            },
            Target::Run(id) => self
                .read(|c| {
                    use rusqlite::OptionalExtension;
                    c.query_row("SELECT plugin FROM runs WHERE id = ?1", [&id], |r| r.get::<_, String>(0)).optional()
                })
                .ok()
                .flatten()
                .is_some_and(|p| p == plugin.id),
            // D564: or a tree of a plugin that implements an interface this one uses (a to-do list opens the
            // item where its source keeps it).
            Target::Node { tree, .. } => self.registry.tree(&tree).is_some_and(|(p, _)| {
                p.id == plugin.id || (self.plugin_enabled(&p.id) && p.manifest.implements.keys().any(|i| plugin.manifest.uses.contains(i)))
            }),
            Target::Plugin(id) => id == plugin.id,
            Target::Page { plugin: p, .. } => p == plugin.id,
            _ => false,
        }
    }
}

/// The plugin's own key of a parent node (`@<rid>/<key>` → `key`); `None` at the resource.
fn parent_plugin_key(parent_key: &str) -> Option<&str> {
    parse_child_key(parent_key).map(|(_, k)| k)
}

/// D565: longest address a provided node may open in a new browser tab.
pub const MAX_EXTERNAL: usize = 2048;

/// One node as a plugin returns it (provided trees and kind children alike).
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct PNode {
    pub key: String,
    pub label: String,
    pub icon: String,
    #[serde(default)]
    pub expandable: bool,
    #[serde(default)]
    pub target: Option<String>,
    #[serde(default)]
    pub badge: Option<String>,
    /// Round 17 (D430), provided trees only: command ids for the node's menu — the plugin's own
    /// (short or `<plugin>:<name>`) or the kernel's `node.*`.
    #[serde(default)]
    pub menu: Option<Vec<String>>,
    /// Round 17 (D430), provided trees only.
    #[serde(default)]
    pub draggable: Option<bool>,
    /// Round 17 (D430), provided trees only: what may be dropped on the node (passed on as is).
    #[serde(default)]
    pub accepts: Option<Vec<String>>,
    /// D565, provided trees only: an http(s) address opened in a new browser tab.
    #[serde(default)]
    pub external: Option<String>,
}

/// Round 17 (D430, D432 / review #14): the only kernel command a provided node's menu may name
/// (the others act on stored resources, and `node.favorite` would let a plugin have any resource favourited).
pub const NODE_COMMANDS: &[&str] = &["node.open"];
/// Round 17 (D430): most menu entries and `accepts` entries of one node.
pub const MAX_NODE_MENU: usize = 32;
pub const MAX_NODE_ACCEPTS: usize = 32;

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct PPage {
    pub nodes: Vec<PNode>,
    /// A number, or a string of digits (plugins often hand back offsets as text).
    #[serde(default, deserialize_with = "next_offset")]
    pub next: Option<u32>,
}

fn next_offset<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<u32>, D::Error> {
    use serde::de::Error;
    match Option::<Value>::deserialize(d)? {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Number(n)) => n.as_u64().and_then(|n| u32::try_from(n).ok()).map(Some).ok_or_else(|| D::Error::custom("next: not an offset")),
        Some(Value::String(s)) => s.trim().parse::<u32>().map(Some).map_err(|_| D::Error::custom("next: not an offset")),
        Some(_) => Err(D::Error::custom("next: not an offset")),
    }
}

/// A batch larger than ours is cut to `BATCH`; the rest is asked for again from where it was cut.
/// Offsets are positions (§5), so the plugin's own `next` is not needed then.
fn cut_to_batch(page: &mut PPage, offset: u32) {
    if page.nodes.len() > BATCH as usize {
        page.nodes.truncate(BATCH as usize);
        page.next = Some(offset + BATCH);
    }
}

/// Most nodes one answer may hold before it is even read (review #11).
pub const MAX_RAW_BATCH: usize = 1000;
/// Labels are cut to this many characters (review #11).
pub const MAX_LABEL: usize = 200;

/// Reads and tidies one batch a plugin returned for a tree (round-10 review #3, #4, #11):
/// - more than `MAX_RAW_BATCH` nodes → `pluginError`, checked before the nodes are parsed;
/// - labels cut to `MAX_LABEL` characters;
/// - a key seen earlier in the batch, or equal to the parent's key, is dropped (the kernel only
///   knows the direct parent; deeper ancestors are the plugin's own business);
/// - a `next` that does not move past `offset`, or a `next` on an empty batch, means the end;
/// - more than `BATCH` nodes are cut to `BATCH` and continued at `offset + BATCH`.
pub(crate) fn parse_batch(plugin: &Plugin, out: Value, offset: u32, parent: Option<&str>) -> KResult<PPage> {
    let out = if out.is_null() { json!({ "nodes": [] }) } else { out };
    let bad = |what: String| err_d(ErrorCode::PluginError, format!("{}: bad tree page: {what}", plugin.id));
    if out.get("nodes").and_then(Value::as_array).is_some_and(|a| a.len() > MAX_RAW_BATCH) {
        return Err(bad(format!("more than {MAX_RAW_BATCH} nodes in one batch")));
    }
    let mut page: PPage = serde_json::from_value(out).map_err(|e| bad(e.to_string()))?;
    // On the plugin's own positions first: a `next` that does not advance, or one on an empty
    // batch, is the end; a batch larger than ours is cut and continued where it was cut.
    if page.next.is_some_and(|n| n <= offset) || page.nodes.is_empty() {
        page.next = None;
    }
    cut_to_batch(&mut page, offset);
    let mut seen = std::collections::HashSet::new();
    page.nodes.retain(|n| Some(n.key.as_str()) != parent && seen.insert(n.key.clone()));
    for n in &mut page.nodes {
        if n.label.chars().count() > MAX_LABEL {
            n.label = n.label.chars().take(MAX_LABEL).collect();
        }
    }
    Ok(page)
}

fn blank_node(tree: &str, parent: &str, key: String) -> TreeNode {
    TreeNode {
        key,
        tree: tree.into(),
        parent_key: Some(parent.into()),
        label: String::new(),
        icon: String::new(),
        kind: String::new(),
        expandable: false,
        state: NodeState::Ok,
        state_reason: None,
        badge: None,
        target: None,
        menu: vec![],
        draggable: false,
        accepts: vec![],
        drop_any: None,
        external: None,
    }
}
