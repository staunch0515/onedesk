//! Order keys of siblings (stage 4 §11, 同-17): fractional indexing. A key is an integer part (a head letter that
//! gives its length, then base-62 digits) and an optional fraction; keys compare as plain bytes, and between any two
//! keys there is always another, so moving a page changes only its own key.
//!
//! Head `a`..`z` = integer parts of 2..27 characters, `A`..`Z` = the negative ones of 2..27 characters (`Z` the
//! longest-but-nearest). Migration 0025 numbers the existing siblings `c000`, `c001`, … ([`nth`]).

const DIGITS: &[u8] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";
const BASE: usize = DIGITS.len();

fn digit(c: u8) -> Option<usize> {
    DIGITS.iter().position(|&d| d == c)
}

/// Length of the integer part that starts with `head`.
fn int_len(head: u8) -> Option<usize> {
    match head {
        b'a'..=b'z' => Some((head - b'a') as usize + 2),
        b'A'..=b'Z' => Some((b'Z' - head) as usize + 2),
        _ => None,
    }
}

/// The integer part and the fraction of a valid key.
fn split(key: &str) -> Option<(&str, &str)> {
    let b = key.as_bytes();
    let n = int_len(*b.first()?)?;
    if n > b.len() || !b[1..].iter().all(|&c| digit(c).is_some()) {
        return None;
    }
    let (i, f) = key.split_at(n);
    // The smallest integer part has nothing below it; a fraction never ends with zero (it would equal a shorter key).
    if i == SMALLEST || f.ends_with('0') {
        return None;
    }
    Some((i, f))
}

const SMALLEST: &str = "A00000000000000000000000000";

/// Whether `key` is a well-formed order key.
pub fn is_valid(key: &str) -> bool {
    split(key).is_some()
}

/// A fraction strictly between `a` and `b` (`None` = no upper bound); `a < b`, neither ends with `0`.
fn midpoint(a: &[u8], b: Option<&[u8]>) -> Vec<u8> {
    if let Some(b) = b {
        let mut n = 0;
        while n < b.len() && a.get(n).copied().unwrap_or(DIGITS[0]) == b[n] {
            n += 1;
        }
        if n > 0 {
            let mut out = b[..n].to_vec();
            out.extend(midpoint(a.get(n..).unwrap_or(&[]), Some(&b[n..])));
            return out;
        }
    }
    let da = a.first().and_then(|&c| digit(c)).unwrap_or(0);
    let db = b.map_or(BASE, |b| b.first().and_then(|&c| digit(c)).unwrap_or(BASE));
    if db - da > 1 {
        vec![DIGITS[(da + db).div_ceil(2)]]
    } else if let Some(b) = b.filter(|b| b.len() > 1) {
        vec![b[0]]
    } else {
        let mut out = vec![DIGITS[da]];
        out.extend(midpoint(a.get(1..).unwrap_or(&[]), None));
        out
    }
}

/// The next integer part (`None` past the largest).
fn increment(i: &str) -> Option<String> {
    let mut b = i.as_bytes().to_vec();
    let head = b[0];
    for k in (1..b.len()).rev() {
        let d = digit(b[k]).expect("valid") + 1;
        if d < BASE {
            b[k] = DIGITS[d];
            return Some(String::from_utf8(b).expect("ascii"));
        }
        b[k] = DIGITS[0];
    }
    match head {
        b'Z' => Some(format!("a{}", DIGITS[0] as char)),
        b'z' => None,
        _ => {
            let h = head + 1;
            let mut digits = b[1..].to_vec();
            if h > b'a' {
                digits.push(DIGITS[0]);
            } else {
                digits.pop();
            }
            Some(format!("{}{}", h as char, String::from_utf8(digits).expect("ascii")))
        }
    }
}

/// The previous integer part (`None` below the smallest).
fn decrement(i: &str) -> Option<String> {
    let mut b = i.as_bytes().to_vec();
    let head = b[0];
    for k in (1..b.len()).rev() {
        let d = digit(b[k]).expect("valid");
        if d > 0 {
            b[k] = DIGITS[d - 1];
            return Some(String::from_utf8(b).expect("ascii"));
        }
        b[k] = DIGITS[BASE - 1];
    }
    match head {
        b'a' => Some(format!("Z{}", DIGITS[BASE - 1] as char)),
        b'A' => None,
        _ => {
            let h = head - 1;
            let mut digits = b[1..].to_vec();
            if h < b'Z' {
                digits.push(DIGITS[BASE - 1]);
            } else {
                digits.pop();
            }
            Some(format!("{}{}", h as char, String::from_utf8(digits).expect("ascii")))
        }
    }
}

fn join(i: &str, f: Vec<u8>) -> String {
    format!("{i}{}", String::from_utf8(f).expect("ascii"))
}

/// A key strictly between `a` and `b` (`None` = the start / the end). `None` when a bound is not a valid key or
/// `a >= b`: two siblings can share a key (two devices inserted at the same place; 同-17 orders them by id), and
/// there is no key between them — the caller renumbers the siblings.
pub fn between(a: Option<&str>, b: Option<&str>) -> Option<String> {
    let sa = a.map(split);
    let sb = b.map(split);
    if sa.is_some_and(|x| x.is_none()) || sb.is_some_and(|x| x.is_none()) {
        return None;
    }
    let (sa, sb) = (sa.flatten(), sb.flatten());
    match (a, b) {
        (Some(a), Some(b)) if a >= b => None,
        (None, None) => Some(format!("a{}", DIGITS[0] as char)),
        (None, Some(b)) => {
            let (ib, fb) = sb.expect("checked");
            if ib == SMALLEST {
                return Some(join(ib, midpoint(&[], Some(fb.as_bytes()))));
            }
            if ib < b {
                return Some(ib.to_string());
            }
            decrement(ib)
        }
        (Some(_), None) => {
            let (ia, fa) = sa.expect("checked");
            Some(increment(ia).unwrap_or_else(|| join(ia, midpoint(fa.as_bytes(), None))))
        }
        (Some(_), Some(b)) => {
            let ((ia, fa), (ib, fb)) = (sa.expect("checked"), sb.expect("checked"));
            if ia == ib {
                return Some(join(ia, midpoint(fa.as_bytes(), Some(fb.as_bytes()))));
            }
            let i = increment(ia)?;
            if i.as_str() < b {
                Some(i)
            } else {
                Some(join(ia, midpoint(fa.as_bytes(), None)))
            }
        }
    }
}

/// A key after `last` (`None` = the group is empty). A broken key (written by hand into the database) is
/// passed over: the new key is then the largest integer part with a fraction.
pub fn after(last: Option<&str>) -> String {
    between(last, None).unwrap_or_else(|| between(Some(LARGEST), None).expect("valid"))
}

const LARGEST: &str = "zzzzzzzzzzzzzzzzzzzzzzzzzzz";

/// The key of the `i`-th sibling when a whole group is numbered (migration 0025, packages): `c000`, `c001`, …,
/// then `d0000`, … — the same keys the migration gives, so a package position and a key map onto each other.
pub fn nth(i: usize) -> String {
    let (mut rest, mut width, mut head) = (i, 3u32, b'c');
    while let Some(cap) = BASE.checked_pow(width).filter(|&c| rest >= c && head < b'z') {
        rest -= cap;
        width += 1;
        head += 1;
    }
    let mut digits = vec![DIGITS[0]; width as usize];
    for k in (0..width as usize).rev() {
        digits[k] = DIGITS[rest % BASE];
        rest /= BASE;
    }
    join(&(head as char).to_string(), digits)
}

/// The key of a position read from a file (package, letter): its `nth`, the position kept within reason.
pub fn of_position(pos: i64) -> String {
    nth(pos.clamp(0, MAX_POSITION) as usize)
}

const MAX_POSITION: i64 = 62 * 62 * 62 * 63 - 1;

/// Keys for `n` siblings in order (a fresh numbering of a group whose keys cannot take a key in between).
pub fn sequence(n: usize) -> Vec<String> {
    (0..n).map(nth).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_between_bounds_sort_between_them() {
        assert_eq!(between(None, None).as_deref(), Some("a0"));
        assert_eq!(between(Some("a0"), None).as_deref(), Some("a1"));
        assert_eq!(between(Some("a0"), Some("a1")).as_deref(), Some("a0V"));
        assert_eq!(between(None, Some("a0")).as_deref(), Some("Zz"));
        assert_eq!(between(Some("az"), None).as_deref(), Some("b00"));
        assert_eq!(between(Some("c000"), Some("c001")).as_deref(), Some("c000V"));
        assert_eq!(between(Some("c00z"), None).as_deref(), Some("c010"));
    }

    #[test]
    fn equal_or_reversed_or_broken_bounds_give_none() {
        assert_eq!(between(Some("c001"), Some("c001")), None);
        assert_eq!(between(Some("c002"), Some("c001")), None);
        assert_eq!(between(Some("c0010"), None), None);
        assert_eq!(between(Some(""), None), None);
        assert_eq!(between(Some("c0"), None), None);
        assert_eq!(between(None, Some("!x")), None);
        assert!(!is_valid(SMALLEST));
    }

    #[test]
    fn nth_matches_the_migration_and_stays_in_order() {
        assert_eq!(nth(0), "c000");
        assert_eq!(nth(1), "c001");
        assert_eq!(nth(62), "c010");
        assert_eq!(nth(BASE.pow(3) - 1), "czzz");
        assert_eq!(nth(BASE.pow(3)), "d0000");
        let keys = sequence(5000);
        assert!(keys.windows(2).all(|w| w[0] < w[1]));
        assert!(keys.iter().all(|k| is_valid(k)));
        assert!(nth(BASE.pow(3) - 1) < nth(BASE.pow(3)));
    }

    /// Inserting again and again at random places keeps every key valid, distinct and in order.
    #[test]
    fn random_inserts_keep_the_order() {
        let mut seed = 0x2545_f491_4f6c_dd1du64;
        let mut next = || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        let mut keys: Vec<String> = Vec::new();
        for _ in 0..3000 {
            let at = (next() % (keys.len() as u64 + 1)) as usize;
            let a = at.checked_sub(1).map(|i| keys[i].as_str());
            let b = keys.get(at).map(String::as_str);
            let k = between(a, b).expect("a key");
            assert!(is_valid(&k), "{k}");
            assert!(a.is_none_or(|a| a < k.as_str()) && b.is_none_or(|b| k.as_str() < b), "{a:?} < {k} < {b:?}");
            keys.insert(at, k);
        }
        // Always at the front, always at the end, always in the same gap.
        let (mut lo, mut hi) = (None::<String>, None::<String>);
        for _ in 0..500 {
            lo = Some(between(None, lo.as_deref()).unwrap());
            hi = Some(between(hi.as_deref(), None).unwrap());
        }
        assert!(lo.unwrap() < hi.unwrap());
        let (a, mut b) = ("c000".to_string(), "c001".to_string());
        for _ in 0..200 {
            b = between(Some(&a), Some(&b)).unwrap();
        }
        assert!(a < b && is_valid(&b));
    }
}
