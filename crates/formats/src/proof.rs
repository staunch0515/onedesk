//! Proof records `.odproof` (7-0 §7, D620–D623; spec §26): a second layer over originals that were kept unchanged.
//!
//! A **volume** is a batch of originals. Each original's digest (its bytes' SHA-256, for `hash: "sha256"`) is a leaf of
//! a fingerprint tree written as RFC 6962 writes one: a leaf is `H(0x00 ‖ digest)`, a node `H(0x01 ‖ left ‖ right)`, and
//! a list that is not a power of two long is split at the largest power of two below its length. The top is the
//! volume's **root**. Witnesses sign only the root (the text [`statement`]), so they can be added one by one later and
//! the root stays the same.
//!
//! A **single-item proof** shows one original only: its leaf and the `path` from it up to the root, the siblings on the
//! way (`["L", x]`: `x` is on the left). A renewed layer (7-0 §7.7) holds the earlier single-item proof as text in
//! `earlier`, its bytes unchanged (R4); its leaf is that text's digest, `what: "proof"`.
//!
//! Checking ([`check_item`]) tells for each layer, newest first, which witnesses signed and when they say they did.
//! Whom to believe, and so how early the original is proven to have been there, is the reader's (7-0 §8.4).

use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::error::{FormatError, Reason};
use crate::keys::{hex, unhex};
use crate::seal::{self, Known, SealFile, Sealer};
use crate::sigfile::Signing;

pub const PROOF_FORMAT: u64 = 1;
/// The first line of what a witness signs.
pub const DOMAIN: &str = "onedesk-proof/1";
/// The purpose a witness's signature block is checked for (a membership's `may`).
pub const ATTEST: &str = "attest";
/// The digests a volume may use (spec §12.12): the first generation only.
pub const HASHES: [&str; 1] = ["sha256"];
/// 7-5 §4.3 (D661): the drill digest, `SHA-256("test-sha256\0" ‖ bytes)`, known only while the drill switch is on.
pub const TEST_SHA256: &str = "test-sha256";

/// Whether a volume's `hash` is known here (the drill digest only while the drill switch is on).
pub fn known_hash(hash: &str) -> bool {
    HASHES.contains(&hash) || (hash == TEST_SHA256 && crate::keys::drill::on())
}
/// The witness kinds this reader checks; others are skipped and said so (7-0 §7.5).
pub const SIG: &str = "sig";
/// Largest proof file read (a volume of some hundred thousand originals).
pub const MAX_PROOF: usize = 64 * 1024 * 1024;
/// Most layers one proof nests (renewed some times in twenty years, 7-0 §7.7).
pub const MAX_LAYERS: usize = 16;
/// Longest path (a tree of 2^64 leaves).
const MAX_PATH: usize = 64;

/// One original in a volume.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Leaf {
    /// The digest of the original's bytes, lower-case hex.
    pub digest: String,
    /// What the original is (`letter-in`, `stamp`, `package-out`, `journal`, `proof`, … spec §26.1): shown, not
    /// covered by the root.
    pub what: String,
    /// What it is about (a resource's id, for a renewed layer the digest of the original under it): shown only.
    #[serde(rename = "ref", default, skip_serializing_if = "Option::is_none")]
    pub reference: Option<String>,
}

/// A proof record, of a whole volume (no `path`) or of one item (`path`, one leaf).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProofFile {
    pub format: u64,
    pub hash: String,
    /// When the volume was made (ms; the maker's own clock: shown, proves nothing).
    pub made: i64,
    /// The root fingerprint of who made it.
    pub by: String,
    pub leaves: Vec<Leaf>,
    pub root: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<Vec<(String, String)>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub earlier: Option<String>,
    #[serde(default)]
    pub witnesses: Vec<Value>,
}

fn bad(what: &'static str) -> FormatError {
    FormatError::new(Reason::BadProof(what))
}

fn h(parts: &[&[u8]]) -> [u8; 32] {
    let mut d = Sha256::new();
    for p in parts {
        d.update(p);
    }
    d.finalize().into()
}

/// The hash function of a volume's `hash` over `parts` (spec §26.2, D803: it makes the whole tree, not only the leaves'
/// digests). `sha256` is SHA-256; the drill digest `test-sha256` is SHA-256 over `test-sha256` 0x00 first. A name not
/// known here falls back to SHA-256: every caller has checked it with [`known_hash`] already.
fn hh(hash: &str, parts: &[&[u8]]) -> [u8; 32] {
    if hash == TEST_SHA256 {
        let mut d = Sha256::new().chain_update(b"test-sha256\0");
        for p in parts {
            d.update(p);
        }
        return d.finalize().into();
    }
    h(parts)
}

/// The digest of an original's bytes, as a volume of `hash` takes it.
pub fn digest(hash: &str, bytes: &[u8]) -> Result<String, FormatError> {
    match hash {
        "sha256" => Ok(hex(&Sha256::digest(bytes))),
        TEST_SHA256 if crate::keys::drill::on() => Ok(hex(&Sha256::new().chain_update(b"test-sha256\0").chain_update(bytes).finalize())),
        other => Err(Reason::TooNewAlg(other.to_string()).into()),
    }
}

/// D803 (spec §26.3): the digest of a renewing layer's one leaf, written from now on: `hash(earlier ‖ 0x00 ‖ original)`,
/// so the new digest covers the original itself too, not only the earlier proof (7-0 §7.7). A reader takes the form
/// written before as well, `hash(earlier)` (the sample `proof-renewed.odproof`), which covers only the earlier proof.
pub fn renewal_digest(hash: &str, earlier: &str, original: &[u8]) -> Result<String, FormatError> {
    let mut b = Vec::with_capacity(earlier.len() + 1 + original.len());
    b.extend_from_slice(earlier.as_bytes());
    b.push(0);
    b.extend_from_slice(original);
    digest(hash, &b)
}

/// `H(0x00 ‖ digest)` (SHA-256).
pub fn leaf_hash(d: &[u8]) -> [u8; 32] {
    leaf_hash_with("sha256", d)
}

/// `H(0x01 ‖ left ‖ right)` (SHA-256).
pub fn node_hash(l: &[u8; 32], r: &[u8; 32]) -> [u8; 32] {
    node_hash_with("sha256", l, r)
}

/// `H(0x00 ‖ digest)` with the volume's hash.
pub fn leaf_hash_with(hash: &str, d: &[u8]) -> [u8; 32] {
    hh(hash, &[&[0], d])
}

/// `H(0x01 ‖ left ‖ right)` with the volume's hash.
pub fn node_hash_with(hash: &str, l: &[u8; 32], r: &[u8; 32]) -> [u8; 32] {
    hh(hash, &[&[1], l, r])
}

/// The largest power of two below `n` (`n` > 1).
fn split(n: usize) -> usize {
    let mut k = 1;
    while k * 2 < n {
        k *= 2;
    }
    k
}

/// The root of the SHA-256 tree over `digests` (in order; at least one).
pub fn tree_root(digests: &[[u8; 32]]) -> [u8; 32] {
    tree_root_with("sha256", digests)
}

/// The root of the tree over `digests` with the volume's hash.
pub fn tree_root_with(hash: &str, digests: &[[u8; 32]]) -> [u8; 32] {
    match digests.len() {
        0 => hh(hash, &[]),
        1 => leaf_hash_with(hash, &digests[0]),
        n => {
            let k = split(n);
            node_hash_with(hash, &tree_root_with(hash, &digests[..k]), &tree_root_with(hash, &digests[k..]))
        }
    }
}

/// The path from leaf `m` to the root, leaf first: each step the side the sibling is on and the sibling (SHA-256).
pub fn audit_path(digests: &[[u8; 32]], m: usize) -> Vec<(char, [u8; 32])> {
    audit_path_with("sha256", digests, m)
}

/// [`audit_path`] with the volume's hash.
pub fn audit_path_with(hash: &str, digests: &[[u8; 32]], m: usize) -> Vec<(char, [u8; 32])> {
    let n = digests.len();
    if n <= 1 {
        return vec![];
    }
    let k = split(n);
    if m < k {
        let mut p = audit_path_with(hash, &digests[..k], m);
        p.push(('R', tree_root_with(hash, &digests[k..])));
        p
    } else {
        let mut p = audit_path_with(hash, &digests[k..], m - k);
        p.push(('L', tree_root_with(hash, &digests[..k])));
        p
    }
}

/// The root a leaf and its path lead to (SHA-256).
pub fn root_from_path(digest: &[u8; 32], path: &[(char, [u8; 32])]) -> [u8; 32] {
    root_from_path_with("sha256", digest, path)
}

/// [`root_from_path`] with the volume's hash.
pub fn root_from_path_with(hash: &str, digest: &[u8; 32], path: &[(char, [u8; 32])]) -> [u8; 32] {
    let mut cur = leaf_hash_with(hash, digest);
    for (side, x) in path {
        cur = if *side == 'L' { node_hash_with(hash, x, &cur) } else { node_hash_with(hash, &cur, x) };
    }
    cur
}

/// What every witness of a volume signs: `onedesk-proof/1`, then `root <hash> <root>` (no newline at the end).
pub fn statement(hash: &str, root: &str) -> String {
    format!("{DOMAIN}\nroot {hash} {root}")
}

fn d32(s: &str, what: &'static str) -> Result<[u8; 32], FormatError> {
    if s.len() != 64 || s.bytes().any(|b| b.is_ascii_uppercase()) {
        return Err(bad(what));
    }
    unhex(s).and_then(|b| b.try_into().ok()).ok_or_else(|| bad(what))
}

/// A volume of `leaves` (put in digest order, each digest once; the first `what` given for it is kept). No witnesses yet.
pub fn volume(hash: &str, made: i64, by: &str, mut leaves: Vec<Leaf>) -> Result<ProofFile, FormatError> {
    if !known_hash(hash) {
        return Err(Reason::TooNewAlg(hash.to_string()).into());
    }
    if leaves.is_empty() {
        return Err(bad("leaves"));
    }
    for l in &leaves {
        d32(&l.digest, "digest")?;
    }
    leaves.sort_by(|a, b| a.digest.cmp(&b.digest));
    leaves.dedup_by(|a, b| a.digest == b.digest);
    let ds: Vec<[u8; 32]> = leaves.iter().map(|l| d32(&l.digest, "digest")).collect::<Result<_, _>>()?;
    Ok(ProofFile { format: PROOF_FORMAT, hash: hash.into(), made, by: by.into(), root: hex(&tree_root_with(hash, &ds)), leaves, path: None, earlier: None, witnesses: vec![] })
}

/// The single-item proof of `digest` in a whole volume (its witnesses as they are now), or `None` when it is not in it.
pub fn single(p: &ProofFile, digest: &str) -> Option<ProofFile> {
    if p.path.is_some() {
        return (p.leaves.len() == 1 && p.leaves[0].digest == digest).then(|| p.clone());
    }
    let m = p.leaves.iter().position(|l| l.digest == digest)?;
    let ds: Vec<[u8; 32]> = p.leaves.iter().map(|l| d32(&l.digest, "digest")).collect::<Result<_, _>>().ok()?;
    let path = audit_path_with(&p.hash, &ds, m).into_iter().map(|(s, x)| (s.to_string(), hex(&x))).collect();
    Some(ProofFile { leaves: vec![p.leaves[m].clone()], path: Some(path), earlier: None, ..p.clone() })
}

/// The single-item proof, in a renewing volume `p`, of an earlier single-item proof (its text, unchanged) of `original`:
/// the leaf is [`renewal_digest`] of the two (D803), or — a layer written before — the text's digest alone; `earlier`
/// the text.
pub fn renewed(p: &ProofFile, earlier: &str, original: Option<&[u8]>) -> Option<ProofFile> {
    let both = original.and_then(|o| renewal_digest(&p.hash, earlier, o).ok()).and_then(|d| single(p, &d));
    let mut s = match both {
        Some(s) => s,
        None => single(p, &digest(&p.hash, earlier.as_bytes()).ok()?)?,
    };
    s.earlier = Some(earlier.to_string());
    Some(s)
}

/// The file's bytes (pretty JSON).
pub fn to_bytes(p: &ProofFile) -> Vec<u8> {
    serde_json::to_vec_pretty(p).unwrap_or_default()
}

/// A `sig` witness: this device's signature block over the volume's statement, for `attest`, carrying the signer's card.
pub fn attest(sealer: &dyn Sealer, hash: &str, root: &str) -> Result<Value, FormatError> {
    let block = seal::make_block(sealer, statement(hash, root).as_bytes(), true)?;
    Ok(serde_json::json!({ "kind": SIG, "seal": block }))
}

/// Reads a proof file: its format, its digest's name, the shape of its leaves and path; the root is checked against
/// the leaves (a whole volume) or the path (a single item). Witnesses are not checked here.
pub fn read(bytes: &[u8]) -> Result<ProofFile, FormatError> {
    if bytes.len() > MAX_PROOF {
        return Err(Reason::TooBig.into());
    }
    let v: Value = serde_json::from_slice(bytes).map_err(|e| FormatError::with(Reason::BadJson, e.to_string()))?;
    match v.get("format").and_then(Value::as_u64) {
        Some(PROOF_FORMAT) => {}
        Some(f) if f > PROOF_FORMAT => return Err(Reason::TooNew { what: "proof", format: f, known: PROOF_FORMAT }.into()),
        _ => return Err(bad("format")),
    }
    let p: ProofFile = serde_json::from_value(v).map_err(|e| FormatError::with(Reason::BadProof("proof"), e.to_string()))?;
    if !known_hash(&p.hash) {
        return Err(Reason::TooNewAlg(p.hash.clone()).into());
    }
    let root = d32(&p.root, "root")?;
    if p.leaves.is_empty() {
        return Err(bad("leaves"));
    }
    let ds: Vec<[u8; 32]> = p.leaves.iter().map(|l| d32(&l.digest, "digest")).collect::<Result<_, _>>()?;
    let got = match &p.path {
        None => {
            if ds.windows(2).any(|w| w[0] >= w[1]) {
                return Err(bad("leaves"));
            }
            tree_root_with(&p.hash, &ds)
        }
        Some(path) => {
            if ds.len() != 1 {
                return Err(bad("path"));
            }
            // D643 ③: over a limit is `tooBig`, as §9.1.
            if path.len() > MAX_PATH {
                return Err(Reason::TooBig.into());
            }
            let steps: Vec<(char, [u8; 32])> = path
                .iter()
                .map(|(s, x)| match s.as_str() {
                    "L" => Ok(('L', d32(x, "path")?)),
                    "R" => Ok(('R', d32(x, "path")?)),
                    _ => Err(bad("path")),
                })
                .collect::<Result<_, _>>()?;
            root_from_path_with(&p.hash, &ds[0], &steps)
        }
    };
    if got != root {
        return Err(Reason::ProofMismatch.into());
    }
    // D643: a renewing layer is a single-item one (with or without `path`) whose one leaf is `what: proof`.
    if p.earlier.is_some() && (p.leaves.len() != 1 || p.leaves[0].what != "proof") {
        return Err(bad("earlier"));
    }
    Ok(p)
}

/// One witness, checked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WitnessCheck {
    /// Its `kind` as written.
    pub kind: String,
    /// A `sig`: its signature block, checked for `attest` over the statement (`None` for a kind not known here).
    pub signing: Option<Signing>,
    /// The time it gives, when it checks out: a `sig`'s `at` (the signer's own clock), a postmark's or a time-stamp
    /// token's time.
    pub at: Option<i64>,
    /// Who it is, for the reader's list of witnesses (7-0 §8.4): a postmark's registry key, a token's certificate's
    /// SHA-256 (a `sig` names its person in `signing`). `None` when it does not check out.
    pub key: Option<String>,
    /// Its name as it says (a token's certificate, the label a postmark was written down with): shown, not trusted.
    pub name: Option<String>,
}

impl WitnessCheck {
    /// Whether it checks out (whoever it is).
    pub fn valid(&self) -> bool {
        match &self.signing {
            Some(s) => matches!(s, Signing::Valid { .. }),
            None => self.key.is_some() && self.at.is_some(),
        }
    }

    /// Whether this version knows how to check its kind.
    pub fn known_kind(&self) -> bool {
        KINDS.contains(&self.kind.as_str())
    }
}

/// A registry's postmark (D630).
pub const POSTMARK: &str = "postmark";
/// A public time-stamp service's token (RFC 3161, D627).
pub const RFC3161: &str = "rfc3161";
/// The kinds of witness this version checks.
pub const KINDS: [&str; 3] = [SIG, POSTMARK, RFC3161];

/// One layer, checked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LayerCheck {
    pub hash: String,
    pub root: String,
    pub made: i64,
    pub by: String,
    /// The leaf's `what` (`proof` for a renewed layer).
    pub what: String,
    /// Whether this layer's digest covers the original itself (D803): always for the innermost layer; for a renewing
    /// one only when its leaf is `hash(earlier ‖ 0x00 ‖ original)`, not the earlier proof's digest alone.
    pub covers_original: bool,
    pub witnesses: Vec<WitnessCheck>,
}

/// A single-item proof checked against its original: the layers, newest first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Checked {
    pub layers: Vec<LayerCheck>,
}

/// Each witness of a volume, checked (`known`: the cards the reader keeps).
pub fn check_witnesses(p: &ProofFile, known: Known) -> Vec<WitnessCheck> {
    let text = statement(&p.hash, &p.root);
    p.witnesses
        .iter()
        .map(|w| {
            let kind = w.get("kind").and_then(Value::as_str).unwrap_or("").to_string();
            let name = w.get("name").and_then(Value::as_str).map(String::from);
            if kind == POSTMARK {
                let slip = w.get("slip").cloned().map(serde_json::from_value::<crate::postmark::Slip>);
                return match slip {
                    Some(Ok(s)) if crate::postmark::check(&s, &p.hash, &p.root).is_ok() => WitnessCheck { kind, signing: None, at: Some(s.at), key: Some(s.registry), name },
                    _ => WitnessCheck { kind, signing: None, at: None, key: None, name },
                };
            }
            if kind == RFC3161 {
                return check_token(w, &text).map(|(at, key, n)| WitnessCheck { kind: kind.clone(), signing: None, at: Some(at), key: Some(key), name: name.clone().or(Some(n)) }).unwrap_or(WitnessCheck { kind, signing: None, at: None, key: None, name });
            }
            if kind != SIG {
                return WitnessCheck { kind, signing: None, at: None, key: None, name };
            }
            let signing = match w.get("seal").cloned().map(serde_json::from_value::<SealFile>) {
                // Spec §26 (D643): a seal must be format 2; any other, or one that does not read (a version-1 string), drops
                // only this witness, as a signature that does not check: `badProof` is for the record itself.
                Some(Ok(s)) if s.format == seal::SEAL_FORMAT => seal::verify_block(&s, text.as_bytes(), ATTEST, known),
                Some(Ok(s)) if s.format > seal::SEAL_FORMAT => Signing::Invalid { why: Reason::TooNew { what: "seal", format: s.format, known: seal::SEAL_FORMAT } },
                _ => Signing::Invalid { why: Reason::BadSignature },
            };
            let at = match &signing {
                Signing::Valid { by: Some(b), .. } => Some(b.at),
                _ => None,
            };
            WitnessCheck { kind, signing: Some(signing), at, key: None, name }
        })
        .collect()
}

/// A time-stamp token witness (`{ kind: "rfc3161", token: <hex DER> }`) over the SHA-256 of `text`: its time, its
/// certificate's SHA-256 and name. `None` when it does not check out, or this build has no `tsa` module.
#[cfg(feature = "tsa")]
fn check_token(w: &Value, text: &str) -> Option<(i64, String, String)> {
    use sha2::Digest;
    let token = crate::keys::unhex(w.get("token")?.as_str()?)?;
    let digest: [u8; 32] = sha2::Sha256::digest(text.as_bytes()).into();
    crate::tsa::check(&token, &digest).ok().map(|c| (c.at, c.cert, c.name))
}

#[cfg(not(feature = "tsa"))]
fn check_token(_: &Value, _: &str) -> Option<(i64, String, String)> {
    None
}

/// Checks a proof (single-item, or a whole volume) of `original`: the original's digest leads to the root through the
/// path, or through each earlier layer in turn; every witness of every layer checked. `proofMismatch` when the
/// original (or an earlier layer) is not what the proof is of.
pub fn check_item(proof: &[u8], original: &[u8], known: Known) -> Result<Checked, FormatError> {
    let mut layers = vec![];
    let mut cur = read(proof)?;
    loop {
        if layers.len() >= MAX_LAYERS {
            return Err(Reason::TooBig.into());
        }
        // D803: a renewing layer's leaf covers the earlier proof and the original together, or (written before) the
        // earlier proof alone.
        let ds: Vec<(String, bool)> = match &cur.earlier {
            Some(e) => vec![(renewal_digest(&cur.hash, e, original)?, true), (digest(&cur.hash, e.as_bytes())?, false)],
            None => vec![(digest(&cur.hash, original)?, true)],
        };
        let leaf = match &cur.path {
            Some(_) => cur.leaves[0].clone(),
            None => cur.leaves.iter().find(|l| ds.iter().any(|(d, _)| *d == l.digest)).cloned().ok_or(Reason::ProofMismatch)?,
        };
        let Some((_, covers_original)) = ds.iter().find(|(d, _)| *d == leaf.digest) else {
            return Err(Reason::ProofMismatch.into());
        };
        layers.push(LayerCheck { hash: cur.hash.clone(), root: cur.root.clone(), made: cur.made, by: cur.by.clone(), what: leaf.what.clone(), covers_original: *covers_original, witnesses: check_witnesses(&cur, known) });
        match cur.earlier.take() {
            Some(e) => cur = read(e.as_bytes())?,
            None => return Ok(Checked { layers }),
        }
    }
}

impl Checked {
    /// The time the original is proven to have been there by (7-0 §7.6): in each layer the earliest time among the
    /// witnesses `trusted` takes, the oldest layer's counting (a newer layer only keeps an older one standing). `None`
    /// when the oldest layer has no witness the reader takes. `trusted` gets the signing of a `sig` witness.
    pub fn not_after(&self, trusted: &dyn Fn(&WitnessCheck) -> bool) -> Option<i64> {
        let oldest = self.layers.last()?;
        oldest.witnesses.iter().filter(|w| w.at.is_some() && trusted(w)).filter_map(|w| w.at).min()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::card2::{self, tests as tc};
    use crate::doc::Doc;
    use crate::keys::test_key::TestSigner;

    fn d(i: u8) -> [u8; 32] {
        h(&[&[i]])
    }

    /// RFC 6962 §2.1.1 by hand for 1–8 leaves: the path of every leaf leads to the root, and changes break it.
    #[test]
    fn paths_lead_to_the_root_for_every_size() {
        for n in 1..=9u8 {
            let ds: Vec<[u8; 32]> = (0..n).map(d).collect();
            let root = tree_root(&ds);
            for m in 0..n as usize {
                let p = audit_path(&ds, m);
                assert_eq!(root_from_path(&ds[m], &p), root, "n={n} m={m}");
                assert_ne!(root_from_path(&d(99), &p), root);
            }
        }
        // Three leaves: ((a b) c), not (a (b c)).
        let ds = [d(0), d(1), d(2)];
        assert_eq!(tree_root(&ds), node_hash(&node_hash(&leaf_hash(&ds[0]), &leaf_hash(&ds[1])), &leaf_hash(&ds[2])));
    }

    struct Dev {
        key: TestSigner,
        cert: Doc,
        card: card2::Card2,
        at: i64,
    }
    impl Sealer for Dev {
        fn device(&self) -> &Doc {
            &self.cert
        }
        fn card(&self) -> &card2::Card2 {
            &self.card
        }
        fn member(&self) -> Option<(&Doc, &card2::Card2)> {
            None
        }
        fn name(&self) -> String {
            "T".into()
        }
        fn now(&self) -> i64 {
            self.at
        }
        fn sign(&self, m: &[u8]) -> Result<String, FormatError> {
            crate::keys::Signer::sign(&self.key, m)
        }
    }

    fn dev() -> Dev {
        let root = TestSigner::new(1);
        let key = TestSigner::new(2);
        let cert = tc::cert(&root, &key, 10);
        let card = card2::make(&root, &tc::body("P", 1, vec![cert.clone()], vec![], vec![])).unwrap();
        Dev { key, cert, card, at: 1000 }
    }

    fn originals() -> Vec<Vec<u8>> {
        (0..5).map(|i| format!("original {i}").into_bytes()).collect()
    }

    fn vol(dev: &Dev) -> ProofFile {
        let leaves = originals().iter().map(|o| Leaf { digest: digest("sha256", o).unwrap(), what: "letter-in".into(), reference: None }).collect();
        let mut v = volume("sha256", 500, "ROOT", leaves).unwrap();
        v.witnesses.push(attest(dev, &v.hash, &v.root).unwrap());
        v
    }

    #[test]
    fn a_single_item_proof_checks_against_its_original_and_no_other() {
        let dev = dev();
        let v = vol(&dev);
        let o = &originals()[3];
        let s = single(&v, &digest("sha256", o).unwrap()).unwrap();
        assert_eq!(s.leaves.len(), 1);
        let c = check_item(&to_bytes(&s), o, &|_: &str| None).unwrap();
        assert_eq!(c.layers.len(), 1);
        assert!(matches!(c.layers[0].witnesses[0].signing, Some(Signing::Valid { .. })));
        assert_eq!(c.not_after(&|_| true), Some(1000));
        assert_eq!(c.not_after(&|_| false), None);
        // The whole volume proves it too.
        assert!(check_item(&to_bytes(&v), o, &|_: &str| None).is_ok());
        // One byte changed: not what it is a proof of.
        let mut o2 = o.clone();
        o2[0] ^= 1;
        assert_eq!(check_item(&to_bytes(&s), &o2, &|_: &str| None).unwrap_err().reason, Reason::ProofMismatch);
        // A changed path or root: refused on reading.
        let mut s2 = s.clone();
        s2.path.as_mut().unwrap()[0].1 = hex(&d(7));
        assert_eq!(read(&to_bytes(&s2)).unwrap_err().reason, Reason::ProofMismatch);
    }

    #[test]
    fn a_witness_over_another_root_or_for_another_purpose_does_not_count() {
        let dev = dev();
        let mut v = vol(&dev);
        v.witnesses.push(attest(&dev, "sha256", &hex(&d(1))).unwrap());
        // Signed over another root: not this volume's witness. A kind not known here: skipped, said so.
        v.witnesses.push(serde_json::json!({ "kind": "rfc3161", "token": "AA" }));
        let w = check_witnesses(&v, &|_: &str| None);
        assert!(matches!(w[0].signing, Some(Signing::Valid { .. })));
        assert_eq!(w[1].signing, Some(Signing::Invalid { why: Reason::BadSignature }));
        assert_eq!((w[2].kind.as_str(), &w[2].signing, w[2].at), ("rfc3161", &None, None));
    }

    #[test]
    fn a_renewed_layer_carries_the_earlier_one_unchanged_and_both_are_checked() {
        let dev = dev();
        let v1 = vol(&dev);
        let o = &originals()[1];
        let s1 = String::from_utf8(to_bytes(&single(&v1, &digest("sha256", o).unwrap()).unwrap())).unwrap();
        let mut v2 = volume("sha256", 9000, "ROOT", vec![Leaf { digest: renewal_digest("sha256", &s1, o).unwrap(), what: "proof".into(), reference: None }, Leaf { digest: hex(&d(3)), what: "letter-in".into(), reference: None }]).unwrap();
        let dev2 = Dev { at: 9100, ..dev };
        v2.witnesses.push(attest(&dev2, &v2.hash, &v2.root).unwrap());
        let s2 = renewed(&v2, &s1, Some(o)).unwrap();
        let c = check_item(&to_bytes(&s2), o, &|_: &str| None).unwrap();
        assert_eq!(c.layers.iter().map(|l| (l.what.as_str(), l.witnesses[0].at, l.covers_original)).collect::<Vec<_>>(), vec![("proof", Some(9100), true), ("letter-in", Some(1000), true)]);
        // D803: the new layer covers the original itself: another original under the same earlier proof is refused.
        assert_eq!(check_item(&to_bytes(&s2), b"another", &|_: &str| None).unwrap_err().reason, Reason::ProofMismatch);
        // The form written before (the earlier proof's digest alone) still reads, covering only that proof.
        let mut v3 = volume("sha256", 9000, "ROOT", vec![Leaf { digest: digest("sha256", s1.as_bytes()).unwrap(), what: "proof".into(), reference: None }]).unwrap();
        v3.witnesses.push(attest(&dev2, &v3.hash, &v3.root).unwrap());
        let s3 = renewed(&v3, &s1, Some(o)).unwrap();
        let c3 = check_item(&to_bytes(&s3), o, &|_: &str| None).unwrap();
        assert_eq!(c3.layers.iter().map(|l| l.covers_original).collect::<Vec<_>>(), vec![false, true]);
        // The time is the oldest layer's.
        assert_eq!(c.not_after(&|_| true), Some(1000));
        // The earlier text changed by one character: refused.
        let mut bad = s2.clone();
        bad.earlier = Some(s1.replacen("letter-in", "letter-ix", 1));
        assert_eq!(check_item(&to_bytes(&bad), o, &|_: &str| None).unwrap_err().reason, Reason::ProofMismatch);
    }

    /// D803 (spec §26.2): a volume's `hash` makes its whole tree. A `sha256` one is as before; one of the drill digest
    /// hashes leaves and nodes with it, and a path checked with SHA-256 does not lead to its root.
    #[test]
    fn the_volume_s_hash_makes_the_whole_tree() {
        crate::keys::drill::enable_here();
        let mut ds: Vec<[u8; 32]> = (0..5).map(d).collect();
        ds.sort();
        assert_eq!(tree_root_with("sha256", &ds), tree_root(&ds));
        let t = tree_root_with(TEST_SHA256, &ds);
        assert_ne!(t, tree_root(&ds));
        let by_hand: [u8; 32] = Sha256::new().chain_update(b"test-sha256\0").chain_update([0u8]).chain_update(ds[0]).finalize().into();
        assert_eq!(leaf_hash_with(TEST_SHA256, &ds[0]), by_hand);
        for m in 0..5 {
            let p = audit_path_with(TEST_SHA256, &ds, m);
            assert_eq!(root_from_path_with(TEST_SHA256, &ds[m], &p), t);
            assert_ne!(root_from_path(&ds[m], &p), t);
        }
        let leaves: Vec<Leaf> = ds.iter().map(|x| Leaf { digest: hex(x), what: "x".into(), reference: None }).collect();
        let v = volume(TEST_SHA256, 1, "ROOT", leaves).unwrap();
        assert_eq!(v.root, hex(&t));
        let one = single(&v, &hex(&ds[2])).unwrap();
        assert!(read(&to_bytes(&one)).is_ok());
        assert!(read(&to_bytes(&v)).is_ok());
        crate::keys::drill::disable_here();
    }

    #[test]
    fn newer_formats_and_digests_say_update() {
        let dev = dev();
        let v = vol(&dev);
        let mut j: Value = serde_json::from_slice(&to_bytes(&v)).unwrap();
        j["format"] = 2.into();
        assert!(read(&serde_json::to_vec(&j).unwrap()).unwrap_err().reason.is_too_new());
        j["format"] = 1.into();
        j["hash"] = "test-sha3".into();
        assert_eq!(read(&serde_json::to_vec(&j).unwrap()).unwrap_err().reason, Reason::TooNewAlg("test-sha3".into()));
        // An unknown key is ignored (R3).
        j["hash"] = "sha256".into();
        j["later"] = "x".into();
        assert!(read(&serde_json::to_vec(&j).unwrap()).is_ok());
    }

    #[test]
    fn a_volume_takes_each_digest_once_in_order() {
        let a = Leaf { digest: hex(&d(1)), what: "stamp".into(), reference: Some("r".into()) };
        let b = Leaf { digest: hex(&d(2)), what: "letter-in".into(), reference: None };
        let v = volume("sha256", 1, "X", vec![b.clone(), a.clone(), b.clone()]).unwrap();
        assert_eq!(v.leaves.len(), 2);
        assert!(v.leaves[0].digest < v.leaves[1].digest);
        assert!(volume("sha256", 1, "X", vec![]).is_err());
    }
}
