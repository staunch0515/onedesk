//! Round 12 (D389, D390; §7.2, §7.5): what a plugin may know of resources that are not its own,
//! and drops onto nodes whose kind decides.
//! - `host.resources.search`: the basic information of every resource (`ResourceInfo`: never the
//!   body or the description) for plugins that declare `requires.resources` (`resourcesAll`).
//! - A kind declaring `drop`: dropping a resource node *onto* its node calls the code instead of
//!   moving, unless the ordinary rules (`accepts`) take the resource anyway.
//!
//! The kernel knows no particular plugin here: it only answers queries and hands drops over.

use std::collections::HashMap;

use onedesk_protocol::*;
use serde::Deserialize;
use serde_json::{json, Value};

use crate::kernel::{valid_locale, Inner, KindMeta};
use crate::manifest::{Plugin, Registry};
use crate::pipeline::Command;
use crate::sandbox::CallInfo;
use crate::store::{self, Row, TREE_RESOURCES};
use crate::util::*;

/// Stage 4.5 §10.3 (D563): the longest text a “not kept” field shows.
pub const MAX_EPHEMERAL_VALUE: usize = 64 * 1024;
/// Stage 4.5 §12.1 (D563): the most rows one page of a server-paged table may ask for.
pub const MAX_PAGE_ROWS: u32 = 500;
/// D563: the most sorts and filters a table may carry, and the most values one filter may hold.
pub const MAX_TABLE_CONDITIONS: usize = 20;

/// D563: a table whose rows another system pages, sorts and filters — the kernel only checks the shape: a view-state
/// parameter for the query, a page no larger than asked, sorts and filters on columns it has and offers, values that
/// fit the comparison.
#[allow(clippy::too_many_arguments)]
fn table_query(
    _id: &str,
    columns: &[OutputColumn],
    rows: usize,
    query_param: &Option<String>,
    paging: &Option<TablePaging>,
    sortable: &Option<Vec<String>>,
    sorts: &Option<Vec<TableSort>>,
    filterable: &Option<Vec<TableFilterable>>,
    filters: &Option<Vec<TableFilter>>,
) -> Result<(), String> {
    let used = paging.is_some() || sortable.is_some() || filterable.is_some() || sorts.is_some() || filters.is_some();
    match query_param {
        Some(p) if !p.starts_with("view.") || p.len() <= "view.".len() => return Err("queryParam must be a view.<name> parameter".into()),
        None if used => return Err("paging, sorts and filters need a queryParam".into()),
        _ => {}
    }
    let has = |c: &str| columns.iter().any(|x| x.key == c);
    if let Some(pg) = paging {
        if pg.limit == 0 || pg.limit > MAX_PAGE_ROWS || rows > pg.limit as usize {
            return Err(format!("paging.limit is 1 to {MAX_PAGE_ROWS} and no smaller than the rows given"));
        }
        if pg.total.is_some_and(|t| t < pg.offset + rows as u64) {
            return Err("paging.total is smaller than the rows shown".into());
        }
    }
    let sortable = sortable.as_deref().unwrap_or_default();
    if sortable.len() > columns.len() || sortable.iter().any(|c| !has(c)) {
        return Err("sortable names columns of the table".into());
    }
    let sorts = sorts.as_deref().unwrap_or_default();
    if sorts.len() > MAX_TABLE_CONDITIONS || sorts.iter().any(|s| !sortable.contains(&s.column)) {
        return Err("sorts are on sortable columns".into());
    }
    let filterable = filterable.as_deref().unwrap_or_default();
    if filterable.len() > columns.len() || filterable.iter().any(|f| !has(&f.column) || f.operators.is_empty() || f.values.as_ref().is_some_and(|v| v.len() > 1000)) {
        return Err("filterable names columns of the table, each with at least one comparison".into());
    }
    let filters = filters.as_deref().unwrap_or_default();
    if filters.len() > MAX_TABLE_CONDITIONS {
        return Err(format!("at most {MAX_TABLE_CONDITIONS} filters"));
    }
    for f in filters {
        let Some(col) = filterable.iter().find(|c| c.column == f.column) else { return Err("filters are on filterable columns".into()) };
        if !col.operators.contains(&f.op) {
            return Err(format!("{}: a comparison the column does not offer", f.column));
        }
        let text = |v: &Value| v.is_string() || v.is_number() || v.is_boolean();
        let ok = match (f.op, &f.value) {
            (FilterOp::Empty | FilterOp::NotEmpty, v) => v.is_none(),
            (FilterOp::Between, Some(Value::Array(a))) => a.len() == 2 && a.iter().all(text),
            (FilterOp::In, Some(Value::Array(a))) => !a.is_empty() && a.len() <= MAX_TABLE_CONDITIONS * 50 && a.iter().all(text),
            (FilterOp::Eq | FilterOp::Ne | FilterOp::Contains, Some(v)) => text(v),
            _ => false,
        };
        if !ok {
            return Err(format!("{}: the value does not fit the comparison", f.column));
        }
    }
    Ok(())
}

/// `limit` when none is given, and its upper bound.
pub const SEARCH_DEFAULT_LIMIT: u32 = 200;
pub const SEARCH_MAX_LIMIT: u32 = 500;
/// Most `ids`, `kinds` and `tags` one search may name.
pub const SEARCH_MAX_IDS: usize = 1000;
pub const SEARCH_MAX_KINDS: usize = 200;
pub const SEARCH_MAX_TAGS: usize = 50;
/// Longest `text`, in characters.
pub const SEARCH_MAX_TEXT: usize = 500;

/// The argument of `resources.search`.
#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SearchOpts {
    #[serde(default)]
    pub kinds: Option<Vec<String>>,
    #[serde(default)]
    pub tags: Option<Vec<String>>,
    #[serde(default)]
    pub text: Option<String>,
    /// Round 18 (X6): like `text`, but the answer is a list of `{ id, kind, name, snippet, score }`.
    #[serde(default)]
    pub query: Option<String>,
    /// Round 18 (X6): `all` (default) or `any` word.
    #[serde(default)]
    pub mode: Option<SearchMode>,
    /// Round 18 (X6): `none` (default) or `relevance`.
    #[serde(default)]
    pub rank: Option<SearchRank>,
    #[serde(default)]
    pub ids: Option<Vec<String>>,
    #[serde(default)]
    pub limit: Option<u32>,
    #[serde(default)]
    pub offset: Option<u32>,
    /// Round 19: only what an AI client may see (`ai_visible`). Never from the wire.
    #[serde(skip)]
    pub ai_only: bool,
}

/// What a kind's `drop` answers.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DropAnswer {
    handled: bool,
    #[serde(default)]
    message: Option<Label>,
}

/// Most row actions on one table (D393), and the longest `context.row`.
pub const MAX_ROW_ACTIONS: usize = 4;
/// D479: turns a conversation view node may show.
pub const MAX_TURNS: usize = 500;
/// D479: look-ups one turn may show.
pub const MAX_TURN_STEPS: usize = 20;
pub const MAX_ROW_KEY: usize = 1000;
/// D487 §13 (K-d): items one sequence may list, and the longest title.
pub const MAX_SEQUENCE_ITEMS: usize = 20_000;
pub const MAX_SEQUENCE_TITLE: usize = 500;
/// D553: the reader's marks on one item of a sequence, the words a mark quotes, and the words before and after it.
pub const MAX_ITEM_MARKS: usize = 2000;
pub const MAX_MARK_WORDS: usize = 1000;
pub const MAX_MARK_CONTEXT: usize = 64;

impl Inner {
    /// D395: the stored trees the user sees resources in — the kernel's resource tree and the
    /// plugins' stored trees (not environments, configuration or plugin state).
    pub(crate) fn stored_tree_ids(&self) -> Vec<String> {
        let mut out = vec![TREE_RESOURCES.to_string()];
        for p in &self.registry.plugins() {
            for t in &p.manifest.contributes.trees {
                if t.source == TreeSource::Stored {
                    out.push(p.full(&t.id));
                }
            }
        }
        out
    }

    pub(crate) fn in_stored_tree(&self, r: &Row) -> bool {
        match r.tree.as_deref() {
            Some(TREE_RESOURCES) => true,
            Some(t) => self.registry.tree(t).is_some_and(|(_, d)| d.source == TreeSource::Stored),
            None => false,
        }
    }

    /// D393: checks the tables of a view a plugin drew: `rowTargets` and `rowKeys` as long as
    /// `rows`, at most `MAX_ROW_ACTIONS` row actions (else `pluginError/badOutput`); row targets
    /// the plugin may not open become `null` (same rule as its children's targets).
    pub(crate) fn check_tables(&self, plugin: &Plugin, own: Option<&str>, view: &mut [ViewNode]) -> KResult<()> {
        let bad = |what: &str| {
            let mut e = err_p(ErrorCode::PluginError, &[("reason", "badOutput"), ("plugin", &plugin.id)]);
            e.detail = Some(format!("table: {what}"));
            e
        };
        for node in view.iter_mut() {
            // D484 §16: an image is a stored blob.
            if let ViewNode::Image { id, blob, .. } = node {
                let known = crate::blobs::is_blob(blob) && self.read(|c| crate::blobs::exists(c, blob))?;
                if !known {
                    let mut e = err_p(ErrorCode::PluginError, &[("reason", "badOutput"), ("plugin", &plugin.id)]);
                    e.detail = Some(format!("image {id}: not a stored file"));
                    return Err(e);
                }
                continue;
            }
            // D487 §27 (K15): table fields have 1–20 columns of the simple kinds; other fields none.
            if let ViewNode::Form { id, fields, .. } | ViewNode::Flow { id, fields, .. } = node {
                use onedesk_protocol::FieldKind as K;
                let bad = fields.iter().any(|f| match (&f.kind, &f.columns) {
                    (K::Rows, Some(c)) => c.is_empty() || c.len() > crate::pages::MAX_COLUMNS || c.iter().any(|c| !matches!(c.kind, K::Text | K::Number | K::Date | K::Enum | K::Ref | K::Boolean)),
                    (K::Rows, None) => true,
                    (_, Some(_)) => true,
                    _ => false,
                });
                if bad {
                    let mut e = err_p(ErrorCode::PluginError, &[("reason", "badOutput"), ("plugin", &plugin.id)]);
                    e.detail = Some(format!("{id}: a rows field has 1 to {} columns (text, number, date, enum, ref, boolean); other fields none", crate::pages::MAX_COLUMNS));
                    return Err(e);
                }
                // Stage 4.5 §10.3 (D563): a “not kept” field carries its own value, binds nothing and is read-only;
                // a value without it is refused.
                for f in fields.iter_mut() {
                    let eph = f.ephemeral == Some(true);
                    let wrong = if eph {
                        f.bind.is_some() || f.param == Some(true) || f.value.as_ref().is_some_and(|v| v.len() > MAX_EPHEMERAL_VALUE)
                    } else {
                        f.value.is_some()
                    };
                    if wrong {
                        let mut e = err_p(ErrorCode::PluginError, &[("reason", "badOutput"), ("plugin", &plugin.id)]);
                        e.detail = Some(format!("{id}.{}: an ephemeral field has a value (at most {MAX_EPHEMERAL_VALUE} bytes) and no bind or param; only it has a value", f.name));
                        return Err(e);
                    }
                    if eph {
                        f.read_only = Some(true);
                    }
                }
            }
            // D487 §23 (K4): every field of a flow once in its text, at `{{field:<name>}}`.
            if let ViewNode::Flow { id, text, fields } = node {
                let mut names = std::collections::HashSet::new();
                let ok = fields.len() <= crate::stamps::MAX_FLOW_FIELDS
                    && fields.iter().all(|f| names.insert(f.name.clone()) && text.matches(&format!("{{{{field:{}}}}}", f.name)).count() == 1);
                if !ok {
                    let mut e = err_p(ErrorCode::PluginError, &[("reason", "badOutput"), ("plugin", &plugin.id)]);
                    e.detail = Some(format!("flow {id}: each field (at most {}) once in the text as {{{{field:<name>}}}}", crate::stamps::MAX_FLOW_FIELDS));
                    return Err(e);
                }
                continue;
            }
            // D487 §15 (K-i): the words references are shown with.
            if let ViewNode::Text { id, ref_labels: Some(labels), .. } = node {
                let too_many = labels.len() > crate::subtree::MAX_REF_LABELS;
                if too_many || labels.iter().any(|(k, v)| k.chars().count() > crate::subtree::MAX_REF_LABEL || v.chars().count() > crate::subtree::MAX_REF_LABEL) {
                    let mut e = err_p(ErrorCode::PluginError, &[("reason", "badOutput"), ("plugin", &plugin.id)]);
                    e.detail = Some(format!("text {id}: refLabels: at most 500, each at most 200 characters"));
                    return Err(e);
                }
                continue;
            }
            // D487 §13 (K-d): a sequence — sizes, levels and arguments; items whose resource is gone show only their title.
            if let ViewNode::Sequence { id, items, start, position_event, select_param, .. } = node {
                let bad = |what: &str| {
                    let mut e = err_p(ErrorCode::PluginError, &[("reason", "badOutput"), ("plugin", &plugin.id)]);
                    e.detail = Some(format!("sequence {id}: {what}"));
                    e
                };
                if items.len() > MAX_SEQUENCE_ITEMS {
                    return Err(bad(&format!("more than {MAX_SEQUENCE_ITEMS} items")));
                }
                if position_event.as_ref().is_some_and(|e| e.is_empty() || e.starts_with("view.")) {
                    return Err(bad("positionEvent must be an event name"));
                }
                if start.as_ref().is_some_and(|s| s.chars().count() > MAX_ROW_KEY) {
                    return Err(bad("start is too long"));
                }
                if select_param.as_ref().is_some_and(|p| !p.starts_with("view.") || p.len() <= "view.".len()) {
                    return Err(bad("selectParam must be a view.<name> parameter"));
                }
                let mut keys = std::collections::HashSet::new();
                for it in items.iter_mut() {
                    if it.key.is_empty() || it.key.chars().count() > MAX_ROW_KEY || !keys.insert(it.key.clone()) {
                        return Err(bad("every item needs a key of its own (at most 1000 characters)"));
                    }
                    if !(1..=9).contains(&it.level) {
                        return Err(bad("level must be 1 to 9"));
                    }
                    if it.title.chars().count() > MAX_SEQUENCE_TITLE {
                        return Err(bad(&format!("a title is over {MAX_SEQUENCE_TITLE} characters")));
                    }
                    if it.args.as_ref().is_some_and(|a| crate::runs::json_size(a) > crate::embed::MAX_EMBED_ARGS) {
                        return Err(bad("args over 4 KB"));
                    }
                    // D553: the reader's marks — at most 2000 an item, words of a sensible size, a span that is one.
                    if let Some(marks) = &it.marks {
                        let wrong = marks.len() > MAX_ITEM_MARKS
                            || marks.iter().any(|m| {
                                m.id.is_empty()
                                    || m.id.chars().count() > MAX_ROW_KEY
                                    || m.exact.is_empty()
                                    || m.exact.chars().count() > MAX_MARK_WORDS
                                    || m.prefix.as_ref().is_some_and(|x| x.chars().count() > MAX_MARK_CONTEXT)
                                    || m.suffix.as_ref().is_some_and(|x| x.chars().count() > MAX_MARK_CONTEXT)
                                    || matches!((m.start, m.end), (Some(a), Some(b)) if a >= b)
                            });
                        if wrong {
                            return Err(bad(&format!("marks: at most {MAX_ITEM_MARKS} an item, each with an id and 1–{MAX_MARK_WORDS} words, context at most {MAX_MARK_CONTEXT}, start before end")));
                        }
                    }
                    if let Some(r) = &it.resource {
                        let live = self.read(|c| store::get(c, r))?.is_some_and(|row| crate::refs::referenceable(&row));
                        if !live {
                            it.resource = None;
                        }
                    }
                }
                continue;
            }
            // D479: a conversation's buttons are like a table's row actions; its input names a run parameter.
            if let ViewNode::Conversation { id, turns, input, target_tab } = node {
                let bad = |what: &str| {
                    let mut e = err_p(ErrorCode::PluginError, &[("reason", "badOutput"), ("plugin", &plugin.id)]);
                    e.detail = Some(format!("conversation: {what}"));
                    e
                };
                if turns.len() > MAX_TURNS {
                    return Err(bad(&format!("{id}: more than {MAX_TURNS} turns")));
                }
                for t in turns.iter() {
                    let a = t.actions.as_deref().unwrap_or_default();
                    if a.len() > MAX_ROW_ACTIONS || a.iter().any(|x| x.id.is_empty()) {
                        return Err(bad(&format!("{id}: a turn has more than {MAX_ROW_ACTIONS} buttons or one without id")));
                    }
                    if t.steps.as_ref().is_some_and(|s| s.len() > MAX_TURN_STEPS) {
                        return Err(bad(&format!("{id}: a turn has more than {MAX_TURN_STEPS} steps")));
                    }
                }
                if let Some(i) = input {
                    if i.name.is_empty() || i.name.starts_with("view.") || i.send.is_empty() {
                        return Err(bad(&format!("{id}: the input needs a parameter name (not view.) and a send action")));
                    }
                }
                if target_tab.as_ref().is_some_and(|t| t.is_empty() || t.chars().count() > 200) {
                    return Err(bad(&format!("{id}: bad targetTab")));
                }
                continue;
            }
            let ViewNode::Table { id, rows, row_targets, row_actions, row_keys, select_param, columns, query_param, paging, sortable, sorts, filterable, filters } = node else { continue };
            table_query(id, columns, rows.len(), query_param, paging, sortable, sorts, filterable, filters).map_err(|what| {
                let mut e = err_p(ErrorCode::PluginError, &[("reason", "badOutput"), ("plugin", &plugin.id)]);
                e.detail = Some(format!("{id}: {what}"));
                e
            })?;
            if let Some(p) = select_param {
                if !p.starts_with("view.") || p.len() <= "view.".len() || row_keys.is_none() {
                    return Err(bad(&format!("{id}: selectParam must be a view.<name> parameter, with rowKeys")));
                }
            }
            if row_targets.as_ref().is_some_and(|t| t.len() != rows.len()) {
                return Err(bad(&format!("{id}: rowTargets and rows differ in length")));
            }
            if row_keys.as_ref().is_some_and(|k| k.len() != rows.len()) {
                return Err(bad(&format!("{id}: rowKeys and rows differ in length")));
            }
            if let Some(a) = row_actions {
                if a.len() > MAX_ROW_ACTIONS {
                    return Err(bad(&format!("{id}: more than {MAX_ROW_ACTIONS} row actions")));
                }
                if a.iter().any(|x| x.id.is_empty()) {
                    return Err(bad(&format!("{id}: row action without id")));
                }
            }
            if let Some(ts) = row_targets {
                for t in ts.iter_mut() {
                    if t.as_deref().is_some_and(|x| !self.plugin_target_ok(plugin, own, x)) {
                        *t = None;
                    }
                }
            }
        }
        Ok(())
    }

    /// `ResourceInfo` of a row; `memo` keeps one kind's meta per batch.
    pub(crate) fn resource_info(&self, r: &Row, memo: &mut HashMap<(String, Option<String>), KindMeta>) -> ResourceInfo {
        let meta = memo.entry((r.kind.clone(), r.plugin_version.clone())).or_insert_with(|| self.row_meta(r));
        ResourceInfo {
            id: r.id.clone(),
            name: r.name.clone(),
            kind: r.kind.clone(),
            kind_label: Some(meta.label.clone()),
            icon: meta.icon.clone(),
            tree: r.tree.clone().unwrap_or_default(),
            parent: r.parent_id.clone(),
            tags: r.tags.clone(),
            deleted: r.deleted_at.is_some(),
        }
    }

    /// `host.resources.search(opts)` (D389).
    pub(crate) fn resources_search(&self, plugin: &Plugin, opts: Value, ai: bool) -> KResult<Value> {
        if !plugin.manifest.requires.resources {
            return Err(denied("notRequested"));
        }
        let mut opts: SearchOpts = if opts.is_null() {
            SearchOpts::default()
        } else {
            serde_json::from_value(opts).map_err(|e| invalid_params(format!("search: {e}")))?
        };
        opts.ai_only = ai;
        // Round 18 (X6): a kind written without `:` is one of the caller's own.
        if let Some(k) = &mut opts.kinds {
            k.iter_mut().for_each(|x| *x = plugin.kind_ref(x));
        }
        match opts.query.take() {
            Some(q) => {
                if opts.text.is_some() {
                    return Err(invalid_params("search: give query or text, not both"));
                }
                opts.text = Some(q);
                opts.limit = Some(opts.limit.unwrap_or(20).min(200));
                let (res, mut scores) = self.search_core(&opts, true)?;
                // Review #4 (D444, D389): a snippet is body text; only of what the caller may read.
                for (i, (_, snippet)) in res.items.iter().zip(scores.iter_mut()) {
                    let own = self.registry.kind(&i.kind).is_some_and(|(o, _)| o.id == plugin.id);
                    if !(own || self.export_allows(plugin, &i.kind, true)) {
                        snippet.clear();
                    }
                }
                let hits: Vec<Value> = res
                    .items
                    .iter()
                    .zip(scores)
                    .map(|(i, (score, snippet))| json!({ "id": i.id, "kind": i.kind, "name": i.name, "snippet": snippet, "score": score }))
                    .collect();
                Ok(Value::Array(hits))
            }
            None => serde_json::to_value(self.search_basic(&opts)?).map_err(internal),
        }
    }

    /// D477: `host.resources.kinds()` — every kind of an enabled plugin that lives in the resource
    /// trees (what "New" offers there, and kinds made only by code), as `{ kind, label, icon }`
    /// with the full kind name; for conditions like a collection's. Needs `requires.resources`.
    pub(crate) fn resources_kinds(&self, plugin: &Plugin) -> KResult<Value> {
        if !plugin.manifest.requires.resources {
            return Err(denied("notRequested"));
        }
        let mut out = Vec::new();
        for p in self.registry.plugins().iter().filter(|p| self.plugin_enabled(&p.id)) {
            for k in &p.manifest.contributes.kinds {
                if k.tree.as_deref().map(|t| p.tree_ref(t)).as_deref() != Some(store::TREE_RESOURCES) || !self.kind_unmet(p, k).is_empty() {
                    continue;
                }
                out.push(json!({ "kind": p.full(&k.id), "label": p.label(&k.label), "icon": k.icon }));
            }
        }
        Ok(Value::Array(out))
    }

    pub(crate) fn search_basic(&self, o: &SearchOpts) -> KResult<ResourceSearchResult> {
        Ok(self.search_core(o, false)?.0)
    }

    /// `search_basic`, and with `ranked` (or `any` / `relevance`) each item's score and snippet.
    pub(crate) fn search_core(&self, o: &SearchOpts, force_rank: bool) -> KResult<(ResourceSearchResult, Vec<(f64, String)>)> {
        let kinds = o.kinds.as_ref().filter(|k| !k.is_empty());
        let tags = o.tags.as_ref().filter(|t| !t.is_empty());
        let text = o.text.as_deref().map(str::trim).filter(|t| !t.is_empty());
        if kinds.is_some_and(|k| k.len() > SEARCH_MAX_KINDS)
            || tags.is_some_and(|t| t.len() > SEARCH_MAX_TAGS)
            || o.ids.as_ref().is_some_and(|i| i.len() > SEARCH_MAX_IDS)
            || text.is_some_and(|t| t.chars().count() > SEARCH_MAX_TEXT)
        {
            return Err(invalid_params("search: too many conditions"));
        }
        let limit = o.limit.unwrap_or(SEARCH_DEFAULT_LIMIT).clamp(1, SEARCH_MAX_LIMIT);
        let offset = o.offset.unwrap_or(0);

        // D395: only what the user sees in a stored tree (not environments, configuration,
        // plugin state, or resources without a tree).
        let mut args: Vec<String> = vec![serde_json::to_string(&self.stored_tree_ids()).map_err(internal)?];
        let mut wheres = vec!["r.tree IN (SELECT value FROM json_each(?1))".to_string()];
        let push = |args: &mut Vec<String>, v: String| {
            args.push(v);
            args.len()
        };
        let mut order = "r.tree, r.name COLLATE NOCASE, r.id".to_string();
        match &o.ids {
            // By id: in the given order; deleted ones too (marked), never-existing ones not at all.
            Some(ids) => {
                let i = push(&mut args, serde_json::to_string(ids).map_err(internal)?);
                wheres.push(format!("r.id IN (SELECT value FROM json_each(?{i}))"));
                order = format!("(SELECT min(key) FROM json_each(?{i}) WHERE value = r.id)");
            }
            // Round 16 (parity A4): nor a resource whose source is gone.
            None => wheres.push("r.deleted_at IS NULL AND r.state <> 'missing'".into()),
        }
        if o.ai_only {
            wheres.push("r.ai_visible = 1".into());
        }
        if let Some(k) = kinds {
            let i = push(&mut args, serde_json::to_string(k).map_err(internal)?);
            wheres.push(format!("r.kind IN (SELECT value FROM json_each(?{i}))"));
        }
        if let Some(t) = tags {
            for tag in t {
                let i = push(&mut args, tag.clone());
                wheres.push(format!("EXISTS (SELECT 1 FROM json_each(r.tags) WHERE value = ?{i})"));
            }
        }
        let any = o.mode == Some(SearchMode::Any);
        let relevance = o.rank == Some(SearchRank::Relevance);
        if let Some(text) = text.filter(|_| any || relevance || force_rank) {
            // Round 18 (X6): ranked; every candidate is read, ordered, then paged.
            let words = crate::search::query_words(text)?;
            let mut cands = self.search_candidates(&words, any, &wheres, &args)?;
            crate::search::rank(&mut cands, &words, relevance);
            let total = cands.len() as u32;
            let page: Vec<_> = cands.into_iter().skip(offset as usize).take(limit as usize).collect();
            let mut rows = Vec::new();
            for c in &page {
                if let Some(r) = self.read(|conn| store::get(conn, &c.id))? {
                    rows.push((r, c.score, c.snippet.clone()));
                }
            }
            let mut memo = HashMap::new();
            let items: Vec<ResourceInfo> = rows.iter().map(|(r, _, _)| self.resource_info(r, &mut memo)).collect();
            let end = offset.saturating_add(items.len() as u32);
            let next = (!items.is_empty() && end < total).then_some(end);
            let scores = rows.into_iter().map(|(_, s, sn)| (s, sn)).collect();
            return Ok((ResourceSearchResult { items, total, next }, scores));
        }
        let mut join = "";
        if let Some(text) = text {
            // The kernel's full-text search (name, description, tags, body): long words through the
            // index, short ones fuzzily (round 17, `search_words`) — as `search.query`.
            join = "JOIN search s ON s.rowid = r.rowid";
            let words: Vec<String> = text.split_whitespace().map(str::to_lowercase).collect();
            crate::search::search_words(&words, &mut args, &mut wheres);
        }
        let from = format!("FROM resources r {join} WHERE {}", wheres.join(" AND "));
        let total: u32 = self.read(|c| {
            c.query_row(&format!("SELECT count(*) {from}"), rusqlite::params_from_iter(args.iter()), |r| r.get(0))
        })?;
        let cols = store::COLUMNS.split(", ").map(|c| format!("r.{c}")).collect::<Vec<_>>().join(", ");
        let stmt_text = format!("SELECT {cols} {from} ORDER BY {order} LIMIT {limit} OFFSET {offset}");
        let rows: Vec<Row> = self.read(|c| {
            let mut st = c.prepare(&stmt_text)?;
            let rows = st.query_map(rusqlite::params_from_iter(args.iter()), store::from_row)?;
            rows.collect()
        })?;
        let mut memo = HashMap::new();
        let items: Vec<ResourceInfo> = rows.iter().map(|r| self.resource_info(r, &mut memo)).collect();
        let end = offset.saturating_add(items.len() as u32);
        let next = (!items.is_empty() && end < total).then_some(end);
        Ok((ResourceSearchResult { items, total, next }, vec![]))
    }

    /// A drop of `row` onto `target` (both in `tree`): when the target's kind decides drops and the
    /// ordinary rules would not take the resource, its plugin's `drop` is called. `None`: go on with
    /// the ordinary move. Errors and timeouts of the handler fail the whole operation
    /// (`pluginError`); nothing is moved then.
    pub(crate) async fn plugin_drop(
        &self,
        tree: &str,
        row: &Row,
        target: &str,
        locale: Option<&str>,
        client: Option<String>,
    ) -> KResult<Option<TreeMoveResult>> {
        let Some(t) = self.read(|c| store::get(c, target))? else { return Ok(None) };
        // D478: a resource tree's view (`resources.<id>`, D473) is stored in `resources`.
        let stored = if self.resource_view(tree).is_some() { TREE_RESOURCES } else { tree };
        if t.id == row.id || t.tree.as_deref() != Some(stored) {
            return Ok(None);
        }
        let meta = self.row_meta(&t);
        let Some(plugin) = meta.plugin.filter(|_| meta.drop_any && meta.state == NodeState::Ok) else { return Ok(None) };
        // The ordinary rules first: what the kind accepts anyway is moved, the plugin is not asked.
        let accepted = self
            .rules
            .read()
            .unwrap()
            .get(&t.kind)
            .is_some_and(|r| r.accepts.iter().any(|a| a == "*" || *a == row.kind));
        if accepted {
            return Ok(None);
        }
        let short = Registry::split(&t.kind).map(|(_, k)| k.to_string()).unwrap_or_default();
        let resource = serde_json::to_value(self.resource(&t)?).map_err(internal)?;
        let resource = crate::deps::without_secrets(resource, &self.secret_fields(&t.kind, t.plugin_version.as_deref()));
        let ctx = json!({ "tree": tree, "locale": valid_locale(locale), "resource": resource });
        let sources = vec![self.resource_info(row, &mut HashMap::new())];
        let ev = json!({ "sources": sources });
        let writes = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let info = CallInfo { client, resource_id: Some(t.id.clone()), drop_writes: Some(writes.clone()), ..Default::default() };
        let as_plugin_error = |e: ProtocolError| ProtocolError { code: ErrorCode::PluginError, params: e.params, detail: e.detail };
        let out = self
            .call_version(plugin, "kinds", &short, "drop", json!([ctx, ev]), info, None, None)
            .await
            .map_err(|e| as_plugin_error(e.to_protocol()))?;
        let answer: DropAnswer = if out.is_null() {
            DropAnswer { handled: false, message: None }
        } else {
            serde_json::from_value(out).map_err(|e| {
                let mut pe = err_p(ErrorCode::PluginError, &[("reason", "badDropAnswer")]);
                pe.detail = Some(format!("{}: {e}", plugin.id));
                pe
            })?
        };
        if !answer.handled {
            return Ok(None);
        }
        // D394: the plugin's updates and the audit row in one transaction; on any failure above
        // (error, timeout, bad answer, not handled) the kept updates are simply dropped.
        let mut cmds = std::mem::take(&mut *writes.lock().unwrap());
        cmds.push(Command::Audit { op: "tree.drop".into(), object: t.id.clone(), summary: json!({ "sources": sources.len() }) });
        self.execute(plugin.actor(), Command::Batch(cmds)).await?;
        Ok(Some(TreeMoveResult { handled: Some(true), message: answer.message }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cols() -> Vec<OutputColumn> {
        ["name", "state"].iter().map(|k| OutputColumn { key: k.to_string(), label: k.to_string(), numeric: None }).collect()
    }
    fn q(paging: Option<TablePaging>, sorts: Value, filters: Value) -> Result<(), String> {
        let filterable: Vec<TableFilterable> =
            serde_json::from_value(json!([{ "column": "state", "operators": ["eq", "in", "empty", "between"] }])).unwrap();
        table_query(
            "t",
            &cols(),
            2,
            &Some("view.q".into()),
            &paging,
            &Some(vec!["name".into()]),
            &serde_json::from_value(sorts).unwrap(),
            &Some(filterable),
            &serde_json::from_value(filters).unwrap(),
        )
    }

    #[test]
    fn a_server_paged_table_is_checked_for_shape_only() {
        let page = |offset, limit, total| Some(TablePaging { offset, limit, total });
        assert_eq!(q(page(0, 50, Some(1234)), json!([{ "column": "name", "asc": false }]), json!([{ "column": "state", "op": "in", "value": ["a", "b"] }])), Ok(()));
        assert_eq!(q(None, json!(null), json!([{ "column": "state", "op": "empty" }, { "column": "state", "op": "between", "value": [1, 9] }])), Ok(()));
        // a page smaller than the rows given, or than allowed; a total smaller than what is shown
        assert!(q(page(0, 1, None), json!(null), json!(null)).is_err());
        assert!(q(page(0, MAX_PAGE_ROWS + 1, None), json!(null), json!(null)).is_err());
        assert!(q(page(10, 50, Some(5)), json!(null), json!(null)).is_err());
        // sorting or filtering where the table does not offer it, or with a value that does not fit
        assert!(q(None, json!([{ "column": "state", "asc": true }]), json!(null)).is_err());
        assert!(q(None, json!(null), json!([{ "column": "name", "op": "eq", "value": "x" }])).is_err());
        assert!(q(None, json!(null), json!([{ "column": "state", "op": "ne", "value": "x" }])).is_err());
        assert!(q(None, json!(null), json!([{ "column": "state", "op": "empty", "value": "x" }])).is_err());
        assert!(q(None, json!(null), json!([{ "column": "state", "op": "between", "value": [1] }])).is_err());
        assert!(q(None, json!(null), json!([{ "column": "state", "op": "eq", "value": { "a": 1 } }])).is_err());
        // without a query parameter, or with one that is not view state
        let none = table_query("t", &cols(), 0, &None, &Some(TablePaging { offset: 0, limit: 5, total: None }), &None, &None, &None, &None);
        assert!(none.is_err());
        let bad = table_query("t", &cols(), 0, &Some("q".into()), &None, &None, &None, &None, &None);
        assert!(bad.is_err());
        assert_eq!(table_query("t", &cols(), 0, &None, &None, &None, &None, &None, &None), Ok(()));
    }
}
