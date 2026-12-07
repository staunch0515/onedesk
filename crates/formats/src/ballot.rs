//! Stage 6.5 §9.3 (D703): the ballots of a call that takes one answer from each person — RSA blind signatures, RFC 9474
//! RSABSSA-SHA384-PSS-Randomized (algorithm `rsabssa-sha384`, spec §12.12), 3072-bit keys.
//!
//! The one who answers makes a one-time Ed25519 key, puts what is to be stamped — `SHA-256("onedesk-ballot/1" ␟ letter
//! id ␟ one-time key)` — into a "carbon-paper envelope" (blinds it) and asks the caller to stamp it; the caller signs
//! what it cannot read; the one who answers takes it out of the envelope (finalizes) and has a stamp the caller cannot
//! tie to the request it signed. Nothing of that tie depends on the strength of RSA (RFC 9474 §7.3).
//!
//! How each is written (base64url without padding, 7-0 §4.3):
//! - the call's key: `rsabssa-sha384:<public key, DER>`;
//! - the request (`letter.ballot.ask`): the blinded message;
//! - the stamp sent back (`letter.ballot.issued`): the blind signature;
//! - the ballot (`letter.ballot.sig`): the message randomizer (32 bytes) followed by the signature;
//! - what the one who answers keeps until the stamp comes (never sent): the blinding secret followed by the randomizer.

use blind_rsa_signatures::{BlindMessage, BlindSignature, BlindingResult, DefaultRng, KeyPair, MessageRandomizer, PublicKey, Randomized, Secret, SecretKey, Sha384, Signature, PSS};
use sha2::{Digest, Sha256};

use crate::error::{FormatError, Reason};
use crate::keys::{b64, unb64};

/// The algorithm's name (spec §12.12).
pub const ALG: &str = "rsabssa-sha384";
/// The size of a call's key.
pub const BITS: usize = 3072;
const DOMAIN: &str = "onedesk-ballot/1";
/// The longest key, request or stamp read (a 4096-bit key's DER and a little).
const MAX_B64: usize = 1200;

type Pk = PublicKey<Sha384, PSS, Randomized>;
type Sk = SecretKey<Sha384, PSS, Randomized>;

fn bad(what: &'static str) -> FormatError {
    FormatError::from(Reason::Schema(what))
}

/// A call's key pair: (`rsabssa-sha384:<public>`, the secret key to keep in the keychain).
pub fn generate() -> Result<(String, String), FormatError> {
    generate_bits(BITS)
}

/// As [`generate`], with another size (tests: 2048 bits is quicker to make).
pub fn generate_bits(bits: usize) -> Result<(String, String), FormatError> {
    let kp = KeyPair::<Sha384, PSS, Randomized>::generate(&mut DefaultRng, bits).map_err(|_| bad("ballotKey"))?;
    let public = kp.pk.to_der().map_err(|_| bad("ballotKey"))?;
    let secret = kp.sk.to_der().map_err(|_| bad("ballotKey"))?;
    Ok((format!("{ALG}:{}", b64(&public)), b64(&secret)))
}

fn public(key: &str) -> Result<Pk, FormatError> {
    let content = key.strip_prefix(ALG).and_then(|r| r.strip_prefix(':')).ok_or_else(|| bad("ballotKey"))?;
    if content.len() > MAX_B64 {
        return Err(bad("ballotKey"));
    }
    Pk::from_der(&unb64(content).ok_or_else(|| bad("ballotKey"))?).map_err(|_| bad("ballotKey"))
}

fn secret(key: &str) -> Result<Sk, FormatError> {
    Sk::from_der(&unb64(key).ok_or_else(|| bad("ballotKey"))?).map_err(|_| bad("ballotKey"))
}

/// Whether `key` is a call's key this reader can check ballots with.
pub fn is_key(key: &str) -> bool {
    public(key).is_ok()
}

/// What is stamped: `SHA-256("onedesk-ballot/1" ␟ letter id ␟ one-time key)`.
pub fn message(letter: &str, one_time_key: &str) -> [u8; 32] {
    Sha256::digest(format!("{DOMAIN}\u{1f}{letter}\u{1f}{one_time_key}").as_bytes()).into()
}

/// The one who answers: the request to send (`ask`) and what to keep until the stamp comes.
pub fn ask(call_key: &str, letter: &str, one_time_key: &str) -> Result<(String, String), FormatError> {
    let pk = public(call_key)?;
    let r = pk.blind(&mut DefaultRng, message(letter, one_time_key)).map_err(|_| bad("ballot"))?;
    let rand = r.msg_randomizer.ok_or_else(|| bad("ballot"))?;
    let mut kept = r.secret.0.clone();
    kept.extend_from_slice(&rand.0);
    Ok((b64(&r.blind_message.0), b64(&kept)))
}

/// The caller (the kernel, by itself): the stamp for a request (`issued`).
pub fn issue(call_secret: &str, ask: &str) -> Result<String, FormatError> {
    let sk = secret(call_secret)?;
    if ask.len() > MAX_B64 {
        return Err(bad("ballot"));
    }
    let blinded = unb64(ask).ok_or_else(|| bad("ballot"))?;
    let s = sk.blind_sign(BlindMessage(blinded)).map_err(|_| bad("ballot"))?;
    Ok(b64(&s.0))
}

/// The one who answers: the ballot (`sig`) from the stamp, checked against the call's key (a false stamp: `Err`).
pub fn finish(call_key: &str, letter: &str, one_time_key: &str, kept: &str, issued: &str) -> Result<String, FormatError> {
    let pk = public(call_key)?;
    let kept = unb64(kept).ok_or_else(|| bad("ballot"))?;
    if kept.len() < 32 || issued.len() > MAX_B64 {
        return Err(bad("ballot"));
    }
    let (sec, rand) = kept.split_at(kept.len() - 32);
    let rand: [u8; 32] = rand.try_into().map_err(|_| bad("ballot"))?;
    let result = BlindingResult { blind_message: BlindMessage(vec![]), secret: Secret(sec.to_vec()), msg_randomizer: Some(MessageRandomizer(rand)) };
    let blind = BlindSignature(unb64(issued).ok_or_else(|| bad("ballot"))?);
    let sig = pk.finalize(&blind, &result, message(letter, one_time_key)).map_err(|_| FormatError::from(Reason::BadSignature))?;
    let mut out = rand.to_vec();
    out.extend_from_slice(&sig.0);
    Ok(b64(&out))
}

/// Whether `sig` is a ballot of the call `letter` (its key `call_key`) for `one_time_key`.
pub fn check(call_key: &str, letter: &str, one_time_key: &str, sig: &str) -> bool {
    let Ok(pk) = public(call_key) else { return false };
    let Some(bytes) = unb64(sig).filter(|_| sig.len() <= MAX_B64) else { return false };
    if bytes.len() <= 32 {
        return false;
    }
    let (rand, s) = bytes.split_at(32);
    let Ok(rand) = <[u8; 32]>::try_from(rand) else { return false };
    pk.verify(&Signature(s.to_vec()), Some(MessageRandomizer(rand)), message(letter, one_time_key)).is_ok()
}

/// A ballot's mark: what the caller keeps of a used one (`ballots_used`), and the first four hex digits shown
/// (“匿名 · 表 #a3f9”).
pub fn mark(sig: &str) -> String {
    crate::keys::sha256_hex(sig.as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;
    use blind_rsa_signatures::reexports::crypto_bigint::{BoxedUint, Resize};
    use blind_rsa_signatures::reexports::rsa::{PrivateKey as RsaPrivateKey, PublicKey as RsaPublicKey};

    fn h(s: &str) -> Vec<u8> {
        crate::keys::unhex(&s.split_whitespace().collect::<String>()).unwrap()
    }

    fn uint(s: &str) -> BoxedUint {
        let b = h(s);
        BoxedUint::from_be_slice(&b, (b.len() * 8) as u32).unwrap()
    }

    /// RFC 9474 Appendix A.1 (RSABSSA-SHA384-PSS-Randomized): the stamp of the given blinded message is the given blind
    /// signature; the given signature checks for the message with the given randomizer, and not with another message.
    #[test]
    fn rfc9474_a1_vector() {
        let n = include_str!("../tests/data/rfc9474-a1/n.hex");
        let e = "010001";
        let d = include_str!("../tests/data/rfc9474-a1/d.hex");
        let p = include_str!("../tests/data/rfc9474-a1/p.hex");
        let q = include_str!("../tests/data/rfc9474-a1/q.hex");
        let width = (h(n).len() * 8) as u32;
        let wide = |s: &str| uint(s).resize(width);
        let sk = RsaPrivateKey::from_components(uint(n), wide(e), wide(d), vec![wide(p), wide(q)]).unwrap();
        let sk = Sk::new(sk);
        let blinded = include_str!("../tests/data/rfc9474-a1/blinded_msg.hex");
        let blind_sig = include_str!("../tests/data/rfc9474-a1/blind_sig.hex");
        assert_eq!(sk.blind_sign(BlindMessage(h(blinded))).unwrap().0, h(blind_sig));
        let pk = Pk::new(RsaPublicKey::new(uint(n), wide(e)).unwrap());
        let msg = h("8f3dc6fb8c4a02f4d6352edf0907822c1210a9b32f9bdda4c45a698c80023aa6b59f8cfec5fdbb36331372ebefedae7d");
        let prefix: [u8; 32] = h("8417e699b219d583fb6216ae0c53ca0e9723442d02f1d1a34295527e7d929e8b").try_into().unwrap();
        let sig = Signature(h(include_str!("../tests/data/rfc9474-a1/sig.hex")));
        assert!(pk.verify(&sig, Some(MessageRandomizer(prefix)), &msg).is_ok());
        assert!(pk.verify(&sig, Some(MessageRandomizer(prefix)), b"another").is_err());
        // Unblinding with the given inverse gives the given signature.
        let inv = include_str!("../tests/data/rfc9474-a1/inv.hex");
        let result = BlindingResult { blind_message: BlindMessage(vec![]), secret: Secret(h(inv)), msg_randomizer: Some(MessageRandomizer(prefix)) };
        assert_eq!(pk.finalize(&BlindSignature(h(blind_sig)), &result, &msg).unwrap().0, sig.0);
    }

    #[test]
    fn ask_issue_finish_check() {
        let (pk, sk) = generate_bits(2048).unwrap();
        assert!(pk.starts_with("rsabssa-sha384:") && is_key(&pk));
        let (a, kept) = ask(&pk, "L1", "k1").unwrap();
        let issued = issue(&sk, &a).unwrap();
        let sig = finish(&pk, "L1", "k1", &kept, &issued).unwrap();
        assert!(check(&pk, "L1", "k1", &sig));
        // Another letter, another key, one byte changed: not a ballot.
        assert!(!check(&pk, "L2", "k1", &sig));
        assert!(!check(&pk, "L1", "k2", &sig));
        let mut b = unb64(&sig).unwrap();
        b[40] ^= 1;
        assert!(!check(&pk, "L1", "k1", &b64(&b)));
        // A stamp of another call's key is found out when it is taken out of the envelope.
        let (_, other) = generate_bits(2048).unwrap();
        let false_stamp = issue(&other, &a).unwrap_or_default();
        assert!(finish(&pk, "L1", "k1", &kept, &false_stamp).is_err());
        // The request is not the message: what the caller sees says nothing of `m`.
        assert_ne!(unb64(&a).unwrap(), message("L1", "k1").to_vec());
        assert_eq!(mark(&sig).len(), 64);
    }

    /// Step 1 (§14): how long a call's 3072-bit key takes to make (`--ignored --nocapture`).
    #[test]
    #[ignore]
    fn measure_key_3072() {
        for _ in 0..3 {
            let t = std::time::Instant::now();
            let (pk, sk) = generate().unwrap();
            let made = t.elapsed();
            let (a, _) = ask(&pk, "L", "k").unwrap();
            let t = std::time::Instant::now();
            issue(&sk, &a).unwrap();
            println!("STAGE65 ballot key 3072: made in {made:?}; one stamp in {:?}", t.elapsed());
        }
    }
}
