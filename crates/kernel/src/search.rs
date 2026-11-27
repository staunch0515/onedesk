//! Text search of resources: the words of a query as conditions on the `search` table,
//! `search.query`, and the ranked search (candidates, scores, snippets) that `search.query` and
//! the host interface share.

use onedesk_protocol::*;

use crate::kernel::Inner;
use crate::store::{self, TREE_PLUGIN_STATE};
use crate::util::*;

/// Most words one ranked search looks at, and most candidates it ranks.
pub const SEARCH_MAX_WORDS: usize = 16;
pub const SEARCH_MAX_CANDIDATES: usize = 2000;

/// Characters of text kept on each side of a hit in a snippet.
const SNIPPET_SIDE: usize = 40;

/// Round 17 (X6, parity L7): the conditions for the words of a search (all must hold), on the
/// `search s` table. Words of 3 characters or more go through the trigram index; shorter ones
/// match fuzzily: the name holds their characters in order (`ab` finds `a-x-b`), or the other
/// text holds the word. Appends to `args` / `wheres` (placeholders `?<n>`).
pub(crate) fn search_words(words: &[String], args: &mut Vec<String>, wheres: &mut Vec<String>) {
    let esc = |c: char| -> String {
        match c {
            '\\' | '%' | '_' => format!("\\{c}"),
            c => c.to_string(),
        }
    };
    let mut long = Vec::new();
    for w in words {
        if w.chars().count() >= 3 {
            long.push(format!("\"{}\"", w.replace('"', "\"\"")));
        } else {
            let fuzzy: String = std::iter::once("%".to_string()).chain(w.chars().map(|c| format!("{}%", esc(c)))).collect();
            let plain = format!("%{}%", w.chars().map(esc).collect::<String>());
            args.push(fuzzy);
            let i = args.len();
            args.push(plain);
            let j = args.len();
            wheres.push(format!("(lower(s.name) LIKE ?{i} ESCAPE '\\' OR lower(s.text) LIKE ?{j} ESCAPE '\\')"));
        }
    }
    if !long.is_empty() {
        args.push(long.join(" AND "));
        wheres.push(format!("search MATCH ?{}", args.len()));
    }
}

/// One resource a ranked search found, with what it needs to be ranked and shown.
pub(crate) struct Candidate {
    pub id: String,
    pub name: String,
    pub text: String,
    pub score: f64,
    pub snippet: String,
}

/// The words of a query: lower case, split on white space, at most `SEARCH_MAX_WORDS`.
pub(crate) fn query_words(text: &str) -> KResult<Vec<String>> {
    let words: Vec<String> = text.split_whitespace().map(str::to_lowercase).collect();
    if words.len() > SEARCH_MAX_WORDS {
        return Err(invalid_params("search: too many words"));
    }
    Ok(words)
}

/// Scores candidates (each word that hits adds `1 + min(count in text, 10) × 0.1`, plus `3` when
/// the name has it), fills the snippets, and orders them best first (ties: name, id). Without
/// `relevance` the score stays `0` and the order is by name.
pub(crate) fn rank(cands: &mut [Candidate], words: &[String], relevance: bool) {
    for c in cands.iter_mut() {
        let (name, text) = (c.name.to_lowercase(), c.text.to_lowercase());
        let mut score = 0.0;
        for w in words {
            let in_name = name.contains(w.as_str());
            let count = if w.is_empty() { 0 } else { text.matches(w.as_str()).count() };
            // A short word also hits a name that holds its characters in order.
            let fuzzy = w.chars().count() < 3 && {
                let mut it = name.chars();
                w.chars().all(|ch| it.any(|n| n == ch))
            };
            if !(in_name || count > 0 || fuzzy) {
                continue;
            }
            score += 1.0 + count.min(10) as f64 * 0.1 + if in_name { 3.0 } else { 0.0 };
            if c.snippet.is_empty() && count > 0 {
                c.snippet = snippet_of(&c.text, &text, w);
            }
        }
        c.score = if relevance { (score * 1000.0).round() / 1000.0 } else { 0.0 };
    }
    cands.sort_by(|a, b| {
        b.score
            .partial_cmp(&a.score)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            .then_with(|| a.id.cmp(&b.id))
    });
}

/// About `SNIPPET_SIDE` characters either side of the first occurrence of `word`.
fn snippet_of(text: &str, lower: &str, word: &str) -> String {
    // `to_lowercase` may change byte lengths; count in characters of the lower-case text.
    let Some(at) = lower.find(word) else { return String::new() };
    let start_char = lower[..at].chars().count();
    let len = word.chars().count();
    let from = start_char.saturating_sub(SNIPPET_SIDE);
    let s: String = text.chars().skip(from).take(len + 2 * SNIPPET_SIDE).collect();
    s.replace(['\n', '\r'], " ")
}

impl Inner {
    pub(crate) fn search(&self, p: SearchQueryParams) -> KResult<Vec<SearchHit>> {
        let terms = crate::search::query_words(&p.text)?;
        if terms.is_empty() {
            return Ok(vec![]);
        }
        let limit = p.limit.unwrap_or(20).clamp(1, 200);
        // Round 18 (X6): `any` / `relevance` / `kinds` go through the ranked search.
        let ranked = p.mode == Some(SearchMode::Any) || p.rank == Some(SearchRank::Relevance) || p.kinds.is_some();
        if ranked {
            let mut wheres = vec!["r.deleted_at IS NULL".to_string(), "r.tree IS NOT ?1".to_string(), "r.state <> 'missing'".to_string()];
            let mut args: Vec<String> = vec![TREE_PLUGIN_STATE.to_string()];
            let mut sets: Vec<Vec<String>> = Vec::new();
            sets.extend(p.kind.iter().map(|k| vec![k.clone()]));
            sets.extend(p.kinds.iter().cloned());
            for set in sets {
                args.push(serde_json::to_string(&set).map_err(internal)?);
                wheres.push(format!("r.kind IN (SELECT value FROM json_each(?{}))", args.len()));
            }
            let mut cands = self.search_candidates(&terms, p.mode == Some(SearchMode::Any), &wheres, &args)?;
            crate::search::rank(&mut cands, &terms, p.rank == Some(SearchRank::Relevance));
            cands.truncate(limit as usize);
            let mut out = Vec::new();
            for c in cands {
                let Some(r) = self.read(|conn| store::get(conn, &c.id))? else { continue };
                out.push(self.search_hit(&r)?);
            }
            return Ok(out);
        }
        // Round 16 (parity A4): a resource whose source is gone is not found.
        let mut wheres = vec!["r.deleted_at IS NULL".to_string(), "r.tree IS NOT ?1".to_string(), "r.state <> 'missing'".to_string()];
        let mut args: Vec<String> = vec![TREE_PLUGIN_STATE.to_string()];
        search_words(&terms, &mut args, &mut wheres);
        if let Some(k) = &p.kind {
            args.push(k.clone());
            wheres.push(format!("r.kind = ?{}", args.len()));
        }
        // Ranking: name hit → favorite → most recently used.
        let name_hit: Vec<String> = terms
            .iter()
            .map(|t| {
                args.push(t.clone());
                format!("instr(lower(s.name), ?{}) > 0", args.len())
            })
            .collect();
        args.push(limit.to_string());
        let stmt_text = format!(
            "SELECT r.id FROM search s JOIN resources r ON r.rowid = s.rowid
             LEFT JOIN resource_meta m ON m.resource_id = r.id
             WHERE {}
             ORDER BY ({}) DESC, COALESCE(m.favorite, 0) DESC, COALESCE(m.last_used_at, 0) DESC, r.name COLLATE NOCASE
             LIMIT ?{}",
            wheres.join(" AND "),
            name_hit.join(" AND "),
            args.len()
        );
        let ids: Vec<String> = self.read(|c| {
            let mut st = c.prepare(&stmt_text)?;
            let rows = st.query_map(rusqlite::params_from_iter(args.iter()), |r| r.get(0))?;
            rows.collect()
        })?;
        let mut out = Vec::new();
        for id in ids {
            let Some(r) = self.read(|c| store::get(c, &id))? else { continue };
            out.push(self.search_hit(&r)?);
        }
        Ok(out)
    }

    fn search_hit(&self, r: &store::Row) -> KResult<SearchHit> {
        let meta = self.row_meta(r);
        let path: Vec<String> = self.read(|c| store::ancestors(c, r))?.into_iter().map(|a| a.name).collect();
        Ok(SearchHit {
            target: format!("resource:{}", r.id),
            title: r.name.clone(),
            icon: meta.icon,
            subtitle: path.join(" / "),
            state: store::shown_state(r, meta.state, &None).0,
        })
    }

    /// Candidates of a text search on `search s JOIN resources r`: every word (`all`) or at least
    /// one (`any`) must hit; `wheres` / `args` are the other conditions (placeholders `?<n>`).
    pub(crate) fn search_candidates(&self, words: &[String], any: bool, wheres: &[String], args: &[String]) -> KResult<Vec<Candidate>> {
        let run = |words: &[String]| -> KResult<Vec<Candidate>> {
            let (mut w, mut a) = (wheres.to_vec(), args.to_vec());
            crate::search::search_words(words, &mut a, &mut w);
            let sql = format!(
                "SELECT r.id, s.name, s.text FROM search s JOIN resources r ON r.rowid = s.rowid WHERE {} ORDER BY r.name COLLATE NOCASE, r.id LIMIT {SEARCH_MAX_CANDIDATES}",
                w.join(" AND ")
            );
            self.read(|c| {
                let mut st = c.prepare(&sql)?;
                let rows = st.query_map(rusqlite::params_from_iter(a.iter()), |r| {
                    Ok(Candidate { id: r.get(0)?, name: r.get(1)?, text: r.get(2)?, score: 0.0, snippet: String::new() })
                })?;
                rows.collect()
            })
        };
        if !any {
            return run(words);
        }
        let mut seen = std::collections::HashSet::new();
        let mut out = Vec::new();
        for w in words {
            for c in run(std::slice::from_ref(w))? {
                if seen.insert(c.id.clone()) && out.len() < SEARCH_MAX_CANDIDATES {
                    out.push(c);
                }
            }
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cand(id: &str, name: &str, text: &str) -> Candidate {
        Candidate { id: id.into(), name: name.into(), text: text.into(), score: 0.0, snippet: String::new() }
    }

    #[test]
    fn name_hits_and_frequency_rank_first() {
        let words = vec!["orders".to_string(), "refund".to_string()];
        let mut c = vec![
            cand("a", "Notes", "orders orders orders"),
            cand("b", "Refund policy", "how a refund works"),
            cand("c", "Misc", "orders and a refund"),
        ];
        rank(&mut c, &words, true);
        let ids: Vec<&str> = c.iter().map(|c| c.id.as_str()).collect();
        assert_eq!(ids, ["b", "c", "a"], "name hit first, then more words, then frequency");
        assert!(c[0].score > c[1].score && c[1].score > c[2].score);
        assert!(c[1].snippet.contains("orders"));
    }

    #[test]
    fn without_relevance_the_order_is_by_name() {
        let mut c = vec![cand("2", "b", "x"), cand("1", "A", "x")];
        rank(&mut c, &["x".to_string()], false);
        assert_eq!((c[0].id.as_str(), c[0].score), ("1", 0.0));
    }
}
