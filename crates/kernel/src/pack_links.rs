//! What an imported package said its references point to (docs/blueprint/stages/3-package-references.md, D821–D827).
//!
//! A package carries, for each row, `links` (each `[[text]]` → the id it pointed to where the package was written) and,
//! for the targets outside the package, a description like a citation (`targets`: the name, and the copy or top-level
//! resource it is in). Kept here (and synced as `aux` `links` / `linkGuess`), so that `refs` connects them the same way
//! on every computer and every time it is built:
//!
//! 1. the id itself, when it is here;
//! 2. else by name inside the same copy (another printing, a starter of it, the publisher's own top-level resource);
//! 3. else, only when the reader switched it on for that import, by name anywhere (the old way);
//! 4. else it waits: broken, showing what it was; the resource with that id connects it when it comes.

use std::collections::{BTreeMap, HashMap};

use onedesk_formats::package::{PackPlace, PackRow, PackTarget};
use rusqlite::{params, Connection, OptionalExtension};

use crate::store::{self, Row};

/// What the package said one `[[text]]` of a row points to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Want {
    pub target: String,
    /// The import it came with (a copy's root, a starter's new root, a letter's root): whose switch counts.
    pub root: String,
}

/// The `[[text]]` → wanted target of a row (empty for rows no package brought).
pub fn wants_of(c: &Connection, resource: &str) -> rusqlite::Result<HashMap<String, Want>> {
    let mut st = c.prepare_cached("SELECT text, target_id, root FROM pack_links WHERE resource_id = ?1")?;
    let v = st.query_map([resource], |r| Ok((r.get::<_, String>(0)?, Want { target: r.get(1)?, root: r.get(2)? })))?;
    v.collect()
}

/// The wanted target of one `[[text]]` of a row.
pub fn want(c: &Connection, resource: &str, text: &str) -> rusqlite::Result<Option<String>> {
    c.prepare_cached("SELECT target_id FROM pack_links WHERE resource_id = ?1 AND text = ?2")?.query_row([resource, text], |r| r.get(0)).optional()
}

/// Whether the reader lets the references of this import that cannot be found be looked up by name (D824; default no).
pub fn guess(c: &Connection, root: &str) -> rusqlite::Result<bool> {
    Ok(c.prepare_cached("SELECT guess FROM pack_roots WHERE root = ?1")?.query_row([root], |r| r.get::<_, i64>(0)).optional()?.unwrap_or(0) != 0)
}

/// Whether `root` is an import that brought references (and so has a switch).
pub fn has_root(c: &Connection, root: &str) -> rusqlite::Result<bool> {
    c.prepare_cached("SELECT 1 FROM pack_roots WHERE root = ?1")?.query_row([root], |_| Ok(())).optional().map(|o| o.is_some())
}

/// D824: the import a row came with, when its package said where its references point: the row itself, the import
/// its own links name, or its nearest ancestor that is one.
pub fn root_of(c: &Connection, row: &Row) -> rusqlite::Result<Option<String>> {
    if has_root(c, &row.id)? {
        return Ok(Some(row.id.clone()));
    }
    if let Some(r) = c.prepare_cached("SELECT root FROM pack_links WHERE resource_id = ?1 LIMIT 1")?.query_row([&row.id], |r| r.get(0)).optional()? {
        return Ok(Some(r));
    }
    for a in store::ancestors(c, row)?.into_iter().rev() {
        if has_root(c, &a.id)? {
            return Ok(Some(a.id));
        }
    }
    Ok(None)
}

/// What a target outside its package is, as the package described it.
pub fn target(c: &Connection, id: &str) -> rusqlite::Result<Option<PackTarget>> {
    let row: Option<(String, Option<String>)> = c.prepare_cached("SELECT name, place FROM pack_targets WHERE id = ?1")?.query_row([id], |r| Ok((r.get(0)?, r.get(1)?))).optional()?;
    Ok(row.map(|(name, place)| PackTarget { name, place: place.and_then(|p| serde_json::from_str(&p).ok()) }))
}

/// Keeps what a package said of `rows` (their `links` replace any earlier ones; a row with none keeps none) and of its
/// `targets`; the import `root` gets its switch (off) unless it has one.
pub fn store(c: &Connection, root: &str, rows: &[PackRow], targets: &BTreeMap<String, PackTarget>) -> rusqlite::Result<()> {
    for r in rows {
        put_links(c, &r.id, root, &r.links)?;
    }
    put_targets(c, targets)?;
    c.prepare_cached("INSERT INTO pack_roots (root, guess) VALUES (?1, 0) ON CONFLICT(root) DO NOTHING")?.execute([root])?;
    Ok(())
}

/// One row's links, as they came (replacing what it had).
pub fn put_links(c: &Connection, resource: &str, root: &str, links: &BTreeMap<String, String>) -> rusqlite::Result<()> {
    c.prepare_cached("DELETE FROM pack_links WHERE resource_id = ?1")?.execute([resource])?;
    let mut st = c.prepare_cached("INSERT OR REPLACE INTO pack_links (resource_id, text, target_id, root) VALUES (?1, ?2, ?3, ?4)")?;
    for (text, target) in links {
        st.execute(params![resource, text, target, root])?;
    }
    Ok(())
}

/// Descriptions of targets; the newest package's holds.
pub fn put_targets(c: &Connection, targets: &BTreeMap<String, PackTarget>) -> rusqlite::Result<()> {
    let mut st = c.prepare_cached("INSERT INTO pack_targets (id, name, place) VALUES (?1, ?2, ?3) ON CONFLICT(id) DO UPDATE SET name = excluded.name, place = excluded.place")?;
    for (id, t) in targets {
        st.execute(params![id, t.name, t.place.as_ref().and_then(|p| serde_json::to_string(p).ok())])?;
    }
    Ok(())
}

/// The reader's switch for an import (D824).
pub fn set_guess(c: &Connection, root: &str, on: bool) -> rusqlite::Result<()> {
    c.prepare_cached("INSERT INTO pack_roots (root, guess) VALUES (?1, ?2) ON CONFLICT(root) DO UPDATE SET guess = excluded.guess")?.execute(params![root, i64::from(on)])?;
    Ok(())
}

/// The rows of an import (whose references the switch changes).
pub fn rows_of_root(c: &Connection, root: &str) -> rusqlite::Result<Vec<String>> {
    let mut st = c.prepare_cached("SELECT DISTINCT resource_id FROM pack_links WHERE root = ?1")?;
    let v = st.query_map([root], |r| r.get(0))?;
    v.collect()
}

/// A purged row: its links go, and the descriptions nobody wants any more.
pub fn forget(c: &Connection, resource: &str) -> rusqlite::Result<()> {
    c.prepare_cached("DELETE FROM pack_links WHERE resource_id = ?1")?.execute([resource])?;
    c.prepare_cached("DELETE FROM pack_targets WHERE id NOT IN (SELECT target_id FROM pack_links)")?.execute([])?;
    Ok(())
}

/// `row` has just come (created, imported, synced, restored, renamed): the rows waiting for it — by its id, or (step 2)
/// by its name, unresolved — to be connected again.
pub fn waiting_for(c: &Connection, row: &Row) -> rusqlite::Result<Vec<String>> {
    let mut st = c.prepare_cached(
        "SELECT DISTINCT resource_id FROM pack_links WHERE target_id = ?1
         UNION
         SELECT DISTINCT p.resource_id FROM pack_links p JOIN refs f ON f.source_id = p.resource_id AND f.text = p.text
         WHERE f.target_id IS NULL AND instr(p.text, ?2) > 0",
    )?;
    let v = st.query_map(params![row.id, row.name], |r| r.get(0))?;
    v.collect()
}

/// Step 2: whether `r` is in the copy (or top-level resource) `place` names: a row of that copy, a row of a starter of
/// it (from the same publisher when the place names one), or the resource itself or one below it.
pub fn in_place(c: &Connection, place: &PackPlace, r: &Row) -> rusqlite::Result<bool> {
    let from = r.origin_ref.as_deref().unwrap_or_default();
    if r.origin == store::ORIGIN_COPY && from == place.root {
        return Ok(true);
    }
    if r.origin == store::ORIGIN_STARTER {
        let mut parts = from.rsplitn(3, '/');
        let (_, root, who) = (parts.next(), parts.next(), parts.next());
        if root == Some(place.root.as_str()) && place.publisher.as_deref().is_none_or(|p| who.is_some_and(|w| crate::identity::same(w, p) || w == p)) {
            return Ok(true);
        }
    }
    if r.id == place.root {
        return Ok(true);
    }
    Ok(store::ancestors(c, r)?.iter().any(|a| a.id == place.root))
}

/// D823: the target of a `[[text]]` whose package named `want` — the four steps of the module's comment. `None` waits.
pub fn resolve(c: &Connection, want: &Want, text: &str, source: &Row) -> rusqlite::Result<Option<String>> {
    if let Some(t) = store::get_any(c, &want.target)?.filter(crate::refs::referenceable) {
        return Ok(Some(t.id));
    }
    if let Some(place) = target(c, &want.target)?.and_then(|t| t.place) {
        let exact = crate::refs::named(c, text)?;
        let cands = if exact.is_empty() { crate::refs::candidates(c, text)? } else { exact };
        let mut inside = Vec::new();
        for r in cands {
            if in_place(c, &place, &r)? {
                inside.push(r);
            }
        }
        if let Some(t) = crate::refs::pick(c, inside, source)? {
            return Ok(Some(t));
        }
    }
    if guess(c, &want.root)? {
        return crate::refs::resolve_mark(c, text, source);
    }
    Ok(None)
}

/// D822: what a package says of a target outside it, from this workspace: its name, and the copy it is in (as that
/// copy's record has it) or its top-level resource. `None` when it is not here.
pub fn describe(c: &Connection, id: &str) -> rusqlite::Result<Option<PackTarget>> {
    let Some(r) = store::get_any(c, id)? else { return Ok(None) };
    let top = |r: &Row| -> rusqlite::Result<(String, String)> {
        let anc = store::ancestors(c, r)?;
        Ok(match anc.into_iter().find(|a| a.kind != store::KIND_TREE) {
            Some(a) => (a.id, a.name),
            None => (r.id.clone(), r.name.clone()),
        })
    };
    let from = r.origin_ref.clone().unwrap_or_default();
    let place = if r.origin == store::ORIGIN_COPY && !from.is_empty() {
        let copy: Option<(String, String, String, u32, Option<String>)> = c
            .prepare_cached("SELECT title, publisher, publisher_name, edition, publisher_key FROM copies WHERE root_id = ?1")?
            .query_row([&from], |x| Ok((x.get(0)?, x.get(1)?, x.get(2)?, x.get(3)?, x.get(4)?)))
            .optional()?;
        match copy {
            Some((title, publisher, publisher_name, edition, key)) => PackPlace {
                root: from,
                title,
                publisher: Some(key.as_deref().and_then(crate::identity::fingerprint).unwrap_or(publisher)),
                publisher_name: Some(publisher_name).filter(|n| !n.is_empty()),
                edition: Some(edition),
            },
            None => PackPlace { title: store::get_any(c, &from)?.map(|x| x.name).unwrap_or_default(), root: from, ..Default::default() },
        }
    } else if r.origin == store::ORIGIN_STARTER && !from.is_empty() {
        let mut parts = from.rsplitn(3, '/');
        let (ed, root, who) = (parts.next(), parts.next(), parts.next());
        let (_, title) = top(&r)?;
        PackPlace {
            root: root.unwrap_or_default().to_string(),
            title,
            publisher: who.map(String::from),
            publisher_name: None,
            edition: ed.and_then(|e| e.split('.').next()).and_then(|e| e.parse().ok()),
        }
    } else {
        let (root, title) = top(&r)?;
        PackPlace { root, title, ..Default::default() }
    };
    Ok(Some(PackTarget { name: r.name, place: Some(place) }))
}
