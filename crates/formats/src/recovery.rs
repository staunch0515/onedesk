//! Recovery codes (stage 2 §6.8): a root key's 32-byte seed as 13 groups of 5 characters (Crockford Base32), each group
//! ending in a check character, so a wrong copy is pinned to its group. No pass phrase.

use sha2::{Digest, Sha256};

use crate::b32;

pub const GROUPS: usize = 13;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RecoveryError {
    /// Not 13 groups of 5 code characters.
    Length,
    /// This group (1-based) does not match its check character.
    Group(usize),
}

fn check_char(index: usize, group: &str) -> char {
    let mut h = Sha256::new();
    h.update(b"onedesk-recovery/1");
    h.update([index as u8]);
    h.update(group.as_bytes());
    b32::encode_bits(&h.finalize(), 1).chars().next().unwrap_or('0')
}

/// The 13 groups for a seed.
pub fn encode(seed: &[u8; 32]) -> Vec<String> {
    let all = b32::encode_bits(seed, 52);
    all.as_bytes()
        .chunks(4)
        .enumerate()
        .map(|(i, c)| {
            let g = String::from_utf8_lossy(c).into_owned();
            format!("{g}{}", check_char(i + 1, &g))
        })
        .collect()
}

/// The seed from a code as typed (any case, spaces and dashes, `I L O` for `1 1 0`).
pub fn decode(text: &str) -> Result<[u8; 32], RecoveryError> {
    let s = b32::normalize(text).ok_or(RecoveryError::Length)?;
    if s.len() != GROUPS * 5 {
        return Err(RecoveryError::Length);
    }
    let mut data = String::new();
    for (i, g) in s.as_bytes().chunks(5).enumerate() {
        let g = std::str::from_utf8(g).map_err(|_| RecoveryError::Length)?;
        let (body, check) = g.split_at(4);
        if !check.starts_with(check_char(i + 1, body)) {
            return Err(RecoveryError::Group(i + 1));
        }
        data.push_str(body);
    }
    let bytes = b32::decode_bits(&data).ok_or(RecoveryError::Length)?;
    bytes.get(..32).and_then(|b| <[u8; 32]>::try_from(b).ok()).ok_or(RecoveryError::Length)
}

/// Whether `answer` is group `index` (1-based) of `groups`, as typed.
pub fn group_matches(groups: &[String], index: usize, answer: &str) -> bool {
    index >= 1 && groups.get(index - 1).is_some_and(|g| b32::normalize(answer).as_deref() == Some(g.as_str()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_round_trip_and_name_the_wrong_group() {
        let seed: [u8; 32] = std::array::from_fn(|i| (i as u8).wrapping_mul(91).wrapping_add(7));
        let g = encode(&seed);
        assert_eq!(g.len(), 13);
        assert!(g.iter().all(|x| x.len() == 5));
        assert_eq!(decode(&g.join(" ")).unwrap(), seed);
        assert_eq!(decode(&g.join("-").to_lowercase()).unwrap(), seed);
        // One character wrong in each group in turn: that group is named.
        for i in 0..13 {
            let mut bad = g.clone();
            let mut chars: Vec<char> = bad[i].chars().collect();
            chars[1] = if chars[1] == 'A' { 'B' } else { 'A' };
            bad[i] = chars.into_iter().collect();
            // One check character catches 31 in 32 such mistakes; one that slips through decodes another seed (the
            // fingerprint shown before anything is done catches it), never the right one.
            match decode(&bad.join("")) {
                Err(e) => assert_eq!(e, RecoveryError::Group(i + 1)),
                Ok(other) => assert_ne!(other, seed),
            }
        }
        let caught = (0..13).filter(|&i| {
            let mut bad = g.clone();
            let mut chars: Vec<char> = bad[i].chars().collect();
            chars[0] = if chars[0] == 'Z' { 'Y' } else { 'Z' };
            bad[i] = chars.into_iter().collect();
            decode(&bad.join("")).is_err()
        });
        assert!(caught.count() >= 10);
        assert_eq!(decode("ABC"), Err(RecoveryError::Length));
        assert!(group_matches(&g, 4, &g[3].to_lowercase()));
        assert!(!group_matches(&g, 4, &g[4]));
        assert!(!group_matches(&g, 0, &g[0]));
    }
}
