//! Spec §21 (stage 5, D906, D891): a sample sync box, so a reader written from the spec (`tools/odcheck --box`) and
//! this format library read the same files. One person with one device "Mac" (writer `a1b2c3d4e5f60718`): a workspace
//! unit and a book unit, their key files (the workspace's with the X-Wing lock, the book's with the first generation),
//! `tips`, `seen` (the workspace's with `want`, §21.5), log segments, and three checkpoints (§21.12): the oldest is
//! complete; the next lists a snapshot that is not there; the newest has a snapshot whose hash is not the listed one.
//! So the newest complete checkpoint is the oldest. A cloud drive's conflict copy is there too and is not looked at.
//! The device's receiving keys are public sample keys (`box/keys.json`). Written once by `write_box_sample`
//! (`cargo test -p onedesk-formats --test samples_box -- --ignored`), then never again (rule R7); what a reader must
//! find is `box/expected.json`.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use onedesk_formats::boxfile::{self, BoxInfo, Checkpoint, CheckpointUnit, Seen, Tips, UnitKey};
use onedesk_formats::card2::{self, AnyCard, Card2, CardBody, Person};
use onedesk_formats::doc::Doc;
use onedesk_formats::envelope::{self, BoxOpener, Recipient, SUITE, XWING};
use onedesk_formats::identity::{self as notes, DeviceCert};
use onedesk_formats::keys::{self, hex, unhex, Signer};
use onedesk_formats::seal::Sealer;
use onedesk_formats::{journal, FormatError, Reason, Signing};
use serde_json::{json, Map, Value};

fn dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/data/box")
}
fn box_dir() -> PathBuf {
    dir().join("sample")
}

const AT: i64 = 1_797_600_000_000;
const W: &str = "a1b2c3d4e5f60718";
const WS: &str = "ws-sample-0001";
const BOOK: &str = "book-sample-0001";

/* ------------------------------------------------------------------ writing, once */

struct Ed(ed25519_dalek::SigningKey);
impl Ed {
    fn random() -> Ed {
        let mut s = [0u8; 32];
        getrandom::fill(&mut s).unwrap();
        Ed(ed25519_dalek::SigningKey::from_bytes(&s))
    }
    fn fp(&self) -> String {
        keys::fingerprint(&self.public_key()).unwrap()
    }
}
impl Signer for Ed {
    fn public_key(&self) -> String {
        hex(self.0.verifying_key().as_bytes())
    }
    fn name(&self) -> String {
        "样本".into()
    }
    fn sign(&self, m: &[u8]) -> Result<String, FormatError> {
        use ed25519_dalek::Signer as _;
        Ok(hex(&self.0.sign(m).to_bytes()))
    }
}

struct Dev<'a> {
    key: &'a Ed,
    cert: Doc,
    card: Card2,
}
impl Sealer for Dev<'_> {
    fn device(&self) -> &Doc {
        &self.cert
    }
    fn card(&self) -> &Card2 {
        &self.card
    }
    fn member(&self) -> Option<(&Doc, &Card2)> {
        None
    }
    fn name(&self) -> String {
        "样本".into()
    }
    fn now(&self) -> i64 {
        AT
    }
    fn sign(&self, m: &[u8]) -> Result<String, FormatError> {
        self.key.sign(m)
    }
}

/// A time of the box's names: milliseconds, 16 hex digits (§21.1).
fn name_ts(ms: i64) -> String {
    format!("{ms:016x}")
}

/// An entry's clock (§20.1): 12 hex digits of milliseconds, 4 of a counter, the writer.
fn entry_ts(ms: i64, count: u16) -> String {
    format!("{ms:012x}{count:04x}-{W}")
}

/// Entries of one unit, chained and hashed (§20.3).
fn chain(unit: &str, person: &str, device: &str, bodies: Vec<Value>) -> Vec<Value> {
    let mut prev = String::new();
    let mut out = Vec::new();
    for (i, body) in bodies.into_iter().enumerate() {
        let n = i as i64 + 1;
        let mut e: Map<String, Value> = body.as_object().unwrap().clone();
        e.insert("f".into(), json!(journal::FORMAT));
        e.insert("unit".into(), json!(unit));
        e.insert("w".into(), json!(W));
        e.insert("n".into(), json!(n));
        e.insert("ts".into(), json!(entry_ts(AT + n * 1000, 0)));
        e.insert("prev".into(), json!(prev));
        e.insert("commit".into(), json!(format!("c{unit}-{n}")));
        e.insert("by".into(), json!({ "person": person, "device": device, "actor": "user" }));
        let h = journal::hash(&e);
        e.insert("hash".into(), json!(h));
        prev = h;
        out.push(Value::Object(e));
    }
    out
}

fn snapshot(unit: &str, ts: &str, entries: &[Value], upto: usize, rows: Value) -> Value {
    json!({
        "f": 1, "unit": unit, "writer": W, "ts": ts,
        "vector": { W: upto }, "tails": { W: entries[upto - 1]["hash"] },
        "rows": rows, "heads": [], "replaced": [], "purged": [], "aux": [],
    })
}

fn row(id: &str, kind: &str, parent: Option<&str>, name: &str, unit_root: bool) -> Value {
    let mut r = json!({
        "id": id, "kind": kind, "pluginVersion": "1.0.0", "tree": "main", "parentId": parent, "ord": 1.0, "name": name,
        "description": "", "tags": [], "body": {}, "origin": "local", "originRef": null, "state": "active", "rev": 1,
        "createdAt": AT, "createdBy": "user", "updatedAt": AT, "updatedBy": "user", "deletedAt": null,
    });
    if unit_root {
        r["unitRoot"] = json!(true);
    }
    r
}

fn put(path: &str, bytes: &[u8]) {
    let p = box_dir().join(path);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, bytes).unwrap();
}

#[test]
#[ignore = "writes tests/data/box once; never run again (rule R7)"]
fn write_box_sample() {
    let (root, mac) = (Ed::random(), Ed::random());
    // Public sample receiving keys: fixed, so anyone can open the sample.
    let box1: [u8; 32] = core::array::from_fn(|i| 0x21 + i as u8);
    let xw: [u8; 32] = core::array::from_fn(|i| 0x61 + i as u8);
    let pub1 = envelope::box_public_of(SUITE, &box1).unwrap();
    let xpub = envelope::box_public_of(XWING, &xw).unwrap();
    let mut c = DeviceCert { root: root.fp(), root_key: root.public_key(), device: mac.fp(), name: "Mac".into(), sign_key: mac.public_key(), box_key: pub1.clone(), since: AT, issued: AT, former_ids: vec![], ..Default::default() };
    c.set_box_keys(std::slice::from_ref(&xpub));
    let cert = Doc::make(&c, notes::DEVICE, &root).unwrap();
    let body = CardBody { kind: "person".into(), name: "样本".into(), serial: 1, updated_at: AT, devices: vec![cert.clone()], ..Default::default() };
    let card = card2::make(&root, &body).unwrap();
    std::fs::create_dir_all(box_dir()).unwrap();
    std::fs::write(dir().join("card.odid"), card2::to_bytes(&card)).unwrap();
    let dev = Dev { key: &mac, cert, card };
    let (person, device) = (root.fp(), mac.fp());

    // Book keys (epoch 1), fixed so the expected file can name them.
    let ws_key = UnitKey { epoch: 1, key: core::array::from_fn(|i| 0x01 + i as u8), names: core::array::from_fn(|i| 0x41 + i as u8) };
    let book_key = UnitKey { epoch: 1, key: core::array::from_fn(|i| 0x81 + i as u8), names: core::array::from_fn(|i| 0xc1 + i as u8) };
    let compact = notes::compact(&device);
    put(&format!("{WS}/keys/000001-{W}-{compact}"), &boxfile::key_file(&dev, WS, &ws_key, &Recipient { device: &device, root: &person, suite: XWING, box_key: &xpub }).unwrap());
    put(&format!("{BOOK}/keys/000001-{W}-{compact}"), &boxfile::key_file(&dev, BOOK, &book_key, &Recipient { device: &device, root: &person, suite: SUITE, box_key: &pub1 }).unwrap());

    put("box.json", &serde_json::to_vec(&BoxInfo { format: 1, workspace: WS.into(), box_id: "box-resource-0001".into(), created: name_ts(AT) }).unwrap());

    let ws_entries = chain(WS, &person, &device, vec![json!({ "op": "aux", "what": "name", "data": "样本工作区" }), json!({ "op": "place", "id": BOOK, "parent": null, "ord": 1.0, "r": [] })]);
    let book_entries = chain(
        BOOK,
        &person,
        &device,
        vec![
            json!({ "op": "create", "id": BOOK, "kind": "x:book", "pluginVersion": "1.0.0", "tree": "main", "unitRoot": true, "fields": { "name": { "v": "样本书", "r": [] } }, "place": { "parent": null, "ord": 1.0 } }),
            json!({ "op": "set", "id": BOOK, "fields": { "name": { "v": "样本书（改）", "r": [entry_ts(AT + 1000, 0)] } } }),
        ],
    );
    let segment = |unit: &str, entries: &[Value]| boxfile::Segment { f: journal::FORMAT, unit: unit.into(), w: W.into(), from: 1, to: entries.len() as i64, entries: entries.to_vec() };
    for (unit, entries, key) in [(WS, &ws_entries, &ws_key), (BOOK, &book_entries, &book_key)] {
        let path = boxfile::segment_path(unit, W, 1, entries.len() as i64);
        put(&path, &boxfile::seal_file(&dev, key, &path, &serde_json::to_vec(&segment(unit, entries)).unwrap()).unwrap());
    }
    let tips = Tips { f: 1, w: W.into(), device: device.clone(), at: (AT + 9000).to_string(), wrote: BTreeMap::from([(WS.to_string(), 2), (BOOK.to_string(), 2)]), acks: vec![], moved: None };
    let path = format!("tips/{W}");
    put(&path, &boxfile::seal_file(&dev, &ws_key, &path, &serde_json::to_vec(&tips).unwrap()).unwrap());

    // Three sets of snapshots and their checkpoints: t1 whole; t2 missing the book's snapshot; t3 with the book's
    // snapshot not the one listed.
    let (t1, t2, t3) = (name_ts(AT + 3000), name_ts(AT + 5000), name_ts(AT + 7000));
    let snaps = |ts: &str| -> Vec<(&str, UnitKey, Value, Value)> {
        vec![
            (WS, ws_key.clone(), snapshot(WS, ts, &ws_entries, 1, json!([])), json!({ W: 1 })),
            (BOOK, book_key.clone(), snapshot(BOOK, ts, &book_entries, 1, json!([row(BOOK, "x:book", None, "样本书", true)])), json!({ W: 1 })),
        ]
    };
    for (ts, missing, wrong) in [(&t1, false, false), (&t2, true, false), (&t3, false, true)] {
        let mut units = BTreeMap::new();
        for (unit, key, snap, vector) in snaps(ts) {
            let path = format!("{unit}/snap/{ts}-{W}");
            let bytes = boxfile::seal_file(&dev, &key, &path, &serde_json::to_vec(&snap).unwrap()).unwrap();
            let mut hash = keys::sha256_hex(&bytes);
            if unit == BOOK && wrong {
                hash = keys::sha256_hex(b"not the file that is there");
            }
            if !(unit == BOOK && missing) {
                put(&path, &bytes);
            }
            units.insert(unit.to_string(), CheckpointUnit { epoch: 1, hash, vector: serde_json::from_value(vector).unwrap() });
        }
        let id = format!("{ts}-{W}");
        let ck = Checkpoint { f: 1, id: id.clone(), w: W.into(), at: (AT + 8000).to_string(), units, absent: BTreeMap::from([("book-later-0001".to_string(), "empty".to_string())]) };
        let path = boxfile::checkpoint_path(ts, W);
        put(&path, &boxfile::seal_file(&dev, &ws_key, &path, &serde_json::to_vec(&ck).unwrap()).unwrap());
    }
    // A cloud drive's conflict copy of the newest checkpoint: not OneDesk's name, never read (§21.1).
    put(&format!("ckpt/{t3}-{W} (1)"), b"conflict copy");

    // seen: the workspace's waits for a set later than t3 (§21.5 `want`); the book's carries a self-check.
    let want = format!("{t3}-~");
    let ws_seen = Seen { f: 1, w: W.into(), at: (AT + 9000).to_string(), seen: BTreeMap::from([(W.to_string(), 2)]), check: None, snap: None, want: Some(want.clone()) };
    let all = BTreeMap::from([(format!("{BOOK}/{W}"), 2), (format!("{WS}/{W}"), 2)]);
    let book_seen = Seen { f: 1, w: W.into(), at: (AT + 9000).to_string(), seen: BTreeMap::from([(W.to_string(), 2)]), check: Some(boxfile::Check { vector: boxfile::vector_hash(&all), digest: keys::sha256_hex(b"sample content digest") }), snap: None, want: None };
    for (unit, seen, key) in [(WS, &ws_seen, &ws_key), (BOOK, &book_seen, &book_key)] {
        let path = format!("{unit}/seen/{W}");
        put(&path, &boxfile::seal_file(&dev, key, &path, &serde_json::to_vec(seen).unwrap()).unwrap());
    }

    let keys = json!({
        "note": "Public sample receiving keys of the sample sync box (spec §21), written once on 2026-12-17. Only for this sample: anyone can read them, nothing else opens with them. Each is the private key as spec §32.1 says (32 bytes, hex; for X-Wing the seed). The same shape as hy-keys.json.",
        "person": person,
        "devices": { device.clone(): { "name": "Mac", "keys": { SUITE: hex(&box1), XWING: hex(&xw) } } },
    });
    std::fs::write(dir().join("keys.json"), serde_json::to_vec_pretty(&keys).unwrap()).unwrap();
    let ck = |ts: &str| format!("{ts}-{W}");
    let exp = json!({
        "note": "What a reader of spec §21 must find in sample/ with card.odid and keys.json (opening as the device below). Checkpoints newest first; `complete` per §21.12, `why` names what is wrong. The newest complete one is `load`.",
        "box": "sample",
        "workspace": WS,
        "person": person,
        "device": device,
        "writer": W,
        "units": {
            WS: { "epoch": 1, "keySuite": XWING, "key": hex(&ws_key.key), "names": hex(&ws_key.names), "entries": 2, "seen": { W: 2 }, "want": want },
            BOOK: { "epoch": 1, "keySuite": SUITE, "key": hex(&book_key.key), "names": hex(&book_key.names), "entries": 2, "seen": { W: 2 } },
        },
        "tips": { W: { WS: 2, BOOK: 2 } },
        "checkpoints": [
            { "id": ck(&t3), "complete": false, "why": "hash", "unit": BOOK },
            { "id": ck(&t2), "complete": false, "why": "missing", "unit": BOOK },
            { "id": ck(&t1), "complete": true, "vectors": { WS: { W: 1 }, BOOK: { W: 1 } }, "absent": { "book-later-0001": "empty" } },
        ],
        "load": ck(&t1),
        "ignored": [format!("ckpt/{t3}-{W} (1)")],
    });
    std::fs::write(dir().join("expected.json"), serde_json::to_vec_pretty(&exp).unwrap()).unwrap();
}

/* ------------------------------------------------------------------ reading */

fn expected() -> Value {
    serde_json::from_slice(&std::fs::read(dir().join("expected.json")).unwrap()).unwrap()
}

fn person() -> Person {
    match card2::read_any(&std::fs::read(dir().join("card.odid")).unwrap()).unwrap() {
        AnyCard::V2(p) => p,
        AnyCard::V1(_) => panic!("format 2"),
    }
}

struct Opener(String, Vec<(String, [u8; 32])>);
impl BoxOpener for Opener {
    fn device(&self) -> String {
        self.0.clone()
    }
    fn open(&self, suite: &str, enc: &[u8], ct: &[u8], info: &[u8], aad: &[u8]) -> Result<Vec<u8>, FormatError> {
        self.1.iter().filter(|(s, _)| s == suite).find_map(|(s, k)| envelope::open_with_suite(s, k, enc, ct, info, aad).ok()).ok_or(Reason::BadSignature.into())
    }
}

fn opener(device: &str) -> Opener {
    let k: Value = serde_json::from_slice(&std::fs::read(dir().join("keys.json")).unwrap()).unwrap();
    let keys = k["devices"][device]["keys"].as_object().unwrap().iter().map(|(s, h)| (s.clone(), unhex(h.as_str().unwrap()).unwrap().try_into().unwrap())).collect();
    Opener(device.into(), keys)
}

/// Every file of the box, by its name in the box (`/` between parts).
fn files(root: &Path) -> Vec<String> {
    fn walk(base: &Path, d: &Path, out: &mut Vec<String>) {
        for e in std::fs::read_dir(d).unwrap() {
            let e = e.unwrap();
            if e.file_name().to_string_lossy().starts_with("._") {
                // macOS's files on the exFAT disk the repository is on; never part of the sample.
                continue;
            }
            if e.file_type().unwrap().is_dir() {
                walk(base, &e.path(), out);
            } else {
                out.push(e.path().strip_prefix(base).unwrap().to_string_lossy().replace('\\', "/"));
            }
        }
    }
    let mut v = Vec::new();
    walk(root, root, &mut v);
    v.sort();
    v
}

fn read(name: &str) -> Option<Vec<u8>> {
    std::fs::read(box_dir().join(name)).ok()
}

/// Read as §21.10 says, with the format library: what the box holds, in the shape of `expected.json`.
fn read_box() -> Value {
    let e = expected();
    let device = e["device"].as_str().unwrap();
    let p = person();
    let known = move |root: &str| Some(p.clone()).filter(|p| notes::same(&p.root, root));
    let names = files(&box_dir());
    let ignored: Vec<&String> = names.iter().filter(|n| !boxfile::is_ours(n)).collect();
    let ours: Vec<&String> = names.iter().filter(|n| boxfile::is_ours(n)).collect();
    let info: BoxInfo = serde_json::from_slice(&read("box.json").unwrap()).unwrap();

    // Step 2: the book keys for this device.
    let me = notes::compact(device);
    let mut keys_of: BTreeMap<String, UnitKey> = BTreeMap::new();
    let mut units = serde_json::Map::new();
    for n in ours.iter().filter(|n| n.split('/').nth(1) == Some("keys") && n.ends_with(&format!("-{me}"))) {
        let unit = n.split('/').next().unwrap();
        let bytes = read(n).unwrap();
        let (_, suite) = envelope::open_saying(&bytes, &opener(device)).unwrap();
        let (k, _, signing) = boxfile::open_key_file(&bytes, unit, &opener(device), &known).unwrap();
        assert!(matches!(signing, Signing::Valid { .. }), "{n}: {signing:?}");
        units.insert(unit.into(), json!({ "epoch": k.epoch, "keySuite": suite, "key": hex(&k.key), "names": hex(&k.names) }));
        keys_of.insert(unit.into(), k);
    }
    let open = |unit: &str, name: &str, bytes: &[u8]| -> Result<Value, FormatError> {
        let (_, signing, payload) = boxfile::open_file(&keys_of[unit], name, bytes, &known)?;
        assert!(matches!(signing, Signing::Valid { .. }), "{name}: {signing:?}");
        Ok(serde_json::from_slice(&payload).unwrap())
    };

    // Step 3: tips.
    let mut tips = serde_json::Map::new();
    for n in ours.iter().filter(|n| n.starts_with("tips/")) {
        let t: Tips = serde_json::from_value(open(&info.workspace, n, &read(n).unwrap()).unwrap()).unwrap();
        assert_eq!(t.w, n["tips/".len()..]);
        tips.insert(t.w.clone(), json!(t.wrote));
    }

    // Segments, chains checked (§21.6, §20.3), and seen.
    for (unit, u) in units.iter_mut() {
        let mut count = 0;
        for n in ours.iter().filter(|n| n.starts_with(&format!("{unit}/log/"))) {
            let s: boxfile::Segment = serde_json::from_value(open(unit, n, &read(n).unwrap()).unwrap()).unwrap();
            assert_eq!(boxfile::segment_range(n), Some((s.from, s.to)));
            let mut prev = String::new();
            for (i, entry) in s.entries.iter().enumerate() {
                let m = entry.as_object().unwrap();
                assert!(journal::verify(m), "{n}: entry {i}");
                assert_eq!(m["prev"].as_str().unwrap(), prev);
                assert_eq!(m["n"].as_i64().unwrap(), s.from + i as i64);
                prev = m["hash"].as_str().unwrap().to_string();
                count += 1;
            }
        }
        u["entries"] = json!(count);
        for n in ours.iter().filter(|n| n.starts_with(&format!("{unit}/seen/"))) {
            let s: Seen = serde_json::from_value(open(unit, n, &read(n).unwrap()).unwrap()).unwrap();
            u["seen"] = json!(s.seen);
            if let Some(w) = s.want {
                u["want"] = json!(w);
            }
        }
    }

    // Step 4: checkpoints, newest first; complete as §21.12 says (as the kernel's `load_checkpoint` checks them).
    let mut cks: Vec<&String> = ours.iter().copied().filter(|n| n.starts_with("ckpt/") && n.matches('/').count() == 1).collect();
    cks.sort();
    cks.reverse();
    let mut list = Vec::new();
    let mut load = Value::Null;
    for n in cks {
        let id = &n["ckpt/".len()..];
        let ck: Checkpoint = serde_json::from_value(open(&info.workspace, n, &read(n).unwrap()).unwrap()).unwrap();
        assert!(ck.f <= 1 && ck.id == id, "{n}");
        let (ts, w) = ck.id.split_once('-').unwrap();
        let mut why = None;
        for (unit, cu) in &ck.units {
            let path = format!("{unit}/snap/{ts}-{w}");
            match read(&path) {
                None => why = Some(("missing", unit)),
                Some(b) if keys::sha256_hex(&b) != cu.hash => why = Some(("hash", unit)),
                Some(b) => {
                    let s = open(unit, &path, &b).unwrap();
                    assert_eq!((s["unit"].as_str(), s["ts"].as_str(), s["writer"].as_str()), (Some(unit.as_str()), Some(ts), Some(w)));
                    assert_eq!(s["vector"], json!(cu.vector));
                    assert_eq!(boxfile::epoch_of(&b).unwrap(), cu.epoch);
                }
            }
            if why.is_some() {
                break;
            }
        }
        match why {
            Some((what, unit)) => list.push(json!({ "id": id, "complete": false, "why": what, "unit": unit })),
            None => {
                let vectors: BTreeMap<&String, &BTreeMap<String, i64>> = ck.units.iter().map(|(u, cu)| (u, &cu.vector)).collect();
                list.push(json!({ "id": id, "complete": true, "vectors": vectors, "absent": ck.absent }));
                if load.is_null() {
                    load = json!(id);
                }
            }
        }
    }
    json!({
        "box": "sample", "workspace": info.workspace, "person": e["person"], "device": device, "writer": e["writer"],
        "units": units, "tips": tips, "checkpoints": list, "load": load, "ignored": ignored,
    })
}

/// The format library reads the sample box as `box/expected.json` says (the same file `tools/odcheck --box` is held to).
#[test]
fn the_sample_box_reads_as_expected() {
    let got = read_box();
    let e = expected();
    let mut e = e.as_object().unwrap().clone();
    e.remove("note");
    assert_eq!(got, Value::Object(e));
}
