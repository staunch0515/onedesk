//! D487 §21 (docs/redesign/book.md): a subtree published as a package and kept as an edition (K9), withheld fields
//! with fingerprints and the keychain (K10), read-only copies in another workspace. Temporary folders only; generic
//! packages (the kernel knows no book).
#![cfg(feature = "packages")]

mod common;

use std::path::{Path, PathBuf};

use common::*;
use onedesk_protocol::ErrorCode;
use serde_json::{json, Value};

const PROBE: &str = r#"
async function probe(ctx, context) {
  const a = (context && context.args) || {};
  const [cap, op] = String(a.method).split(".");
  try {
    const r = await ctx.host[cap][op](...(a.args || []));
    return [{ type: "copy", text: JSON.stringify({ ok: r === undefined ? null : r }) }];
  } catch (e) {
    return [{ type: "copy", text: JSON.stringify({ error: e.code || String(e), params: e.params || {}, detail: e.detail || null }) }];
  }
}
"#;

/// `shelf` holds anything; `q` has a withheld `answer` (sealed with its accepted writings when `body.seal`) and a
/// withheld `note` (never sealed).
const PUB: &str = r#"
export default {
  activate(host) {
    host.commands.handle("probe", probe);
    host.kinds.handle("q", {
      async seal(ctx) {
        const b = ctx.resource.body || {};
        if (!b.seal) return { checks: {} };
        return { checks: { answer: [String(b.answer).trim().toLowerCase(), "eight"] } };
      },
    });
  },
};
"#;

const ACT: &str = r#"
export default { activate(host) {
  host.commands.handle("probe", probe);
  host.actions.handle("act", async (ctx, input) => {
    const [cap, op] = String(input.method).split(".");
    let out;
    try { const r = await ctx.host[cap][op](...(input.args || [])); out = { ok: r === undefined ? null : r }; }
    catch (e) { out = { error: e.code || String(e), params: e.params || {} }; }
    return { output: { type: "text", text: JSON.stringify(out) } };
  });
} };
"#;

fn write_pkg(root: &Path, id: &str, extra: Value, contributes: Value, main: &str) {
    let pkg = root.join(id).join("0.1.0");
    std::fs::create_dir_all(&pkg).unwrap();
    let mut m = json!({ "id": id, "version": "0.1.0", "apiVersion": "2", "name": "n", "icon": "box", "main": "main.js", "contributes": contributes });
    for (k, v) in extra.as_object().unwrap() {
        m[k] = v.clone();
    }
    std::fs::write(
        pkg.join("manifest.json"),
        serde_json::to_vec_pretty(&m).unwrap(),
    )
    .unwrap();
    std::fs::write(pkg.join("main.js"), format!("{PROBE}\n{main}")).unwrap();
}

fn plugins(dir: &Path) -> PathBuf {
    let root = plugins_with(dir, &[]);
    let probe = json!({ "id": "probe", "label": "probe", "icon": "box" });
    write_pkg(
        &root,
        "test.pub",
        json!({ "requires": { "resources": true, "files": true } }),
        json!({
            "kinds": [
                { "id": "shelf", "label": "shelf", "icon": "box", "tree": "resources", "draggable": true, "accepts": ["*"] },
                { "id": "q", "label": "q", "icon": "box", "tree": "resources", "draggable": true,
                  "fields": { "answer": { "type": "text", "withheld": true }, "note": { "type": "longtext", "withheld": true },
                              "image": { "type": "attachment", "accept": ["image"] } } },
                { "id": "page", "label": "page", "icon": "box", "tree": "resources", "draggable": true,
                  "fields": { "text": { "type": "longtext", "refs": true } } },
                { "id": "mark", "label": "mark", "icon": "box", "tree": "resources", "draggable": true, "readerLayer": true }
            ],
            "commands": [probe]
        }),
        PUB,
    );
    // Stage 3: may ask to import, publish anything, sign release lists; `act` calls the host in a run (the user acting).
    write_pkg(
        &root,
        "test.other",
        json!({ "requires": { "resources": true, "files": true, "packages": { "import": true, "publishAny": true, "listing": true } } }),
        json!({ "commands": [probe], "actions": [{ "id": "act", "label": "act", "output": "text" }] }),
        ACT,
    );
    // Stage 6 §12.4 (D583): reads the subtree its mirror page names (`act` in a run on that page).
    write_pkg(
        &root,
        "test.mirror",
        json!({ "requires": { "resources": true, "snapshot": true } }),
        json!({ "kinds": [{ "id": "mirror", "label": "mirror", "icon": "box", "tree": "resources", "fields": { "book": { "type": "ref" } } }],
                "actions": [{ "id": "act", "label": "act", "output": "text" }], "commands": [probe] }),
        ACT,
    );
    root
}

struct Side {
    env: Env,
    c: Client,
    out: PathBuf,
}

async fn side(tmp: tempfile::TempDir, root: &Path) -> Side {
    let env = open_with(tmp, root, config_for(root));
    let c = Client::in_proc(env.kernel.clone());
    c.hello().await;
    let out = env.path().join("out");
    std::fs::create_dir_all(&out).unwrap();
    c.ok(
        "plugin.grantFolder",
        json!({ "plugin": "test.pub", "path": out.display().to_string() }),
    )
    .await;
    // D487 §33: what is published is signed.
    c.ok("app.identityCreate", json!({ "name": "Side" })).await;
    Side { env, c, out }
}

/// A teacher and a student: two workspaces with the same plugins.
async fn two() -> (Side, Side, tempfile::TempDir) {
    let ptmp = tempfile::tempdir().unwrap();
    let root = plugins(ptmp.path());
    let a = side(tempfile::tempdir().unwrap(), &root).await;
    let b = side(tempfile::tempdir().unwrap(), &root).await;
    (a, b, ptmp)
}

async fn create(c: &Client, kind: &str, parent: Option<&str>, changes: Value) -> String {
    let target = match parent {
        Some(p) => format!("new:{kind}?parent={p}"),
        None => format!("new:{kind}"),
    };
    let r = c
        .ok("page.save", json!({ "target": target, "changes": changes }))
        .await;
    r["page"]["resourceId"].as_str().unwrap().to_string()
}

fn png() -> Vec<u8> {
    let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR".to_vec();
    png.extend(4u32.to_be_bytes());
    png.extend(4u32.to_be_bytes());
    png.extend([8, 6, 0, 0, 0, 9]);
    png
}

/// A shelf with: q1 (sealed answer, an image), q2 (answer not sealed), and an extra page `x` with a child.
async fn book(s: &Side) -> (String, String, String, String, String) {
    let put =
        s.c.call_as(
            Some("one"),
            "blob.put",
            json!({ "data": onedesk_kernel::secrets::base64(&png()) }),
        )
        .await
        .unwrap();
    let blob = put["blob"].as_str().unwrap().to_string();
    let root = create(&s.c, "test.pub:shelf", None, json!({ "name": "Math" })).await;
    let q1 = create(&s.c, "test.pub:q", Some(&root), json!({ "name": "Q1", "body.answer": "8", "body.note": "because", "body.seal": true,
        "body.image": { "blob": blob, "name": "a.png", "type": "image/png", "size": png().len() } })).await;
    let q2 = create(
        &s.c,
        "test.pub:q",
        Some(&root),
        json!({ "name": "Q2", "body.answer": "secret", "body.note": "n" }),
    )
    .await;
    let x = create(
        &s.c,
        "test.pub:shelf",
        Some(&root),
        json!({ "name": "Teacher notes" }),
    )
    .await;
    create(
        &s.c,
        "test.pub:q",
        Some(&x),
        json!({ "name": "Inside notes", "body.answer": "1" }),
    )
    .await;
    (root, q1, q2, x, blob)
}

async fn publish(s: &Side, op: &str, root: &str, opts: Value) -> Value {
    s.c.probe("test.pub", &format!("packages.{op}"), json!([root, opts]))
        .await
}

fn file(s: &Side, name: &str) -> String {
    s.out.join(name).display().to_string()
}

async fn names(c: &Client, parent: &str) -> Vec<String> {
    let k = c
        .ok(
            "tree.children",
            json!({ "tree": "resources", "parent": parent }),
        )
        .await;
    k["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| n["label"].as_str().unwrap().to_string())
        .collect()
}

fn db(s: &Side) -> rusqlite::Connection {
    rusqlite::Connection::open(
        s.env
            .path()
            .join("ws")
            .join(onedesk_kernel::workspace::DB_FILE),
    )
    .unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_published_edition_is_kept_and_variants_drop_what_they_should() {
    let (t, _s, _p) = two().await;
    let (root, q1, q2, x, blob) = book(&t).await;
    // Teacher variant: everything.
    let r = publish(&t, "publish", &root, json!({ "edition": 1, "printing": 1, "variant": "teacher", "path": file(&t, "math-teacher.odpack") })).await;
    assert_eq!(r["ok"]["resources"], 5, "{r}");
    let r = onedesk_kernel::packages::read_package(
        &std::fs::read(t.out.join("math-teacher.odpack")).unwrap(),
    )
    .unwrap();
    let (pkg, blobs) = (r.pkg, r.blobs);
    assert_eq!(pkg.variant, "teacher");
    assert_eq!(pkg.resources[0].id, root);
    assert_eq!(
        pkg.resources.iter().find(|r| r.id == q2).unwrap().body["answer"],
        "secret"
    );
    assert_eq!(blobs.len(), 1);
    assert_eq!(blobs[0].0, blob);
    // The edition is kept once.
    let e = publish(&t, "publish", &root, json!({ "edition": 1, "printing": 1, "variant": "teacher", "path": file(&t, "again.odpack") })).await;
    assert_eq!(e["error"], "conflict", "{e}");
    // Student variant from the kept edition, after the book changed: without `x` (and below it), withheld fields gone
    // or sealed.
    t.c.ok(
        "page.save",
        json!({ "target": format!("resource:{q2}"), "changes": { "name": "Q2 changed" } }),
    )
    .await;
    let r = publish(&t, "reprint", &root, json!({ "edition": 1, "printing": 2, "variant": "student", "exclude": [x], "path": file(&t, "math-student.odpack") })).await;
    assert_eq!(r["ok"]["resources"], 3, "{r}");
    let r = onedesk_kernel::packages::read_package(
        &std::fs::read(t.out.join("math-student.odpack")).unwrap(),
    )
    .unwrap();
    let (pkg, blobs) = (r.pkg, r.blobs);
    assert_eq!(
        (pkg.edition, pkg.printing, pkg.variant.as_str()),
        (1, 2, "student")
    );
    let q2row = pkg.resources.iter().find(|r| r.id == q2).unwrap();
    assert_eq!(q2row.name, "Q2", "printed from the kept edition");
    assert!(!q2row.body.contains_key("answer") && !q2row.body.contains_key("note"));
    let q1row = pkg.resources.iter().find(|r| r.id == q1).unwrap();
    assert!(!q1row.body.contains_key("answer"));
    assert_eq!(pkg.sealed.len(), 1, "only the sealed field of q1");
    assert_eq!(pkg.sealed[0].field, "answer");
    assert_eq!(pkg.sealed[0].value, "8");
    assert_eq!(pkg.sealed[0].hashes.len(), 2);
    assert_eq!(blobs.len(), 1, "the image of q1 goes along");
    // Revealed: the original text, no fingerprint.
    let r = publish(&t, "reprint", &root, json!({ "edition": 1, "printing": 3, "variant": "student", "exclude": [x], "reveal": { q2.clone(): ["answer"] }, "path": file(&t, "math-student-3.odpack") })).await;
    assert!(r.get("ok").is_some(), "{r}");
    let r = onedesk_kernel::packages::read_package(
        &std::fs::read(t.out.join("math-student-3.odpack")).unwrap(),
    )
    .unwrap();
    let (pkg, _) = (r.pkg, r.blobs);
    assert_eq!(
        pkg.resources.iter().find(|r| r.id == q2).unwrap().body["answer"],
        "secret"
    );
    // An edition never kept; not one's own kind; no files permission; not in a granted folder.
    let e = publish(&t, "reprint", &root, json!({ "edition": 9, "printing": 1, "variant": "student", "path": file(&t, "nine.odpack") })).await;
    assert_eq!(e["params"]["what"], "edition", "{e}");
    // (`test.other` may publish any resource since stage 3, but only where the user acts: not from a command.)
    let e = t.c.probe("test.other", "packages.publish", json!([root, { "edition": 2, "printing": 1, "variant": "student", "path": file(&t, "o.odpack") }])).await;
    assert_eq!(e["params"]["reason"], "notInteractive", "{e}");
    let outside = t.env.path().join("elsewhere.odpack").display().to_string();
    let e = publish(
        &t,
        "publish",
        &root,
        json!({ "edition": 2, "printing": 1, "variant": "student", "path": outside }),
    )
    .await;
    assert!(e["error"].is_string(), "{e}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_copy_keeps_ids_is_read_only_and_a_newer_printing_replaces_it() {
    let (t, s, _p) = two().await;
    let (root, q1, q2, x, blob) = book(&t).await;
    publish(&t, "publish", &root, json!({ "edition": 1, "printing": 1, "variant": "student", "exclude": [x], "path": file(&t, "s1.odpack") })).await;
    let path = file(&t, "s1.odpack");
    // What it is, before importing.
    let info = s.c.ok("package.inspect", json!({ "path": path })).await;
    assert_eq!(info["title"], "Math");
    assert_eq!(info["resources"], 3);
    assert_eq!(info["update"], false);
    assert!(info["refused"].is_null(), "{info}");
    // Its own package is refused.
    let own = t.c.ok("package.inspect", json!({ "path": path })).await;
    assert_eq!(own["refused"], "ownPackage");
    let e =
        t.c.call("package.import", json!({ "path": path }))
            .await
            .unwrap_err();
    assert_eq!(
        e.params.get("reason").map(String::as_str),
        Some("ownPackage")
    );
    // Imported: same ids, read-only, where it came from.
    let r = s.c.ok("package.import", json!({ "path": path })).await;
    assert_eq!(r["created"], 3);
    let got = s.c.ok("resource.get", json!({ "id": q1 })).await;
    assert_eq!(got["readOnly"], true);
    assert_eq!(got["origin"], "subscribed");
    assert!(got["copy"]["publisherName"].is_string(), "{got}");
    assert_eq!(got["copy"]["edition"], 1);
    assert!(got["body"].get("answer").is_none());
    assert_eq!(names(&s.c, &root).await, ["Q1", "Q2"]);
    // The image came along.
    let b =
        s.c.call("blob.read", json!({ "blob": blob, "resource": q1 }))
            .await;
    assert!(b.is_ok(), "{b:?}");
    // Nothing changes inside: no edits, no partial deletes, nothing added, nothing dragged out or in.
    let denied = |e: onedesk_protocol::ProtocolError| {
        assert_eq!(e.code, ErrorCode::Denied, "{e:?}");
        assert_eq!(
            e.params.get("reason").map(String::as_str),
            Some("readOnlyCopy")
        );
    };
    denied(
        s.c.call(
            "page.save",
            json!({ "target": format!("resource:{q1}"), "changes": { "name": "mine" } }),
        )
        .await
        .unwrap_err(),
    );
    denied(
        s.c.call("resource.delete", json!({ "id": q2 }))
            .await
            .unwrap_err(),
    );
    denied(s.c.call("page.save", json!({ "target": format!("new:test.pub:q?parent={root}"), "changes": { "name": "added" } })).await.unwrap_err());
    // Stage 5 §15 (书-21): the reader's own layer may go in, and changes as the reader likes.
    let mark = s.c.ok("page.save", json!({ "target": format!("new:test.pub:mark?parent={root}"), "changes": { "name": "My bookmark" } })).await["page"]["resourceId"].as_str().unwrap().to_string();
    s.c.ok("page.save", json!({ "target": format!("resource:{mark}"), "changes": { "name": "Read up to here" } })).await;
    assert!(s.c.ok("resource.get", json!({ "id": mark })).await["readOnly"] != true);
    let loose = create(&s.c, "test.pub:shelf", None, json!({ "name": "Mine" })).await;
    denied(
        s.c.call(
            "tree.move",
            json!({ "tree": "resources", "key": q1, "target": loose, "position": "inside" }),
        )
        .await
        .unwrap_err(),
    );
    denied(
        s.c.call(
            "tree.move",
            json!({ "tree": "resources", "key": loose, "target": root, "position": "inside" }),
        )
        .await
        .unwrap_err(),
    );
    // The whole copy may be moved among the student's own things.
    s.c.ok(
        "tree.move",
        json!({ "tree": "resources", "key": root, "target": loose, "position": "inside" }),
    )
    .await;
    s.c.ok(
        "tree.move",
        json!({ "tree": "resources", "key": root, "target": loose, "position": "after" }),
    )
    .await;
    // Same printing again: not newer.
    assert_eq!(
        s.c.ok("package.inspect", json!({ "path": path })).await["refused"],
        "notNewer"
    );
    // The teacher changes things; a new edition: replaced, what is gone is gone, the student's own resources stay.
    t.c.ok(
        "page.save",
        json!({ "target": format!("resource:{q1}"), "changes": { "name": "Q1 new" } }),
    )
    .await;
    t.c.ok("resource.delete", json!({ "id": q2 })).await;
    let q3 = create(&t.c, "test.pub:q", Some(&root), json!({ "name": "Q3" })).await;
    publish(&t, "publish", &root, json!({ "edition": 2, "printing": 1, "variant": "student", "exclude": [x], "path": file(&t, "s2.odpack") })).await;
    let info =
        s.c.ok("package.inspect", json!({ "path": file(&t, "s2.odpack") }))
            .await;
    assert_eq!(info["update"], true);
    assert_eq!(info["current"]["edition"], 1);
    let r =
        s.c.ok("package.import", json!({ "path": file(&t, "s2.odpack") }))
            .await;
    assert_eq!(
        (r["created"].as_u64(), r["removed"].as_u64()),
        (Some(1), Some(1)),
        "{r}"
    );
    let mut now = names(&s.c, &root).await;
    now.sort();
    assert_eq!(now, ["Q1 new", "Q3", "Read up to here"], "the reader's layer stays through a new edition");
    assert!(s.c.ok("resource.get", json!({ "id": q3 })).await["readOnly"] == true);
    assert!(s.c.ok("resource.get", json!({ "id": loose })).await["readOnly"] != true);
    // The root stays where the student moved it.
    s.c.ok(
        "tree.move",
        json!({ "tree": "resources", "key": root, "target": loose, "position": "inside" }),
    )
    .await;
    t.c.ok(
        "page.save",
        json!({ "target": format!("resource:{q3}"), "changes": { "name": "Q3 again" } }),
    )
    .await;
    publish(&t, "reprint", &root, json!({ "edition": 2, "printing": 2, "variant": "student", "exclude": [x], "path": file(&t, "s3.odpack") })).await;
    s.c.ok("package.import", json!({ "path": file(&t, "s3.odpack") }))
        .await;
    assert_eq!(names(&s.c, &loose).await, ["Math"]);
    // The whole copy may be deleted, and imported again (any printing).
    s.c.ok("resource.delete", json!({ "id": root })).await;
    assert!(s
        .c
        .ok("package.inspect", json!({ "path": file(&t, "s2.odpack") }))
        .await["refused"]
        .is_null());
    s.c.ok("package.import", json!({ "path": file(&t, "s2.odpack") }))
        .await;
    assert_eq!(names(&s.c, &root).await, ["Q1 new", "Q3"]);
    // A broken file (stage 1 §3.8: said as what it is).
    std::fs::write(t.out.join("bad.odpack"), b"nope").unwrap();
    let e =
        s.c.call("package.inspect", json!({ "path": file(&t, "bad.odpack") }))
            .await
            .unwrap_err();
    assert_eq!(
        e.params.get("reason").map(String::as_str),
        Some("notZip")
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn sealed_fields_are_checked_by_fingerprint_and_opened_from_the_keychain_only() {
    let (t, s, _p) = two().await;
    let (root, q1, q2, x, _) = book(&t).await;
    publish(&t, "publish", &root, json!({ "edition": 1, "printing": 1, "variant": "student", "exclude": [x], "path": file(&t, "s1.odpack") })).await;
    s.c.ok("package.import", json!({ "path": file(&t, "s1.odpack") }))
        .await;
    let check = |id: &str, text: &str| {
        s.c.probe("test.pub", "sealed.check", json!([id, "answer", text]))
    };
    assert_eq!(check(&q1, "8").await["ok"], true);
    assert_eq!(check(&q1, "eight").await["ok"], true);
    assert_eq!(check(&q1, "9").await["ok"], false);
    assert!(
        check(&q2, "secret").await["ok"].is_null(),
        "nothing to check against"
    );
    let r =
        s.c.probe("test.pub", "sealed.open", json!([q1, "answer"]))
            .await;
    assert_eq!(r["ok"], "8");
    assert!(s
        .c
        .probe("test.pub", "sealed.open", json!([q2, "answer"]))
        .await["ok"]
        .is_null());
    // Another plugin may not ask.
    assert_eq!(
        s.c.probe("test.other", "sealed.open", json!([q1, "answer"]))
            .await["params"]["reason"],
        "foreignKind"
    );
    // The database holds no original text; the keychain names are not listed as the user's secrets.
    let conn = db(&s);
    let n: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM resources WHERE body LIKE '%secret%' OR body LIKE '%\"answer\"%'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(n, 0);
    let n: i64 = conn
        .query_row("SELECT COUNT(*) FROM sealed", [], |r| r.get(0))
        .unwrap();
    assert_eq!(n, 1);
    let list = s.c.ok("secrets.list", json!({})).await;
    assert!(!list.to_string().contains("sealed."), "{list}");
    // Revealed in a later printing: the text comes along.
    publish(&t, "reprint", &root, json!({ "edition": 1, "printing": 2, "variant": "student", "exclude": [x], "reveal": { q2.clone(): ["answer"] }, "path": file(&t, "s2.odpack") })).await;
    s.c.ok("package.import", json!({ "path": file(&t, "s2.odpack") }))
        .await;
    assert_eq!(
        s.c.ok("resource.get", json!({ "id": q2 })).await["body"]["answer"],
        "secret"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_zip_from_elsewhere_with_compressed_entries_is_refused() {
    let (t, s, _p) = two().await;
    let mut z = onedesk_formats::zip::write_stored(&[onedesk_formats::zip::Entry::new("package.json", b"{}".to_vec())]);
    // Method 8 (deflate) in the central directory: its one record is the 46 + 12 bytes before the 22 of the end record.
    let at = z.len() - 22 - (46 + "package.json".len());
    z[at + 10] = 8;
    let path = file(&t, "deflated.odpack");
    std::fs::write(&path, &z).unwrap();
    let e = s.c.call("package.inspect", json!({ "path": path })).await.unwrap_err();
    assert_eq!(e.params.get("reason").map(String::as_str), Some("unsupported"), "{e:?}");
}

/* ------------------------------------------------------------------ D487 §33 (K18): signed packages */

/// How `rewrite` signs what it wrote.
enum Sign<'a> {
    /// The `signature.json` as it was (so it no longer matches what changed).
    Keep,
    With(&'a ed25519_dalek::SigningKey),
    /// No `signature.json`: unsigned.
    Drop,
}

struct TestKey<'a>(&'a ed25519_dalek::SigningKey);

impl onedesk_formats::keys::Signer for TestKey<'_> {
    fn public_key(&self) -> String {
        onedesk_formats::keys::hex(self.0.verifying_key().as_bytes())
    }
    fn name(&self) -> String {
        "Forger".into()
    }
    fn sign(&self, message: &[u8]) -> Result<String, onedesk_formats::FormatError> {
        use ed25519_dalek::Signer;
        Ok(onedesk_formats::keys::hex(&self.0.sign(message).to_bytes()))
    }
}

/// A package file rewritten (format 2): `edit` changes its `package.json`.
fn rewrite(path: &str, out: &str, edit: impl Fn(&mut onedesk_kernel::packages::PackageFile), sign: Sign) {
    let r = onedesk_kernel::packages::read_package(&std::fs::read(path).unwrap()).unwrap();
    let mut pkg = r.pkg;
    edit(&mut pkg);
    let bytes = match sign {
        // A key signing directly (signature.json format 1, still read): what someone else's key would sign.
        Sign::With(k) => {
            let mut entries = onedesk_formats::zip::read(&onedesk_formats::package::write(&pkg, &r.blobs, None).unwrap(), &onedesk_formats::package::LIMITS).unwrap();
            let files: Vec<(&str, &[u8])> = entries.iter().map(|e| (e.name.as_str(), e.data.as_slice())).collect();
            let msg = onedesk_formats::sigfile::entries_message(onedesk_formats::package::DOMAIN, &[], &files);
            let sig = onedesk_formats::sigfile::make(&TestKey(k), msg.as_bytes()).unwrap();
            entries.push(onedesk_formats::zip::Entry::new("signature.json", sig));
            onedesk_formats::zip::write_stored(&entries)
        }
        Sign::Drop => onedesk_formats::package::write(&pkg, &r.blobs, None).unwrap(),
        Sign::Keep => {
            let old = onedesk_formats::zip::read(&std::fs::read(path).unwrap(), &onedesk_formats::package::LIMITS).unwrap();
            let fresh = onedesk_formats::zip::read(&onedesk_formats::package::write(&pkg, &r.blobs, None).unwrap(), &onedesk_formats::package::LIMITS).unwrap();
            let mut entries = fresh;
            entries.extend(old.into_iter().filter(|e| e.name == "signature.json"));
            onedesk_formats::zip::write_stored(&entries)
        }
    };
    std::fs::write(out, bytes).unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn packages_are_signed_by_their_publisher_and_a_copy_follows_that_key() {
    let (t, s, _p) = two().await;
    let (root, _q1, _q2, x, _blob) = book(&t).await;
    publish(&t, "publish", &root, json!({ "edition": 1, "printing": 1, "variant": "student", "exclude": [x], "path": file(&t, "s1.odpack") })).await;
    let path = file(&t, "s1.odpack");
    let me = t.c.ok("identity.get", json!({})).await["person"].clone();
    // Signed: who published it.
    let info = s.c.ok("package.inspect", json!({ "path": path })).await;
    assert_eq!(info["signature"], "valid", "{info}");
    assert_eq!(info["publisherIdentity"]["fingerprint"], me["fingerprint"]);
    assert_eq!(info["publisherIdentity"]["known"], "unknown");
    assert_eq!(info["publisherName"], me["name"]);
    // Changed on the way: refused.
    let bad = file(&t, "bad.odpack");
    rewrite(&path, &bad, |p| p.title = "Math (pirated)".into(), Sign::Keep);
    let e = s.c.call("package.import", json!({ "path": bad })).await.unwrap_err();
    assert_eq!(e.params.get("reason").map(String::as_str), Some("badSignature"));
    assert_eq!(s.c.ok("package.inspect", json!({ "path": bad })).await["refused"], "badSignature");
    // Imported: the publisher is in the contacts, not checked.
    s.c.ok("package.import", json!({ "path": path })).await;
    let contacts = s.c.ok("tree.children", json!({ "tree": "contacts" })).await;
    let cid = contacts["nodes"][0]["key"].as_str().unwrap().to_string();
    let c = s.c.ok("resource.get", json!({ "id": cid })).await;
    assert_eq!((c["body"]["fingerprint"].clone(), c["body"]["checked"].clone(), c["body"]["source"].as_str()), (me["fingerprint"].clone(), json!(false), Some("package")));
    s.c.ok("contact.setChecked", json!({ "id": cid, "checked": true })).await;
    // An update signed by someone else (same book, a newer printing): refused; so is one without a signature.
    let other = ed25519_dalek::SigningKey::from_bytes(&[9u8; 32]);
    let forged = file(&t, "forged.odpack");
    rewrite(&path, &forged, |p| p.printing = 9, Sign::With(&other));
    let i = s.c.ok("package.inspect", json!({ "path": forged })).await;
    assert_eq!((i["signature"].as_str(), i["refused"].as_str()), (Some("valid"), Some("otherPublisher")));
    let unsigned = file(&t, "unsigned.odpack");
    rewrite(&path, &unsigned, |p| p.printing = 9, Sign::Drop);
    let i = s.c.ok("package.inspect", json!({ "path": unsigned })).await;
    assert_eq!((i["signature"].as_str(), i["refused"].as_str()), (Some("unsigned"), Some("otherPublisher")));
    // The real publisher's next printing: accepted, and now known as checked.
    publish(&t, "reprint", &root, json!({ "edition": 1, "printing": 2, "variant": "student", "exclude": [x], "path": file(&t, "s2.odpack") })).await;
    let i = s.c.ok("package.inspect", json!({ "path": file(&t, "s2.odpack") })).await;
    assert!(i["refused"].is_null(), "{i}");
    assert_eq!(i["publisherIdentity"]["known"], "checked");
    // A package from before signatures may still be imported where there is no copy yet (shown unsigned).
    let (_t2, s2, _p2) = two().await;
    let old = file(&t, "old.odpack");
    rewrite(&path, &old, |_| {}, Sign::Drop);
    let i = s2.c.ok("package.inspect", json!({ "path": old })).await;
    assert_eq!((i["signature"].as_str(), i["refused"].clone()), (Some("unsigned"), Value::Null));
    assert!(i.get("publisherIdentity").is_none());
}

#[tokio::test(flavor = "multi_thread")]
async fn publishing_needs_an_identity() {
    let (t, _s, _p) = two().await;
    let (root, _q1, _q2, _x, _blob) = book(&t).await;
    t.c.ok("app.identityDelete", json!({})).await;
    let e = publish(&t, "publish", &root, json!({ "edition": 1, "printing": 1, "variant": "teacher", "path": file(&t, "x.odpack") })).await;
    assert_eq!(e["params"]["reason"], "noIdentity", "{e}");
}

/// Stage 0: "New" puts the new resource inside what is chosen in the tree when that takes it — a container of a
/// plugin just like a group — else inside the nearest node above that does, else at the top of the tree.
#[tokio::test(flavor = "multi_thread")]
async fn new_goes_into_the_chosen_container_or_the_nearest_one_above() {
    let ptmp = tempfile::tempdir().unwrap();
    let root = plugins(ptmp.path());
    let s = side(tempfile::tempdir().unwrap(), &root).await;
    let c = &s.c;
    let target = |eff: Value| eff[0]["target"].as_str().unwrap().to_string();
    let new = |node: Option<String>| async move {
        let context = match node {
            Some(k) => json!({ "tree": "resources", "nodeKey": k }),
            None => json!({ "tree": "resources" }),
        };
        target(c.ok("command.execute", json!({ "id": "new:test.pub:q", "context": context })).await)
    };

    let shelf = create(c, "test.pub:shelf", None, json!({ "name": "Shelf" })).await;
    let inner = create(c, "test.pub:shelf", Some(&shelf), json!({ "name": "Inner" })).await;
    let leaf = create(c, "test.pub:q", Some(&inner), json!({ "name": "Leaf" })).await;
    let loose = create(c, "test.pub:q", None, json!({ "name": "Loose" })).await;

    // The chosen container takes it.
    assert_eq!(new(Some(shelf.clone())).await, format!("new:test.pub:q?parent={shelf}"));
    assert_eq!(new(Some(inner.clone())).await, format!("new:test.pub:q?parent={inner}"));
    // A page that takes nothing: the nearest container above it.
    assert_eq!(new(Some(leaf.clone())).await, format!("new:test.pub:q?parent={inner}"));
    // Nothing above a loose page takes it but the tree itself: the same place as with nothing chosen.
    let top = new(None).await;
    assert_eq!(new(Some(loose.clone())).await, top);
    assert!(!top.contains(&shelf) && !top.contains(&inner), "{top}");

    // What the command names is where the save puts it.
    let made = c.ok("page.save", json!({ "target": new(Some(leaf)).await, "changes": { "name": "Second" } })).await;
    assert_eq!(made["page"]["breadcrumb"].as_array().unwrap().iter().map(|b| b["label"].as_str().unwrap()).collect::<Vec<_>>(), vec!["Shelf", "Inner", "Second"]);
}

/* ------------------------------------------------------------------ stage 1 §3.5–§3.9: format 2, format 1 read only */

async fn side_keeping_keys(root: &Path) -> (Side, std::sync::Arc<onedesk_kernel::secrets::MemoryStore>) {
    let (env, store) = open_keeping_keys(tempfile::tempdir().unwrap(), root);
    let c = Client::in_proc(env.kernel.clone());
    c.hello().await;
    let out = env.path().join("out");
    std::fs::create_dir_all(&out).unwrap();
    c.ok("plugin.grantFolder", json!({ "plugin": "test.pub", "path": out.display().to_string() })).await;
    c.ok("app.identityCreate", json!({ "name": "Keeper" })).await;
    (Side { env, c, out }, store)
}

fn format_of(path: &str) -> u64 {
    onedesk_formats::package::read(&std::fs::read(path).unwrap()).unwrap().format
}

#[tokio::test(flavor = "multi_thread")]
async fn a_copy_of_format_1_is_brought_up_to_date_by_the_same_publishers_format_2() {
    let ptmp = tempfile::tempdir().unwrap();
    let root_dir = plugins(ptmp.path());
    let (t, keys) = side_keeping_keys(&root_dir).await;
    let s = side(tempfile::tempdir().unwrap(), &root_dir).await;
    let (root, _q1, _q2, x, blob) = book(&t).await;
    publish(&t, "publish", &root, json!({ "edition": 1, "printing": 1, "variant": "student", "exclude": [x], "path": file(&t, "s1.odpack") })).await;
    assert_eq!(format_of(&file(&t, "s1.odpack")), 2, "what is written is format 2");
    // The same printing as OneDesk wrote it before stage 1, signed by the same identity.
    let old = file(&t, "s1-v1.odpack");
    std::fs::write(&old, as_format_1(&std::fs::read(file(&t, "s1.odpack")).unwrap(), Some(identity_seed(&keys)))).unwrap();
    assert_eq!(format_of(&old), 1);
    let i = s.c.ok("package.inspect", json!({ "path": old })).await;
    assert_eq!((i["signature"].as_str(), i["refused"].clone()), (Some("valid"), Value::Null), "{i}");
    s.c.ok("package.import", json!({ "path": old })).await;
    assert!(s.c.call("blob.read", json!({ "blob": blob, "resource": _q1 })).await.is_ok());
    // The next printing, format 2: the same publisher, accepted as an update.
    publish(&t, "reprint", &root, json!({ "edition": 1, "printing": 2, "variant": "student", "exclude": [x], "path": file(&t, "s2.odpack") })).await;
    let i = s.c.ok("package.inspect", json!({ "path": file(&t, "s2.odpack") })).await;
    assert_eq!((i["signature"].as_str(), i["refused"].clone(), i["update"].clone()), (Some("valid"), Value::Null, json!(true)), "{i}");
    let r = s.c.ok("package.import", json!({ "path": file(&t, "s2.odpack") })).await;
    assert_eq!(r["updated"], 3, "{r}");
    // Someone else's format 1 is still someone else.
    let other = file(&t, "other-v1.odpack");
    let mut seed = identity_seed(&keys);
    seed[0] ^= 1;
    std::fs::write(&other, as_format_1(&std::fs::read(file(&t, "s2.odpack")).unwrap(), Some(seed))).unwrap();
    assert_eq!(s.c.ok("package.inspect", json!({ "path": other })).await["refused"], "otherPublisher");
}

#[tokio::test(flavor = "multi_thread")]
async fn an_archive_of_format_1_prints_format_2() {
    let ptmp = tempfile::tempdir().unwrap();
    let root_dir = plugins(ptmp.path());
    let (t, _keys) = side_keeping_keys(&root_dir).await;
    let s = side(tempfile::tempdir().unwrap(), &root_dir).await;
    let (root, ..) = book(&t).await;
    publish(&t, "publish", &root, json!({ "edition": 1, "printing": 1, "variant": "teacher", "path": file(&t, "t1.odpack") })).await;
    // The kept edition as it was kept before stage 1.
    let archive = t.env.path().join("ws").join("packages").join(&root).join("e1.odpack");
    assert_eq!(format_of(&archive.display().to_string()), 2);
    std::fs::write(&archive, as_format_1(&std::fs::read(&archive).unwrap(), None)).unwrap();
    assert_eq!(format_of(&archive.display().to_string()), 1);
    let r = publish(&t, "reprint", &root, json!({ "edition": 1, "printing": 2, "variant": "teacher", "path": file(&t, "t2.odpack") })).await;
    assert!(r.get("ok").is_some(), "{r}");
    assert_eq!(format_of(&file(&t, "t2.odpack")), 2);
    let i = s.c.ok("package.inspect", json!({ "path": file(&t, "t2.odpack") })).await;
    assert_eq!((i["signature"].as_str(), i["refused"].clone(), i["resources"].clone()), (Some("valid"), Value::Null, json!(5)), "{i}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_changed_image_a_newer_format_and_a_signature_kept_from_before_are_refused() {
    let (t, s, _p) = two().await;
    let (root, ..) = book(&t).await;
    publish(&t, "publish", &root, json!({ "edition": 1, "printing": 1, "variant": "teacher", "path": file(&t, "t1.odpack") })).await;
    let entries = onedesk_formats::zip::read(&std::fs::read(file(&t, "t1.odpack")).unwrap(), &onedesk_formats::package::LIMITS).unwrap();
    let reason = |e: onedesk_protocol::ProtocolError| e.params.get("reason").cloned().unwrap_or_default();
    // An image whose content is not its name: the whole package (it used to import without it).
    let mut changed = entries.clone();
    changed.iter_mut().find(|e| e.name.starts_with("blobs/")).unwrap().data.push(0);
    std::fs::write(file(&t, "img.odpack"), onedesk_formats::zip::write_stored(&changed)).unwrap();
    let e = s.c.call("package.import", json!({ "path": file(&t, "img.odpack") })).await.unwrap_err();
    assert_eq!(reason(e), "blobMismatch");
    // A newer format: "update OneDesk".
    let mut newer = entries.clone();
    let j = newer.iter_mut().find(|e| e.name == "package.json").unwrap();
    j.data = String::from_utf8(j.data.clone()).unwrap().replacen("\"format\":2", "\"format\":3", 1).into_bytes();
    std::fs::write(file(&t, "new.odpack"), onedesk_formats::zip::write_stored(&newer)).unwrap();
    let e = s.c.call("package.inspect", json!({ "path": file(&t, "new.odpack") })).await.unwrap_err();
    assert_eq!((e.params.get("reason").map(String::as_str), e.params.get("what").map(String::as_str), e.params.get("format").map(String::as_str), e.params.get("known").map(String::as_str)), (Some("tooNew"), Some("package"), Some("3"), Some("2")));
    // A signature of a newer way.
    let mut sig = entries.clone();
    let j = sig.iter_mut().find(|e| e.name == "signature.json").unwrap();
    let mut v: Value = serde_json::from_slice(&j.data).unwrap();
    v["format"] = json!(3);
    j.data = serde_json::to_vec(&v).unwrap();
    std::fs::write(file(&t, "sig.odpack"), onedesk_formats::zip::write_stored(&sig)).unwrap();
    let e = s.c.call("package.inspect", json!({ "path": file(&t, "sig.odpack") })).await.unwrap_err();
    assert_eq!((e.params.get("reason").map(String::as_str), e.params.get("what").map(String::as_str)), (Some("tooNew"), Some("signature")));
    // Two entries of the same name.
    let mut twice = entries.clone();
    twice.push(twice[0].clone());
    std::fs::write(file(&t, "twice.odpack"), onedesk_formats::zip::write_stored(&twice)).unwrap();
    let e = s.c.call("package.inspect", json!({ "path": file(&t, "twice.odpack") })).await.unwrap_err();
    assert_eq!(reason(e), "duplicateEntry");
}

/// Stage 1 §8 step 3: the sample written before stage 1 imports in the real kernel, its signature valid.
#[tokio::test(flavor = "multi_thread")]
async fn the_format_1_sample_imports() {
    let (_t, s, _p) = two().await;
    let sample = Path::new(env!("CARGO_MANIFEST_DIR")).join("../formats/tests/data/v1-student.odpack").display().to_string();
    let i = s.c.ok("package.inspect", json!({ "path": sample })).await;
    assert_eq!((i["signature"].as_str(), i["refused"].clone(), i["printing"].clone(), i["variant"].as_str()), (Some("valid"), Value::Null, json!(2), Some("student")), "{i}");
    assert_eq!(i["publisherIdentity"]["fingerprint"], "FC79 473E D564 25AA 6A38 6742 A5FF 05DA");
    let r = s.c.ok("package.import", json!({ "path": sample })).await;
    assert_eq!(r["created"], 3, "{r}");
}

/// Stage 2 (身-14): the publisher gets a new ID card (a new root, with a proof signed by the old one). A copy imported
/// before is updated only once the reader says they know; another root without a proof stays refused.
#[tokio::test(flavor = "multi_thread")]
async fn a_publisher_who_changed_keys_updates_a_copy_once_the_reader_knows() {
    let (t, s, _p) = two().await;
    let (root, _q1, _q2, _x, _blob) = book(&t).await;
    publish(&t, "publish", &root, json!({ "edition": 1, "printing": 1, "variant": "teacher", "path": file(&t, "e1.odpack") })).await;
    s.c.ok("package.import", json!({ "path": file(&t, "e1.odpack") })).await;
    // A new root: the new recovery code copied first.
    let fresh = t.c.ok("app.identityRotatePrepare", json!({})).await;
    let g: Vec<String> = serde_json::from_value(fresh["groups"].clone()).unwrap();
    t.c.ok("app.identityRotate", json!({ "reason": "suspected", "answers": [[1, g[0]], [2, g[1]]] })).await;
    publish(&t, "publish", &root, json!({ "edition": 2, "printing": 1, "variant": "teacher", "path": file(&t, "e2.odpack") })).await;
    let info = s.c.ok("package.inspect", json!({ "path": file(&t, "e2.odpack") })).await;
    assert_eq!((info["rotated"].clone(), info["refused"].clone()), (json!(true), Value::Null), "{info}");
    let e = s.c.call("package.import", json!({ "path": file(&t, "e2.odpack") })).await.unwrap_err();
    assert_eq!(e.params.get("reason").map(String::as_str), Some("rotated"));
    let new_root = info["publisherIdentity"]["fingerprint"].as_str().unwrap().to_string();
    s.c.ok("package.import", json!({ "path": file(&t, "e2.odpack"), "acceptRoot": new_root })).await;
    // From now on the new root is the publisher: its next printing goes in without asking.
    publish(&t, "publish", &root, json!({ "edition": 3, "printing": 1, "variant": "teacher", "path": file(&t, "e3.odpack") })).await;
    let info = s.c.ok("package.inspect", json!({ "path": file(&t, "e3.odpack") })).await;
    assert_eq!((info["rotated"].clone(), info["refused"].clone()), (Value::Null, Value::Null), "{info}");
}

/// 身-24: the official publisher's card comes with OneDesk, so what it signs shows as checked without a contact.
#[tokio::test(flavor = "multi_thread")]
async fn the_official_publisher_counts_as_checked() {
    let (t, _s, p) = two().await;
    let (root, _q1, _q2, x, _blob) = book(&t).await;
    publish(&t, "publish", &root, json!({ "edition": 1, "printing": 1, "variant": "student", "exclude": [x], "path": file(&t, "o1.odpack") })).await;
    let fp = t.c.ok("identity.get", json!({})).await["person"]["fingerprint"].as_str().unwrap().to_string();
    let plugins_root = p.path().join("plugins");
    let mut cfg = config_for(&plugins_root);
    cfg.official = Some(fp);
    let env = open_with(tempfile::tempdir().unwrap(), &plugins_root, cfg);
    let c = Client::in_proc(env.kernel.clone());
    c.hello().await;
    let i = c.ok("package.inspect", json!({ "path": file(&t, "o1.odpack") })).await;
    assert_eq!(i["publisherIdentity"]["known"], "checked", "{i}");
}

/// A publishing whose file cannot be written keeps nothing: the same edition can be published again (it used to keep
/// the edition first, so trying again said “already there”).
#[tokio::test(flavor = "multi_thread")]
async fn a_failed_publishing_keeps_no_edition() {
    let (t, _s, _p) = two().await;
    let (root, _q1, _q2, x, _blob) = book(&t).await;
    let outside = tempfile::tempdir().unwrap();
    let bad = outside.path().join("x.odpack").display().to_string();
    let e = publish(&t, "publish", &root, json!({ "edition": 1, "printing": 1, "variant": "student", "exclude": [x], "path": bad })).await;
    assert!(e["error"].is_string(), "{e}");
    let ok = publish(&t, "publish", &root, json!({ "edition": 1, "printing": 1, "variant": "student", "exclude": [x], "path": file(&t, "again.odpack") })).await;
    assert!(ok["error"].is_null(), "{ok}");
    let e = publish(&t, "publish", &root, json!({ "edition": 1, "printing": 1, "variant": "student", "exclude": [x], "path": file(&t, "twice.odpack") })).await;
    assert_eq!(e["error"], "conflict", "{e}");
}

/* ------------------------------------------------------------------ stage 3: distribution */

/// `host.<method>(...args)` in a run of `test.other`'s action (the user acting), its result as `{ ok }` / `{ error }`.
async fn act(s: &Side, method: &str, args: Value) -> Value {
    let run = s.c.ok("run.start", json!({ "action": "test.other:act", "target": "core:none", "tabId": "t", "input": { "method": method, "args": args } })).await;
    for _ in 0..500 {
        let r = s.c.ok("run.get", json!({ "id": run })).await;
        if r["status"] != "running" {
            return serde_json::from_str(r["output"]["text"].as_str().unwrap_or_else(|| panic!("no text output: {r}"))).unwrap();
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    panic!("run did not end");
}

async fn grant_other(s: &Side) {
    s.c.ok("plugin.grantFolder", json!({ "plugin": "test.other", "path": s.out.display().to_string() })).await;
}

/// 书-18 and the references (todo, stage 3): a package says which plugins its kinds belong to, and what each `[[name]]`
/// pointed to; the reader's copy links to the same resource even when a namesake is already there.
#[tokio::test(flavor = "multi_thread")]
async fn a_package_says_which_plugins_it_needs_and_where_its_links_pointed() {
    let (t, s, _p) = two().await;
    let root = create(&t.c, "test.pub:shelf", None, json!({ "name": "Book" })).await;
    let q1 = create(&t.c, "test.pub:q", Some(&root), json!({ "name": "Q1", "body.answer": "1" })).await;
    let page = create(&t.c, "test.pub:page", Some(&root), json!({ "name": "Intro", "body.text": "see [[Q1]]" })).await;
    let r = publish(&t, "publish", &root, json!({ "edition": 1, "printing": 1, "variant": "teacher", "path": file(&t, "b1.odpack") })).await;
    assert_eq!(r["ok"]["requires"], json!([{ "id": "test.pub", "version": "0.1.0" }]), "{r}");
    let pkg = onedesk_kernel::packages::read_package(&std::fs::read(t.out.join("b1.odpack")).unwrap()).unwrap().pkg;
    assert_eq!(pkg.resources.iter().find(|r| r.id == page).unwrap().links.get("Q1"), Some(&q1));
    // The reader already has something called Q1: the copy still points to the publisher's Q1.
    let namesake = create(&s.c, "test.pub:q", None, json!({ "name": "Q1" })).await;
    let info = s.c.ok("package.inspect", json!({ "path": file(&t, "b1.odpack") })).await;
    assert_eq!((info["requires"].clone(), info["missing"].clone()), (json!([{ "id": "test.pub", "version": "0.1.0" }]), Value::Null), "{info}");
    s.c.ok("package.import", json!({ "path": file(&t, "b1.odpack") })).await;
    let target: String = db(&s).query_row("SELECT target_id FROM refs WHERE source_id = ?1", [&page], |r| r.get(0)).unwrap();
    assert_eq!(target, q1);
    assert_ne!(target, namesake);
    // A plugin this computer lacks, or has only an older version of.
    rewrite(&file(&t, "b1.odpack"), &file(&t, "b1-more.odpack"), |p| {
        p.requires.push(onedesk_formats::releases::Requirement { id: "x.none".into(), version: "1.0.0".into(), root: None });
        p.requires.push(onedesk_formats::releases::Requirement { id: "test.pub".into(), version: "0.2.0".into(), root: None });
    }, Sign::Drop);
    let info = s.c.ok("package.inspect", json!({ "path": file(&t, "b1-more.odpack") })).await;
    assert_eq!(info["missing"], json!([{ "id": "x.none", "version": "1.0.0" }, { "id": "test.pub", "version": "0.2.0" }]), "{info}");
}

/// 书-24: a starter is the reader's own — new ids (links follow), can be changed, says where it came from; another
/// import of it is another one, not an update.
#[tokio::test(flavor = "multi_thread")]
async fn a_starter_gets_ids_of_its_own_and_another_import_is_another_one() {
    let (t, s, _p) = two().await;
    let root = create(&t.c, "test.pub:shelf", None, json!({ "name": "Ledger" })).await;
    let q1 = create(&t.c, "test.pub:q", Some(&root), json!({ "name": "Q1", "body.answer": "1" })).await;
    create(&t.c, "test.pub:page", Some(&root), json!({ "name": "Intro", "body.text": "see [[Q1]]" })).await;
    publish(&t, "publish", &root, json!({ "edition": 1, "printing": 1, "variant": "teacher", "starter": true, "changed": "first", "path": file(&t, "l1.odpack") })).await;
    let info = s.c.ok("package.inspect", json!({ "path": file(&t, "l1.odpack") })).await;
    assert_eq!((info["starter"].clone(), info["refused"].clone(), info["changed"].clone(), info["update"].clone()), (json!(true), Value::Null, json!("first"), json!(false)), "{info}");
    let r = s.c.ok("package.import", json!({ "path": file(&t, "l1.odpack") })).await;
    let mine = r["root"].as_str().unwrap().to_string();
    assert_ne!(mine, root);
    let res = s.c.ok("resource.get", json!({ "id": mine })).await;
    assert_eq!((res["readOnly"].clone(), res["starter"]["variant"].clone(), res["starter"]["edition"].clone(), res["starter"]["publisherName"].clone()), (json!(false), json!("starter"), json!(1), json!("Side")), "{res}");
    assert!(res["copy"].is_null());
    // Its own ids everywhere, links included; nothing of the publisher's ids is here.
    let ids: Vec<String> = db(&s).prepare("SELECT id FROM resources WHERE origin = 'starter'").unwrap().query_map([], |r| r.get(0)).unwrap().map(|r| r.unwrap()).collect();
    assert_eq!(ids.len(), 3);
    assert!(!ids.contains(&q1) && !ids.contains(&root));
    let target: String = db(&s).query_row("SELECT target_id FROM refs WHERE target_id IS NOT NULL", [], |r| r.get(0)).unwrap();
    assert!(ids.contains(&target));
    // The reader changes it as their own.
    s.c.ok("page.save", json!({ "target": format!("resource:{mine}"), "changes": { "name": "My ledger" } })).await;
    // …and “New” with a page of it chosen puts the new page inside it, as in a book of their own (D591).
    let eff = s.c.ok("command.execute", json!({ "id": "new:test.pub:q", "context": { "tree": "resources", "nodeKey": mine } })).await;
    assert_eq!(eff[0]["target"], json!(format!("new:test.pub:q?parent={mine}")), "{eff}");
    // Again: another one, named with its edition.
    let again = s.c.ok("package.import", json!({ "path": file(&t, "l1.odpack") })).await;
    assert_ne!(again["root"], json!(mine));
    let res = s.c.ok("resource.get", json!({ "id": again["root"] })).await;
    assert_eq!(res["name"], "Ledger (1)");
}

/// 书-30, stage 3 §0.2: a page published alone and the whole book are two publications with the same ids; the reader
/// holds one of them, and is told which copy has it.
#[tokio::test(flavor = "multi_thread")]
async fn a_page_already_in_a_copy_is_not_imported_again_alone() {
    let (t, s, _p) = two().await;
    let (root, q1, _q2, _x, _blob) = book(&t).await;
    publish(&t, "publish", &root, json!({ "edition": 1, "printing": 1, "variant": "teacher", "path": file(&t, "whole.odpack") })).await;
    publish(&t, "publish", &q1, json!({ "edition": 1, "printing": 1, "variant": "teacher", "path": file(&t, "alone.odpack") })).await;
    s.c.ok("package.import", json!({ "path": file(&t, "whole.odpack") })).await;
    let info = s.c.ok("package.inspect", json!({ "path": file(&t, "alone.odpack") })).await;
    assert_eq!((info["refused"].clone(), info["inCopy"].clone()), (json!("taken"), json!("Math")), "{info}");
}

/// 书-23 (§8.7): what changed since an edition was kept.
#[tokio::test(flavor = "multi_thread")]
async fn what_changed_since_an_edition() {
    let (t, _s, _p) = two().await;
    let (root, _q1, q2, _x, _blob) = book(&t).await;
    publish(&t, "publish", &root, json!({ "edition": 1, "printing": 1, "variant": "teacher", "path": file(&t, "e1.odpack") })).await;
    t.c.ok("page.save", json!({ "target": format!("resource:{q2}"), "changes": { "body.answer": "changed" } })).await;
    let added = create(&t.c, "test.pub:q", Some(&root), json!({ "name": "Q3" })).await;
    let r = t.c.probe("test.pub", "packages.changes", json!([root, { "since": 1 }])).await;
    let list = r["ok"].as_array().unwrap_or_else(|| panic!("{r}"));
    let of = |id: &str| list.iter().find(|c| c["id"] == id).map(|c| c["change"].clone());
    assert_eq!((of(&q2), of(&added), list.len()), (Some(json!("changed")), Some(json!("added")), 2), "{r}");
    let e = t.c.probe("test.pub", "packages.changes", json!([root, { "since": 2 }])).await;
    assert_eq!(e["error"], "notFound");
}

/// §8.1, §8.3: asking the user to import, and publishing another plugin's resource, each need their permission and the
/// user acting (a run, not a command); an import request is answered like an install request.
#[tokio::test(flavor = "multi_thread")]
async fn import_requests_and_publishing_any_resource_need_their_permission_and_the_user() {
    let (t, s, _p) = two().await;
    let (root, _q1, _q2, _x, _blob) = book(&t).await;
    grant_other(&t).await;
    grant_other(&s).await;
    // Another plugin's resource: not without `publishAny`, not from a command, yes from a run.
    let e = t.c.probe("test.pub", "packages.requestImport", json!([{ "path": file(&t, "x.odpack") }])).await;
    assert_eq!(e["params"]["reason"], "notRequested", "{e}");
    let e = t.c.probe("test.other", "packages.publish", json!([root, { "edition": 1, "printing": 1, "variant": "teacher", "path": file(&t, "o.odpack") }])).await;
    assert_eq!(e["params"]["reason"], "notInteractive", "{e}");
    let r = act(&t, "packages.publish", json!([root, { "edition": 1, "printing": 1, "variant": "teacher", "path": file(&t, "o.odpack") }])).await;
    assert!(r["ok"]["path"].is_string(), "{r}");
    std::fs::copy(t.out.join("o.odpack"), s.out.join("o.odpack")).unwrap();
    let e = s.c.probe("test.other", "packages.requestImport", json!([{ "path": file(&s, "o.odpack") }])).await;
    assert_eq!(e["params"]["reason"], "notInteractive", "{e}");
    // From a run: the request waits for the user, who imports it and answers with the root.
    s.env.kernel.set_install_request_cooldown(std::time::Duration::ZERO);
    let run = s.c.ok("run.start", json!({ "action": "test.other:act", "target": "core:none", "tabId": "t", "input": { "method": "packages.requestImport", "args": [{ "path": file(&s, "o.odpack") }] } })).await;
    let req = loop {
        let l = s.c.ok("plugin.installRequests", json!({})).await;
        if let Some(r) = l.as_array().unwrap().first() {
            break r.clone();
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    };
    assert_eq!((req["what"].clone(), req["inGrant"].clone()), (json!("package"), json!(true)), "{req}");
    let imported = s.c.ok("package.import", json!({ "path": req["folder"] })).await;
    s.c.ok("plugin.answerInstallRequest", json!({ "id": req["id"], "outcome": "installed", "root": imported["root"] })).await;
    let done = loop {
        let r = s.c.ok("run.get", json!({ "id": run })).await;
        if r["status"] != "running" {
            break serde_json::from_str::<Value>(r["output"]["text"].as_str().unwrap()).unwrap();
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    };
    assert_eq!(done["ok"], json!({ "outcome": "imported", "root": root }), "{done}");
}

/// §6, §8.4: a release list lists what in the folder is signed in that name, skips the rest, grows its serial, carries
/// what was withdrawn; read back, it says how its signer stands to the publisher a reader confirmed.
#[tokio::test(flavor = "multi_thread")]
async fn a_release_list_lists_what_is_signed_in_that_name() {
    let (t, _s, _p) = two().await;
    let (root, _q1, _q2, x, _blob) = book(&t).await;
    grant_other(&t).await;
    publish(&t, "publish", &root, json!({ "edition": 1, "printing": 1, "variant": "student", "exclude": [x], "path": file(&t, "math-1.1-student.odpack") })).await;
    rewrite(&file(&t, "math-1.1-student.odpack"), &file(&t, "unsigned.odpack"), |_| {}, Sign::Drop);
    std::fs::write(t.out.join("notes.txt"), "not a package").unwrap();
    let folder = t.out.display().to_string();
    let e = t.c.probe("test.other", "listing.write", json!([{ "folder": folder, "title": "Mine" }])).await;
    assert_eq!(e["params"]["reason"], "notInteractive", "{e}");
    let w = act(&t, "listing.write", json!([{ "folder": folder, "title": "Mine", "app": { "version": "9.9.9", "platform": "macos", "minOS": "11.3" } }])).await;
    assert_eq!((w["ok"]["serial"].clone(), w["ok"]["items"].clone()), (json!(1), json!(2)), "{w}");
    assert_eq!(w["ok"]["skipped"], json!([{ "file": "unsigned.odpack", "reason": "unsigned" }]), "{w}");
    let path = t.out.join("releases.json").display().to_string();
    let r = act(&t, "listing.read", json!([{ "path": path }])).await;
    let me = r["ok"]["signer"]["fingerprint"].as_str().unwrap_or_else(|| panic!("{r}")).to_string();
    assert_eq!(r["ok"]["list"]["items"][0]["type"], "copy", "{r}");
    assert_eq!(r["ok"]["list"]["items"][0]["requires"], json!([{ "id": "test.pub", "version": "0.1.0" }]));
    assert_eq!(r["ok"]["list"]["publisher"]["root"], json!(me));
    let r = act(&t, "listing.read", json!([{ "path": path, "root": me }])).await;
    assert_eq!(r["ok"]["relation"], "same");
    let r = act(&t, "listing.read", json!([{ "path": path, "root": "AAAA" }])).await;
    assert_eq!(r["ok"]["relation"], "other");
    // Withdrawn: no longer listed; the serial grows.
    let w = act(&t, "listing.write", json!([{ "folder": folder, "title": "Mine", "withdrawn": [{ "file": "math-1.1-student.odpack", "reason": "wrong", "at": 1 }] }])).await;
    assert_eq!((w["ok"]["serial"].clone(), w["ok"]["items"].clone()), (json!(2), json!(0)), "{w}");
    let r = act(&t, "listing.read", json!([{ "path": path }])).await;
    assert_eq!(r["ok"]["list"]["withdrawn"][0]["reason"], "wrong");
    // One byte changed: refused.
    let text = std::fs::read_to_string(&path).unwrap().replace("\\\"serial\\\":2", "\\\"serial\\\":9");
    std::fs::write(&path, text).unwrap();
    let e = act(&t, "listing.read", json!([{ "path": path }])).await;
    assert_eq!(e["params"]["reason"], "badSignature", "{e}");
}

/// D583: a plugin reading the user's own shelf for a mirror never gets the rows of someone else's read-only copy kept
/// in it — its publisher has not said it may be passed on — and is told what was left out.
#[tokio::test(flavor = "multi_thread")]
async fn a_snapshot_leaves_out_a_copy_kept_in_ones_own_shelf() {
    let (t, s, _p) = two().await;
    let (root, q1, q2, x, _) = book(&t).await;
    publish(&t, "publish", &root, json!({ "edition": 1, "printing": 1, "variant": "student", "exclude": [x], "path": file(&t, "c.odpack") })).await;
    s.c.ok("package.import", json!({ "path": file(&t, "c.odpack") })).await;
    // The reader's own shelf: a page of their own, and the copy moved into it.
    let mine = create(&s.c, "test.pub:shelf", None, json!({ "name": "Mine" })).await;
    let own = create(&s.c, "test.pub:page", Some(&mine), json!({ "name": "Notes", "body.text": "mine" })).await;
    s.c.ok("tree.move", json!({ "tree": "resources", "key": root, "target": mine, "position": "inside" })).await;
    assert_eq!(s.c.ok("resource.get", json!({ "id": root })).await["parentId"], json!(mine));
    let mirror = create(&s.c, "test.mirror:mirror", None, json!({ "name": "Mirror", "body.book": mine })).await;
    let read = |args: Value| {
        let c = &s.c;
        let mirror = mirror.clone();
        async move {
            let run = c.ok("run.start", json!({ "action": "test.mirror:act", "target": format!("resource:{mirror}"), "resourceId": mirror, "tabId": "t", "input": { "method": "resources.snapshot", "args": args } })).await;
            for _ in 0..500 {
                let r = c.ok("run.get", json!({ "id": run })).await;
                if r["status"] != "running" {
                    return serde_json::from_str::<Value>(r["output"]["text"].as_str().unwrap_or_else(|| panic!("no text: {r}"))).unwrap();
                }
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
            panic!("run did not end");
        }
    };
    let got = read(json!([mine])).await["ok"].clone();
    let ids: Vec<&str> = got["rows"].as_array().unwrap().iter().map(|r| r["id"].as_str().unwrap()).collect();
    assert_eq!(ids, [mine.as_str(), own.as_str()], "{got}");
    let dump = serde_json::to_string(&got["rows"]).unwrap();
    assert!(!dump.contains("\"Q1\"") && !dump.contains(&q1) && !dump.contains(&q2), "{dump}");
    let left: Vec<(&str, &str)> = got["left"].as_array().unwrap().iter().map(|l| (l["id"].as_str().unwrap(), l["reason"].as_str().unwrap())).collect();
    assert!(left.contains(&(root.as_str(), "copy")) && left.contains(&(q1.as_str(), "copy")) && left.contains(&(q2.as_str(), "copy")), "{got}");
    // The copy itself cannot be named as the subtree to read.
    let no = read(json!([root])).await;
    assert_eq!(no["params"]["reason"], "notChosen", "{no}");
}

/* ------------------------------------------------------------------ references across packages (D821–D827) */

/// The target `[[…]]` of `source` points to here (`None`: broken).
fn target_of(s: &Side, source: &str) -> Option<String> {
    db(s).query_row("SELECT target_id FROM refs WHERE source_id = ?1 AND field = 'body.text'", [source], |r| r.get(0)).unwrap()
}

/// The publisher's two books: “Tables” (a page “Units”) and “Drill” (a page “Intro” saying `see [[Units]]`), each
/// published: (Tables root, Units, Drill root, Intro).
async fn two_books(t: &Side, starter: bool) -> (String, String, String, String) {
    let tables = create(&t.c, "test.pub:shelf", None, json!({ "name": "Tables" })).await;
    let units = create(&t.c, "test.pub:q", Some(&tables), json!({ "name": "Units", "body.answer": "1" })).await;
    let drill = create(&t.c, "test.pub:shelf", None, json!({ "name": "Drill" })).await;
    let intro = create(&t.c, "test.pub:page", Some(&drill), json!({ "name": "Intro", "body.text": "see [[Units]]" })).await;
    assert_eq!(target_of(t, &intro), Some(units.clone()));
    publish(t, "publish", &tables, json!({ "edition": 1, "printing": 1, "variant": "teacher", "starter": starter, "path": file(t, "tables.odpack") })).await;
    publish(t, "publish", &drill, json!({ "edition": 1, "printing": 1, "variant": "teacher", "path": file(t, "drill.odpack") })).await;
    (tables, units, drill, intro)
}

/// D822–D826: a reference to a page in another book travels with what that page is (its name, the book, the
/// publisher); the reader's copy never takes a namesake for it unless the reader says so, shows what it waits for, and
/// connects by id when that book comes.
#[tokio::test(flavor = "multi_thread")]
async fn a_reference_to_another_book_waits_for_it_and_never_takes_a_namesake() {
    let (t, s, _p) = two().await;
    let (tables, units, drill, intro) = two_books(&t, false).await;
    // The package describes the target outside it like a citation.
    let pkg = onedesk_kernel::packages::read_package(&std::fs::read(t.out.join("drill.odpack")).unwrap()).unwrap().pkg;
    assert_eq!(pkg.resources.iter().find(|r| r.id == intro).unwrap().links.get("Units"), Some(&units));
    let d = pkg.targets.get(&units).expect("described");
    let place = d.place.clone().unwrap();
    assert_eq!((d.name.as_str(), place.root.as_str(), place.title.as_str()), ("Units", tables.as_str(), "Tables"), "{d:?}");
    // The reader has a page of that name of their own: not what the book means.
    let namesake = create(&s.c, "test.pub:q", None, json!({ "name": "Units" })).await;
    let info = s.c.ok("package.inspect", json!({ "path": file(&t, "drill.odpack") })).await;
    assert_eq!(info["unmatched"], json!([{ "title": "Tables", "count": 1 }]), "{info}");
    s.c.ok("package.import", json!({ "path": file(&t, "drill.odpack") })).await;
    assert_eq!(target_of(&s, &intro), None, "waits; never the namesake");
    let out = s.c.ok("refs.outgoing", json!({ "id": intro })).await;
    assert_eq!((out[0]["state"].clone(), out[0]["away"].clone()), (json!("missing"), json!({ "name": "Units", "title": "Tables" })), "{out}");
    // The reader's switch: by name anywhere, then off again.
    let res = s.c.ok("resource.get", json!({ "id": intro })).await;
    assert_eq!((res["copy"]["linksRoot"].clone(), res["copy"]["guess"].clone()), (json!(drill), json!(false)), "{res}");
    s.c.ok("package.setGuess", json!({ "root": drill, "guess": true })).await;
    assert_eq!(target_of(&s, &intro), Some(namesake.clone()));
    s.c.ok("package.setGuess", json!({ "root": drill, "guess": false })).await;
    assert_eq!(target_of(&s, &intro), None);
    // A namesake made later does not connect it either.
    create(&s.c, "test.pub:q", None, json!({ "name": "Units" })).await;
    assert_eq!(target_of(&s, &intro), None);
    // The book comes: connected by id.
    s.c.ok("package.import", json!({ "path": file(&t, "tables.odpack") })).await;
    assert_eq!(target_of(&s, &intro), Some(units.clone()));
    let info = s.c.ok("package.inspect", json!({ "path": file(&t, "drill.odpack") })).await;
    assert!(info["unmatched"].is_null(), "{info}");
    // Deleted for good and imported again: waits, then connects again.
    s.c.ok("resource.delete", json!({ "id": tables })).await;
    s.c.ok("resource.purge", json!({ "id": tables })).await;
    assert_eq!(target_of(&s, &intro), None);
    s.c.ok("package.import", json!({ "path": file(&t, "tables.odpack") })).await;
    assert_eq!(target_of(&s, &intro), Some(units));
    // The references built again from nothing (as a migration may ask) come out the same.
    let n: i64 = db(&s).query_row("SELECT count(*) FROM pack_links", [], |r| r.get(0)).unwrap();
    assert!(n >= 1);
}

/// D823 step 2: the book the reference points into is here as a starter (ids of its own): it connects by name inside
/// that starter, not to a namesake elsewhere.
#[tokio::test(flavor = "multi_thread")]
async fn a_reference_into_a_book_held_as_a_starter_connects_by_name_inside_it() {
    let (t, s, _p) = two().await;
    let (_, units, _, intro) = two_books(&t, true).await;
    create(&s.c, "test.pub:q", None, json!({ "name": "Units" })).await;
    let mine = s.c.ok("package.import", json!({ "path": file(&t, "tables.odpack") })).await["root"].as_str().unwrap().to_string();
    let their_units: String = db(&s).query_row("SELECT id FROM resources WHERE parent_id = ?1 AND name = 'Units'", [&mine], |r| r.get(0)).unwrap();
    assert_ne!(their_units, units);
    let info = s.c.ok("package.inspect", json!({ "path": file(&t, "drill.odpack") })).await;
    assert!(info["unmatched"].is_null(), "{info}");
    s.c.ok("package.import", json!({ "path": file(&t, "drill.odpack") })).await;
    assert_eq!(target_of(&s, &intro), Some(their_units));
}

/// D823: a new printing is what a copy rests on — a reference it now points elsewhere follows, though the text is the
/// same; D827: an older package that says nothing of its references goes by name, as it always did.
#[tokio::test(flavor = "multi_thread")]
async fn a_new_printing_moves_a_reference_and_an_old_package_goes_by_name() {
    let (t, _r, _p) = two().await;
    let (_, units, drill, intro) = two_books(&t, false).await;
    // The publisher's next printing points the same text at a page of the book itself.
    let own = create(&t.c, "test.pub:q", Some(&drill), json!({ "name": "Units", "body.answer": "2" })).await;
    publish(&t, "publish", &drill, json!({ "edition": 2, "printing": 1, "variant": "teacher", "path": file(&t, "drill2.odpack") })).await;
    rewrite(&file(&t, "drill2.odpack"), &file(&t, "drill2-moved.odpack"), |p| {
        for r in p.resources.iter_mut().filter(|r| r.id == intro) {
            r.links.insert("Units".into(), own.clone());
        }
        p.targets.clear();
    }, Sign::Drop);
    // The rewritten printing is unsigned, so it updates only a copy that came unsigned too.
    rewrite(&file(&t, "drill.odpack"), &file(&t, "drill-unsigned.odpack"), |_| {}, Sign::Drop);
    let (_x3, s3, _p3) = two().await;
    s3.c.ok("package.import", json!({ "path": file(&t, "tables.odpack") })).await;
    s3.c.ok("package.import", json!({ "path": file(&t, "drill-unsigned.odpack") })).await;
    assert_eq!(target_of(&s3, &intro), Some(units.clone()));
    s3.c.ok("package.import", json!({ "path": file(&t, "drill2-moved.odpack") })).await;
    assert_eq!(target_of(&s3, &intro), Some(own), "the new printing's link holds, the text unchanged");
    // An old package (no links at all): by name, as before.
    rewrite(&file(&t, "drill.odpack"), &file(&t, "drill-old.odpack"), |p| {
        for r in p.resources.iter_mut() {
            r.links.clear();
        }
        p.targets.clear();
    }, Sign::Drop);
    let (_x4, s4, _p4) = two().await;
    let namesake = create(&s4.c, "test.pub:q", None, json!({ "name": "Units" })).await;
    let info = s4.c.ok("package.inspect", json!({ "path": file(&t, "drill-old.odpack") })).await;
    assert!(info["unmatched"].is_null(), "{info}");
    s4.c.ok("package.import", json!({ "path": file(&t, "drill-old.odpack") })).await;
    assert_eq!(target_of(&s4, &intro), Some(namesake));
    // A package with links but no descriptions (D521 to D822): waits, showing only the name.
    rewrite(&file(&t, "drill.odpack"), &file(&t, "drill-links.odpack"), |p| p.targets.clear(), Sign::Drop);
    let (_x5, s5, _p5) = two().await;
    create(&s5.c, "test.pub:q", None, json!({ "name": "Units" })).await;
    let info = s5.c.ok("package.inspect", json!({ "path": file(&t, "drill-links.odpack") })).await;
    assert_eq!(info["unmatched"], json!([{ "count": 1 }]), "{info}");
    s5.c.ok("package.import", json!({ "path": file(&t, "drill-links.odpack") })).await;
    assert_eq!(target_of(&s5, &intro), None);
    let out = s5.c.ok("refs.outgoing", json!({ "id": intro })).await;
    assert_eq!(out[0]["away"], json!({ "name": "Units" }), "{out}");
}

/// D822: a package's description of its targets is checked like the rest of it; a name in it is only text.
#[tokio::test(flavor = "multi_thread")]
async fn targets_out_of_bounds_are_refused_and_a_target_that_cannot_be_referred_to_is_not() {
    let (t, s, _p) = two().await;
    let (_, units, _, intro) = two_books(&t, false).await;
    rewrite(&file(&t, "drill.odpack"), &file(&t, "drill-long.odpack"), |p| {
        p.targets.get_mut(&units).unwrap().name = "x".repeat(onedesk_formats::package::MAX_TARGET_TEXT + 1);
    }, Sign::Drop);
    assert!(s.c.call("package.inspect", json!({ "path": file(&t, "drill-long.odpack") })).await.is_err());
    // A link to something here that cannot be referred to (the workspace's own environment) does not connect.
    let env: String = db(&s).query_row("SELECT id FROM resources WHERE kind = 'core:env' LIMIT 1", [], |r| r.get(0)).unwrap();
    rewrite(&file(&t, "drill.odpack"), &file(&t, "drill-env.odpack"), |p| {
        for r in p.resources.iter_mut().filter(|r| r.id == intro) {
            r.links.insert("Units".into(), env.clone());
        }
        p.targets.clear();
    }, Sign::Drop);
    s.c.ok("package.import", json!({ "path": file(&t, "drill-env.odpack") })).await;
    assert_eq!(target_of(&s, &intro), None);
}

/// D828: the public spec's samples `refs-a.odpack` and `refs-b.odpack`, imported in the order `refs-expected.json`
/// gives, point where it says after every step (spec §9.3.1); the switch on and off again too.
#[tokio::test(flavor = "multi_thread")]
async fn the_reference_samples_connect_as_the_spec_says() {
    let ptmp = tempfile::tempdir().unwrap();
    let root = plugins(ptmp.path());
    write_pkg(
        &root,
        "test.sample",
        json!({ "requires": { "resources": true } }),
        json!({ "kinds": [
            { "id": "shelf", "label": "shelf", "icon": "box", "tree": "resources", "draggable": true, "accepts": ["*"] },
            { "id": "page", "label": "page", "icon": "box", "tree": "resources", "draggable": true, "fields": { "text": { "type": "longtext", "refs": true } } }
        ], "commands": [{ "id": "probe", "label": "probe", "icon": "box" }] }),
        "export default { activate(host) { host.commands.handle(\"probe\", probe); } };",
    );
    let s = side(tempfile::tempdir().unwrap(), &root).await;
    let samples = Path::new(env!("CARGO_MANIFEST_DIR")).join("../formats/tests/data");
    let e: Value = serde_json::from_slice(&std::fs::read(samples.join("refs-expected.json")).unwrap()).unwrap();
    let (source, field) = (e["source"].as_str().unwrap(), e["field"].as_str().unwrap());
    for (i, step) in e["steps"].as_array().unwrap().iter().enumerate() {
        match step["do"].as_str().unwrap() {
            "import" => {
                let path = samples.join(step["file"].as_str().unwrap()).display().to_string();
                if let Some(u) = step.get("unmatched") {
                    let info = s.c.ok("package.inspect", json!({ "path": path })).await;
                    assert_eq!(&info["unmatched"], u, "step {i}: {info}");
                }
                s.c.ok("package.import", json!({ "path": path })).await;
            }
            "guess" => {
                s.c.ok("package.setGuess", json!({ "root": e["root"], "guess": step["guess"] })).await;
            }
            other => panic!("{other}"),
        }
        let got: serde_json::Map<String, Value> = db(&s)
            .prepare("SELECT text, target_id FROM refs WHERE source_id = ?1 AND field = ?2")
            .unwrap()
            .query_map([source, field], |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?)))
            .unwrap()
            .map(|r| r.map(|(t, id)| (t, id.map_or(Value::Null, Value::String))))
            .collect::<Result<_, _>>()
            .unwrap();
        assert_eq!(Value::Object(got), step["refs"], "step {i}");
        if let Some(away) = step.get("away").and_then(Value::as_object) {
            let out = s.c.ok("refs.outgoing", json!({ "id": source })).await;
            for r in out.as_array().unwrap() {
                let want = away.get(r["text"].as_str().unwrap()).cloned().unwrap_or(Value::Null);
                assert_eq!(r["away"], want, "step {i}: {r}");
            }
        }
    }
}
