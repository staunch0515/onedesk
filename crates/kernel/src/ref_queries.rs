//! Reference queries: what a resource refers to and what refers to it, suggestions while a
//! reference is typed, rewriting the marks of a text, and a row as readers see it.
//! (Parsing and keeping references is `refs.rs`.)

use std::collections::{BTreeMap, HashMap};

use onedesk_protocol::*;
use serde_json::Value;

use crate::kernel::Inner;
use crate::store::{self, Row};
use crate::util::*;

/// D487 §17: whether a reference is a call (`[[=…]]`, or `![[…]]` with parameters), and its parameters as written.
fn call_of(text: &str, embed: Option<bool>) -> (Option<bool>, Option<String>) {
    let p = crate::refs::parse(text);
    let params = p.params.filter(|x| !x.is_empty());
    ((p.call || (embed == Some(true) && params.is_some())).then_some(true), params)
}

/// D481: whether the reference is written `![[…]]`, and its section (none when the target's whole name is the text).
fn mark_of(src: &Row, r: &crate::refs::RefRow, target_name: Option<&str>) -> (Option<bool>, Option<String>) {
    let key = r.field.strip_prefix("body.").unwrap_or(&r.field);
    let embed = src
        .body
        .get(key)
        .and_then(Value::as_str)
        .and_then(|t| crate::refs::marks(t).into_iter().nth(r.seq as usize))
        .is_some_and(|m| m.embed && m.text == r.text);
    let section = match crate::refs::parse(&r.text).section {
        Some(s) if target_name != Some(r.text.as_str()) => Some(s),
        _ => None,
    };
    (embed.then_some(true), section)
}

impl Inner {
    pub(crate) fn named(&self, r: &Row) -> NamedRef {
        NamedRef { id: r.id.clone(), name: r.name.clone() }
    }

    fn ref_target(&self, target: Option<&str>) -> KResult<(Option<NamedRef>, RefState)> {
        let Some(t) = target else { return Ok((None, RefState::Missing)) };
        Ok(match self.read(|c| store::get_any(c, t))? {
            Some(r) if r.deleted_at.is_some() => (Some(self.named(&r)), RefState::Deleted),
            Some(r) => (Some(self.named(&r)), RefState::Ok),
            None => (None, RefState::Missing),
        })
    }

    /// Round 6: the label the source kind's declaration gives the field (`body.<key>`), if any.
    fn field_label(&self, src: &Row, field: &str) -> Option<Label> {
        let key = field.strip_prefix("body.")?;
        let (p, k) = self.registry.kind_at(&src.kind, src.plugin_version.as_deref()).or_else(|| self.registry.kind(&src.kind))?;
        k.fields.get(key)?.label.as_deref().map(|l| p.label(l))
    }

    pub(crate) fn visible_row(&self, id: &str) -> KResult<Row> {
        match self.read(|c| store::get_any(c, id))? {
            Some(r) if !self.hidden_tree(&r) => Ok(r),
            _ => Err(not_found("resource")),
        }
    }

    /// D482 `refs.suggest`: resources whose name holds `text` (its name part; a path narrows them down), exact names
    /// first, then those that start with it, then the rest, each by name; with where it is and the shortest text that
    /// means only it.
    pub fn refs_suggest(&self, p: RefsSuggestParams) -> KResult<Vec<RefSuggestion>> {
        let limit = p.limit.unwrap_or(20).clamp(1, 50) as usize;
        let parsed = crate::refs::parse(&p.text);
        let want = parsed.name.to_lowercase();
        let rows: Vec<Row> = self.read(|c| {
            let mut st = c.prepare_cached(&format!(
                "SELECT {} FROM resources WHERE deleted_at IS NULL AND instr(lower(name), ?1) > 0 ORDER BY name LIMIT 1000",
                store::COLUMNS
            ))?;
            let v = st.query_map([&want], store::from_row)?.collect::<Result<Vec<_>, _>>();
            v
        })?;
        let mut hits: Vec<(u8, Row, Vec<String>)> = Vec::new();
        for r in rows {
            if !crate::refs::referenceable(&r) || self.hidden_tree(&r) || !self.in_stored_tree(&r) {
                continue;
            }
            let path: Vec<String> = self.read(|c| store::ancestors(c, &r))?.into_iter().map(|a| a.name).collect();
            if !parsed.path.is_empty() && !(parsed.path.len() <= path.len() && path[path.len() - parsed.path.len()..] == parsed.path[..]) {
                continue;
            }
            let lower = r.name.to_lowercase();
            let rank = if lower == want { 0 } else if lower.starts_with(&want) { 1 } else { 2 };
            hits.push((rank, r, path));
        }
        hits.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.name.cmp(&b.1.name)).then_with(|| a.2.cmp(&b.2)));
        hits.truncate(limit);
        let mut memo = HashMap::new();
        let mut out = Vec::new();
        for (_, r, path) in hits {
            let (short, name) = self.read(|c| crate::refs::shortest(c, &r))?;
            let info = self.resource_info(&r, &mut memo);
            out.push(RefSuggestion {
                id: r.id.clone(),
                name: r.name.clone(),
                icon: info.icon,
                kind_label: info.kind_label,
                path,
                write: crate::refs::Parsed::default().write(&short, &name),
            });
        }
        Ok(out)
    }

    /// D482 `refs.rewrite`: one reference written again as the shortest text that means only its target (keeping `!`,
    /// `=`, the section and the parameters). An ordinary write of the source: in its history, undoable.
    pub async fn refs_rewrite(&self, p: RefsRewriteParams) -> KResult<RefsRewriteResult> {
        let src = self.live_row(&p.source)?;
        let key = p.field.strip_prefix("body.").ok_or_else(|| invalid_params("field"))?.to_string();
        let row = self
            .read(|c| crate::refs::rows_of(c, &src.id))?
            .into_iter()
            .find(|r| r.field == p.field && r.seq == i64::from(p.seq))
            .ok_or_else(|| not_found("reference"))?;
        let target = row.target.clone().ok_or_else(|| invalid("noTarget"))?;
        let target = self.live_row(&target)?;
        let text = src.body.get(&key).and_then(Value::as_str).unwrap_or_default().to_string();
        let m = crate::refs::marks(&text).into_iter().nth(p.seq as usize).filter(|m| m.text == row.text).ok_or_else(|| invalid("changed"))?;
        let (path, name) = self.read(|c| crate::refs::shortest(c, &target))?;
        let inner = crate::refs::parse(&m.text).write(&path, &name);
        let new_text = format!("{}[[{}]]{}", &text[..m.start], inner, &text[m.end..]);
        let mut changes = BTreeMap::new();
        changes.insert(p.field.clone(), Value::String(new_text));
        let changes = crate::pipeline::Changes::from_bind_map(&changes)?;
        self.execute(crate::pipeline::Actor::User, crate::pipeline::Command::Update { id: src.id.clone(), changes, basis: None, overwrite: vec![] }).await?;
        Ok(RefsRewriteResult { text: inner })
    }

    pub fn refs_outgoing(&self, id: &str) -> KResult<Vec<RefInfo>> {
        let src = self.visible_row(id)?;
        let mut out = Vec::new();
        for r in self.read(|c| crate::refs::rows_of(c, id))? {
            let (target, state) = self.ref_target(r.target.as_deref())?;
            let field_label = self.field_label(&src, &r.field);
            let (embed, section) = mark_of(&src, &r, target.as_ref().map(|t| t.name.as_str()));
            // D482: what is written may mean several resources, or no longer lead to the target.
            let (ambiguous, stale, place) = self.read(|c| {
                let exact = crate::refs::named(c, &r.text)?;
                let n = if exact.is_empty() { crate::refs::candidates(c, &r.text)?.len() } else { exact.len() };
                let path = crate::refs::parse(&r.text).path;
                let stale = match (&r.target, exact.is_empty() && !path.is_empty()) {
                    (Some(t), true) => match store::get(c, t)? {
                        Some(row) => !crate::refs::path_matches(c, &row, &path)?,
                        None => false,
                    },
                    _ => false,
                };
                let place = match (&r.target, n > 1 || stale) {
                    (Some(t), true) => match store::get(c, t)? {
                        Some(row) => Some(store::ancestors(c, &row)?.into_iter().map(|a| a.name).collect::<Vec<_>>()),
                        None => None,
                    },
                    _ => None,
                };
                Ok(((n > 1).then_some(n as u32), stale.then_some(true), place))
            })?;
            let (call, params) = call_of(&r.text, embed);
            let away = if state == RefState::Missing { self.read(|c| away_of(c, &src, &r.field, &r.text))? } else { None };
            out.push(RefInfo { source: self.named(&src), field: r.field, text: r.text, target, state, field_label, embed, section, ambiguous, stale, place, call, params, away });
        }
        Ok(out)
    }

    pub fn refs_incoming(&self, id: &str) -> KResult<Vec<RefInfo>> {
        let me = self.visible_row(id)?;
        let state = if me.deleted_at.is_some() { RefState::Deleted } else { RefState::Ok };
        let mut out = Vec::new();
        for (src, r) in self.read(|c| crate::refs::sources_of(c, id, false))? {
            let Some(s) = self.read(|c| store::get(c, &src))? else { continue };
            let field_label = self.field_label(&s, &r.field);
            let (embed, section) = mark_of(&s, &r, Some(&me.name));
            let (call, params) = call_of(&r.text, embed);
            out.push(RefInfo { source: self.named(&s), field: r.field, text: r.text, target: Some(self.named(&me)), state, field_label, embed, section, ambiguous: None, stale: None, place: None, call, params, away: None });
        }
        Ok(out)
    }

    /// The row as readers see it: resolved `[[old]]` marks show the target's current name (D321).
    pub fn display_row(&self, r: &Row) -> KResult<Row> {
        let rule = self.rules.read().unwrap().get(&r.kind).cloned();
        self.read(|c| crate::refs::display(c, rule.as_ref(), r))
    }
}

/// D826: what a broken reference pointed to, as its package described it — the id the package named for a `[[text]]`
/// (or the id a single-reference field holds), and that target's description. `None` when no package said.
pub(crate) fn away_of(c: &rusqlite::Connection, source: &Row, field: &str, text: &str) -> rusqlite::Result<Option<RefAway>> {
    let from_body = field.strip_prefix("body.").and_then(|k| source.body.get(k)).and_then(crate::refs::ref_id).map(String::from);
    let id = match from_body {
        Some(id) => Some(id),
        None => crate::pack_links::want(c, &source.id, text)?,
    };
    let Some(id) = id else { return Ok(None) };
    let t = crate::pack_links::target(c, &id)?;
    Ok(match t {
        Some(t) => {
            let place = t.place.unwrap_or_default();
            Some(RefAway {
                name: t.name,
                title: Some(place.title).filter(|x| !x.is_empty()),
                publisher_name: place.publisher_name.filter(|x| !x.is_empty()),
                edition: place.edition,
            })
        }
        // An older package named the id but did not describe it: the name written is all there is.
        None if from_body_is_none(field, source) => Some(RefAway { name: crate::refs::parse(text).name, title: None, publisher_name: None, edition: None }),
        None => None,
    })
}

fn from_body_is_none(field: &str, source: &Row) -> bool {
    field.strip_prefix("body.").and_then(|k| source.body.get(k)).and_then(crate::refs::ref_id).is_none()
}
