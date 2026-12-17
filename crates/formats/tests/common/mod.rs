//! D642: the samples' shared answers. `tests/data/verify-expected.json` (kept with the independent checker,
//! `tools/odcheck/`, which reads only the spec) says what every sample must check as; this reads each sample with the
//! format library and gives the same fields, so both implementations are held to one file. A sample there that this
//! cannot check, a field it does not give, or a sample file in `tests/data` that is not there, fails.
//!
//! The sample test files each check their own group ([`GROUPS`]); `samples.rs` also checks that the groups and the
//! folder together are exactly the file's samples.

#![allow(dead_code)]

use std::collections::BTreeSet;
use std::path::PathBuf;

use onedesk_formats::card2::{self, AnyCard, Card2, Person};
use onedesk_formats::doc::Doc;
use onedesk_formats::identity as notes;
use onedesk_formats::keys::drill;
use onedesk_formats::{algorithms, envelope, package, plugin, proof, seal, zip, FormatError, Reason, Signing};
use serde_json::{json, Map, Value};

pub fn dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/data")
}

pub fn data(name: &str) -> Vec<u8> {
    std::fs::read(dir().join(name)).unwrap_or_else(|e| panic!("{name}: {e}"))
}

pub fn shared() -> Value {
    serde_json::from_slice(&data("verify-expected.json")).unwrap()
}

/// Which test file checks which samples (by the start of the name).
pub const GROUPS: &[(&str, &[&str])] = &[("samples", &["v1-", "signed-plugin."]), ("samples_v2", &["v2-"]), ("samples_alg", &["alg-"]), ("samples_proof", &["proof-"]), ("samples_rotation", &["rot-"]), ("samples_refs", &["refs-"]), ("samples_hybrid", &["hy-"])];

/// The files in `tests/data` that are not samples (as `tools/odcheck` leaves them out): the answers, and what the
/// samples were made from. Folders hold samples with answers of their own (`readable/`, `tsa/`).
pub const NOT_SAMPLES: &[&str] = &["README.md", "expected.json", "v2-expected.json", "keys.json", "verify-expected.json", "proof-expected.json", "proof-journal.json", "proof-ahead-revocation.json", "proof-witness-expected.json", "rot-expected.json", "refs-expected.json", "hy-keys.json", "hy-expected.json"];

pub fn group_of(name: &str) -> Vec<&'static str> {
    GROUPS.iter().filter(|(_, starts)| starts.iter().any(|s| name.starts_with(s))).map(|(g, _)| *g).collect()
}

/// The sample files in `tests/data`.
pub fn sample_files() -> BTreeSet<String> {
    std::fs::read_dir(dir())
        .unwrap()
        .map(|e| e.unwrap())
        .filter(|e| e.file_type().unwrap().is_file())
        .map(|e| e.file_name().into_string().unwrap())
        .filter(|n| !n.starts_with("._") && !NOT_SAMPLES.contains(&n.as_str()))
        .collect()
}

/// What the reader brings beside a sample (`given`): originals, proofs, cards it keeps.
struct Given {
    originals: Vec<String>,
    proofs: Vec<String>,
    cards: Vec<Person>,
}

fn given(v: Option<&Value>) -> Given {
    let mut g = Given { originals: vec![], proofs: vec![], cards: vec![] };
    let Some(v) = v else { return g };
    let names = |k: &str| v.get(k).map(|x| x.as_array().unwrap().iter().map(|n| n.as_str().unwrap().to_string()).collect()).unwrap_or_default();
    for k in v.as_object().unwrap().keys() {
        assert!(["originals", "proofs", "cards"].contains(&k.as_str()), "given `{k}`: not something these tests know how to bring");
    }
    g.originals = names("originals");
    g.proofs = names("proofs");
    for c in names("cards") {
        let card: Card2 = serde_json::from_slice(&data(&c)).unwrap();
        g.cards.push(Person::open(&card).unwrap_or_else(|e| panic!("card {c}: {e}")));
    }
    g
}

impl Given {
    fn known(&self, root: &str) -> Option<Person> {
        self.cards.iter().find(|p| notes::same(&p.root, root)).cloned()
    }
}

fn refused(e: &Reason) -> Value {
    match e {
        Reason::TooNewAlg(n) => json!({ "status": "tooNew", "what": "alg", "name": n }),
        Reason::TooNew { what, format, known } => json!({ "status": "tooNew", "what": what, "format": format, "known": known }),
        Reason::TooBig => json!({ "status": "tooBig", "reason": "tooBig" }),
        other => json!({ "status": "invalid", "reason": other.code() }),
    }
}

fn err(e: FormatError) -> Value {
    refused(&e.reason)
}

fn signing(s: &Signing) -> Value {
    match s {
        Signing::Valid { fingerprint, by: Some(b), .. } => {
            let mut v = json!({ "status": "valid", "signer": fingerprint, "revokedLater": b.revoked_later, "algs": b.algs, "alsoUnknown": b.also_unknown });
            if !b.member_algs.is_empty() {
                v["memberAlgs"] = json!(b.member_algs); // D805
            }
            v
        }
        Signing::Valid { fingerprint, .. } => json!({ "status": "valid", "signer": fingerprint, "revokedLater": null }),
        Signing::Unsigned => json!({ "status": "unsigned" }),
        Signing::Invalid { why } => refused(why),
    }
}

fn merge(mut a: Value, b: Value) -> Value {
    let (Value::Object(x), Value::Object(y)) = (&mut a, b) else { panic!() };
    for (k, v) in y {
        x.entry(k).or_insert(v);
    }
    a
}

fn card(bytes: &[u8]) -> Value {
    match card2::read_any(bytes) {
        Ok(AnyCard::V1(c)) => json!({ "status": "valid", "format": 1, "signer": c.fingerprint }),
        Ok(AnyCard::V2(p)) => {
            // D920: the devices that open nothing (`receives: false`), as the independent checker lists them.
            let mut none: Vec<String> = p.devices.values().filter(|(c, _)| !c.receives()).map(|(c, _)| c.device.clone()).collect();
            none.sort();
            let mut v = json!({ "status": "valid", "format": 2, "signer": p.root, "kind": p.kind, "devices": p.devices.len(), "revoked": p.revoked.len(), "previous": p.previous.len(), "algs": p.algs, "alsoUnknown": p.also_unknown });
            if !none.is_empty() {
                v["opensNothing"] = json!(none);
            }
            v
        }
        Err(e) => err(e),
    }
}

fn pkg(bytes: &[u8], g: &Given) -> Value {
    let r = match package::read(bytes) {
        Ok(r) => r,
        Err(e) => return err(e),
    };
    let known = |root: &str| g.known(root);
    let mut s = seal::recheck(&r.signing, &known);
    // §26.6: the earliest time the proofs the reader brings give this file.
    let proven = g.proofs.iter().filter_map(|p| proof::check_item(&data(p), bytes, &known).ok()?.not_after(&|_| true)).min();
    // D804: a revocation counts from the earlier of its date and the time the proofs the reader brings give its text.
    let rev_proven = |text: &str| g.proofs.iter().filter_map(|p| proof::check_item(&data(p), text.as_bytes(), &known).ok()?.not_after(&|_| true)).min();
    if let Some(t) = proven {
        s = seal::proven_before_with(&s, t, &known, &rev_proven);
    }
    merge(signing(&s), json!({ "format": r.format, "variant": r.pkg.variant }))
}

fn plugin_package(bytes: &[u8]) -> Value {
    let files: Vec<(String, Vec<u8>)> = match zip::read(bytes, &zip::Limits::plugin(1 << 20)) {
        Ok(e) => e.into_iter().map(|x| (x.name, x.data)).collect(),
        Err(e) => return err(e),
    };
    let id = files.iter().find(|(n, _)| n == "manifest.json").and_then(|(_, d)| serde_json::from_slice::<Value>(d).ok()).and_then(|m| m["id"].as_str().map(String::from));
    merge(signing(&plugin::verify_files(&files)), json!({ "plugin": id }))
}

fn sealed(bytes: &[u8]) -> Value {
    match envelope::header(bytes) {
        // 8-0 §6 (spec §32.2): each item's suite, as written outside.
        Ok((h, _)) => json!({ "status": "sealed", "recipients": h.to.len(), "suites": h.to.iter().map(|t| h.suite_of(t)).collect::<Vec<_>>() }),
        Err(e) => err(e),
    }
}

/// A single signed note on its own (spec §12.5): which one it is, and who signed it.
fn receipt(bytes: &[u8], g: &Given) -> Value {
    let Ok(d) = serde_json::from_slice::<Doc>(bytes) else { return refused(&Reason::BadJson) };
    let ok = |domain: &str, signer: String| json!({ "status": "valid", "receipt": domain, "signer": signer });
    if let Ok(p) = notes::open_pair(&d) {
        return ok(notes::PAIR, p.device());
    }
    if let Ok(c) = notes::open_device(&d) {
        return ok(notes::DEVICE, c.root);
    }
    if let Ok(r) = notes::open_revocation(&d) {
        return ok(notes::REVOKE, r.root);
    }
    if let Ok(r) = notes::open_rotation(&d) {
        return ok(notes::ROTATE, r.old);
    }
    if let Ok(m) = notes::open_membership(&d) {
        return ok(notes::MEMBER, m.org);
    }
    // 8-0 §7.2 (spec §32.3): a later-box request, against its device's certificate in a card the reader brings.
    if let Ok(r) = d.body::<notes::LaterBoxRequest>() {
        if let Some(c) = g.cards.iter().flat_map(|p| p.devices.values()).find(|(c, _)| notes::same(&c.device, &r.device)) {
            return match notes::open_later_box(&d, &c.0) {
                Ok(r) => ok(notes::LATER_BOX, r.device),
                Err(e) => err(e),
            };
        }
    }
    refused(&Reason::BadSignature)
}

/// An algorithm status table (spec §28.4): who signed it, and its items as written.
fn table(bytes: &[u8]) -> Value {
    match algorithms::read(bytes, &|_| None) {
        Ok(r) => merge(signing(&r.signing), json!({ "issued": r.table.issued, "items": r.table.items })),
        Err(e) => err(e),
    }
}

/// A proof record (§26.5), checked against each original the reader brings.
fn proof_record(bytes: &[u8], g: &Given) -> Value {
    let p = match proof::read(bytes) {
        Ok(p) => p,
        Err(e) => return err(e),
    };
    assert!(!g.originals.is_empty(), "a proof record checked without an original: these tests check through `check_item` only");
    let known = |root: &str| g.known(root);
    let mut seen: Option<Value> = None;
    for o in &g.originals {
        let c = match proof::check_item(bytes, &data(o), &known) {
            Ok(c) => c,
            Err(e) => return merge(err(e), json!({ "original": o })),
        };
        let t = c.not_after(&|_| true);
        // Who gave that time: a witness of the innermost layer.
        let witness = c.layers.last().and_then(|l| l.witnesses.iter().find(|w| w.at.is_some() && w.at == t)).and_then(|w| match &w.signing {
            Some(Signing::Valid { fingerprint, .. }) => Some(fingerprint.clone()),
            _ => None,
        });
        // D803: whether each layer's digest covers the original itself, outermost first.
        let covers: Vec<bool> = c.layers.iter().map(|l| l.covers_original).collect();
        let v = json!({ "status": "valid", "root": c.layers[0].root, "layers": c.layers.len(), "leaves": p.leaves.len(), "notAfter": t, "witness": witness, "covers": covers });
        match &seen {
            Some(s) => assert_eq!(s, &v, "{o}: another original of the same record gave another answer"),
            None => seen = Some(v),
        }
    }
    merge(seen.unwrap(), json!({ "originals": g.originals.len() }))
}

/// Everything this library says about a sample, in the shared file's terms.
fn check(name: &str, g: &Given) -> Value {
    let bytes = data(name);
    let ext = name.rsplit('.').next().unwrap();
    match ext {
        "odid" => card(&bytes),
        // 8-0 (spec §13.7, §32.2): a sealed letter is read from the outside, as an envelope.
        "odletter" if matches!(envelope::header(&bytes), Ok(_) | Err(FormatError { reason: Reason::TooNewAlg(_), .. })) => sealed(&bytes),
        "odpack" | "odletter" => pkg(&bytes, g),
        "odplugin" => plugin_package(&bytes),
        "odenv" => sealed(&bytes),
        "odproof" => proof_record(&bytes, g),
        "json" if serde_json::from_slice::<Value>(&bytes).is_ok_and(|v| v.get("seal").is_some()) => table(&bytes),
        "json" => receipt(&bytes, g),
        _ => panic!("{name}: a kind of sample these tests cannot check"),
    }
}

/// The fields `want` names, from `got`; a field `got` does not have is a mismatch, not a pass.
fn compare(name: &str, got: &Value, want: &Map<String, Value>) -> Result<(), String> {
    let mut picked = Map::new();
    for k in want.keys() {
        match got.get(k) {
            Some(v) => {
                picked.insert(k.clone(), v.clone());
            }
            None => return Err(format!("{name}: expected `{k}`, which this library does not give (got {got})")),
        }
    }
    if &picked == want {
        Ok(())
    } else {
        Err(format!("{name}: expected {}, got {}", Value::Object(want.clone()), Value::Object(picked)))
    }
}

/// Checks every sample of `group` (and every `with` case on its files) against the shared file.
pub fn check_group(group: &str) {
    let e = shared();
    let mut bad = vec![];
    let mut n = 0;
    for (name, want) in e["samples"].as_object().unwrap() {
        if !group_of(name).contains(&group) {
            continue;
        }
        let mut want = want.as_object().unwrap().clone();
        let g = given(want.remove("given").as_ref());
        n += 1;
        if let Err(m) = compare(name, &check(name, &g), &want) {
            bad.push(m);
        }
    }
    for case in e["with"].as_array().unwrap() {
        let name = case["file"].as_str().unwrap();
        if !group_of(name).contains(&group) {
            continue;
        }
        let g = given(Some(&case["given"]));
        n += 1;
        if let Err(m) = compare(&format!("{name} with {}", case["given"]), &check(name, &g), case["expect"].as_object().unwrap()) {
            bad.push(m);
        }
    }
    assert!(n > 0, "group {group}: no sample in verify-expected.json");
    assert!(bad.is_empty(), "not as verify-expected.json says:\n{}", bad.join("\n"));
}

/// D790: the samples of `group` that `drill.samples` lists, read with the drill algorithms known (spec §28.7). The
/// switch is per thread: this runs in a thread of its own.
pub fn check_drill_group(group: &'static str) {
    std::thread::spawn(move || {
        drill::enable_here();
        let e = shared();
        let mut bad = vec![];
        let mut n = 0;
        for (name, want) in e["drill"]["samples"].as_object().unwrap() {
            if !group_of(name).contains(&group) {
                continue;
            }
            let mut want = want.as_object().unwrap().clone();
            let g = given(want.remove("given").as_ref());
            n += 1;
            if let Err(m) = compare(&format!("{name} (drill)"), &check(name, &g), &want) {
                bad.push(m);
            }
        }
        assert!(n > 0, "group {group}: no sample in verify-expected.json's drill");
        assert!(bad.is_empty(), "not as verify-expected.json's drill says:\n{}", bad.join("\n"));
    })
    .join()
    .unwrap();
}
