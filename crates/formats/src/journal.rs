//! Journal entries (stage 4 §9.2, 同-14): every change to synced data, one entry per unit and resource, chained per
//! writer and unit by `prev` → `hash`.
//!
//! The hash is SHA-256 of the entry's canonical text without `hash`: keys sorted (by their UTF-8 bytes), no
//! whitespace, strings escaped the way `serde_json` writes them, numbers as `serde_json` writes them. Entries larger
//! than [`PACK_OVER`] bytes are stored deflated ([`pack`] / [`unpack`]); the hash is always of the plain text.
//!
//! **Format 2** (stage 5 §8.1): in a `create` or `set`, each register written (`fields.<name>`) is hashed as
//! `{ "h": <SHA-256 of the value's canonical text>, … }` instead of `{ "v": <value>, … }`. So a value can be left out
//! — the entry then carries only its `h` — and the chain still checks ([`thin`], stage 5 §8.3). Format 1 entries are
//! hashed as they are.

use std::io::{Read, Write};

use serde_json::{Map, Value};
use sha2::{Digest, Sha256};

/// The format version this code writes (`f`); it reads this one and every earlier one.
pub const FORMAT: u64 = 2;

/// The newest format this code reads (stage 7, D746): format 3 is format 2 written in a shared unit, with `mv`
/// (`share::SHARED_FORMAT`); hashed the same way.
pub const READS: u64 = 3;

/// Stored text longer than this is deflated.
pub const PACK_OVER: usize = 1024;

/// What a permanently deleted entry's content becomes (stage 4 §13.3): its hash stays, so the chain still holds.
pub const PURGED: &str = "{\"purged\":true}";

/// The canonical text of `v` (sorted keys, no whitespace).
pub fn canonical(v: &Value) -> String {
    let mut out = String::new();
    write(v, &mut out);
    out
}

fn write(v: &Value, out: &mut String) {
    match v {
        Value::Object(o) => {
            let mut keys: Vec<&String> = o.keys().collect();
            keys.sort_by(|a, b| a.as_bytes().cmp(b.as_bytes()));
            out.push('{');
            for (i, k) in keys.into_iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                out.push_str(&Value::String(k.clone()).to_string());
                out.push(':');
                write(&o[k], out);
            }
            out.push('}');
        }
        Value::Array(a) => {
            out.push('[');
            for (i, x) in a.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write(x, out);
            }
            out.push(']');
        }
        other => out.push_str(&other.to_string()),
    }
}

fn hex(d: &[u8]) -> String {
    d.iter().map(|b| format!("{b:02x}")).collect()
}

/// The `h` of a register's value (format 2): SHA-256 of its canonical text.
pub fn value_hash(v: &Value) -> String {
    hex(&Sha256::digest(canonical(v).as_bytes()))
}

/// Whether `op` carries register values that format 2 hashes by their `h` (and [`thin`] may leave out).
fn hashes_values(op: Option<&str>) -> bool {
    matches!(op, Some("create" | "set"))
}

/// The text the hash is taken of: without `hash`; in format 2, each register's value replaced by its `h`.
fn hashed_form(entry: &Map<String, Value>) -> Value {
    let mut e = entry.clone();
    e.remove("hash");
    let f = e.get("f").and_then(Value::as_u64).unwrap_or(1);
    if f >= 2 && hashes_values(e.get("op").and_then(Value::as_str)) {
        if let Some(Value::Object(fields)) = e.get_mut("fields") {
            for w in fields.values_mut() {
                if let Some(o) = w.as_object_mut() {
                    if let Some(v) = o.remove("v") {
                        o.insert("h".into(), Value::String(value_hash(&v)));
                    }
                }
            }
        }
    }
    Value::Object(e)
}

/// The hash of an entry: SHA-256 (lower-case hex) of its canonical text without the `hash` key (format 2: with each
/// register's value as its `h`).
pub fn hash(entry: &Map<String, Value>) -> String {
    hex(&Sha256::digest(canonical(&hashed_form(entry)).as_bytes()))
}

/// Whether the stored hash of `entry` is right, and every register that carries both a value and its `h` agrees.
pub fn verify(entry: &Map<String, Value>) -> bool {
    if let Some(Value::Object(fields)) = entry.get("fields") {
        for w in fields.values() {
            if let (Some(v), Some(h)) = (w.get("v"), w.get("h").and_then(Value::as_str)) {
                if value_hash(v) != h {
                    return false;
                }
            }
        }
    }
    entry.get("hash").and_then(Value::as_str) == Some(hash(entry).as_str())
}

/// Whether a register of the entry came without its value (left out by [`thin`]).
pub fn thinned(w: &Value) -> bool {
    w.get("v").is_none() && w.get("h").is_some()
}

/// Stage 5 §8.3: leaves out the values that a later `set` in `entries` says it replaced (its `r` names the earlier
/// write's timestamp). `entries` are one writer's, in one unit, oldest first, and go out together. Once the later
/// write is taken the earlier one is no head anywhere, so its value never shows; only the history in between is
/// shorter. (A later write of the same register does not always replace the earlier one: when another copy's newer
/// write had arrived in between, it replaced that one, and the earlier write stays a head — its value is kept.)
/// Format 1 entries, and everything but `set`, are left as they are. Returns how many values it left out.
pub fn thin(entries: &mut [Map<String, Value>]) -> usize {
    use std::collections::{HashMap, HashSet};
    let mut replaced: HashMap<(String, String), HashSet<String>> = HashMap::new();
    let mut n = 0;
    for e in entries.iter_mut().rev() {
        let f = e.get("f").and_then(Value::as_u64).unwrap_or(1);
        let op = e.get("op").and_then(Value::as_str).map(String::from);
        let id = e.get("id").and_then(Value::as_str).unwrap_or_default().to_string();
        let ts = e.get("ts").and_then(Value::as_str).unwrap_or_default().to_string();
        if op.as_deref() != Some("set") {
            continue;
        }
        let Some(Value::Object(fields)) = e.get_mut("fields") else { continue };
        for (k, w) in fields.iter_mut() {
            let key = (id.clone(), k.clone());
            if f >= 2 && replaced.get(&key).is_some_and(|r| r.contains(&ts)) {
                if let Some(o) = w.as_object_mut() {
                    if let Some(v) = o.remove("v") {
                        o.insert("h".into(), Value::String(value_hash(&v)));
                        n += 1;
                    }
                }
            }
            let r = w.get("r").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).map(String::from);
            replaced.entry(key).or_default().extend(r);
        }
    }
    n
}

/// The stored form of an entry's text: `(bytes, packed)`.
pub fn pack(text: &str) -> (Vec<u8>, bool) {
    if text.len() <= PACK_OVER {
        return (text.as_bytes().to_vec(), false);
    }
    let mut e = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::default());
    e.write_all(text.as_bytes()).expect("writes to memory");
    (e.finish().expect("writes to memory"), true)
}

/// The text of a stored entry.
pub fn unpack(bytes: &[u8], packed: bool) -> std::io::Result<String> {
    if !packed {
        return String::from_utf8(bytes.to_vec()).map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e));
    }
    let mut s = String::new();
    flate2::read::DeflateDecoder::new(bytes).read_to_string(&mut s)?;
    Ok(s)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn canonical_text_sorts_keys_at_every_level_and_has_no_spaces() {
        let v = json!({ "b": 1, "a": { "z": [true, null, "x\"y"], "é": 2, "A": 3 } });
        assert_eq!(canonical(&v), r#"{"a":{"A":3,"z":[true,null,"x\"y"],"é":2},"b":1}"#);
    }

    #[test]
    fn the_hash_leaves_out_hash_and_changes_with_any_content() {
        let mut e = json!({ "f": 1, "op": "set", "n": 1 }).as_object().unwrap().clone();
        let h = hash(&e);
        assert_eq!(h.len(), 64);
        e.insert("hash".into(), json!(h));
        assert!(verify(&e));
        e.insert("n".into(), json!(2));
        assert!(!verify(&e));
    }

    fn set(n: u64, id: &str, field: &str, v: Value) -> Map<String, Value> {
        set_r(n, id, field, v, &[])
    }

    fn set_r(n: u64, id: &str, field: &str, v: Value, r: &[u64]) -> Map<String, Value> {
        let r: Vec<String> = r.iter().map(|x| format!("t{x}")).collect();
        let mut e = json!({ "f": 2, "op": "set", "n": n, "ts": format!("t{n}"), "id": id, "fields": { field: { "v": v, "r": r } } }).as_object().unwrap().clone();
        let h = hash(&e);
        e.insert("hash".into(), json!(h));
        e
    }

    #[test]
    fn format_2_hashes_a_value_by_its_hash_so_it_can_be_left_out() {
        let e = set(1, "a", "body.text", json!("a long text"));
        assert!(verify(&e));
        let mut without = e.clone();
        let w = without["fields"]["body.text"].as_object_mut().unwrap();
        let v = w.remove("v").unwrap();
        w.insert("h".into(), json!(value_hash(&v)));
        assert!(verify(&without), "the chain still checks without the value");
        assert!(thinned(&without["fields"]["body.text"]));
        // Another value with the same `h` claimed: refused.
        without["fields"]["body.text"]["v"] = json!("something else");
        assert!(!verify(&without));
        // Format 1 hashes the values themselves.
        let mut old = e.clone();
        old.insert("f".into(), json!(1));
        old.insert("hash".into(), json!(hash(&old)));
        assert!(verify(&old));
        old["fields"]["body.text"]["v"] = json!("changed");
        assert!(!verify(&old));
    }

    #[test]
    fn thinning_leaves_out_only_values_written_again_later() {
        let mut es = vec![
            set(1, "a", "body.text", json!("one")),
            set(2, "a", "name", json!("A")),
            set_r(3, "a", "body.text", json!("two"), &[1]),
            set_r(4, "b", "body.text", json!("other page"), &[1]),
            set_r(5, "a", "body.text", json!("three"), &[3]),
            // Another copy's write (t9) had come in: this one replaced that, not t5, which keeps its value.
            set_r(6, "a", "body.text", json!("four"), &[9]),
        ];
        assert_eq!(thin(&mut es), 2);
        assert!(thinned(&es[0]["fields"]["body.text"]) && thinned(&es[2]["fields"]["body.text"]));
        for i in [1, 3, 4, 5] {
            assert!(!es[i]["fields"].as_object().unwrap().values().any(thinned), "{i}");
        }
        assert!(es.iter().all(verify));
    }

    #[test]
    fn long_entries_are_deflated_and_come_back_whole() {
        let short = "{\"a\":1}";
        assert_eq!(pack(short), (short.as_bytes().to_vec(), false));
        let long = format!("{{\"text\":\"{}\"}}", "same words again ".repeat(200));
        let (bytes, packed) = pack(&long);
        assert!(packed && bytes.len() < long.len() / 4);
        assert_eq!(unpack(&bytes, packed).unwrap(), long);
    }
}
