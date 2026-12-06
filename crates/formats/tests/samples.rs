//! Stage 1 §3.9 (rule R7): the files written before stage 1 (`tests/data`, never regenerated) keep reading, keep their
//! signatures, and hold what they held; changing any one byte never gives other content with a valid signature.

mod common;

use common::data;
use onedesk_formats::{card, package, plugin, zip, Signing};
use serde_json::Value;

fn json(name: &str) -> Value {
    serde_json::from_slice(&data(name)).unwrap()
}

fn key(who: &str) -> String {
    json("keys.json")[who]["publicKey"].as_str().unwrap().to_string()
}

const PACKAGES: [&str; 6] = ["v1-teacher.odpack", "v1-student.odpack", "v1-unsigned.odpack", "v1-archive.odpack", "v1-letter.odletter", "v1-reply.odletter"];

/// Who signed a sample, as the shared answers (`verify-expected.json`) say; `None` when it is unsigned.
fn signer(name: &str) -> Option<String> {
    common::shared()["samples"][name]["signer"].as_str().map(String::from)
}

/// D642: every sample checks as `verify-expected.json` says (the same file the independent checker is held to), and
/// that file, the sample folder and the test files' groups agree: nothing left out on either side.
#[test]
fn every_sample_is_in_the_shared_answers_and_each_belongs_to_one_test_file() {
    let e = common::shared();
    let answered: std::collections::BTreeSet<String> = e["samples"].as_object().unwrap().keys().cloned().collect();
    let files = common::sample_files();
    assert_eq!(files.difference(&answered).collect::<Vec<_>>(), Vec::<&String>::new(), "sample files with no answer in verify-expected.json");
    assert_eq!(answered.difference(&files).collect::<Vec<_>>(), Vec::<&String>::new(), "answers for samples that are not in tests/data");
    for name in &answered {
        assert_eq!(common::group_of(name).len(), 1, "{name}: checked by no sample test file, or by more than one");
    }
    for case in e["with"].as_array().unwrap() {
        assert!(answered.contains(case["file"].as_str().unwrap()), "{case}");
    }
    for name in e["drill"]["samples"].as_object().unwrap().keys() {
        assert!(answered.contains(name), "drill: {name} is not a sample");
    }
}

#[test]
fn the_format_1_samples_check_as_the_shared_answers_say() {
    common::check_group("samples");
}

/// What a package holds, as `expected.json` records it.
fn held(r: &package::ReadPackage) -> Value {
    let mut v = serde_json::to_value(&r.pkg).unwrap();
    v.as_object_mut().unwrap().remove("signature");
    v["blobs"] = serde_json::json!(r.blobs.iter().map(|(h, _)| h).collect::<Vec<_>>());
    v
}

#[test]
fn every_format_1_sample_reads_verifies_and_holds_what_it_held() {
    let expected = json("expected.json");
    // Whether each verifies, and who signed it: `the_format_1_samples_check_as_the_shared_answers_say`.
    for name in PACKAGES {
        let r = package::read(&data(name)).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(held(&r), expected[name], "{name}");
    }
    // The tricky text (decimals, non-ASCII, escapes) is what fixes format 1's JSON: it is in the signed teacher edition.
    let t = package::read(&data("v1-teacher.odpack")).unwrap();
    let q1 = t.pkg.resources.iter().find(|r| r.id == expected["ids"]["q1"]).unwrap();
    assert_eq!(q1.body["number"], 1.5);
    assert_eq!(q1.body["big"], 1e21);
    assert!(q1.body["text"].as_str().unwrap().contains("😀 </script>"));
    // The student printing: one sealed field, the image.
    let s = package::read(&data("v1-student.odpack")).unwrap();
    assert_eq!((s.pkg.variant.as_str(), s.pkg.printing, s.pkg.sealed.len(), s.blobs.len()), ("student", 2, 1, 1));
}

#[test]
fn the_card_and_the_plugin_package_are_the_teachers() {
    // keys.json, written with the samples, names the key behind the fingerprint the shared answers give.
    let c = card::read(&data("v1-card.odid")).unwrap();
    assert_eq!(c.public_key, key("teacher"));
    let files: Vec<(String, Vec<u8>)> = zip::read(&data("signed-plugin.odplugin"), &zip::Limits::plugin(1 << 20)).unwrap().into_iter().map(|e| (e.name, e.data)).collect();
    assert!(matches!(plugin::verify_files(&files), Signing::Valid { public_key, .. } if public_key == key("teacher")));
}

/// Each byte changed in turn: refused, or not valid, or read as exactly the same (a byte no check looks at).
#[test]
fn no_changed_byte_reads_as_other_content_with_a_valid_signature() {
    for (name, signer) in PACKAGES.into_iter().filter_map(|n| Some((n, signer(n)?))) {
        let original = data(name);
        let base = package::read(&original).unwrap();
        let base_held = held(&base);
        let mut where_ = std::collections::BTreeMap::new();
        for at in 0..original.len() {
            let mut b = original.clone();
            b[at] ^= 0x01;
            let outcome = match package::read(&b) {
                Err(_) => "refused",
                Ok(r) if !matches!(r.signing, Signing::Valid { .. }) => "not valid",
                Ok(r) => {
                    assert_eq!((held(&r), r.blobs.clone()), (base_held.clone(), base.blobs.clone()), "{name}: byte {at} gave other content with a valid signature");
                    assert!(matches!(&r.signing, Signing::Valid { fingerprint, .. } if *fingerprint == signer), "{name}: byte {at}");
                    "same"
                }
            };
            *where_.entry(outcome).or_insert(0) += 1;
        }
        assert!(where_.get("refused").copied().unwrap_or(0) > 0, "{name}: {where_:?}");
        // The same inside the entries with their CRC made right again (only the signature can catch it then).
        let entries = zip::read(&original, &package::LIMITS).unwrap();
        for (i, e) in entries.iter().enumerate() {
            for at in 0..e.data.len() {
                let mut changed = entries.clone();
                changed[i].data[at] ^= 0x01;
                // Format 1 does not protect keys it does not know (that is why format 2 exists): a byte that turns a
                // key into an unknown one whose value was the default reads as the same content, validly.
                if let Ok(r) = package::read(&zip::write_stored(&changed)) {
                    if matches!(r.signing, Signing::Valid { .. }) {
                        assert_eq!(held(&r), base_held, "{name}: {} byte {at} changed, other content, still valid", e.name);
                    }
                }
            }
        }
    }
    let original = data("v1-card.odid");
    let base = card::read(&original).unwrap();
    for at in 0..original.len() {
        let mut b = original.clone();
        b[at] ^= 0x01;
        if let Ok(c) = card::read(&b) {
            assert_eq!(c, base, "card: byte {at}");
        }
    }
    let original = data("signed-plugin.odplugin");
    let files = |b: &[u8]| zip::read(b, &zip::Limits::plugin(1 << 20)).map(|v| v.into_iter().map(|e| (e.name, e.data)).collect::<Vec<_>>());
    let base = files(&original).unwrap();
    for at in 0..original.len() {
        let mut b = original.clone();
        b[at] ^= 0x01;
        if let Ok(f) = files(&b) {
            if matches!(plugin::verify_files(&f), Signing::Valid { .. }) {
                // `publisher` in signature.json is outside the signature (shown only): everything else is the same.
                let strip = |v: &[(String, Vec<u8>)]| v.iter().filter(|(p, _)| p != "signature.json").cloned().collect::<Vec<_>>();
                assert_eq!(strip(&f), strip(&base), "plugin: byte {at}");
            }
        }
    }
}
