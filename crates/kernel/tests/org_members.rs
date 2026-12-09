//! Stage 7 §13 (D740, D849): a book shared with an organisation's members — Ann holds Acme's seal and keeps the book;
//! its table names "Acme, accountant", not Bo. Bo takes a membership file, asks for the book's key in Acme's name,
//! writes in Acme's name; once Acme revokes the membership, Ann's copy cuts Bo's writer off and turns the key over.
//! Temporary folders and in-memory keychains only; the generic test shelf plugin.
#![cfg(feature = "sync")]

mod common;
#[path = "common/devices.rs"]
mod devices;
#[path = "common/people.rs"]
mod people;

use devices::make;
use onedesk_kernel::person::Store as People;
use people::*;
use serde_json::json;

fn items(pc: &Pc, book: &str) -> Vec<String> {
    let mut v: Vec<String> = pc
        .db()
        .prepare("SELECT name FROM resources WHERE unit = ?1 AND kind = 'test.shelf:item' AND deleted_at IS NULL")
        .unwrap()
        .query_map([book], |r| r.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    v.sort();
    v
}

#[tokio::test(flavor = "multi_thread")]
async fn an_organisations_member_keeps_its_book_until_the_membership_is_revoked() {
    let pcs = people(&["Ann", "Bo"]).await;
    let (a, b) = (&pcs[0], &pcs[1]);
    let ann = People::new(a.id_dir.clone(), a.secrets.clone());
    let bo = People::new(b.id_dir.clone(), b.secrets.clone());
    let acme = ann.create_org("Acme").unwrap();
    let doc = ann.issue_membership(&acme.root, &bo.me().unwrap(), "会计", &["books".into()], None).unwrap();
    let id = onedesk_formats::identity::open_membership(&doc).unwrap().id;
    bo.accept_membership(&ann.membership_file(&acme.root, &id).unwrap()).unwrap();

    let tmp = tempfile::tempdir().unwrap();
    let bx = Folder::new(&tmp.path().join("share"));
    let book = make(&a.d.c, "book", "Ledger", None).await;
    let rows = json!([{ "who": { "org": acme.root, "title": "会计" }, "kinds": { "test.shelf:item": ["create", "edit"] } }]);
    a.k().share_members_set(&book, json!({ "rows": rows })).await.unwrap();
    a.k().share_attach(&*bx, &book, "the shared folder", None, &a.root()).await.unwrap();
    round(a, &bx, &book).await;
    b.k().share_attach(&*bx, &book, "the shared folder", None, &a.root()).await.unwrap();
    // Bo has no key yet: he asks in Acme's name; Ann's round gives him one.
    let r = round(b, &bx, &book).await;
    assert!(r.to_string().contains("waitingForKey"), "{r}");
    assert!(bx.bytes().iter().any(|(n, _)| n.starts_with(&format!("{book}/asks/"))), "the request is in the box");
    settle(&[a, b], &bx, &book).await;
    assert!(digest(b, &book).is_some(), "Bo has the book");

    // Bo writes in Acme's name; Ann's copy takes it and knows who and as what.
    make(&b.d.c, "item", "Paper", Some(&book)).await;
    settle(&[a, b], &bx, &book).await;
    assert_eq!(items(a, &book), vec!["Paper"]);
    let (org, title, member): (Option<String>, Option<String>, Option<String>) =
        a.db().query_row("SELECT org, title, member FROM share_signers WHERE unit = ?1 AND person = ?2", rusqlite::params![book, b.root()], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).unwrap();
    assert_eq!((org.as_deref(), title.as_deref(), member.as_deref()), (Some(acme.root.as_str()), Some("会计"), Some(id.as_str())));
    assert_same(&[a, b], &book);

    // Acme revokes the membership: Ann's next round cuts Bo's writer off at what she has and turns the key over.
    ann.revoke_membership(&acme.root, &id, onedesk_kernel_now(), "left").unwrap();
    let r = round(a, &bx, &book).await;
    assert!(r.to_string().contains("membershipRevoked"), "{r}");
    let cut: i64 = a.db().query_row("SELECT count(*) FROM unit_cutoffs WHERE unit = ?1", [&book], |r| r.get(0)).unwrap();
    assert!(cut >= 1);
    settle(&[a, b], &bx, &book).await;
    // What Bo writes from now on does not count on Ann's copy.
    let _ = b.d.c.call("page.save", json!({ "target": format!("new:test.shelf:item?parent={book}"), "changes": { "name": "Pens" } })).await;
    settle(&[a, b], &bx, &book).await;
    assert_eq!(items(a, &book), vec!["Paper"]);
}

fn onedesk_kernel_now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis() as i64
}

#[tokio::test(flavor = "multi_thread")]
async fn an_organisation_is_a_books_custodian_through_a_membership_that_keeps_books() {
    let pcs = people(&["Ann", "Bo"]).await;
    let (a, b) = (&pcs[0], &pcs[1]);
    let ann = People::new(a.id_dir.clone(), a.secrets.clone());
    let acme = ann.create_org("Acme").unwrap();
    let book = make(&a.d.c, "book", "Ledger", None).await;
    let spec = json!({ "custodian": { "org": acme.root }, "rows": rows(&[(b.root().as_str(), json!({ "test.shelf:item": ["create"] }))]) });
    a.k().share_members_set(&book, spec.clone()).await.unwrap();
    let m = a.db().query_row("SELECT custodian FROM unit_members WHERE unit = ?1", [&book], |r| r.get::<_, String>(0)).unwrap();
    assert!(m.contains(&acme.root.replace(' ', "")) || m.contains(&acme.root), "{m}");
    // Bo holds no membership of Acme: he cannot make it his book's custodian.
    let other = make(&b.d.c, "book", "Mine", None).await;
    assert!(b.k().share_members_set(&other, spec).await.is_err());
}
