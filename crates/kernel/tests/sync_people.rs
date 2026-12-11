//! Stage 7 §6.9, §7.8, attachment A §10 (共-18 to 共-27): several people sharing a book through its own box. Each
//! person has a workspace of their own; the book's custodian keeps its members table; every entry that comes in is
//! judged by it; somebody removed is cut off, what they wrote after that is taken back into a proposal, and the book
//! key turns over. Temporary folders and in-memory keychains only; the generic test shelf plugin.
#![cfg(feature = "sync")]

mod common;
#[path = "common/devices.rs"]
mod devices;
#[path = "common/people.rs"]
mod people;

use devices::make;
use people::*;
use serde_json::{json, Value};

const PAGE: &str = "test.shelf:page";
const BOOK: &str = "test.shelf:book";

/// Ann keeps a book with a page; Bo edits pages, Cy reads. All three use its box.
async fn shared() -> (Vec<Pc>, std::sync::Arc<Folder>, tempfile::TempDir, String, String) {
    let pcs = people(&["Ann", "Bo", "Cy"]).await;
    let tmp = tempfile::tempdir().unwrap();
    let bx = Folder::new(&tmp.path().join("share"));
    let (a, b, c) = (&pcs[0], &pcs[1], &pcs[2]);
    let book = make(&a.d.c, "book", "Handbook", None).await;
    let page = make(&a.d.c, "page", "Chapter 1", Some(&book)).await;
    a.d.c.ok("page.save", json!({ "target": format!("resource:{page}"), "changes": { "body.text": "first words" } })).await;
    let spec = json!({ "rows": rows(&[
        (&b.root(), json!({ PAGE: ["create", "edit", "move", "propose"] })),
        (&c.root(), json!({ "*": ["propose"] })),
    ]), "remark": "first" });
    let v = a.k().share_members_set(&book, spec).await.unwrap();
    assert_eq!(v["v"], 1, "{v}");
    a.k().share_attach(&*bx, &book, "the shared folder", None, &a.root()).await.unwrap();
    round(a, &bx, &book).await;
    for pc in [b, c] {
        pc.k().share_attach(&*bx, &book, "the shared folder", None, &a.root()).await.unwrap();
    }
    settle(&[a, b, c], &bx, &book).await;
    (pcs, bx, tmp, book, page)
}

/// D856: Bo, removed, makes a page inside Ann's page P after his cutoff; Cy takes it before she hears of the cutoff and
/// makes a page under it (then moves that out); Dee deletes P for good, Bo's page with it. Ann's copy built again from
/// her journal with Bo's page arriving after Dee's deletion and Cy's page, and before them, comes out the same: Cy's page
/// does not count either way.
#[tokio::test(flavor = "multi_thread")]
async fn a_page_never_made_and_then_purged_is_judged_alike_whichever_came_first() {
    let pcs = people(&["Ann", "Bo", "Cy", "Dee"]).await;
    let (a, b, c, d) = (&pcs[0], &pcs[1], &pcs[2], &pcs[3]);
    introduce(&pcs).await;
    let tmp = tempfile::tempdir().unwrap();
    let bx = Folder::new(&tmp.path().join("share"));
    let book = make(&a.d.c, "book", "Handbook", None).await;
    let editor = json!({ PAGE: ["create", "edit", "move", "delete"] });
    let all = json!({ "rows": rows(&[(&b.root(), editor.clone()), (&c.root(), editor.clone()), (&d.root(), editor.clone())]) });
    a.k().share_members_set(&book, all).await.unwrap();
    a.k().share_attach(&*bx, &book, "the shared folder", None, &a.root()).await.unwrap();
    round(a, &bx, &book).await;
    for pc in [b, c, d] {
        pc.k().share_attach(&*bx, &book, "the shared folder", None, &a.root()).await.unwrap();
    }
    let p = make(&a.d.c, "page", "P", Some(&book)).await;
    settle(&[a, b, c, d], &bx, &book).await;
    // Ann takes Bo off (not sent yet); Bo, not knowing, makes a page; Cy and Dee take it.
    let rest = json!({ "rows": rows(&[(&c.root(), editor.clone()), (&d.root(), editor.clone())]) });
    a.k().share_members_set(&book, rest).await.unwrap();
    let x = make(&b.d.c, "page", "Bo's late page", Some(&p)).await;
    round(b, &bx, &book).await;
    round(c, &bx, &book).await;
    let y = make(&c.d.c, "page", "Cy's page under it", Some(&x)).await;
    c.d.c.ok("tree.move", json!({ "tree": "resources", "key": y, "target": book, "position": "inside" })).await;
    round(c, &bx, &book).await;
    round(d, &bx, &book).await;
    d.d.c.ok("resource.delete", json!({ "id": p })).await;
    d.d.c.ok("resource.purge", json!({ "id": p })).await;
    settle(&[a, b, c, d], &bx, &book).await;
    let verdict = |pc: &Pc| -> Option<String> {
        pc.db().query_row("SELECT refused FROM journal WHERE unit = ?1 AND rid = ?2 AND op = 'create'", [&book, &y], |r| r.get(0)).unwrap()
    };
    for pc in [a, c, d] {
        assert_eq!(verdict(pc).as_deref(), Some("notMade"), "person {}: Cy's page under Bo's does not count", pc.person);
    }
    assert_same(&[a, c, d], &book);
    let want = digest(a, &book);
    // Ann's journal again: Dee's deletion, then Cy's page, then Bo's (purge before create); and Bo's first.
    let chains: Vec<(String, i64)> = a.db().prepare("SELECT writer, seq FROM journal WHERE unit = ?1 ORDER BY writer, seq").unwrap().query_map([&book], |r| Ok((r.get(0)?, r.get(1)?))).unwrap().map(Result::unwrap).collect();
    let writer_of = |id: &str| -> String { a.db().query_row("SELECT writer FROM journal WHERE rid = ?1 AND op = 'create'", [id], |r| r.get(0)).unwrap() };
    let (bo, cy) = (writer_of(&x), writer_of(&y));
    let of = |w: &str| -> Vec<(String, i64)> { chains.iter().filter(|(x, _)| x == w).cloned().collect() };
    let others: Vec<(String, i64)> = chains.iter().filter(|(w, _)| *w != bo && *w != cy).cloned().collect();
    for (what, batches) in [("purge, then Cy's, then Bo's", vec![others.clone(), of(&cy), of(&bo)]), ("Bo's first", vec![of(&bo), of(&cy), others.clone()])] {
        let got = a.k().share_replay(&book, batches).await.unwrap();
        assert_eq!(got, want, "{what}");
        assert_eq!(verdict(a).as_deref(), Some("notMade"), "{what}");
    }
}

/// D853: two moves on two copies close a loop of pages inside the shared book. Every copy puts the page moved last at
/// the book's root, whichever of the two moves it came to first, and the pages stay in the book.
#[tokio::test(flavor = "multi_thread")]
async fn a_loop_made_on_two_copies_stays_in_the_book() {
    let (pcs, bx, _tmp, book, page) = shared().await;
    let (a, b, c) = (&pcs[0], &pcs[1], &pcs[2]);
    let p = make(&b.d.c, "page", "P", Some(&book)).await;
    let q = make(&b.d.c, "page", "Q", Some(&page)).await;
    settle(&[a, b, c], &bx, &book).await;
    // Ann puts Chapter 1 under P; then Bo puts P under Q (below Chapter 1): a loop of three.
    a.d.c.ok("tree.move", json!({ "tree": "resources", "key": page, "target": p, "position": "inside" })).await;
    b.d.c.ok("tree.move", json!({ "tree": "resources", "key": p, "target": q, "position": "inside" })).await;
    settle(&[a, b, c], &bx, &book).await;
    for pc in [a, b, c] {
        for id in [&page, &p, &q] {
            let unit: String = pc.db().query_row("SELECT unit FROM resources WHERE id = ?1", [id], |r| r.get(0)).unwrap();
            assert_eq!(&unit, &book, "person {}: {id} left the book", pc.person);
        }
        let parent: Option<String> = pc.db().query_row("SELECT parent_id FROM resources WHERE id = ?1", [&p], |r| r.get(0)).unwrap();
        assert_eq!(parent.as_deref(), Some(book.as_str()), "person {}: P, moved last, at the book's root", pc.person);
    }
    assert_same(&[a, b, c], &book);
}

#[tokio::test(flavor = "multi_thread")]
async fn members_join_and_an_editor_edits_while_a_reader_cannot() {
    let (pcs, bx, _tmp, book, page) = shared().await;
    let (a, b, c) = (&pcs[0], &pcs[1], &pcs[2]);
    for pc in [b, c] {
        assert_eq!(text(pc, &page).as_deref(), Some("first words"), "person {} has the page", pc.person);
        assert_eq!(pc.k().share_members_get(&book).unwrap()["v"], 1);
    }
    assert_same(&[a, b, c], &book);
    // Bo edits; everyone has it.
    b.d.c.ok("page.save", json!({ "target": format!("resource:{page}"), "changes": { "body.text": "Bo's words" } })).await;
    settle(&[a, b, c], &bx, &book).await;
    assert_eq!(text(a, &page).as_deref(), Some("Bo's words"));
    assert_eq!(text(c, &page).as_deref(), Some("Bo's words"));
    // Cy may not: the write is refused here, nothing is written.
    let e = c.d.c.call("page.save", json!({ "target": format!("resource:{page}"), "changes": { "body.text": "Cy's words" } })).await.unwrap_err();
    assert_eq!(e.params.get("reason").map(String::as_str), Some("noRight"), "{e:?}");
    assert_eq!(text(c, &page).as_deref(), Some("Bo's words"));
    assert_same(&[a, b, c], &book);
    // Nothing in the box says what is in the book.
    for (name, bytes) in bx.bytes() {
        for secret in ["Bo's words", "first words", "Handbook"] {
            assert!(!bytes.windows(secret.len()).any(|w| w == secret.as_bytes()), "{secret} in {name}");
        }
    }
    let _ = BOOK;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_members_page_changed_elsewhere_than_the_keeper_does_not_take_effect() {
    let (pcs, _bx, _tmp, book, _page) = shared().await;
    // Bo is no keeper: writing a version is refused.
    let e = pcs[1].k().share_members_set(&book, json!({ "rows": [] })).await.unwrap_err();
    assert_eq!(e.params.get("reason").map(String::as_str), Some("notKeeper"), "{e:?}");
}

/// §7.8 first item: Cy (a reader) runs a changed program that skips the check here and puts an edit of the text in
/// the box. Nobody else takes it; it is kept as refused, and Ann is told.
#[tokio::test(flavor = "multi_thread")]
async fn an_edit_from_a_reader_with_a_changed_program_is_taken_by_nobody() {
    let (pcs, bx, _tmp, book, page) = shared().await;
    let (a, b, c) = (&pcs[0], &pcs[1], &pcs[2]);
    // The changed program: its members table says Cy may edit (the version's hash left as it was).
    let mine = json!([{ "who": { "person": c.root() }, "kinds": { "*": ["edit"] } }]).to_string();
    c.db().execute("UPDATE unit_members SET data = json_set(data, '$.rows', json(?1)) WHERE unit = ?2", [&mine, &book]).unwrap();
    c.d.c.ok("page.save", json!({ "target": format!("resource:{page}"), "changes": { "body.text": "Cy's words" } })).await;
    let r = round(c, &bx, &book).await;
    assert_eq!(r["sent"], 1, "{r}");
    let r = round(a, &bx, &book).await;
    assert_eq!(r["refused"], 1, "{r}");
    assert!(r["notices"].as_array().unwrap().iter().any(|n| n["code"] == "memberRefused"), "{r}");
    settle(&[a, b], &bx, &book).await;
    for pc in [a, b] {
        assert_eq!(text(pc, &page).as_deref(), Some("first words"), "person {}", pc.person);
        assert_eq!(refused(pc, &book).get("noRight"), Some(&1), "person {}", pc.person);
    }
    assert_same(&[a, b], &book);
}

/// §7.8 second and third items (D744): Bo edits three times offline while Ann removes him. Back online, the three
/// edits count nowhere: everybody, Bo too, has them as a proposal, and the values are back. What Bo wrote before and
/// Ann had seen stays. The new key never reaches Bo.
#[tokio::test(flavor = "multi_thread")]
async fn somebody_removed_while_offline_finds_what_they_wrote_after_as_a_proposal() {
    let (pcs, bx, _tmp, book, page) = shared().await;
    let (a, b, c) = (&pcs[0], &pcs[1], &pcs[2]);
    // Seen by Ann before: it stays.
    b.d.c.ok("page.save", json!({ "target": format!("resource:{page}"), "changes": { "body.text": "seen" } })).await;
    settle(&[a, b, c], &bx, &book).await;
    // Offline, three edits.
    for w in ["one", "two", "three"] {
        b.d.c.ok("page.save", json!({ "target": format!("resource:{page}"), "changes": { "body.text": w } })).await;
    }
    let plan = a.k().share_members_plan(&book, json!({ "rows": rows(&[(&c.root(), json!({ "*": ["propose"] }))]) })).unwrap();
    assert_eq!(plan["rotate"], true, "{plan}");
    let v = a.k().share_members_set(&book, json!({ "rows": rows(&[(&c.root(), json!({ "*": ["propose"] }))]) })).await.unwrap();
    assert_eq!(v["v"], 2, "{v}");
    settle(&[a, c], &bx, &book).await;
    // Bo comes back.
    settle(&[a, b, c], &bx, &book).await;
    for pc in [a, b, c] {
        assert_eq!(text(pc, &page).as_deref(), Some("seen"), "person {}", pc.person);
        let n: i64 = pc.db().query_row("SELECT count(*) FROM resources WHERE unit = ?1 AND json_extract(body, '$.source') = 'retracted'", [&book], |r| r.get(0)).unwrap_or(-1);
        assert_eq!(n, 1, "person {} has the proposal", pc.person);
    }
    assert_same(&[a, c], &book);
    // Ann's newest key epoch never reached Bo.
    let epochs = |pc: &Pc| -> Vec<i64> { pc.db().prepare("SELECT epoch FROM unit_keys WHERE unit = ?1").unwrap().query_map([&book], |r| r.get(0)).unwrap().map(Result::unwrap).collect() };
    let newest = *epochs(a).iter().max().unwrap();
    assert!(epochs(c).contains(&newest));
    assert!(!epochs(b).contains(&newest), "{:?}", epochs(b));
}

/// §8.9 (attachment B, D729–D733): Ann's device keeps the master copy. Bo's save is handed in — his copy shows it over
/// the master copy's value, nothing is written there — and the host posts it as Bo; everybody gets it as the host's
/// entry. Cy may not edit: what she hands in comes back returned, with the reason.
#[tokio::test(flavor = "multi_thread")]
async fn in_a_master_copy_a_save_is_handed_in_and_posted_by_the_host() {
    let (pcs, bx, _tmp, book, page) = shared().await;
    let (a, b, c) = (&pcs[0], &pcs[1], &pcs[2]);
    let host = a.device();
    let spec = json!({ "rows": rows(&[
        (&b.root(), json!({ PAGE: ["create", "edit", "move", "propose", "submit"] })),
        (&c.root(), json!({ "*": ["propose", "submit"] })),
    ]), "writer": host });
    let v = a.k().share_members_set(&book, spec).await.unwrap();
    assert_eq!(v["v"], 2, "{v}");
    settle(&[a, b, c], &bx, &book).await;
    // Bo saves: handed in, not written; his page shows it.
    let saved = b.d.c.ok("page.save", json!({ "target": format!("resource:{page}"), "changes": { "body.text": "Bo's words" } })).await;
    assert_eq!(text(b, &page).as_deref(), Some("first words"), "the master copy is not changed by a member");
    assert_eq!(saved["page"]["found"], true, "{saved}");
    let (status, op): (String, String) = b.db().query_row("SELECT status, op FROM submits WHERE unit = ?1", [&book], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
    assert_eq!(status, "draft");
    assert!(op.contains("Bo's words"), "{op}");
    let r = round(b, &bx, &book).await;
    assert!(r["sent"].as_u64().unwrap() >= 1, "{r}");
    let r = round(a, &bx, &book).await;
    assert!(r["notices"].as_array().unwrap().iter().any(|n| n["code"] == "posted"), "{r}");
    settle(&[a, b, c], &bx, &book).await;
    for pc in [a, b, c] {
        assert_eq!(text(pc, &page).as_deref(), Some("Bo's words"), "person {}", pc.person);
    }
    assert_same(&[a, b, c], &book);
    let status: String = b.db().query_row("SELECT status FROM submits WHERE unit = ?1", [&book], |r| r.get(0)).unwrap();
    assert_eq!(status, "posted");
    // The host wrote it, for Bo.
    let (data, packed): (Vec<u8>, bool) = a.db().query_row("SELECT data, packed FROM journal WHERE unit = ?1 AND op = 'set' ORDER BY rowid DESC LIMIT 1", [&book], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
    let e: serde_json::Value = serde_json::from_str(&onedesk_formats::journal::unpack(&data, packed).unwrap()).unwrap();
    assert!(onedesk_formats::identity::same(e["by"]["person"].as_str().unwrap_or_default(), &b.root()), "{e}");
    // Cy may only propose: what she hands in is returned.
    c.d.c.ok("page.save", json!({ "target": format!("resource:{page}"), "changes": { "body.text": "Cy's words" } })).await;
    settle(&[a, b, c], &bx, &book).await;
    let (status, back): (String, String) = c.db().query_row("SELECT status, back FROM submits WHERE unit = ?1", [&book], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
    assert_eq!(status, "returned", "{back}");
    assert!(back.contains("noRight"), "{back}");
    assert_eq!(text(a, &page).as_deref(), Some("Bo's words"));
    // 7-0 (D850): what was handed in and what came back are originals, on both sides, each kept once.
    let whats = |pc: &Pc| -> Vec<(String, i64)> { pc.db().prepare("SELECT what, count(*) FROM originals WHERE what IN ('submit', 'back') GROUP BY what ORDER BY what").unwrap().query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap().map(Result::unwrap).collect() };
    for pc in [a, b, c] {
        let got = whats(pc);
        assert!(got.iter().any(|(w, n)| w == "submit" && *n >= 1) && got.iter().any(|(w, n)| w == "back" && *n >= 1), "person {}: {got:?}", pc.person);
    }
    let digests: i64 = a.db().query_row("SELECT count(*) - count(DISTINCT digest) FROM originals", [], |r| r.get(0)).unwrap();
    assert_eq!(digests, 0);
}

/// Attachment B §4.2–§4.4 (D742, D755): an act clicked by a member of a master copy is handed in; the host clicks it
/// as that member (`ctx.actor`). The plugin refuses an audit by the one who made the page: returned, with its words.
/// Somebody else's audit is posted.
#[tokio::test(flavor = "multi_thread")]
async fn an_act_handed_in_is_done_by_the_host_as_the_member_and_the_plugin_may_refuse_it() {
    let (pcs, bx, _tmp, book, page) = shared().await;
    let (a, b, c) = (&pcs[0], &pcs[1], &pcs[2]);
    // Bo made the page.
    a.d.c.ok("page.save", json!({ "target": format!("resource:{page}"), "changes": { "body.maker": b.root() } })).await;
    let spec = json!({ "rows": rows(&[
        (&b.root(), json!({ PAGE: ["edit", "submit", "act:audit"] })),
        (&c.root(), json!({ PAGE: ["submit", "act:audit"] })),
    ]), "writer": a.device() });
    a.k().share_members_set(&book, spec).await.unwrap();
    settle(&[a, b, c], &bx, &book).await;
    // Bo audits his own: handed in, returned by the plugin's rule.
    b.d.c.ok("page.event", json!({ "target": format!("resource:{page}"), "event": "audit" })).await;
    settle(&[a, b, c], &bx, &book).await;
    let (status, back): (String, String) = b.db().query_row("SELECT status, back FROM submits WHERE unit = ?1", [&book], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
    assert_eq!(status, "returned", "{back}");
    assert!(back.contains("selfAudit") && back.contains("somebody else"), "{back}");
    // Cy audits: posted, as Cy.
    c.d.c.ok("page.event", json!({ "target": format!("resource:{page}"), "event": "audit" })).await;
    settle(&[a, b, c], &bx, &book).await;
    for pc in [a, b, c] {
        let who: String = pc.db().query_row("SELECT json_extract(body, '$.audited') FROM resources WHERE id = ?1", [&page], |r| r.get(0)).unwrap_or_default();
        assert!(onedesk_formats::identity::same(&who, &c.root()), "person {}: {who}", pc.person);
    }
    assert_same(&[a, b, c], &book);
}

/* ------------------------------------------------------------------ §14.1 the random test */

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: usize) -> usize {
        if n == 0 { 0 } else { (self.next() % n as u64) as usize }
    }
    fn chance(&mut self, percent: u64) -> bool {
        self.next() % 100 < percent
    }
}

/// The live and the deleted resources of the book on a computer (the book itself left out).
fn in_book(pc: &Pc, book: &str, deleted: bool) -> Vec<String> {
    let q = format!("SELECT id FROM resources WHERE unit = ?1 AND id <> ?1 AND kind LIKE 'test.shelf:%' AND deleted_at IS {} NULL", if deleted { "NOT" } else { "" });
    pc.db().prepare(&q).unwrap().query_map([book], |r| r.get(0)).unwrap().map(Result::unwrap).collect()
}

/// One change at random, as a member does it from the page (refusals are fine: the check here is part of the test).
async fn member_change(pc: &Pc, book: &str, rng: &mut Rng, n: usize) {
    let live = in_book(pc, book, false);
    let gone = in_book(pc, book, true);
    let pick = |rng: &mut Rng, v: &[String]| v.get(rng.below(v.len())).cloned();
    let roll = rng.below(100);
    let c = &pc.d.c;
    let _ = if roll < 25 || live.is_empty() {
        let parent = pick(rng, &live).filter(|_| rng.chance(50)).unwrap_or_else(|| book.to_string());
        c.call("page.save", json!({ "target": format!("new:{PAGE}?parent={parent}"), "changes": { "name": format!("page {n}") } })).await.map(|_| ())
    } else if roll < 60 {
        let id = pick(rng, &live).unwrap();
        c.call("page.save", json!({ "target": format!("resource:{id}"), "changes": { "body.text": format!("text {n} by {}", pc.person) } })).await.map(|_| ())
    } else if roll < 72 {
        let id = pick(rng, &live).unwrap();
        let to = pick(rng, &live).unwrap_or_else(|| book.to_string());
        c.call("tree.move", json!({ "tree": "resources", "key": id, "target": to, "position": "inside" })).await.map(|_| ())
    } else if roll < 84 {
        let id = pick(rng, &live).unwrap();
        c.call("resource.delete", json!({ "id": id })).await.map(|_| ())
    } else if roll < 94 {
        let Some(id) = pick(rng, &gone) else { return };
        c.call("resource.undelete", json!({ "id": id })).await.map(|_| ())
    } else {
        let Some(id) = pick(rng, &gone) else { return };
        c.call("resource.purge", json!({ "id": id })).await.map(|_| ())
    };
}

/// The changed program (§14.1 "坏电脑"): before each write its members table says it may do anything.
fn tamper(pc: &Pc, book: &str) {
    let all = json!([{ "who": { "person": pc.root() }, "kinds": { "*": ["create", "edit", "move", "delete"] } }]).to_string();
    pc.db().execute("UPDATE unit_members SET data = json_set(data, '$.rows', json(?1)) WHERE unit = ?2", [&all, book]).unwrap();
}

/// Stage 7 §14.1: Ann keeps the book (two computers, the keeper is the first); Bo edits pages (two computers); Cy only
/// proposes; Dee joins part way and is removed part way (often while offline); Eve's program is changed: it writes what
/// she may not, turns its clock back and writes in Ann's name. After her removal Dee's program turns its clock back too.
/// Random changes, members tables, rounds, computers offline. At the end: the honest copies are the same, whatever the
/// order they took things in; nothing of Eve's counts anywhere; what Dee wrote after her removal is a proposal
/// everywhere, every entry of it; Dee never gets the key after; nothing waits for ever.
async fn people_at_random(seed: u64, steps: usize) {
    let mut pcs = people(&["Ann", "Bo", "Cy", "Dee", "Eve"]).await;
    let a2 = second(&pcs[0]).await;
    let b2 = second(&pcs[1]).await;
    pcs.push(a2);
    pcs.push(b2);
    introduce(&pcs).await;
    let (a, b, c, d, e, a2, b2) = (&pcs[0], &pcs[1], &pcs[2], &pcs[3], &pcs[4], &pcs[5], &pcs[6]);
    const DEE: usize = 3;
    const EVE: usize = 4;
    let tmp = tempfile::tempdir().unwrap();
    let bx = Folder::new(&tmp.path().join("share"));
    let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
    let book = make(&a.d.c, "book", "Handbook", None).await;
    make(&a.d.c, "page", "Chapter 1", Some(&book)).await;
    let bo_full = json!({ PAGE: ["create", "edit", "move", "delete", "propose"] });
    let bo_narrow = json!({ PAGE: ["edit", "propose"] });
    let dee = json!({ PAGE: ["create", "edit", "move", "delete"] });
    let base = |bo: &Value| vec![(b.root(), bo.clone()), (c.root(), json!({ "*": ["propose"] })), (e.root(), json!({ "*": ["propose"] }))];
    let spec = |list: &[(String, Value)]| json!({ "rows": rows(&list.iter().map(|(p, k)| (p.as_str(), k.clone())).collect::<Vec<_>>()) });
    a.k().share_members_set(&book, spec(&base(&bo_full))).await.unwrap();
    a.k().share_attach(&*bx, &book, "the shared folder", None, &a.root()).await.unwrap();
    round(a, &bx, &book).await;
    for pc in [b, c, e, a2, b2] {
        pc.k().share_attach(&*bx, &book, "the shared folder", None, &a.root()).await.unwrap();
    }
    settle(&[a, b, c, e, a2, b2], &bx, &book).await;
    let (join_at, remove_at) = (steps / 4 + rng.below(steps / 8 + 1), steps / 2 + rng.below(steps / 8 + 1));
    let mut offline = [false; 7];
    let mut bo = bo_full.clone();
    let mut dee_in = false;
    for i in 0..steps {
        if i == join_at {
            let mut list = base(&bo);
            list.push((d.root(), dee.clone()));
            a.k().share_members_set(&book, spec(&list)).await.unwrap();
            note(a, &book);
            round(a, &bx, &book).await;
            d.k().share_attach(&*bx, &book, "the shared folder", None, &a.root()).await.unwrap();
            note(d, &book);
            dee_in = true;
        }
        if i == remove_at {
            // Removed; half the time while she is offline and writing.
            offline[DEE] = rng.chance(50);
            a.k().share_members_set(&book, spec(&base(&bo))).await.unwrap();
            note(a, &book);
        }
        let who = rng.below(7);
        if who == DEE && !dee_in {
            continue;
        }
        let pc = &pcs[who];
        match rng.below(100) {
            0..=54 => {
                if who == EVE {
                    tamper(pc, &book);
                }
                member_change(pc, &book, &mut rng, i).await;
                // The changed programs: a clock turned back, a name not one's own.
                if who == EVE && rng.chance(30) {
                    forge(pc, &book, rng.chance(50).then(|| a.root()).as_deref());
                }
                if who == DEE && i > remove_at && rng.chance(50) {
                    forge(pc, &book, None);
                }
                note(pc, &book);
            }
            55..=84 => {
                if !offline[who] {
                    round(pc, &bx, &book).await;
                }
            }
            85..=92 => {
                if who != DEE || i < remove_at {
                    offline[who] = !offline[who];
                }
            }
            _ => {
                // Ann (the keeper) narrows or widens Bo.
                bo = if bo == bo_full { bo_narrow.clone() } else { bo_full.clone() };
                let mut list = base(&bo);
                if dee_in && i < remove_at {
                    list.push((d.root(), dee.clone()));
                }
                a.k().share_members_set(&book, spec(&list)).await.unwrap();
                note(a, &book);
            }
        }
    }
    // Everybody comes back.
    let all: Vec<&Pc> = pcs.iter().filter(|p| p.person != DEE || dee_in).collect();
    settle(&all, &bx, &book).await;
    let honest = [a, b, c, a2, b2];
    if std::env::var("SHARE_DEBUG").is_ok() {
        eprintln!("seed {seed}: refused on Ann's copy {:?}", refused(a, &book));
    }
    assert_same(&honest, &book);
    for pc in honest {
        // 2. Nothing Eve wrote counts (she may only propose, and only edits): every entry of her writers is refused.
        let signers: Vec<(String, String)> = pc.db().prepare("SELECT writer, person FROM share_signers WHERE unit = ?1").unwrap().query_map([&book], |r| Ok((r.get(0)?, r.get(1)?))).unwrap().map(Result::unwrap).collect();
        for (w, _) in signers.iter().filter(|(_, p)| onedesk_formats::identity::same(p, &e.root())) {
            let taken: i64 = pc.db().query_row("SELECT count(*) FROM journal WHERE writer = ?1 AND unit = ?2 AND refused IS NULL AND op <> 'unit'", [w, &book], |r| r.get(0)).unwrap();
            assert_eq!(taken, 0, "seed {seed}: person {} took {taken} of Eve's entries", pc.person);
        }
        // 3. What Dee wrote past her cutoff is a proposal, every entry of it.
        let cut: Vec<(String, i64)> = pc.db().prepare("SELECT writer, seq FROM journal WHERE unit = ?1 AND refused = 'afterCutoff'").unwrap().query_map([&book], |r| Ok((r.get(0)?, r.get(1)?))).unwrap().map(Result::unwrap).collect();
        let props: Vec<(String, i64, i64)> = pc.db().prepare("SELECT json_extract(body, '$.writer'), json_extract(body, '$.from'), json_extract(body, '$.to') FROM resources WHERE unit = ?1 AND json_extract(body, '$.source') = 'retracted'").unwrap().query_map([&book], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).unwrap().map(Result::unwrap).collect();
        for (w, n) in &cut {
            assert!(props.iter().any(|(pw, f, t)| pw == w && f <= n && n <= t), "seed {seed}: person {}: {w}#{n} past the cutoff is in no proposal ({props:?})", pc.person);
        }
        // 5. Nothing waits for ever; the self-check agrees.
        let waiting: Vec<(String, i64, String)> =
            pc.db().prepare("SELECT writer, seq, reason FROM journal_waiting ORDER BY writer, seq").unwrap().query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).unwrap().map(Result::unwrap).collect();
        assert!(waiting.is_empty(), "seed {seed}: {} entries left waiting on person {}, first {:?}", waiting.len(), pc.person, &waiting[..waiting.len().min(5)]);
    }
    // 4. Dee never has the key turned after her removal.
    if dee_in {
        let epochs = |pc: &Pc| -> Vec<i64> { pc.db().prepare("SELECT epoch FROM unit_keys WHERE unit = ?1").unwrap().query_map([&book], |r| r.get(0)).unwrap().map(Result::unwrap).collect() };
        let newest = *epochs(a).iter().max().unwrap();
        assert!(!epochs(d).contains(&newest), "seed {seed}: Dee has the newest key: {:?}", epochs(d));
    }
    // 6. §22 item 7 (D764): each honest copy built again from its journal in the order every other one received it, and
    // in made-up orders, comes out the same.
    for pc in honest {
        let shuffles = std::env::var("ONEDESK_PEOPLE_SHUFFLES").ok().and_then(|s| s.parse().ok()).unwrap_or(2);
        same_whatever_the_order(pc, &honest, &book, seed, shuffles).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn people_at_random_a_few_seeds() {
    for seed in 1..=3 {
        people_at_random(seed, 200).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "the long run (§14.1): ONEDESK_PEOPLE_SEEDS seeds (10) × ONEDESK_PEOPLE_STEPS steps (1,000)"]
async fn people_at_random_the_long_run() {
    let seeds: u64 = std::env::var("ONEDESK_PEOPLE_SEEDS").ok().and_then(|s| s.parse().ok()).unwrap_or(10);
    let steps: usize = std::env::var("ONEDESK_PEOPLE_STEPS").ok().and_then(|s| s.parse().ok()).unwrap_or(1000);
    let first: u64 = std::env::var("ONEDESK_PEOPLE_FIRST").ok().and_then(|s| s.parse().ok()).unwrap_or(1);
    for seed in first..first + seeds {
        eprintln!("seed {seed}");
        people_at_random(seed, steps).await;
    }
}

/// §22 item 7 (found by the long run, seed 5): Ann deletes a page and then deletes it for good; meanwhile Bo, who saw
/// the deletion, puts the page back and makes a new page under it. Ann takes Bo's new page after her permanent
/// deletion, Bo takes the permanent deletion after his new page: both copies have the new page, in the book, at its top.
#[tokio::test(flavor = "multi_thread")]
async fn a_page_made_under_one_deleted_for_good_meanwhile_stays_in_the_book_whatever_comes_first() {
    let (pcs, bx, _tmp, book, page) = shared().await;
    let (a, b, c) = (&pcs[0], &pcs[1], &pcs[2]);
    let spec = json!({ "rows": rows(&[
        (&b.root(), json!({ PAGE: ["create", "edit", "move", "delete", "propose"] })),
        (&c.root(), json!({ "*": ["propose"] })),
    ]) });
    a.k().share_members_set(&book, spec).await.unwrap();
    a.d.c.ok("resource.delete", json!({ "id": page })).await;
    settle(&[a, b, c], &bx, &book).await;
    // Apart: Ann deletes it for good; Bo puts it back and makes a page under it.
    a.d.c.ok("resource.purge", json!({ "id": page })).await;
    b.d.c.ok("resource.undelete", json!({ "id": page })).await;
    let made = b.d.c.ok("page.save", json!({ "target": format!("new:{PAGE}?parent={page}"), "changes": { "name": "under it" } })).await;
    let q = made["page"]["resourceId"].as_str().unwrap().to_string();
    // Ann's first to Cy, Bo's first to Ann's… each takes the other's after its own.
    round(a, &bx, &book).await;
    round(c, &bx, &book).await;
    round(b, &bx, &book).await;
    settle(&[a, b, c], &bx, &book).await;
    for pc in [a, b, c] {
        let unit: Option<String> = pc.db().query_row("SELECT unit FROM resources WHERE id = ?1", [&q], |r| r.get(0)).ok();
        assert_eq!(unit.as_deref(), Some(book.as_str()), "person {}: the new page is in the book", pc.person);
    }
    assert_same(&[a, b, c], &book);
    same_whatever_the_order(c, &[a, b, c], &book, 7, 4).await;
}

/// For debugging a made-up-order failure of the random tests: the copy they dumped (`ONEDESK_PEOPLE_DUMP`) built again
/// in the order they wrote down. `ONEDESK_REPLAY_DIR`: the `ws-<person>-<seed>` folder; `ONEDESK_REPLAY_JSON`: the
/// `replay-<person>-<seed>.json` file.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "debugging only: ONEDESK_REPLAY_DIR and ONEDESK_REPLAY_JSON"]
async fn replay_from_a_dump() {
    let dir = std::path::PathBuf::from(std::env::var("ONEDESK_REPLAY_DIR").unwrap());
    let order: Value = serde_json::from_slice(&std::fs::read(std::env::var("ONEDESK_REPLAY_JSON").unwrap()).unwrap()).unwrap();
    let (_ds, plugins) = devices::devices(1).await;
    let tmp = tempfile::tempdir().unwrap();
    common::copy_dir(&dir, tmp.path());
    let env = common::open_with(tmp, &plugins, common::config_for(&plugins));
    let unit = order["unit"].as_str().unwrap();
    let before = env.kernel.digests().unwrap().get(unit).cloned();
    let batches: Vec<Vec<(String, i64)>> = serde_json::from_value(order["batches"].clone()).unwrap();
    let got = env.kernel.share_replay(unit, batches).await.unwrap();
    let db = rusqlite::Connection::open(env.kernel.db_path()).unwrap();
    let waiting: Vec<String> = db.prepare("SELECT writer || '#' || seq || ':' || reason FROM journal_waiting").unwrap().query_map([], |r| r.get(0)).unwrap().map(Result::unwrap).collect();
    eprintln!("before {before:?}\nafter {got:?}\nwaiting {waiting:?}");
    assert_eq!(got, before);
}

/// 8-0 §9.6: three people share a book; Cy's second computer logged in with a OneDesk from before 8-0 (no receiving
/// key of the new lock). The keeper waits; once that computer has the new lock the book key changes, given only in it.
#[tokio::test(flavor = "multi_thread")]
async fn the_keeper_moves_a_shared_book_to_the_new_lock_once_every_member_has_it() {
    use onedesk_formats::doc::Doc;
    use onedesk_formats::envelope::{SUITE, XWING};
    use onedesk_formats::identity::{PairRequest, PAIR};
    use onedesk_kernel::person::Store as People;
    let mut pcs = people(&["Ann", "Bo", "Cy"]).await;
    // Cy's old laptop.
    let (mut ds, _) = devices::devices(1).await;
    let d = ds.remove(0);
    let dir = d.env.tmp.path().join("identity");
    let s = d.kernel().secrets_for_test();
    let old = People::new(dir.clone(), s.clone());
    let (req, check) = old.pair_request("123456", "Cy's old laptop").unwrap();
    let mut r: PairRequest = req.body().unwrap();
    r.box_keys.clear();
    let req = Doc::make(&r, PAIR, &old.device_signer().unwrap()).unwrap();
    let cy = People::new(pcs[2].id_dir.clone(), pcs[2].secrets.clone());
    old.join_with_card(&cy.admit(&req, &check).unwrap()).unwrap();
    pcs.push(Pc { d, person: 2, id_dir: dir, secrets: s, arrived: Default::default() });
    introduce(&pcs).await;
    let tmp = tempfile::tempdir().unwrap();
    let bx = Folder::new(&tmp.path().join("share"));
    let (a, b, c, c2) = (&pcs[0], &pcs[1], &pcs[2], &pcs[3]);
    let book = make(&a.d.c, "book", "Handbook", None).await;
    let spec = json!({ "rows": rows(&[(&b.root(), json!({ PAGE: ["create", "edit"] })), (&c.root(), json!({ "*": ["propose"] }))]) });
    a.k().share_members_set(&book, spec).await.unwrap();
    a.k().share_attach(&*bx, &book, "the shared folder", None, &a.root()).await.unwrap();
    round(a, &bx, &book).await;
    for pc in [b, c, c2] {
        pc.k().share_attach(&*bx, &book, "the shared folder", None, &a.root()).await.unwrap();
    }
    settle(&[a, b, c, c2], &bx, &book).await;
    let suites = |epoch: u32| -> std::collections::BTreeSet<String> {
        bx.bytes()
            .into_iter()
            .filter(|(n, _)| onedesk_kernel::sync::keys::key_name_parts(n).is_some_and(|(e, _, _)| e == epoch) && n.contains("/keys/"))
            .flat_map(|(_, b)| {
                let (h, _) = onedesk_formats::envelope::header(&b).unwrap();
                h.to.iter().map(|t| h.suite_of(t).to_string()).collect::<Vec<_>>()
            })
            .collect()
    };
    let rekeys = |pc: &Pc| -> i64 { pc.db().query_row("SELECT count(*) FROM aux_log WHERE what = 'rekey'", [], |r| r.get(0)).unwrap() };
    assert!(suites(1).contains(SUITE), "the old laptop's key in the old lock");
    assert_eq!(rekeys(a), 0, "the keeper waits for it");
    // The laptop is updated: Cy's first computer lists its new lock; everybody learns of it.
    let ask = old_store(c2).later_box_request(XWING).unwrap();
    cy.admit_later_box(&ask).unwrap();
    introduce(&pcs).await;
    settle(&[a, b, c, c2], &bx, &book).await;
    assert_eq!(rekeys(a), 1, "the key moved");
    assert_eq!(suites(2), [XWING.to_string()].into_iter().collect(), "only in the new lock");
    // Everybody has the new key and goes on: a page by Bo reaches everyone.
    let p = make(&b.d.c, "page", "After the move", Some(&book)).await;
    settle(&[a, b, c, c2], &bx, &book).await;
    for pc in [a, c, c2] {
        let n: i64 = pc.db().query_row("SELECT count(*) FROM resources WHERE id = ?1", [&p], |r| r.get(0)).unwrap();
        assert_eq!(n, 1, "person {} has it", pc.person);
    }
    assert_same(&[a, b, c, c2], &book);
}

fn old_store(pc: &Pc) -> onedesk_kernel::person::Store {
    onedesk_kernel::person::Store::new(pc.id_dir.clone(), pc.secrets.clone())
}
