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

/// Stage 7 §14.1: Ann keeps the book; Bo edits pages; Cy only proposes; Dee joins part way and is removed part way
/// (often while offline); Eve's program is changed and writes what she may not. Random changes, members tables, rounds,
/// people offline. At the end: the honest copies are the same; nothing of Eve's counts anywhere; what Dee wrote after
/// her removal is a proposal everywhere, every entry of it; Dee never gets the key after; nothing waits for ever.
async fn people_at_random(seed: u64, steps: usize) {
    let pcs = people(&["Ann", "Bo", "Cy", "Dee", "Eve"]).await;
    let (a, b, c, d, e) = (&pcs[0], &pcs[1], &pcs[2], &pcs[3], &pcs[4]);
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
    for pc in [b, c, e] {
        pc.k().share_attach(&*bx, &book, "the shared folder", None, &a.root()).await.unwrap();
    }
    settle(&[a, b, c, e], &bx, &book).await;
    let (join_at, remove_at) = (steps / 4 + rng.below(steps / 8 + 1), steps / 2 + rng.below(steps / 8 + 1));
    let mut offline = [false; 5];
    let mut bo = bo_full.clone();
    let mut dee_in = false;
    for i in 0..steps {
        if i == join_at {
            let mut list = base(&bo);
            list.push((d.root(), dee.clone()));
            a.k().share_members_set(&book, spec(&list)).await.unwrap();
            round(a, &bx, &book).await;
            d.k().share_attach(&*bx, &book, "the shared folder", None, &a.root()).await.unwrap();
            dee_in = true;
        }
        if i == remove_at {
            // Removed; half the time while she is offline and writing.
            offline[3] = rng.chance(50);
            a.k().share_members_set(&book, spec(&base(&bo))).await.unwrap();
        }
        let who = rng.below(5);
        if who == 3 && !dee_in {
            continue;
        }
        let pc = &pcs[who];
        match rng.below(100) {
            0..=54 => {
                if who == 4 {
                    tamper(pc, &book);
                }
                member_change(pc, &book, &mut rng, i).await;
            }
            55..=84 => {
                if !offline[who] {
                    round(pc, &bx, &book).await;
                }
            }
            85..=92 => {
                if who != 3 || i < remove_at {
                    offline[who] = !offline[who];
                }
            }
            _ => {
                // Ann narrows or widens Bo.
                bo = if bo == bo_full { bo_narrow.clone() } else { bo_full.clone() };
                let mut list = base(&bo);
                if dee_in && i < remove_at {
                    list.push((d.root(), dee.clone()));
                }
                a.k().share_members_set(&book, spec(&list)).await.unwrap();
            }
        }
    }
    // Everybody comes back.
    let all: Vec<&Pc> = pcs.iter().filter(|p| p.person != 3 || dee_in).collect();
    settle(&all, &bx, &book).await;
    let honest = [a, b, c];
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
        let waiting: i64 = pc.db().query_row("SELECT count(*) FROM journal_waiting", [], |r| r.get(0)).unwrap();
        assert_eq!(waiting, 0, "seed {seed}: entries left waiting on person {}", pc.person);
    }
    // 4. Dee never has the key turned after her removal.
    if dee_in {
        let epochs = |pc: &Pc| -> Vec<i64> { pc.db().prepare("SELECT epoch FROM unit_keys WHERE unit = ?1").unwrap().query_map([&book], |r| r.get(0)).unwrap().map(Result::unwrap).collect() };
        let newest = *epochs(a).iter().max().unwrap();
        assert!(!epochs(d).contains(&newest), "seed {seed}: Dee has the newest key: {:?}", epochs(d));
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
