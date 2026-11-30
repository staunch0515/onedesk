//! Stage 4 §12, §21.1 (the small tests): one rule each, two or three copies, the order of exchange set by hand.

mod common;
#[path = "common/devices.rs"]
mod devices;

use devices::{assert_pair, assert_same, devices, make, settle_all, Device};
use serde_json::{json, Value};

async fn rename(d: &Device, id: &str, name: &str) {
    d.c.ok("page.save", json!({ "target": format!("resource:{id}"), "changes": { "name": name } })).await;
}

async fn set(d: &Device, id: &str, changes: Value) {
    d.c.ok("page.save", json!({ "target": format!("resource:{id}"), "changes": changes })).await;
}

async fn mv(d: &Device, id: &str, into: Option<&str>) {
    d.c.ok("tree.move", json!({ "tree": "resources", "key": id, "target": into, "position": "inside" })).await;
}

fn row(d: &Device, id: &str) -> Option<(String, Option<String>, Option<i64>)> {
    d.db().query_row("SELECT name, parent_id, deleted_at FROM resources WHERE id = ?1", [id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).ok()
}

/// What `from` has that `to` has not, taken by `to`.
async fn send(from: &Device, to: &Device) -> Value {
    to.take(from.news_for(to)).await
}

#[tokio::test(flavor = "multi_thread")]
async fn what_one_copy_does_the_other_gets() {
    let (ds, _) = devices(2).await;
    let (a, b) = (&ds[0], &ds[1]);
    let book = make(&a.c, "book", "Book", None).await;
    let page = make(&a.c, "page", "Page", Some(&book)).await;
    set(a, &page, json!({ "body.text": "hello", "body.n": 3 })).await;
    send(a, b).await;
    assert_eq!(row(b, &page).unwrap().0, "Page");
    let text: String = b.db().query_row("SELECT json_extract(body, '$.text') FROM resources WHERE id = ?1", [&page], |r| r.get(0)).unwrap();
    assert_eq!(text, "hello");
    assert_same(&ds);
    // And back: b changes it, a gets it.
    rename(b, &page, "Page from b").await;
    send(b, a).await;
    assert_eq!(row(a, &page).unwrap().0, "Page from b");
    assert_same(&ds);
    // Sending again takes nothing new.
    let again = b.take(a.kernel().journal_export(&Default::default()).unwrap()).await;
    assert_eq!(again["taken"], 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn different_registers_both_hold_and_the_same_text_keeps_both_heads() {
    let (ds, _) = devices(2).await;
    let (a, b) = (&ds[0], &ds[1]);
    let page = make(&a.c, "page", "P", None).await;
    send(a, b).await;
    // Different registers: both changes stand.
    set(a, &page, json!({ "body.text": "from a" })).await;
    set(b, &page, json!({ "description": "from b" })).await;
    settle_all(&ds).await;
    for d in &ds {
        let (t, desc): (String, String) =
            d.db().query_row("SELECT json_extract(body, '$.text'), description FROM resources WHERE id = ?1", [&page], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
        assert_eq!((t.as_str(), desc.as_str()), ("from a", "from b"), "{}", d.name);
    }
    assert_same(&ds);
    // The same text register: the newer wins everywhere, and both heads stay (for the proposal, §12.3).
    rename(a, &page, "A's name").await;
    rename(b, &page, "B's name").await;
    settle_all(&ds).await;
    assert_same(&ds);
    let names: Vec<String> = ds.iter().map(|d| row(d, &page).unwrap().0).collect();
    assert_eq!(names[0], names[1]);
    assert_eq!(onedesk_kernel::journal::heads(&a.db(), &page, "name").unwrap().len(), 2);
    // Writing it again on one copy replaces the head shown only; the other stays.
    rename(a, &page, "A again").await;
    settle_all(&ds).await;
    assert_same(&ds);
}

#[tokio::test(flavor = "multi_thread")]
async fn entries_out_of_order_wait_and_duplicates_are_skipped() {
    let (ds, _) = devices(2).await;
    let (a, b) = (&ds[0], &ds[1]);
    let page = make(&a.c, "page", "P", None).await;
    rename(a, &page, "P2").await;
    rename(a, &page, "P3").await;
    let mut news = a.news_for(b);
    news.reverse();
    // Only the last ones first: they wait for the ones before them.
    let late: Vec<Value> = news.iter().take(2).cloned().collect();
    let r = b.take(late.clone()).await;
    assert_eq!((r["taken"].as_i64(), r["waiting"].as_i64()), (Some(0), Some(2)));
    assert_eq!(b.waiting(), 2);
    // The rest, twice over, in reverse.
    let mut all = news.clone();
    all.extend(news);
    let r = b.take(all).await;
    assert_eq!(b.waiting(), 0, "{r}");
    assert_eq!(row(b, &page).unwrap().0, "P3");
    assert_same(&ds);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_broken_chain_is_refused_and_a_newer_format_or_a_clock_far_ahead_waits() {
    let (ds, _) = devices(2).await;
    let (a, b) = (&ds[0], &ds[1]);
    let page = make(&a.c, "page", "P", None).await;
    send(a, b).await;
    rename(a, &page, "P2").await;
    let news = a.news_for(b);
    // Content changed on the way: refused.
    let mut forged = news.clone();
    for e in forged.iter_mut() {
        if e["op"] == "set" {
            e["fields"]["name"]["v"] = json!("forged");
        }
    }
    let r = b.take(forged).await;
    assert!(r["refused"].as_i64().unwrap() >= 1, "{r}");
    assert_eq!(row(b, &page).unwrap().0, "P");
    // A newer format waits (and is not lost).
    let mut newer = news.clone();
    for e in newer.iter_mut() {
        e["f"] = json!(2);
    }
    let r = b.take(newer).await;
    assert!(r["waiting"].as_i64().unwrap() >= 1, "{r}");
    assert!(r["notices"].as_array().unwrap().iter().any(|n| n["code"] == "newerFormat"), "{r}");
    b.db().execute("DELETE FROM journal_waiting", []).unwrap();
    // The real ones are taken.
    send(a, b).await;
    assert_eq!(row(b, &page).unwrap().0, "P2");
    assert_same(&ds);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_move_and_an_edit_both_hold_and_two_moves_take_the_newer() {
    let (ds, _) = devices(2).await;
    let (a, b) = (&ds[0], &ds[1]);
    let x = make(&a.c, "page", "X", None).await;
    let f1 = make(&a.c, "page", "F1", None).await;
    let f2 = make(&a.c, "page", "F2", None).await;
    send(a, b).await;
    mv(a, &x, Some(&f1)).await;
    rename(b, &x, "X renamed").await;
    settle_all(&ds).await;
    assert_eq!(row(b, &x).unwrap(), ("X renamed".to_string(), Some(f1.clone()), None));
    assert_same(&ds);
    mv(a, &x, Some(&f2)).await;
    mv(b, &x, None).await;
    settle_all(&ds).await;
    assert_eq!(row(a, &x).unwrap().1, row(b, &x).unwrap().1);
    assert_same(&ds);
}

#[tokio::test(flavor = "multi_thread")]
async fn moves_that_make_a_loop_put_one_page_at_the_top_on_every_copy() {
    let (ds, _) = devices(2).await;
    let (a, b) = (&ds[0], &ds[1]);
    let p = make(&a.c, "page", "P", None).await;
    let q = make(&a.c, "page", "Q", None).await;
    send(a, b).await;
    mv(a, &p, Some(&q)).await;
    mv(b, &q, Some(&p)).await;
    settle_all(&ds).await;
    for d in &ds {
        let (pp, qp) = (row(d, &p).unwrap().1, row(d, &q).unwrap().1);
        assert!(!(pp.as_deref() == Some(q.as_str()) && qp.as_deref() == Some(p.as_str())), "{}: a loop", d.name);
    }
    assert_eq!((row(a, &p).unwrap().1, row(a, &q).unwrap().1), (row(b, &p).unwrap().1, row(b, &q).unwrap().1));
    assert_same(&ds);
}

#[tokio::test(flavor = "multi_thread")]
async fn moving_a_page_into_a_book_on_one_copy_arrives_through_out_and_in() {
    let (ds, _) = devices(2).await;
    let (a, b) = (&ds[0], &ds[1]);
    let book = make(&a.c, "book", "Book", None).await;
    let page = make(&a.c, "page", "Loose", None).await;
    let child = make(&a.c, "page", "Child", Some(&page)).await;
    send(a, b).await;
    mv(a, &page, Some(&book)).await;
    // Only the book's entries first: the page comes with what is below it.
    let news: Vec<Value> = a.news_for(b).into_iter().filter(|e| e["unit"] == book.as_str()).collect();
    b.take(news).await;
    assert_eq!(row(b, &page).unwrap().1, Some(book.clone()));
    let unit: String = b.db().query_row("SELECT unit FROM resources WHERE id = ?1", [&child], |r| r.get(0)).unwrap();
    assert_eq!(unit, book);
    settle_all(&ds).await;
    assert_same(&ds);
}

#[tokio::test(flavor = "multi_thread")]
async fn trash_and_permanent_deletion() {
    let (ds, _) = devices(2).await;
    let (a, b) = (&ds[0], &ds[1]);
    let g = make(&a.c, "page", "G", None).await;
    let inner = make(&a.c, "page", "Inner", Some(&g)).await;
    send(a, b).await;
    // One copy deletes, the other edits inside: both hold (the edit is in the trash with it).
    a.c.ok("resource.delete", json!({ "id": g })).await;
    rename(b, &inner, "Inner edited").await;
    settle_all(&ds).await;
    for d in &ds {
        let (name, _, deleted) = row(d, &inner).unwrap();
        assert_eq!(name, "Inner edited");
        assert!(deleted.is_some(), "{}", d.name);
    }
    assert_same(&ds);
    // Restored on b.
    b.c.ok("resource.undelete", json!({ "id": g })).await;
    settle_all(&ds).await;
    assert!(row(a, &g).unwrap().2.is_none() && row(a, &inner).unwrap().2.is_none());
    assert_same(&ds);
    // Permanently deleted on a while b makes a new page inside: the new page goes to the top on both, the rest is gone.
    a.c.ok("resource.delete", json!({ "id": g })).await;
    a.c.ok("resource.purge", json!({ "id": g })).await;
    let late = make(&b.c, "page", "Made inside meanwhile", Some(&g)).await;
    settle_all(&ds).await;
    for d in &ds {
        assert!(row(d, &g).is_none() && row(d, &inner).is_none(), "{}", d.name);
        let (_, parent, _) = row(d, &late).unwrap();
        assert_eq!(parent, None, "{}", d.name);
    }
    // Writes about it arriving later are dropped; nothing of its text stays in a's journal.
    let left: i64 = a.db().query_row("SELECT count(*) FROM journal WHERE rid = ?1 AND op <> 'purge' AND data <> ?2", rusqlite::params![inner, onedesk_formats::journal::PURGED.as_bytes()], |r| r.get(0)).unwrap();
    assert_eq!(left, 0);
    assert_same(&ds);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_fourth_copy_given_everything_in_any_order_ends_the_same() {
    // Three that work, five fresh ones of the same workspace that only receive at the end.
    let (all, _) = devices(8).await;
    let (ds, fresh) = all.split_at(3);
    let book = make(&ds[0].c, "book", "B", None).await;
    let p = make(&ds[1].c, "page", "P", None).await;
    settle_all(ds).await;
    rename(&ds[0], &p, "zero").await;
    rename(&ds[1], &p, "one").await;
    mv(&ds[2], &p, Some(&book)).await;
    settle_all(ds).await;
    assert_same(ds);
    let everything = ds[0].kernel().journal_export(&Default::default()).unwrap();
    for (seed, f) in fresh.iter().enumerate() {
        let mut v = everything.clone();
        // A fixed shuffle per seed.
        let mut s = (seed as u64).wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        for i in (1..v.len()).rev() {
            s = s.wrapping_mul(6364136223846793005).wrapping_add(1);
            v.swap(i, (s >> 33) as usize % (i + 1));
        }
        f.take(v).await;
        assert_eq!(f.waiting(), 0, "seed {seed}");
        assert_pair(&ds[0], f);
    }
}
