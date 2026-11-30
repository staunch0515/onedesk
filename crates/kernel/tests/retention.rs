//! Stage 4 §18 (补-27): how big a workspace is, tidying the history only when asked, the audit of the years before
//! last moved to yearly files, and what the trash says about its age. Temporary folders only.

mod common;

use common::{fixtures, open, Client, Env};
use onedesk_kernel::retention::{days_from_civil, year_of};
use rusqlite::Connection;
use serde_json::{json, Value};

const DAY: i64 = 86_400_000;

async fn setup() -> (Env, Client) {
    let env = open(&fixtures());
    let c = Client::in_proc(env.kernel.clone());
    c.hello().await;
    (env, c)
}

fn db(env: &Env) -> Connection {
    Connection::open(env.kernel.db_path()).unwrap()
}

async fn item(c: &Client, name: &str) -> String {
    let r = c.ok("page.save", json!({ "target": "new:test.alpha:item", "changes": { "name": name, "body.text": "" } })).await;
    r["page"]["resourceId"].as_str().unwrap().to_string()
}

async fn save(c: &Client, id: &str, text: &str) {
    c.ok("page.save", json!({ "target": format!("resource:{id}"), "changes": { "body.text": text } })).await;
}

fn revs(env: &Env, id: &str) -> Vec<i64> {
    db(env).prepare("SELECT rev FROM revisions WHERE resource_id = ?1 ORDER BY rev").unwrap().query_map([id], |r| r.get(0)).unwrap().map(Result::unwrap).collect()
}

/// Moves revision `rev` of `id` to `at` (as if it was made then).
fn backdate(env: &Env, id: &str, rev: i64, at: i64) {
    db(env).execute("UPDATE revisions SET at = ?3 WHERE resource_id = ?1 AND rev = ?2", rusqlite::params![id, rev, at]).unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn tidying_keeps_one_a_day_after_90_days_one_a_week_after_a_year_and_what_must_stay() {
    let (env, c) = setup().await;
    let id = item(&c, "Notes").await;
    for i in 0..9 {
        save(&c, &id, &format!("text {i} {}", "x".repeat(1000))).await;
    }
    // Revisions 1..=10: 1–3 on one day 200 days ago, 4–6 in one week 400 days ago (two days of it), 7–9 recent, 10 now.
    let now = onedesk_kernel::util::now_ms();
    let base = now.div_euclid(DAY) * DAY;
    for (rev, at) in [(1, base - 200 * DAY + 1000), (2, base - 200 * DAY + 2000), (3, base - 200 * DAY + 3000)] {
        backdate(&env, &id, rev, at);
    }
    // A Monday more than a year ago, and that Wednesday.
    let monday = {
        let d = (base - 400 * DAY).div_euclid(DAY);
        (d - (d + 3).rem_euclid(7)) * DAY
    };
    for (rev, at) in [(4, monday + 1000), (5, monday + 2 * DAY), (6, monday + 2 * DAY + 1000)] {
        backdate(&env, &id, rev, at);
    }
    for rev in 1..=6 {
        // Ordered by revision, as they were made.
        let at: i64 = db(&env).query_row("SELECT at FROM revisions WHERE resource_id = ?1 AND rev = ?2", rusqlite::params![id, rev], |r| r.get(0)).unwrap();
        assert!(at < now - 90 * DAY);
    }
    // Counting first changes nothing.
    let plan = c.ok("history.tidy", json!({ "offsetMinutes": 0 })).await;
    assert_eq!(plan["revisions"], 4, "{plan}");
    assert!(plan["bytes"].as_f64().unwrap() > 4000.0);
    assert_eq!(revs(&env, &id).len(), 10);
    let done = c.ok("history.tidy", json!({ "offsetMinutes": 0, "apply": true })).await;
    assert_eq!(done, plan);
    // Day bucket: 3 stays (the last of that day); week bucket: 6 stays (the last of that week).
    assert_eq!(revs(&env, &id), vec![3, 6, 7, 8, 9, 10]);
    // Audited; the history still reads and a second run finds nothing.
    let audit: i64 = db(&env).query_row("SELECT count(*) FROM audit WHERE op = 'history.tidy'", [], |r| r.get(0)).unwrap();
    assert_eq!(audit, 1);
    assert!(!c.ok("resource.history", json!({ "id": id })).await.as_array().unwrap().is_empty());
    assert_eq!(c.ok("history.tidy", json!({ "apply": true })).await["revisions"], 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_stamped_revision_and_one_whose_body_is_lent_to_a_remaining_one_stay() {
    let (env, c) = setup().await;
    let id = item(&c, "Kept").await;
    save(&c, &id, "one").await; // rev 2
    c.ok("page.save", json!({ "target": format!("resource:{id}"), "changes": { "name": "Kept 2" } })).await; // rev 3 borrows rev 2's body
    save(&c, &id, "two").await; // rev 4
    save(&c, &id, "three").await; // rev 5
    db(&env).execute("INSERT INTO stamp_log (resource_id, action, label, signer, reason, rev, at, actor) VALUES (?1, 'stamp', 'ok', '', NULL, 4, 0, 'user')", [&id]).unwrap();
    let day = onedesk_kernel::util::now_ms() - 100 * DAY;
    for rev in 1..=4 {
        backdate(&env, &id, rev, day + rev * 1000);
    }
    let body_at: Option<i64> = db(&env).query_row("SELECT body_at FROM revisions WHERE resource_id = ?1 AND rev = 3", [&id], |r| r.get(0)).unwrap();
    assert_eq!(body_at, Some(2));
    // 4 is the day's last and stamped; 1, 2 and 3 go (2 lent its body only to 3, which goes too).
    c.ok("history.tidy", json!({ "resource": id, "apply": true })).await;
    assert_eq!(revs(&env, &id), vec![4, 5]);
    // Lent to one that stays: kept.
    save(&c, &id, "four").await; // rev 6
    c.ok("page.save", json!({ "target": format!("resource:{id}"), "changes": { "name": "Kept 3" } })).await; // rev 7 borrows 6
    c.ok("page.save", json!({ "target": format!("resource:{id}"), "changes": { "name": "Kept 4" } })).await; // rev 8 borrows 6
    for rev in 6..=7 {
        backdate(&env, &id, rev, day + DAY + rev * 1000);
    }
    c.ok("history.tidy", json!({ "resource": id, "apply": true })).await;
    assert_eq!(revs(&env, &id), vec![4, 5, 6, 7, 8]);
    // Only this resource was looked at.
    let other = item(&c, "Other").await;
    save(&c, &other, "a").await;
    backdate(&env, &other, 1, day);
    assert_eq!(c.ok("history.tidy", json!({ "resource": id })).await["revisions"], 0);
    assert_eq!(c.ok("history.tidy", json!({})).await["revisions"], 0, "the other's first is the only one of its day");
    assert!(c.call("history.tidy", json!({ "resource": "nope" })).await.is_err());
}

#[tokio::test(flavor = "multi_thread")]
async fn usage_counts_the_parts_and_names_the_heavy_histories() {
    let (env, c) = setup().await;
    let id = item(&c, "Heavy").await;
    for i in 0..205 {
        save(&c, &id, &format!("v{i}")).await;
    }
    let u = c.ok("workspace.usage", json!({})).await;
    for k in ["database", "history", "journal", "audit"] {
        assert!(u[k].as_f64().unwrap() > 0.0, "{k}: {u}");
    }
    assert_eq!(u["archives"], 0);
    assert_eq!(u["heavy"].as_array().unwrap().len(), 1, "{u}");
    assert_eq!((u["heavy"][0]["id"].as_str(), u["heavy"][0]["name"].as_str(), u["heavy"][0]["entries"].as_i64()), (Some(id.as_str()), Some("Heavy"), Some(206)));
    drop(env);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_audit_of_the_years_before_last_goes_to_yearly_files_and_nothing_is_lost() {
    let (env, c) = setup().await;
    let now = days_from_civil(2026, 11, 30) * DAY;
    let conn = db(&env);
    let insert = |at: i64, op: &str| {
        conn.execute("INSERT INTO audit (at, actor, op, object, summary, result) VALUES (?1, 'user', ?2, 'o', '{\"k\":1}', 'ok')", rusqlite::params![at, op]).unwrap();
    };
    let jan = |y: i64| days_from_civil(y, 1, 1) * DAY;
    insert(jan(2023) + 5, "old.a");
    insert(jan(2024) - 1, "old.b"); // the last moment of 2023
    insert(jan(2024) + 7, "old.c");
    insert(jan(2025) + 9, "last.year"); // stays: last year
    let before: i64 = conn.query_row("SELECT count(*) FROM audit", [], |r| r.get(0)).unwrap();
    // Without the archive's mark, deleting is still refused.
    assert!(conn.execute("DELETE FROM audit WHERE op = 'old.a'", []).is_err());
    assert_eq!(env.kernel.archive_audit(now).await.unwrap(), 3);
    let dir = env.kernel.db_path().parent().unwrap().join("archive");
    let y2023 = std::fs::read_to_string(dir.join("audit-2023.jsonl")).unwrap();
    let lines: Vec<Value> = y2023.lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    assert_eq!(lines.iter().map(|l| l["op"].as_str().unwrap()).collect::<Vec<_>>(), vec!["old.a", "old.b"]);
    assert_eq!(lines[0]["summary"], json!({ "k": 1 }));
    let sum = std::fs::read_to_string(dir.join("audit-2023.jsonl.sha256")).unwrap();
    use sha2::Digest;
    let digest: String = sha2::Sha256::digest(y2023.as_bytes()).iter().map(|b| format!("{b:02x}")).collect();
    assert_eq!(sum, format!("{digest}  audit-2023.jsonl\n"));
    assert!(dir.join("audit-2024.jsonl").exists());
    // In the database: last year's, this year's and the archive's own record; the mark is gone.
    let ops: Vec<String> = conn.prepare("SELECT op FROM audit WHERE op LIKE 'old.%' OR op = 'last.year' ORDER BY seq").unwrap().query_map([], |r| r.get(0)).unwrap().map(Result::unwrap).collect();
    assert_eq!(ops, vec!["last.year"]);
    let after: i64 = conn.query_row("SELECT count(*) FROM audit", [], |r| r.get(0)).unwrap();
    assert_eq!(after, before - 3 + 1);
    let mark: i64 = conn.query_row("SELECT count(*) FROM meta WHERE key = 'audit.archiving'", [], |r| r.get(0)).unwrap();
    assert_eq!(mark, 0);
    assert!(conn.execute("DELETE FROM audit", []).is_err());
    // Again: nothing left to move. A year whose file is there gets a second file, never overwritten.
    assert_eq!(env.kernel.archive_audit(now).await.unwrap(), 0);
    insert(jan(2023) + 99, "late");
    assert_eq!(env.kernel.archive_audit(now).await.unwrap(), 1);
    assert!(std::fs::read_to_string(dir.join("audit-2023-2.jsonl")).unwrap().contains("\"late\""));
    assert_eq!(std::fs::read_to_string(dir.join("audit-2023.jsonl")).unwrap(), y2023);
    // The usage counts the files; the folder can be shown.
    assert_eq!(c.ok("workspace.usage", json!({})).await["archives"], 3);
    c.ok("audit.revealArchive", json!({})).await;
    assert_eq!(year_of(now), 2026);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_trash_says_when_each_went() {
    let (_env, c) = setup().await;
    let id = item(&c, "Gone").await;
    let t0 = onedesk_kernel::util::now_ms();
    c.ok("resource.delete", json!({ "id": id })).await;
    let list = c.ok("resource.listDeleted", json!({})).await;
    let at = list[0]["deletedAt"].as_i64().unwrap();
    assert!(at >= t0 - 1000 && at <= onedesk_kernel::util::now_ms());
    let live = item(&c, "Here").await;
    assert!(c.ok("resource.get", json!({ "id": live })).await.get("deletedAt").is_none());
}
