//! Journal entries, format 1 (stage 4 §9.2, 同-14): every change to synced data, one entry per unit and resource,
//! chained per writer and unit by `prev` → `hash`.
//!
//! The hash is SHA-256 of the entry's canonical text without `hash`: keys sorted (by their UTF-8 bytes), no
//! whitespace, strings escaped the way `serde_json` writes them, numbers as `serde_json` writes them. Entries larger
//! than [`PACK_OVER`] bytes are stored deflated ([`pack`] / [`unpack`]); the hash is always of the plain text.

use std::io::{Read, Write};

use serde_json::{Map, Value};
use sha2::{Digest, Sha256};

/// The format version this code writes and reads (`f`).
pub const FORMAT: u64 = 1;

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

/// The hash of an entry: SHA-256 (lower-case hex) of its canonical text without the `hash` key.
pub fn hash(entry: &Map<String, Value>) -> String {
    let mut e = entry.clone();
    e.remove("hash");
    let digest = Sha256::digest(canonical(&Value::Object(e)).as_bytes());
    digest.iter().map(|b| format!("{b:02x}")).collect()
}

/// Whether the stored hash of `entry` is right.
pub fn verify(entry: &Map<String, Value>) -> bool {
    entry.get("hash").and_then(Value::as_str) == Some(hash(entry).as_str())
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
