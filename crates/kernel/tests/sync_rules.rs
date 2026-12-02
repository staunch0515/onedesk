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

/// Stage 5 §25.12: an entry that waited and is here meanwhile (a snapshot holding it was loaded) waits no more.
#[tokio::test(flavor = "multi_thread")]
async fn a_waiting_entry_that_came_meanwhile_waits_no_more() {
    let (ds, _) = devices(2).await;
    let (a, b) = (&ds[0], &ds[1]);
    let page = make(&a.c, "page", "P", None).await;
    send(a, b).await;
    rename(a, &page, "P2").await;
    rename(a, &page, "P3").await;
    let last = a.news_for(b).last().cloned().unwrap();
    b.take(vec![last.clone()]).await;
    assert_eq!(b.waiting(), 1);
    // As loading a snapshot does: the chain is here up to that entry.
    b.db()
        .execute(
            "UPDATE journal_seen SET upto = ?1 WHERE unit = ?2 AND writer = ?3",
            rusqlite::params![last["n"].as_i64().unwrap(), last["unit"].as_str().unwrap(), last["w"].as_str().unwrap()],
        )
        .unwrap();
    let r = b.take(vec![]).await;
    assert_eq!(b.waiting(), 0, "{r}");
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
    // Stage 5 §8.1: a value swapped for its hash (left out) is no forgery either, but a value with another's hash is.
    let mut lied = news.clone();
    for e in lied.iter_mut() {
        if e["op"] == "set" {
            let h = onedesk_formats::journal::value_hash(&e["fields"]["name"]["v"]);
            e["fields"]["name"] = json!({ "v": "forged", "h": h, "r": e["fields"]["name"]["r"].clone() });
        }
    }
    let r = b.take(lied).await;
    assert!(r["refused"].as_i64().unwrap() >= 1, "{r}");
    // A newer format waits (and is not lost).
    let mut newer = news.clone();
    for e in newer.iter_mut() {
        e["f"] = json!(onedesk_formats::journal::FORMAT + 1);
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

fn conflicts(d: &Device) -> Vec<String> {
    onedesk_kernel::conflicts::all(&d.db()).unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn the_same_text_changed_on_two_copies_is_a_proposal_on_both_and_accepting_it_closes_it_everywhere() {
    let (ds, _) = devices(2).await;
    let (a, b) = (&ds[0], &ds[1]);
    let page = make(&a.c, "page", "P", None).await;
    send(a, b).await;
    rename(a, &page, "From a").await;
    rename(b, &page, "From b").await;
    settle_all(&ds).await;
    let (pa, pb) = (conflicts(a), conflicts(b));
    assert_eq!(pa.len(), 1, "one losing head, one proposal");
    assert_eq!(pa, pb, "the same id on both copies");
    let shown = row(a, &page).unwrap().0;
    let view = a.c.ok("proposal.get", json!({ "id": pa[0] })).await;
    // It shows as any proposal does: the field, the value shown, the other copy's value.
    assert_eq!((view["proposer"].as_str(), view["items"][0]["fields"][0]["path"].as_str()), (Some("sync"), Some("name")), "{view}");
    let theirs = view["items"][0]["fields"][0]["proposed"].clone();
    assert_ne!(theirs, json!(shown), "{view}");
    // Accepted on b: the other value is the name everywhere, the proposal is gone everywhere.
    b.c.ok("proposal.review", json!({ "id": pa[0], "items": [{ "index": 0, "decision": "accept" }] })).await;
    settle_all(&ds).await;
    for d in &ds {
        assert_eq!(json!(row(d, &page).unwrap().0), theirs, "{}", d.name);
        assert!(conflicts(d).is_empty(), "{}", d.name);
        assert_eq!(onedesk_kernel::journal::heads(&d.db(), &page, "name").unwrap().len(), 1);
    }
    assert_same(&ds);
}

#[tokio::test(flavor = "multi_thread")]
async fn discarding_keeps_the_value_shown_and_numbers_or_equal_values_make_no_proposal() {
    let (ds, _) = devices(2).await;
    let (a, b) = (&ds[0], &ds[1]);
    let page = make(&a.c, "page", "P", None).await;
    send(a, b).await;
    set(a, &page, json!({ "description": "one", "body.n": 1 })).await;
    set(b, &page, json!({ "description": "two", "body.n": 2 })).await;
    settle_all(&ds).await;
    let p = conflicts(a);
    assert_eq!(p.len(), 1, "the number makes none: {p:?}");
    let shown: String = a.db().query_row("SELECT description FROM resources WHERE id = ?1", [&page], |r| r.get(0)).unwrap();
    a.c.ok("proposal.review", json!({ "id": p[0], "items": [{ "index": 0, "decision": "reject" }] })).await;
    settle_all(&ds).await;
    for d in &ds {
        let now: String = d.db().query_row("SELECT description FROM resources WHERE id = ?1", [&page], |r| r.get(0)).unwrap();
        assert_eq!(now, shown);
        assert!(conflicts(d).is_empty());
    }
    // The same value on both: no proposal.
    rename(a, &page, "Same").await;
    rename(b, &page, "Same").await;
    settle_all(&ds).await;
    assert!(conflicts(a).is_empty() && conflicts(b).is_empty());
    assert_same(&ds);
}

async fn event(d: &Device, id: &str, name: &str) -> String {
    let r = d.c.ok("page.event", json!({ "target": format!("resource:{id}"), "event": name, "context": { "params": {} } })).await;
    r["message"]["en-US"].as_str().unwrap_or_default().to_string()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_change_the_stamping_copy_had_not_seen_does_not_change_the_stamped_page() {
    let (ds, _) = devices(2).await;
    let (a, b) = (&ds[0], &ds[1]);
    let page = make(&a.c, "page", "Signed text", None).await;
    send(a, b).await;
    // b changes it; a stamps it without having seen that.
    rename(b, &page, "Changed on b").await;
    assert_eq!(event(a, &page, "sign").await, "ok");
    settle_all(&ds).await;
    for d in &ds {
        assert_eq!(row(d, &page).unwrap().0, "Signed text", "{}: the stamped content stays", d.name);
        let ps = conflicts(d);
        assert_eq!(ps.len(), 1, "{}: b's change waits as a proposal", d.name);
    }
    assert_same(&ds);
    // Taking it needs the stamp off first.
    let p = conflicts(a)[0].clone();
    assert!(a.c.call("proposal.review", json!({ "id": p, "items": [{ "index": 0, "decision": "accept" }] })).await.is_err());
    // Taken off on a: the newest change shows again everywhere, the proposal goes.
    assert_eq!(event(a, &page, "unsign").await, "ok");
    settle_all(&ds).await;
    for d in &ds {
        assert_eq!(row(d, &page).unwrap().0, "Changed on b", "{}", d.name);
        assert!(conflicts(d).is_empty(), "{}", d.name);
    }
    assert_same(&ds);
    // Two copies stamping the same page each keep their stamp.
    assert_eq!(event(a, &page, "sign").await, "ok");
    assert_eq!(event(b, &page, "sign").await, "ok");
    settle_all(&ds).await;
    for d in &ds {
        let n: i64 = d.db().query_row("SELECT count(*) FROM stamps WHERE resource_id = ?1", [&page], |r| r.get(0)).unwrap();
        assert_eq!(n, 2, "{}", d.name);
    }
    assert_same(&ds);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_rule_lifted_on_another_copy_holds_here_until_the_user_agrees() {
    let (ds, _) = devices(2).await;
    let (a, b) = (&ds[0], &ds[1]);
    let config: String = a.db().query_row("SELECT id FROM resources WHERE kind = 'core:config' AND parent_id IS NULL", [], |r| r.get(0)).unwrap();
    let page = make(&a.c, "page", "P", None).await;
    a.c.ok("params.set", json!({ "node": config, "name": "protection.readonly", "value": "true", "type": "boolean" })).await;
    send(a, b).await;
    assert!(b.c.call("page.save", json!({ "target": format!("resource:{page}"), "changes": { "name": "no" } })).await.is_err(), "read-only on b");
    // a lifts it; on b it still holds until b's user agrees.
    a.c.ok("params.set", json!({ "node": config, "name": "protection.readonly", "value": "false", "type": "boolean" })).await;
    send(a, b).await;
    assert_same(&ds);
    let pending = b.kernel().loosen_pending().unwrap();
    assert_eq!(pending.len(), 1);
    assert!(b.c.call("page.save", json!({ "target": format!("resource:{page}"), "changes": { "name": "still no" } })).await.is_err());
    b.kernel().confirm_loosen(&pending[0].0, &pending[0].1, true).await.unwrap();
    b.c.ok("page.save", json!({ "target": format!("resource:{page}"), "changes": { "name": "now yes" } })).await;
    settle_all(&ds).await;
    assert_same(&ds);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_rename_reaches_the_other_copy_and_this_computers_settings_stay_here() {
    let (ds, _) = devices(2).await;
    let (a, b) = (&ds[0], &ds[1]);
    // The main process renames by rewriting workspace.json; the kernel keeps it and passes it on.
    let file = a.kernel().db_path().parent().unwrap().join("workspace.json");
    let mut info: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    info["name"] = json!("Renamed on a");
    std::fs::write(&file, serde_json::to_vec(&info).unwrap()).unwrap();
    assert_eq!(a.c.ok("workspace.info", json!({})).await["name"], "Renamed on a");
    // The name is kept by the writer thread, which the next command waits behind.
    let _ = make(&a.c, "page", "after the rename", None).await;
    send(a, b).await;
    let theirs: Value = serde_json::from_slice(&std::fs::read(b.kernel().db_path().parent().unwrap().join("workspace.json")).unwrap()).unwrap();
    assert_eq!(theirs["name"], "Renamed on a");
    assert_eq!(b.c.ok("workspace.info", json!({})).await["name"], "Renamed on a");
    // The configuration's language is this computer's: no entry, and the digests still agree.
    let config: String = a.db().query_row("SELECT id FROM resources WHERE kind = 'core:config' AND parent_id IS NULL", [], |r| r.get(0)).unwrap();
    let before = a.kernel().journal_export(&Default::default()).unwrap().len();
    a.c.ok("params.set", json!({ "node": config, "name": "ui.language", "value": "ja-JP", "type": "text" })).await;
    assert_eq!(a.kernel().journal_export(&Default::default()).unwrap().len(), before);
    settle_all(&ds).await;
    assert_same(&ds);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_number_that_lost_is_in_the_history_and_can_be_put_back() {
    let (ds, _) = devices(2).await;
    let (a, b) = (&ds[0], &ds[1]);
    let page = make(&a.c, "page", "P", None).await;
    send(a, b).await;
    set(a, &page, json!({ "body.n": 1 })).await;
    set(b, &page, json!({ "body.n": 2 })).await;
    settle_all(&ds).await;
    assert_same(&ds);
    // The newer one shows; on the copy whose value lost, the history lists it, and it can come back.
    let shown: i64 = a.db().query_row("SELECT json_extract(body, '$.n') FROM resources WHERE id = ?1", [&page], |r| r.get(0)).unwrap();
    let loser = if shown == 2 { a } else { b };
    let lost = if shown == 2 { "1" } else { "2" };
    let h = loser.c.ok("resource.history", json!({ "id": page })).await;
    let e = h.as_array().unwrap().iter().find(|e| e["op"] == "overridden").unwrap_or_else(|| panic!("no overridden entry: {h}")).clone();
    assert_eq!((e["field"].as_str(), e["before"].as_str(), e["after"].as_str()), (Some("body.n"), Some(shown.to_string().as_str()), Some(lost)));
    loser.c.ok("resource.restore", json!({ "id": page, "entryId": e["id"] })).await;
    settle_all(&ds).await;
    for d in &ds {
        let n: String = d.db().query_row("SELECT json_extract(body, '$.n') FROM resources WHERE id = ?1", [&page], |r| r.get(0)).map(|v: i64| v.to_string()).unwrap();
        assert_eq!(n, lost, "{}", d.name);
    }
    assert_same(&ds);
    // Deleting it for good takes these along (D283).
    a.c.ok("resource.delete", json!({ "id": page })).await;
    a.c.ok("resource.purge", json!({ "id": page })).await;
    settle_all(&ds).await;
    for d in &ds {
        let n: i64 = d.db().query_row("SELECT count(*) FROM overridden WHERE resource_id = ?1", [&page], |r| r.get(0)).unwrap();
        assert_eq!(n, 0, "{}", d.name);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn the_lifted_rules_are_listed_and_answered_through_the_protocol() {
    let (ds, _) = devices(2).await;
    let (a, b) = (&ds[0], &ds[1]);
    let config: String = a.db().query_row("SELECT id FROM resources WHERE kind = 'core:config' AND parent_id IS NULL", [], |r| r.get(0)).unwrap();
    a.c.ok("params.set", json!({ "node": config, "name": "protection.no_export", "value": "true", "type": "boolean" })).await;
    send(a, b).await;
    a.c.ok("params.set", json!({ "node": config, "name": "protection.no_export", "value": "false", "type": "boolean" })).await;
    send(a, b).await;
    let list = b.c.ok("sync.loosenPending", json!({})).await;
    assert_eq!(list, json!([{ "resourceId": config, "name": "core:config.default", "field": "params.protection.no_export" }]));
    // Keeping the rule writes it back, so a gets it too.
    b.c.ok("sync.confirmLoosen", json!({ "resourceId": config, "field": "params.protection.no_export", "accept": false })).await;
    assert_eq!(b.c.ok("sync.loosenPending", json!({})).await, json!([]));
    settle_all(&ds).await;
    assert_same(&ds);
    let v: String = a.db().query_row("SELECT json_extract(body, '$.params.\"protection.no_export\".value') FROM resources WHERE id = ?1", [&config], |r| r.get(0)).unwrap();
    assert_eq!(v, "true");
}

#[tokio::test(flavor = "multi_thread")]
async fn pages_made_on_two_copies_both_stay_even_with_the_same_name() {
    let (ds, _) = devices(2).await;
    let (a, b) = (&ds[0], &ds[1]);
    let book = make(&a.c, "book", "B", None).await;
    send(a, b).await;
    let x = make(&a.c, "page", "Same", Some(&book)).await;
    let y = make(&b.c, "page", "Same", Some(&book)).await;
    settle_all(&ds).await;
    for d in &ds {
        assert_eq!(row(d, &x).unwrap().0, "Same", "{}", d.name);
        assert_eq!(row(d, &y).unwrap().0, "Same", "{}", d.name);
        assert_eq!(row(d, &x).unwrap().1.as_deref(), Some(book.as_str()));
    }
    assert_same(&ds);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_page_of_a_plugin_this_copy_lacks_is_kept_and_read_only_until_it_is_installed() {
    let (mut ds, plugins) = devices(2).await;
    // b runs without the shelf plugin: the same folder opened again with a plugins folder that lacks it.
    let b = ds.pop().unwrap();
    let devices::Device { env, c, name } = b;
    drop(c);
    let common::Env { tmp, kernel } = env;
    drop(kernel);
    let without = tempfile::tempdir().unwrap();
    common::copy_dir(&plugins, without.path());
    std::fs::remove_dir_all(without.path().join("test.shelf")).unwrap();
    let env = common::open_with(tmp, without.path(), common::config_for(without.path()));
    let c = common::Client::in_proc(env.kernel.clone());
    c.hello().await;
    let b = Device { env, c, name };
    let a = &ds[0];
    let page = make(&a.c, "page", "Shelf page", None).await;
    set(a, &page, json!({ "body.text": "kept" })).await;
    let report = send(a, &b).await;
    assert!(report["notices"].as_array().unwrap().iter().any(|n| n["code"] == "needPlugin" && n["params"]["kind"] == "test.shelf:page"), "{report}");
    // The data came as it was; here it cannot be changed.
    let text: String = b.db().query_row("SELECT json_extract(body, '$.text') FROM resources WHERE id = ?1", [&page], |r| r.get(0)).unwrap();
    assert_eq!(text, "kept");
    assert!(b.c.call("page.save", json!({ "target": format!("resource:{page}"), "changes": { "name": "changed here" } })).await.is_err());
    assert_eq!(row(&b, &page).unwrap().0, "Shelf page");
    std::mem::forget(without);
}

#[tokio::test(flavor = "multi_thread")]
async fn after_the_journals_are_cleaned_the_chains_go_on_and_the_copies_stay_alike() {
    // Stage 5 §10.1: entries every copy has seen leave the journal; what is kept (the end of each chain, the side
    // records) is enough to go on.
    let (ds, _) = devices(2).await;
    let (a, b) = (&ds[0], &ds[1]);
    let book = make(&a.c, "book", "Book", None).await;
    let page = make(&a.c, "page", "Page", Some(&book)).await;
    a.c.ok("resource.setFavorite", json!({ "id": page, "favorite": true })).await;
    send(a, b).await;
    send(b, a).await;
    assert_same(&ds);
    let far = 4_000_000_000_000i64;
    assert!(a.kernel().clean_journal(far).await.unwrap() > 0);
    assert!(b.kernel().clean_journal(far).await.unwrap() > 0);
    assert_same(&ds);
    // Both go on writing; what each sends is taken by the other (the chain checks against the noted end).
    rename(a, &page, "From a").await;
    set(b, &page, json!({ "body.n": 7 })).await;
    let r = send(a, b).await;
    assert!(r["taken"].as_u64() > Some(0) && r["refused"] == 0 && r["waiting"] == 0, "{r}");
    let r = send(b, a).await;
    assert!(r["taken"].as_u64() > Some(0) && r["refused"] == 0 && r["waiting"] == 0, "{r}");
    assert_eq!(row(b, &page).unwrap().0, "From a");
    assert_same(&ds);
}

#[tokio::test(flavor = "multi_thread")]
async fn values_left_out_of_a_chain_still_end_up_like_the_writer() {
    // Stage 5 §8.3: three edits of the same text on one copy go out with only the last value; the other copy ends
    // up the same (and a change it made meanwhile is still a head beside it).
    let (ds, _) = devices(2).await;
    let (a, b) = (&ds[0], &ds[1]);
    let page = make(&a.c, "page", "P", None).await;
    send(a, b).await;
    for t in ["one", "two", "three"] {
        set(a, &page, json!({ "body.text": t })).await;
    }
    set(b, &page, json!({ "body.text": "from b" })).await;
    let mut news: Vec<serde_json::Map<String, Value>> = a.news_for(b).into_iter().map(|v| v.as_object().unwrap().clone()).collect();
    assert_eq!(onedesk_formats::journal::thin(&mut news), 2);
    let r = b.take(news.into_iter().map(Value::Object).collect()).await;
    assert_eq!(r["refused"], 0, "{r}");
    send(b, a).await;
    assert_same(&ds);
    let text: String = b.db().query_row("SELECT json_extract(body, '$.text') FROM resources WHERE id = ?1", [&page], |r| r.get(0)).unwrap();
    assert!(text == "three" || text == "from b", "{text}");
    let heads: i64 = b.db().query_row("SELECT count(*) FROM field_heads WHERE resource_id = ?1 AND field = 'body.text'", [&page], |r| r.get(0)).unwrap();
    assert_eq!(heads, 2, "the two copies' last texts both stand");
}
