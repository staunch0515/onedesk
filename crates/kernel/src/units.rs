//! Stage 4 §8 (同-5 to 同-8): the sync unit of every resource. A unit is the outermost resource above a resource
//! (or the resource itself) whose `unit_root` is set — a book, and everything in it, sub-books included — or, when
//! there is none, the workspace (its id is the workspace's). `resources.unit` holds the result; it is derived and
//! kept up to date here: on create, when a save changes the parent, and once for the rows that existed before
//! migration 0026 (`build`).

use std::collections::HashMap;

use rusqlite::{params, Connection, OptionalExtension};

use crate::pipeline::KindRule;

/// Deeper than any real tree; a cycle in a damaged database stops here.
const MAX_DEPTH: i64 = 10_000;

/// The workspace unit's id: the workspace's own (`meta.workspace_id`).
pub fn workspace_unit(c: &Connection) -> rusqlite::Result<String> {
    Ok(c.prepare_cached("SELECT value FROM meta WHERE key = 'workspace_id'")?.query_row([], |r| r.get(0)).optional()?.unwrap_or_default())
}

/// The outermost unit root on the way from the top of the tree down to `id` (itself included).
fn outermost_root(c: &Connection, id: &str) -> rusqlite::Result<Option<String>> {
    c.prepare_cached(
        "WITH RECURSIVE up(id, parent_id, unit_root, depth) AS (
           SELECT id, parent_id, unit_root, 0 FROM resources WHERE id = ?1
           UNION ALL
           SELECT r.id, r.parent_id, r.unit_root, up.depth + 1 FROM resources r JOIN up ON r.id = up.parent_id WHERE up.depth < ?2)
         SELECT id FROM up WHERE unit_root = 1 ORDER BY depth DESC LIMIT 1",
    )?
    .query_row(params![id, MAX_DEPTH], |r| r.get(0))
    .optional()
}

/// The unit of the resource `id` as it stands.
pub fn unit_of(c: &Connection, id: &str) -> rusqlite::Result<String> {
    match outermost_root(c, id)? {
        Some(u) => Ok(u),
        None => workspace_unit(c),
    }
}

/// The unit of a resource about to be made under `parent`: the parent's when that is in a book (the outermost root
/// is above it), else the new resource itself when it is a root, else the workspace's.
pub(crate) fn for_new(c: &Connection, id: &str, parent: Option<&str>, unit_root: bool) -> rusqlite::Result<String> {
    let ws = workspace_unit(c)?;
    let above: Option<String> = match parent {
        Some(p) => c.prepare_cached("SELECT unit FROM resources WHERE id = ?1")?.query_row([p], |r| r.get(0)).optional()?.flatten(),
        None => None,
    };
    Ok(match above {
        Some(u) if u != ws => u,
        _ if unit_root => id.to_string(),
        _ => ws,
    })
}

/// `id` has a new parent: it and everything below it (deleted rows too) get their units again.
pub(crate) fn replace_subtree(c: &Connection, id: &str) -> rusqlite::Result<()> {
    let ws = workspace_unit(c)?;
    let top = outermost_root(c, id)?;
    let mut kids = c.prepare_cached("SELECT id, unit_root FROM resources WHERE parent_id = ?1")?;
    let mut set = c.prepare_cached("UPDATE resources SET unit = ?2 WHERE id = ?1 AND unit IS NOT ?2")?;
    set.execute(params![id, top.as_deref().unwrap_or(&ws)])?;
    let mut queue = vec![(id.to_string(), top)];
    let mut seen = std::collections::HashSet::from([id.to_string()]);
    while let Some((p, carried)) = queue.pop() {
        let rows: Vec<(String, Option<i64>)> = kids.query_map([&p], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<Result<_, _>>()?;
        for (k, root) in rows {
            if !seen.insert(k.clone()) {
                continue;
            }
            let unit = carried.clone().or_else(|| (root == Some(1)).then(|| k.clone()));
            set.execute(params![k, unit.as_deref().unwrap_or(&ws)])?;
            queue.push((k, unit));
        }
    }
    Ok(())
}

/// Once, for the rows made before migration 0026: `unit_root` from the kind rules as they are now (§8.1), then the
/// unit of every row. Returns how many rows changed.
pub(crate) fn build(c: &Connection, rules: &HashMap<String, KindRule>) -> rusqlite::Result<usize> {
    let mut st = c.prepare_cached("UPDATE resources SET unit_root = 1 WHERE kind = ?1 AND unit_root IS NULL")?;
    for (kind, _) in rules.iter().filter(|(_, r)| r.unit) {
        st.execute([kind])?;
    }
    c.execute("UPDATE resources SET unit_root = 0 WHERE unit_root IS NULL", [])?;
    let ws = workspace_unit(c)?;
    let rows: Vec<(String, Option<String>, bool, Option<String>)> = c
        .prepare("SELECT id, parent_id, unit_root, unit FROM resources")?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get::<_, i64>(2)? == 1, r.get(3)?)))?
        .collect::<Result<_, _>>()?;
    let known: std::collections::HashSet<&str> = rows.iter().map(|r| r.0.as_str()).collect();
    let mut children: HashMap<Option<&str>, Vec<usize>> = HashMap::new();
    for (i, (_, parent, _, _)) in rows.iter().enumerate() {
        let p = parent.as_deref().filter(|p| known.contains(p));
        children.entry(p).or_default().push(i);
    }
    let mut want: Vec<Option<String>> = vec![None; rows.len()];
    let mut stack: Vec<(usize, Option<String>)> = Vec::new();
    for &i in children.get(&None).map(Vec::as_slice).unwrap_or(&[]) {
        stack.push((i, None));
    }
    while let Some((i, carried)) = stack.pop() {
        let (id, _, root, _) = &rows[i];
        let unit = carried.or_else(|| root.then(|| id.clone()));
        want[i] = Some(unit.clone().unwrap_or_else(|| ws.clone()));
        for &k in children.get(&Some(id.as_str())).map(Vec::as_slice).unwrap_or(&[]) {
            stack.push((k, unit.clone()));
        }
    }
    let mut set = c.prepare_cached("UPDATE resources SET unit = ?2 WHERE id = ?1")?;
    let mut n = 0;
    for (i, (id, _, _, now)) in rows.iter().enumerate() {
        // Rows in a cycle (a damaged database) are reached from nowhere: the workspace's.
        let unit = want[i].clone().unwrap_or_else(|| ws.clone());
        if now.as_deref() != Some(unit.as_str()) {
            set.execute(params![id, unit])?;
            n += 1;
        }
    }
    Ok(n)
}
