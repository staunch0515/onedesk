//! D828 (spec §9.2, §9.3.1): two unsigned packages whose references point across books. `refs-b.odpack` (“Clock”)
//! refers to pages of `refs-a.odpack` (“Units”) and of a book that is in neither (“Calendar”), and carries what each
//! target outside it is (`targets`); `refs-expected.json` says where each reference must point after importing b, then
//! a, then with the reader's switch on and off again (the kernel's `packages.rs` test imports them and holds the kernel
//! to it). Written once by `write_reference_samples` (run by hand,
//! `cargo test -p onedesk-formats --test samples_refs -- --ignored`), then never again (rule R7).

mod common;

use std::collections::BTreeMap;
use std::path::PathBuf;

use onedesk_formats::package::{self, JsonMap, PackPlace, PackRow, PackTarget, PackageFile};
use serde_json::{json, Value};

fn dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/data")
}
fn data(name: &str) -> Vec<u8> {
    std::fs::read(dir().join(name)).unwrap_or_else(|e| panic!("{name}: {e}"))
}

const PUBLISHER: &str = "5a3e0c1d2b4f60718293a4b5c6d7e8f9";
const A: [&str; 4] = ["a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0", "a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1", "a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2", "a3a3a3a3a3a3a3a3a3a3a3a3a3a3a3a3"];
/// “Hours” as it was when b was published: another printing of a gave it a new id.
const OLD_HOURS: &str = "a4a4a4a4a4a4a4a4a4a4a4a4a4a4a4a4";
const B: [&str; 4] = ["b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0", "b1b1b1b1b1b1b1b1b1b1b1b1b1b1b1b1", "b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2", "b3b3b3b3b3b3b3b3b3b3b3b3b3b3b3b3"];
const CALENDAR: &str = "c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0";
const DAYS: &str = "c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1";

fn row(id: &str, kind: &str, parent: Option<&str>, pos: i64, name: &str, text: Option<&str>, links: &[(&str, &str)]) -> PackRow {
    let mut body = JsonMap::new();
    if let Some(t) = text {
        body.insert("text".into(), json!(t));
    }
    PackRow {
        id: id.into(),
        kind: format!("test.sample:{kind}"),
        parent: parent.map(Into::into),
        pos,
        name: name.into(),
        description: String::new(),
        tags: vec![],
        body,
        links: links.iter().map(|(a, b)| ((*a).into(), (*b).into())).collect(),
    }
}

fn pkg(root: &str, title: &str, resources: Vec<PackRow>, targets: BTreeMap<String, PackTarget>) -> PackageFile {
    PackageFile {
        format: 2,
        publisher: PUBLISHER.into(),
        publisher_name: "Sample Publisher 样本".into(),
        root: root.into(),
        title: title.into(),
        edition: 1,
        printing: 1,
        variant: "teacher".into(),
        published_at: 1_796_500_000_000,
        resources,
        sealed: vec![],
        publisher_key: None,
        signature: None,
        letter: None,
        requires: vec![],
        starter: false,
        changed: None,
        targets,
    }
}

fn units(name: &str) -> PackTarget {
    PackTarget {
        name: name.into(),
        place: Some(PackPlace { root: A[0].into(), title: "Units 单位".into(), publisher: Some(PUBLISHER.into()), publisher_name: Some("Sample Publisher 样本".into()), edition: Some(1) }),
    }
}

#[test]
#[ignore = "writes tests/data once; never run again (rule R7)"]
fn write_reference_samples() {
    let a = pkg(
        A[0],
        "Units 单位",
        vec![row(A[0], "shelf", None, 0, "Units 单位", None, &[]), row(A[1], "page", Some(A[0]), 0, "Seconds", Some(""), &[]), row(A[2], "page", Some(A[0]), 1, "Minutes", Some(""), &[]), row(A[3], "page", Some(A[0]), 2, "Hours", Some(""), &[])],
        BTreeMap::new(),
    );
    let text = "[[Seconds]], [[Minutes]], [[Hours]] and [[Days]]; the [[Hands]].";
    let links = [("Seconds", A[1]), ("Minutes", A[2]), ("Hours", OLD_HOURS), ("Days", DAYS), ("Hands", B[2])];
    let targets = BTreeMap::from([
        (A[1].to_string(), units("Seconds")),
        (A[2].to_string(), units("Minutes")),
        (OLD_HOURS.to_string(), units("Hours")),
        (DAYS.to_string(), PackTarget { name: "Days".into(), place: Some(PackPlace { root: CALENDAR.into(), title: "Calendar 日历".into(), ..Default::default() }) }),
    ]);
    let b = pkg(
        B[0],
        "Clock 钟表",
        vec![row(B[0], "shelf", None, 0, "Clock 钟表", None, &[]), row(B[1], "page", Some(B[0]), 0, "Reading the clock", Some(text), &links), row(B[2], "page", Some(B[0]), 1, "Hands", Some(""), &[]), row(B[3], "page", Some(B[0]), 2, "Days", Some(""), &[])],
        targets,
    );
    std::fs::write(dir().join("refs-a.odpack"), package::write(&a, &[], None).unwrap()).unwrap();
    std::fs::write(dir().join("refs-b.odpack"), package::write(&b, &[], None).unwrap()).unwrap();
    let away_units = |name: &str| json!({ "name": name, "title": "Units 单位", "publisherName": "Sample Publisher 样本", "edition": 1 });
    let waiting = json!({ "Seconds": null, "Minutes": null, "Hours": null, "Days": null, "Hands": B[2] });
    let after_a = json!({ "Seconds": A[1], "Minutes": A[2], "Hours": A[3], "Days": null, "Hands": B[2] });
    let guessed = json!({ "Seconds": A[1], "Minutes": A[2], "Hours": A[3], "Days": B[3], "Hands": B[2] });
    let expected = json!({
        "note": "Where each reference in the body of “Reading the clock” (refs-b.odpack) points after each step (spec §9.3.1). The steps run in order in one workspace that has nothing else. `null`: waits (shown broken, with `away`, what refs-b.odpack's `targets` says). “Hours” connects by name inside the copy of “Units” (step 2: its id is not there); “Days” never takes the namesake in “Clock” unless the reader's switch is on (step 3).",
        "source": B[1],
        "field": "body.text",
        "root": B[0],
        "steps": [
            { "do": "import", "file": "refs-b.odpack", "refs": waiting,
              "away": { "Seconds": away_units("Seconds"), "Minutes": away_units("Minutes"), "Hours": away_units("Hours"), "Days": { "name": "Days", "title": "Calendar 日历" } },
              "unmatched": [{ "title": "Calendar 日历", "count": 1 }, { "title": "Units 单位", "publisherName": "Sample Publisher 样本", "count": 3 }] },
            { "do": "import", "file": "refs-a.odpack", "refs": after_a },
            { "do": "guess", "guess": true, "refs": guessed },
            { "do": "guess", "guess": false, "refs": after_a },
        ],
    });
    std::fs::write(dir().join("refs-expected.json"), serde_json::to_vec_pretty(&expected).unwrap()).unwrap();
}

/// D642: both read as unsigned format-2 packages, as the shared answers say.
#[test]
fn the_reference_samples_read_as_the_shared_answers_say() {
    common::check_group("samples_refs");
}

/// What the format library reads from `refs-b.odpack` is what `refs-expected.json` relies on: each reference's id in
/// `links`, and a description in `targets` for each one outside the package.
#[test]
fn the_reference_sample_carries_links_and_targets() {
    let b = package::read(&data("refs-b.odpack")).unwrap().pkg;
    let e: Value = serde_json::from_slice(&data("refs-expected.json")).unwrap();
    let page = b.resources.iter().find(|r| r.id == e["source"]).unwrap();
    let inside: Vec<&str> = b.resources.iter().map(|r| r.id.as_str()).collect();
    for (text, id) in &page.links {
        assert!(page.body["text"].as_str().unwrap().contains(&format!("[[{text}]]")));
        assert_eq!(b.targets.contains_key(id), !inside.contains(&id.as_str()), "{text}: described only when outside");
    }
    let away = e["steps"][0]["away"].as_object().unwrap();
    for (text, want) in away {
        let t = &b.targets[&page.links[text]];
        let p = t.place.as_ref().unwrap();
        assert_eq!((t.name.as_str(), p.title.as_str()), (want["name"].as_str().unwrap(), want["title"].as_str().unwrap()));
    }
    let a = package::read(&data("refs-a.odpack")).unwrap().pkg;
    assert!(a.targets.is_empty() && a.resources.iter().all(|r| r.links.is_empty()));
}
