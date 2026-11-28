//! Crockford Base32 (stage 2 §6.7, §6.8, §8.3): `0-9` and `A-Z` without `I L O U`, so a code read aloud or copied by
//! hand is hard to get wrong. Used for recovery codes, login check codes and identity numbers. Not encryption.

pub const ALPHABET: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";

/// The first `chars` × 5 bits of `bytes` (missing bits are 0), as Crockford Base32.
pub fn encode_bits(bytes: &[u8], chars: usize) -> String {
    let bit = |i: usize| -> u8 { bytes.get(i / 8).map(|b| (b >> (7 - i % 8)) & 1).unwrap_or(0) };
    (0..chars)
        .map(|c| {
            let v = (0..5).fold(0u8, |acc, k| (acc << 1) | bit(c * 5 + k));
            ALPHABET[v as usize] as char
        })
        .collect()
}

/// The value of one character as people type it: either case; `I`, `L` read as 1, `O` as 0. `None`: not a code letter.
pub fn value(c: char) -> Option<u8> {
    let c = match c.to_ascii_uppercase() {
        'I' | 'L' => '1',
        'O' => '0',
        x => x,
    };
    ALPHABET.iter().position(|&a| a as char == c).map(|p| p as u8)
}

/// Text as people type it, made canonical: spaces and dashes dropped, look-alikes mapped. `None` when another
/// character is in it.
pub fn normalize(text: &str) -> Option<String> {
    text.chars().filter(|c| !c.is_whitespace() && *c != '-').map(|c| value(c).map(|v| ALPHABET[v as usize] as char)).collect()
}

/// Bytes from canonical Base32 (`chars.len() * 5` bits; a last partial byte is dropped).
pub fn decode_bits(text: &str) -> Option<Vec<u8>> {
    let vals: Vec<u8> = text.chars().map(value).collect::<Option<_>>()?;
    let bits = vals.len() * 5;
    let mut out = vec![0u8; bits / 8];
    for i in 0..(bits / 8) * 8 {
        let v = vals[i / 5];
        let b = (v >> (4 - i % 5)) & 1;
        out[i / 8] |= b << (7 - i % 8);
    }
    Some(out)
}

/// `ABCD-EFGH-…`: groups of `n`.
pub fn grouped(s: &str, n: usize) -> String {
    s.as_bytes().chunks(n).map(|c| String::from_utf8_lossy(c).into_owned()).collect::<Vec<_>>().join("-")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_and_look_alikes() {
        let bytes: Vec<u8> = (0u8..32).map(|i| i.wrapping_mul(37)).collect();
        let s = encode_bits(&bytes, 52);
        assert_eq!(s.len(), 52);
        assert_eq!(decode_bits(&s).unwrap()[..32], bytes[..]);
        assert_eq!(normalize("ab-c d\tIlO").as_deref(), Some("ABCD110"));
        assert_eq!(normalize("U"), None);
        assert_eq!(grouped("ABCDEFGH", 4), "ABCD-EFGH");
    }
}
