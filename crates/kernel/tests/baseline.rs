//! Baseline of data growth and speed (blueprint 补-27 step 1, 同-42; stage 0 item 15).
//!
//! Builds a workspace that looks like one person's year of daily use, through the kernel's normal
//! entry points (`page.save`, `tree.*`, `resource.*`, `run.start`), then measures the size of the
//! database and how long opening, reading, searching and writing take. Nothing here asserts on
//! speed: the numbers are printed (and once more as one JSON line starting with `BASELINE_JSON`)
//! and recorded in `docs/blueprint/stages/0-baseline.md`. Stage 4 compares against them.
//!
//! All ignored: `cargo test` does not run them. To measure:
//!
//! ```text
//! cargo test -p onedesk-kernel --test baseline --release -- --ignored --nocapture --test-threads=1
//! ```
//!
//! Generating takes long (the one-year workspace about an hour, the three-year one several). With
//! `ONEDESK_BASELINE_DIR=<folder>` the generated workspaces are kept there and only measured the
//! next time (on a copy), so the times can be taken again when the machine is quiet.
//!
//! The data is generated from a fixed seed, so the amounts (rows, bytes) repeat exactly; times
//! depend on the machine.

mod common;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use common::*;
use onedesk_kernel::Kernel;
use rusqlite::{Connection, OpenFlags};
use serde_json::{json, Value};

const SEED: u64 = 0x0D15_EA5E_2026_1127;

/// One person, one year (scale 1.0). Every amount below is multiplied by the scale.
const BOOKS: f64 = 40.0;
const GROUPS: f64 = 100.0;
const PAGES: f64 = 2400.0;
const JOBS: f64 = 50.0;
/// 150 changes on each of about 265 working days.
const CHANGES: f64 = 40_000.0;
const RUNS: f64 = 5_000.0;
/// How often each read or write is repeated when measuring.
const REPEAT: usize = 30;
/// A word that is planted in exactly this many pages (the "rare word" of the search test).
const RARE_WORD: &str = "鹦鹉螺号";
const RARE_PAGES: usize = 3;

/* ------------------------------------------------------------------ random, text */

/// splitmix64: small, fixed, no dependency.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    fn below(&mut self, n: usize) -> usize {
        if n == 0 {
            0
        } else {
            (self.next() % n as u64) as usize
        }
    }
    fn range(&mut self, lo: usize, hi: usize) -> usize {
        lo + self.below(hi - lo + 1)
    }
    fn chance(&mut self, percent: f64) -> bool {
        self.unit() * 100.0 < percent
    }
    /// In `[0, 1)`.
    fn unit(&mut self) -> f64 {
        (self.next() >> 11) as f64 / (1u64 << 53) as f64
    }
}

/// Words the search test looks for, and where they stand in the lexicon (rank 0 is the most used).
const COMMON_WORD: &str = "工作区";
const TWO_CHARS: &str = "合同";
const TWO_LETTERS: &str = "db";
const MEDIUM_WORD: &str = "应收账款";
const MEDIUM_LATIN: &str = "inventory";
const PLACED: &[(usize, &str)] = &[(8, COMMON_WORD), (60, TWO_CHARS), (150, TWO_LETTERS), (400, MEDIUM_WORD), (500, MEDIUM_LATIN)];
const TAGS: &[&str] = &["重要", "待办", "已完成", "草稿", "客户", "财务", "技术", "周报", "归档", "跟进"];
const LEXICON_WORDS: usize = 12_000;
const LEXICON_CHARS: usize = 3500;

/// A made-up vocabulary with the statistics of real text, which is what the trigram index and the
/// history's size depend on: 12 000 words (mostly two Chinese characters, some of one, three or
/// four, about one in eight Latin), used with Zipf frequencies (the word of rank r about 1/r as
/// often as the first). A list of a hundred real words would make every page share every trigram.
struct Lexicon {
    words: Vec<String>,
    /// Running total of the weights, for picking by frequency.
    upto: Vec<f64>,
}

impl Lexicon {
    fn new() -> Lexicon {
        let mut rng = Rng(SEED ^ 0x1E_C1C0);
        let mut words = Vec::with_capacity(LEXICON_WORDS);
        for rank in 0..LEXICON_WORDS {
            if let Some((_, w)) = PLACED.iter().find(|(r, _)| *r == rank) {
                words.push(w.to_string());
            } else if rng.below(8) == 0 {
                words.push((0..rng.range(3, 9)).map(|_| (b'a' + rng.below(26) as u8) as char).collect());
            } else {
                let len = match rng.below(100) {
                    0..=14 => 1,
                    15..=74 => 2,
                    75..=89 => 3,
                    _ => 4,
                };
                // Characters, too, are far from equally common.
                let mut ch = || char::from_u32(0x4E00 + (rng.below(LEXICON_CHARS) * rng.below(LEXICON_CHARS) / LEXICON_CHARS) as u32).unwrap();
                words.push((0..len).map(|_| ch()).collect());
            }
        }
        let mut total = 0.0;
        let upto = (0..LEXICON_WORDS)
            .map(|r| {
                total += 1.0 / (r as f64 + 1.0);
                total
            })
            .collect();
        Lexicon { words, upto }
    }

    fn word(&self, rng: &mut Rng) -> &str {
        let x = rng.unit() * self.upto[self.upto.len() - 1];
        &self.words[self.upto.partition_point(|u| *u < x).min(self.words.len() - 1)]
    }
}

/// About `chars` characters of prose: words, commas, full stops, a new paragraph now and then.
fn prose(rng: &mut Rng, lex: &Lexicon, chars: usize) -> Vec<char> {
    let mut out: Vec<char> = Vec::with_capacity(chars + 16);
    let mut in_sentence = 0;
    while out.len() < chars {
        let w = lex.word(rng);
        if w.is_ascii() && out.last().is_some_and(|c| !c.is_whitespace()) {
            out.push(' ');
        }
        out.extend(w.chars());
        if w.is_ascii() {
            out.push(' ');
        }
        in_sentence += 1;
        if in_sentence >= rng.range(4, 14) {
            in_sentence = 0;
            out.push('。');
            if rng.chance(15.0) {
                out.push('\n');
            }
        } else if rng.chance(30.0) {
            out.push('，');
        }
    }
    out
}

/// Short, medium or long: most pages are a few hundred characters, one in ten is 8–30 thousand.
fn page_length(rng: &mut Rng) -> usize {
    match rng.below(100) {
        0..=59 => rng.range(200, 800),
        60..=89 => rng.range(1000, 5000),
        _ => rng.range(8000, 30_000),
    }
}

/// One small edit of a long text: replace a short stretch, add a sentence, or cut a stretch.
fn small_edit(rng: &mut Rng, lex: &Lexicon, text: &mut Vec<char>) {
    let at = rng.below(text.len().max(1));
    match rng.below(10) {
        0..=5 => {
            let cut = rng.range(5, 30).min(text.len() - at);
            let n = rng.range(5, 30);
            let new = prose(rng, lex, n);
            text.splice(at..at + cut, new);
        }
        6..=8 => {
            let n = rng.range(10, 60);
            let new = prose(rng, lex, n);
            text.splice(at..at, new);
        }
        _ => {
            let cut = rng.range(5, 40).min(text.len() - at);
            text.drain(at..at + cut);
        }
    }
    if text.is_empty() {
        text.extend(prose(rng, lex, 20));
    }
}

/* ------------------------------------------------------------------ measuring */

fn ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1000.0
}

fn round3(v: f64) -> f64 {
    (v * 1000.0).round() / 1000.0
}

/// `{n, median, p95, max}` in milliseconds.
fn summary(samples: &[f64]) -> Value {
    if samples.is_empty() {
        return json!({ "n": 0 });
    }
    let mut s = samples.to_vec();
    s.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let at = |p: f64| s[((p * s.len() as f64).ceil() as usize).clamp(1, s.len()) - 1];
    json!({ "n": s.len(), "medianMs": round3(at(0.5)), "p95Ms": round3(at(0.95)), "maxMs": round3(s[s.len() - 1]) })
}

fn file_size(p: &Path) -> u64 {
    std::fs::metadata(p).map(|m| m.len()).unwrap_or(0)
}

fn dir_size(p: &Path) -> u64 {
    std::fs::read_dir(p).into_iter().flatten().flatten().map(|e| file_size(&e.path())).sum()
}

#[derive(Default)]
struct Times(BTreeMap<&'static str, Vec<f64>>);

impl Times {
    /// Changes made while generating are also counted together (`change.all`), and the edits of
    /// a text, short or long, as `change.edit`.
    fn add(&mut self, what: &'static str, d: Duration) {
        self.0.entry(what).or_default().push(ms(d));
        if what.starts_with("change.") {
            self.0.entry("change.all").or_default().push(ms(d));
        }
        if what.starts_with("change.edit") {
            self.0.entry("change.edit").or_default().push(ms(d));
        }
    }
    fn json(&self) -> Value {
        Value::Object(self.0.iter().map(|(k, v)| (k.to_string(), summary(v))).collect())
    }
}

/* ------------------------------------------------------------------ the plugin */

const MAIN_JS: &str = r#"
export default {
  activate(host) {
    host.pages.handle("editor", {
      async render(ctx) {
        return { view: [{ type: "form", id: "main", layout: "stack",
          fields: [{ name: "text", label: "Text", kind: "longtext", bind: "body.text", fill: true }] }] };
      },
    });
  },
};
"#;

/// The fixture plugins (one of them has a runnable kind) plus `test.base`: a container kind and a
/// page kind whose long text holds `[[references]]`.
fn plugins(dir: &Path) -> PathBuf {
    plugins_with(
        dir,
        &[(
            "test.base",
            json!({
                "kinds": [
                    { "id": "book", "label": "book", "icon": "box", "tree": "resources", "draggable": true, "accepts": ["*"] },
                    { "id": "page", "label": "page", "icon": "box", "tree": "resources", "draggable": true, "page": "editor",
                      "defaults": { "text": "" }, "fields": { "text": { "type": "longtext", "refs": true } } }
                ],
                "pages": [ { "id": "editor", "actions": [ { "id": "save", "role": "save", "label": "save", "icon": "save", "primary": true } ] } ],
                "menus": { "new": ["book", "page"] }
            }),
            MAIN_JS,
        )],
    )
}

/* ------------------------------------------------------------------ the workspace model */

struct Page {
    id: String,
    name: String,
    text: Vec<char>,
    live: bool,
    /// Pages that get most of the edits are never deleted (they are what the history test reads).
    hot: bool,
}

struct World {
    c: Client,
    rng: Rng,
    lex: Lexicon,
    books: Vec<String>,
    pages: Vec<Page>,
    times: Times,
    failed: BTreeMap<String, u64>,
    serial: u64,
}

impl World {
    /// A call that is timed under `what`; a refusal is counted, not fatal.
    async fn timed(&mut self, what: &'static str, method: &str, params: Value) -> Option<Value> {
        let t = Instant::now();
        let r = self.c.call(method, params).await;
        self.times.add(what, t.elapsed());
        match r {
            Ok(v) => Some(v),
            Err(e) => {
                let key = format!("{method}: {:?}", e.code);
                let n = self.failed.entry(key.clone()).or_default();
                *n += 1;
                if *n <= 3 {
                    eprintln!("baseline: {key} {:?}", e.params);
                }
                None
            }
        }
    }

    /// Events are not read here; drop them so they do not pile up.
    async fn drain_events(&self) {
        if let Client::InProc { events, .. } = &self.c {
            let mut rx = events.lock().await;
            while rx.try_recv().is_ok() {}
        }
    }

    fn next_name(&mut self, prefix: &str) -> String {
        self.serial += 1;
        format!("{prefix}{} {}", self.serial, self.lex.word(&mut self.rng))
    }

    fn live_page(&mut self, only_cold: bool) -> Option<usize> {
        for _ in 0..50 {
            let i = self.rng.below(self.pages.len());
            if self.pages[i].live && !(only_cold && self.pages[i].hot) {
                return Some(i);
            }
        }
        None
    }

    /// `[[name]]` of some other live page.
    fn reference(&mut self) -> Vec<char> {
        match self.live_page(false) {
            Some(i) => format!("[[{}]]", self.pages[i].name).chars().collect(),
            None => Vec::new(),
        }
    }

    async fn new_page(&mut self, what: &'static str, parent: Option<String>, chars: usize) -> Option<usize> {
        let mut text = prose(&mut self.rng, &self.lex, chars);
        if !self.pages.is_empty() && self.rng.chance(50.0) {
            for _ in 0..self.rng.range(1, 5) {
                let at = self.rng.below(text.len());
                let r = self.reference();
                text.splice(at..at, r);
            }
        }
        let name = self.next_name("页");
        let target = match &parent {
            Some(p) => format!("new:test.base:page?parent={p}"),
            None => "new:test.base:page".to_string(),
        };
        let body: String = text.iter().collect();
        let r = self.timed(what, "page.save", json!({ "target": target, "changes": { "name": name, "body.text": body } })).await?;
        let id = r["page"]["resourceId"].as_str().expect("resource id").to_string();
        self.pages.push(Page { id, name, text, live: true, hot: false });
        Some(self.pages.len() - 1)
    }

    async fn save_text(&mut self, what: &'static str, i: usize) {
        let body: String = self.pages[i].text.iter().collect();
        let target = format!("resource:{}", self.pages[i].id);
        self.timed(what, "page.save", json!({ "target": target, "changes": { "body.text": body } })).await;
    }
}

/* ------------------------------------------------------------------ database figures */

fn reader(db: &Path) -> Connection {
    Connection::open_with_flags(db, OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap()
}

fn one(conn: &Connection, sql: &str) -> i64 {
    conn.query_row(sql, [], |r| r.get::<_, Option<i64>>(0)).unwrap().unwrap_or(0)
}

/// Bytes of the file each table takes (its rows and its indexes), from `dbstat`; the tables of the
/// full-text index count as `search`. `None` when this SQLite has no `dbstat`.
fn table_bytes(conn: &Connection) -> Option<BTreeMap<String, i64>> {
    let mut owner: BTreeMap<String, String> = BTreeMap::new();
    let mut q = conn.prepare("SELECT name, tbl_name FROM sqlite_master").unwrap();
    for row in q.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))).unwrap().flatten() {
        let table = if row.1.starts_with("search") { "search".to_string() } else { row.1 };
        owner.insert(row.0, table);
    }
    let mut out: BTreeMap<String, i64> = BTreeMap::new();
    let mut q = conn.prepare("SELECT name, SUM(pgsize) FROM dbstat GROUP BY name").ok()?;
    let rows = q.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))).ok()?;
    for (name, bytes) in rows.flatten() {
        let table = owner.get(&name).cloned().unwrap_or(name);
        *out.entry(table).or_default() += bytes;
    }
    Some(out)
}

fn database_figures(ws: &Path) -> Value {
    let db = ws.join("workspace.db");
    let conn = reader(&db);
    let mut rows = BTreeMap::new();
    let mut q = conn.prepare("SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'search_%' AND name NOT LIKE 'sqlite_%'").unwrap();
    for t in q.query_map([], |r| r.get::<_, String>(0)).unwrap().flatten() {
        rows.insert(t.clone(), one(&conn, &format!("SELECT count(*) FROM \"{t}\"")));
    }
    let page_size = one(&conn, "PRAGMA page_size");
    json!({
        "dbBytes": file_size(&db),
        "walBytes": file_size(&ws.join("workspace.db-wal")),
        "pageSize": page_size,
        "freeBytes": one(&conn, "PRAGMA freelist_count") * page_size,
        "rows": rows,
        "tableBytes": table_bytes(&conn),
        "content": {
            "resourcesLive": one(&conn, "SELECT count(*) FROM resources WHERE deleted_at IS NULL"),
            "resourcesBodyBytes": one(&conn, "SELECT SUM(LENGTH(CAST(body AS BLOB))) FROM resources"),
            "revisionsSnapshotBytes": one(&conn, "SELECT SUM(LENGTH(CAST(snapshot AS BLOB))) FROM revisions"),
            "revisionsMaxPerResource": one(&conn, "SELECT MAX(n) FROM (SELECT count(*) n FROM revisions GROUP BY resource_id)"),
            "auditSummaryBytes": one(&conn, "SELECT SUM(LENGTH(CAST(summary AS BLOB))) FROM audit"),
            "runsOutputBytes": one(&conn, "SELECT SUM(LENGTH(CAST(output AS BLOB))) FROM runs"),
            "refsResolved": one(&conn, "SELECT count(*) FROM refs WHERE target_id IS NOT NULL"),
        },
    })
}

/// The resources with the longest history: `(id, revisions, snapshot bytes)`.
fn longest_histories(db: &Path, n: usize) -> Vec<(String, i64, i64)> {
    let conn = reader(db);
    let mut q = conn
        .prepare(
            "SELECT v.resource_id, count(*), SUM(LENGTH(CAST(v.snapshot AS BLOB))) FROM revisions v
             JOIN resources r ON r.id = v.resource_id WHERE r.deleted_at IS NULL
             GROUP BY v.resource_id ORDER BY 2 DESC, 1 LIMIT ?1",
        )
        .unwrap();
    q.query_map([n as i64], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).unwrap().flatten().collect()
}

/* ------------------------------------------------------------------ the measurement */

fn amount(base: f64, scale: f64, least: usize) -> usize {
    ((base * scale).round() as usize).max(least)
}

/// Builds the workspace in `home` (`plugins/` and `ws/`) and answers with what was made: the
/// amounts, how long the calls took while generating, and the sizes in the closed database.
async fn generate(home: &Path, scale: f64) -> Value {
    let started = Instant::now();
    std::fs::create_dir_all(home).unwrap();
    let root = plugins(home);
    let ws = home.join("ws");
    let open = || Arc::new(Kernel::open(&ws, &root, config_for(&root)).unwrap());
    eprintln!("baseline: scale {scale}, generating in {}", home.display());

    let kernel = open();
    let c = Client::in_proc(kernel.clone());
    c.hello().await;
    let mut w = World { c, rng: Rng(SEED), lex: Lexicon::new(), books: vec![], pages: vec![], times: Times::default(), failed: BTreeMap::new(), serial: 0 };

    /* ---- the starting content ---- */
    let t_build = Instant::now();
    for _ in 0..amount(BOOKS, scale, 2) {
        let name = w.next_name("书");
        let r = w.timed("build.book", "page.save", json!({ "target": "new:test.base:book", "changes": { "name": name } })).await.expect("book");
        w.books.push(r["page"]["resourceId"].as_str().unwrap().to_string());
    }
    let mut groups = Vec::new();
    for i in 0..amount(GROUPS, scale, 2) {
        let parent = if i % 2 == 0 { None } else { Some(w.books[w.rng.below(w.books.len())].clone()) };
        let name = w.next_name("组");
        if let Some(g) = w.timed("build.group", "tree.createGroup", json!({ "tree": "resources", "parent": parent, "name": name })).await {
            groups.push(g["key"].as_str().unwrap().to_string());
        }
    }
    // Where pages go: one book in ten pages is the big book (`books[0]`), most of the rest are
    // spread over the other books, some are in groups, some lie loose at the top.
    for _ in 0..amount(PAGES, scale, 20) {
        let parent = match w.rng.below(100) {
            0..=9 => Some(w.books[0].clone()),
            10..=74 => Some(w.books[w.rng.below(w.books.len())].clone()),
            75..=84 if !groups.is_empty() => Some(groups[w.rng.below(groups.len())].clone()),
            _ => None,
        };
        let chars = page_length(&mut w.rng);
        w.new_page("build.page", parent, chars).await.expect("page");
    }
    let mut jobs = Vec::new();
    for _ in 0..amount(JOBS, scale, 5) {
        let name = w.next_name("任务");
        let text = format!("rows {}", w.rng.range(5, 200));
        let r = w.timed("build.job", "page.save", json!({ "target": "new:test.runner:job", "changes": { "name": name, "body.text": text } })).await.expect("job");
        jobs.push(r["page"]["resourceId"].as_str().unwrap().to_string());
    }
    // The rare word, in a fixed number of pages whatever the scale.
    for k in 0..RARE_PAGES {
        let i = (k * 7 + 3) % w.pages.len();
        let at = w.pages[i].text.len() / 2;
        w.pages[i].text.splice(at..at, RARE_WORD.chars());
        w.save_text("build.page", i).await;
    }
    // Which pages are worked on: a few all the time, one in twenty often.
    let very_hot: Vec<usize> = (0..amount(10.0, scale, 3)).map(|_| w.rng.below(w.pages.len())).collect();
    let hot: Vec<usize> = (0..amount(PAGES * 0.05, scale, 5)).map(|_| w.rng.below(w.pages.len())).collect();
    for i in very_hot.iter().chain(&hot) {
        w.pages[*i].hot = true;
    }
    let build_ms = ms(t_build.elapsed());
    w.drain_events().await;

    /* ---- a year of changes ---- */
    let t_changes = Instant::now();
    let changes = amount(CHANGES, scale, 100);
    let (mut done, mut by_kind): (usize, BTreeMap<&str, usize>) = (0, BTreeMap::new());
    // The three-year workspace takes many hours to generate; `ONEDESK_BASELINE_MAX_MINUTES` stops
    // the changes after that long. The answer says how many were planned and how many were made.
    let budget = std::env::var("ONEDESK_BASELINE_MAX_MINUTES").ok().and_then(|m| m.parse::<f64>().ok()).map(|m| Duration::from_secs_f64(m * 60.0));
    while done < changes && budget.is_none_or(|b| t_changes.elapsed() < b) {
        let roll = w.rng.below(10_000);
        let kind = match roll {
            0..=7599 => "edit",
            7600..=8399 => "rename",
            8400..=8899 => "tags",
            8900..=9099 => "describe",
            9100..=9599 => "move",
            9600..=9749 => "new",
            9750..=9899 => "deleteRestore",
            9900..=9949 => "delete",
            _ => "purge",
        };
        match kind {
            "edit" => {
                let i = match w.rng.below(100) {
                    0..=9 => very_hot[w.rng.below(very_hot.len())],
                    10..=69 => hot[w.rng.below(hot.len())],
                    _ => match w.live_page(false) {
                        Some(i) => i,
                        None => continue,
                    },
                };
                let mut text = std::mem::take(&mut w.pages[i].text);
                small_edit(&mut w.rng, &w.lex, &mut text);
                if w.rng.chance(3.0) {
                    let at = w.rng.below(text.len());
                    let r = w.reference();
                    text.splice(at..at, r);
                }
                let long = text.len() >= 8000;
                w.pages[i].text = text;
                w.save_text(if long { "change.editLong" } else { "change.editShort" }, i).await;
                done += 1;
            }
            "rename" => {
                let Some(i) = w.live_page(false) else { continue };
                let name = w.next_name("页");
                let key = w.pages[i].id.clone();
                if w.timed("change.rename", "tree.rename", json!({ "tree": "resources", "key": key, "name": name })).await.is_some() {
                    w.pages[i].name = name;
                }
                done += 1;
            }
            "tags" => {
                let Some(i) = w.live_page(false) else { continue };
                let tags: Vec<&str> = (0..w.rng.range(1, 3)).map(|_| TAGS[w.rng.below(TAGS.len())]).collect();
                let target = format!("resource:{}", w.pages[i].id);
                w.timed("change.tags", "page.save", json!({ "target": target, "changes": { "tags": tags } })).await;
                done += 1;
            }
            "describe" => {
                let Some(i) = w.live_page(false) else { continue };
                let text: String = prose(&mut w.rng, &w.lex, 30).iter().collect();
                let target = format!("resource:{}", w.pages[i].id);
                w.timed("change.describe", "page.save", json!({ "target": target, "changes": { "description": text } })).await;
                done += 1;
            }
            "move" => {
                let Some(i) = w.live_page(false) else { continue };
                let (key, book) = (w.pages[i].id.clone(), w.books[w.rng.below(w.books.len())].clone());
                w.timed("change.move", "tree.move", json!({ "tree": "resources", "key": key, "target": book, "position": "inside" })).await;
                done += 1;
            }
            "new" => {
                let book = w.books[w.rng.below(w.books.len())].clone();
                let chars = page_length(&mut w.rng);
                w.new_page("change.new", Some(book), chars).await;
                done += 1;
            }
            _ => {
                let Some(i) = w.live_page(true) else { continue };
                let id = w.pages[i].id.clone();
                if w.timed("change.delete", "resource.delete", json!({ "id": id })).await.is_none() {
                    continue;
                }
                done += 1;
                match kind {
                    "deleteRestore" => {
                        w.timed("change.undelete", "resource.undelete", json!({ "id": id })).await;
                        done += 1;
                    }
                    "purge" => {
                        w.timed("change.purge", "resource.purge", json!({ "id": id })).await;
                        w.pages[i].live = false;
                        done += 1;
                    }
                    _ => w.pages[i].live = false,
                }
            }
        }
        *by_kind.entry(kind).or_default() += 1;
        if done % 1000 == 0 {
            w.drain_events().await;
        }
        if done % (changes / 8).max(1) == 0 {
            eprintln!("baseline: {done}/{changes} changes, {:.0} s", t_changes.elapsed().as_secs_f64());
        }
    }
    let changes_ms = ms(t_changes.elapsed());

    /* ---- runs ---- */
    let t_runs = Instant::now();
    let runs = amount(RUNS, scale, 20);
    for n in 0..runs {
        let job = jobs[w.rng.below(jobs.len())].clone();
        let t = Instant::now();
        let params = json!({ "action": "run", "resourceId": job, "target": format!("resource:{job}"), "tabId": "t1", "input": {}, "params": {} });
        let id = w.c.ok("run.start", params).await.as_str().expect("run id").to_string();
        loop {
            if w.c.ok("run.get", json!({ "id": id })).await["status"] != "running" {
                break;
            }
            assert!(t.elapsed() < Duration::from_secs(30), "run {id} did not finish");
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
        w.times.add("run.startToEnd", t.elapsed());
        if n % 500 == 0 {
            w.drain_events().await;
        }
    }
    let runs_ms = ms(t_runs.elapsed());
    let generation = w.times.json();
    eprintln!("baseline: generated in {:.0} s", started.elapsed().as_secs_f64());

    /* ---- sizes, with the kernel closed ---- */
    let failed = w.failed.clone();
    drop(w);
    kernel.shutdown();
    drop(kernel);
    json!({
        "scale": scale,
        "seed": format!("{SEED:#x}"),
        "profile": if cfg!(debug_assertions) { "debug" } else { "release" },
        "amounts": { "changes": done, "changesPlanned": changes, "changesByKind": by_kind, "runs": runs },
        "generation": {
            "buildMs": build_ms.round(), "changesMs": changes_ms.round(), "runsMs": runs_ms.round(),
            "totalMs": (build_ms + changes_ms + runs_ms).round(), "calls": generation,
        },
        "database": database_figures(&ws),
        "refused": failed,
        "generationWallSeconds": started.elapsed().as_secs_f64().round(),
    })
}

/// A timed call that must succeed.
async fn timed(c: &Client, times: &mut Times, what: &'static str, method: &str, params: Value) -> Value {
    let t = Instant::now();
    let r = c.ok(method, params).await;
    times.add(what, t.elapsed());
    r
}

fn ids(db: &Path, sql: &str) -> Vec<String> {
    let conn = reader(db);
    let mut q = conn.prepare(sql).unwrap();
    let rows = q.query_map([], |r| r.get::<_, String>(0)).unwrap();
    rows.flatten().collect()
}

/// One small edit of a page's text, saved; only the save is timed.
async fn edit_and_save(c: &Client, times: &mut Times, what: &'static str, rng: &mut Rng, lex: &Lexicon, id: &str) {
    let res = c.ok("resource.get", json!({ "id": id })).await;
    let mut text: Vec<char> = res["body"]["text"].as_str().unwrap_or_default().chars().collect();
    small_edit(rng, lex, &mut text);
    let body: String = text.iter().collect();
    timed(c, times, what, "page.save", json!({ "target": format!("resource:{id}"), "changes": { "body.text": body } })).await;
}

/// Opening, reading, searching and writing in a generated workspace (which it changes a little:
/// some edits, thirty new pages deleted again, five resources purged). Everything it needs it
/// reads from the workspace itself, so it can be repeated on a kept copy.
async fn measure(home: &Path) -> Value {
    let (root, ws) = (home.join("plugins"), home.join("ws"));
    let db = ws.join("workspace.db");
    let open = || Arc::new(Kernel::open(&ws, &root, config_for(&root)).unwrap());
    let (mut rng, lex) = (Rng(SEED ^ 0x5EED), Lexicon::new());

    /* ---- opening: closed → the first answer ---- */
    let mut open_times = Vec::new();
    let mut first_open_ms = 0.0;
    let mut backup_ms = 0.0;
    let mut open_only = Vec::new();
    for n in 0..8 {
        let t = Instant::now();
        let k = open();
        let opened = t.elapsed();
        let c = Client::in_proc(k.clone());
        c.hello().await;
        c.ok("tree.children", json!({ "tree": "resources" })).await;
        let total = ms(t.elapsed());
        if n == 0 {
            // The first opening of a day also copies the database into `backups/` (D280); since stage 4 the copy
            // runs after opening (§17.1), so the opening itself is in `toFirstAnswer` and this is the copy.
            first_open_ms = total;
            open_times.push(total);
            open_only.push(ms(opened));
            let b = Instant::now();
            k.wait_startup_backup();
            backup_ms = ms(b.elapsed());
        } else {
            open_times.push(total);
            open_only.push(ms(opened));
        }
        drop(c);
        k.shutdown();
    }
    let backups_bytes = dir_size(&ws.join("backups"));

    /* ---- reads ---- */
    let kernel = open();
    let c = Client::in_proc(kernel.clone());
    c.hello().await;
    let mut times = Times::default();
    let live_pages = "FROM resources WHERE kind = 'test.base:page' AND deleted_at IS NULL";
    // In the order they were made: the first book is the big one.
    let books = ids(&db, "SELECT id FROM resources WHERE kind = 'test.base:book' AND deleted_at IS NULL ORDER BY rowid");
    let pages = ids(&db, &format!("SELECT id {live_pages} ORDER BY rowid"));
    let long_id = ids(&db, &format!("SELECT id {live_pages} ORDER BY LENGTH(body) DESC, rowid LIMIT 1")).remove(0);
    let histories = longest_histories(&db, 5);
    let (big_book, most_edited) = (books[0].clone(), histories[0].0.clone());
    let long_chars = c.ok("resource.get", json!({ "id": long_id })).await["body"]["text"].as_str().map(|t| t.chars().count());
    let mut shape = json!({ "longestPageChars": long_chars, "mostEditedRevisions": histories[0].1, "mostEditedSnapshotBytes": histories[0].2 });
    let searches: [(&'static str, Value); 7] = [
        ("search.common", json!({ "text": COMMON_WORD })),
        ("search.commonRanked", json!({ "text": COMMON_WORD, "rank": "relevance" })),
        ("search.medium", json!({ "text": MEDIUM_WORD })),
        ("search.rare", json!({ "text": RARE_WORD })),
        ("search.twoChars", json!({ "text": TWO_CHARS })),
        ("search.twoLetters", json!({ "text": TWO_LETTERS })),
        ("search.twoWords", json!({ "text": format!("{MEDIUM_WORD} {MEDIUM_LATIN}") })),
    ];
    for round in 0..=REPEAT {
        let top = timed(&c, &mut times, "read.treeTop", "tree.children", json!({ "tree": "resources" })).await;
        let book = timed(&c, &mut times, "read.treeBigBook", "tree.children", json!({ "tree": "resources", "parent": big_book })).await;
        timed(&c, &mut times, "read.pageLong", "page.resolve", json!({ "target": format!("resource:{long_id}") })).await;
        let hist = timed(&c, &mut times, "read.history", "resource.history", json!({ "id": most_edited })).await;
        for (what, params) in &searches {
            let hits = timed(&c, &mut times, what, "search.query", params.clone()).await;
            shape[format!("{what}.hits")] = json!(hits.as_array().map(Vec::len));
        }
        if round == 0 {
            // The first round warms up (the plugin's runtime starts on the first page): not counted.
            times = Times::default();
            shape["treeTopNodes"] = json!(top["nodes"].as_array().map(Vec::len));
            shape["treeTopHasMore"] = json!(!top["next"].is_null());
            shape["treeBigBookNodes"] = json!(book["nodes"].as_array().map(Vec::len));
            shape["treeBigBookHasMore"] = json!(!book["next"].is_null());
            shape["historyEntries"] = json!(hist.as_array().map(Vec::len));
            shape["historyAnswerBytes"] = json!(hist.to_string().len());
        }
    }

    /* ---- writes ---- */
    // An everyday save: a small edit of any page (most are short).
    for _ in 0..200 {
        let id = pages[rng.below(pages.len())].clone();
        edit_and_save(&c, &mut times, "write.editAnyPage", &mut rng, &lex, &id).await;
    }
    let mut fresh = Vec::new();
    for n in 0..REPEAT {
        edit_and_save(&c, &mut times, "write.editLong", &mut rng, &lex, &long_id).await;
        let book = &books[1 + n % (books.len() - 1)];
        timed(&c, &mut times, "write.moveLong", "tree.move", json!({ "tree": "resources", "key": long_id, "target": book, "position": "inside" })).await;
        let book = &books[rng.below(books.len())];
        let body: String = prose(&mut rng, &lex, 500).iter().collect();
        let changes = json!({ "name": format!("新页 {n}"), "body.text": body });
        let made = timed(&c, &mut times, "write.new", "page.save", json!({ "target": format!("new:test.base:page?parent={book}"), "changes": changes })).await;
        let id = made["page"]["resourceId"].as_str().expect("resource id").to_string();
        let book = &books[rng.below(books.len())];
        timed(&c, &mut times, "write.moveShort", "tree.move", json!({ "tree": "resources", "key": id, "target": book, "position": "inside" })).await;
        fresh.push(id);
    }
    for id in fresh {
        timed(&c, &mut times, "write.delete", "resource.delete", json!({ "id": id })).await;
    }
    // Permanent deletion of the resources with the longest histories.
    let mut purges = Vec::new();
    for (id, revisions, bytes) in &histories {
        c.ok("resource.delete", json!({ "id": id })).await;
        let t = Instant::now();
        c.ok("resource.purge", json!({ "id": id })).await;
        times.add("write.purgeLongHistory", t.elapsed());
        purges.push(json!({ "revisions": revisions, "snapshotBytes": bytes, "ms": round3(ms(t.elapsed())) }));
    }
    drop(c);
    kernel.shutdown();
    json!({
        "backupsBytesAfterFirstReopen": backups_bytes,
        "open": { "firstOfDayWithSnapshotMs": round3(first_open_ms), "backgroundSnapshotMs": round3(backup_ms), "toFirstAnswer": summary(&open_times), "kernelOpenOnly": summary(&open_only) },
        "shape": shape,
        "measured": times.json(),
        "purges": purges,
    })
}

/// Generates (unless `ONEDESK_BASELINE_DIR` already holds this scale's workspace), measures, prints.
///
/// Without `ONEDESK_BASELINE_DIR` everything is in a temporary folder and gone afterwards. With
/// it, the generated workspace is kept in `<dir>/scale-<scale>/` and measured on a copy, so the
/// measurement can be repeated (when the machine is quiet) without generating again.
async fn baseline(scale: f64) {
    let started = Instant::now();
    let tmp = tempfile::tempdir().unwrap();
    let kept = std::env::var_os("ONEDESK_BASELINE_DIR").map(|d| PathBuf::from(d).join(format!("scale-{scale}")));
    let home = kept.clone().unwrap_or_else(|| tmp.path().join("made"));
    let record = home.join("generation.json");
    if !record.exists() {
        let made = generate(&home, scale).await;
        std::fs::write(&record, serde_json::to_vec_pretty(&made).unwrap()).unwrap();
    }
    let mut result: Value = serde_json::from_slice(&std::fs::read(&record).unwrap()).unwrap();
    let work = match kept {
        Some(_) => {
            let work = tmp.path().join("work");
            copy_dir(&home, &work);
            work
        }
        None => home,
    };
    eprintln!("baseline: scale {scale}, measuring in {}", work.display());
    let speed = measure(&work).await;
    for (k, v) in speed.as_object().unwrap() {
        result[k] = v.clone();
    }
    result["wallSeconds"] = json!(started.elapsed().as_secs_f64().round());
    println!("{}", serde_json::to_string_pretty(&result).unwrap());
    println!("BASELINE_JSON {result}");
}

/// A tenth of a year (to see how the figures grow with the amount of data).
#[tokio::test(flavor = "multi_thread")]
#[ignore = "measurement, not a check: run with --ignored --nocapture --release"]
async fn baseline_tenth_of_a_year() {
    baseline(0.1).await;
}

/// A third of a year.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "measurement, not a check: run with --ignored --nocapture --release"]
async fn baseline_third_of_a_year() {
    baseline(0.3).await;
}

/// One person's year of daily use: the baseline itself.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "measurement, not a check: run with --ignored --nocapture --release"]
async fn baseline_one_year() {
    baseline(1.0).await;
}

/// Three years.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "measurement, not a check: run with --ignored --nocapture --release"]
async fn baseline_three_years() {
    baseline(3.0).await;
}
