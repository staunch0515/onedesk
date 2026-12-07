//! Before stage 7 (docs/blueprint/stages/7-0-signature-agility.md §7, D620–D625): proof records. The kernel does only
//! what is general and cannot be done without the signatures (原-21): it lists the originals kept (§6), computes a
//! volume's fingerprint tree and keeps it (table `proofs`, synced as the side record `proof`), has this device sign
//! `attest` over a volume's root (a plugin never holds the key), checks a witness before it is kept, writes one item's
//! proof out, and counts the proofs when a signature is shown (§7.6). When to make a volume, which originals, whom to
//! ask: the plugin that plays the register of evidence decides (`host.evidence.*`, `requires.evidence`).

use onedesk_formats::proof::{self, Leaf, ProofFile, WitnessCheck};
use onedesk_formats::Signing;
use onedesk_protocol::SigningProof;
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};

use crate::kernel::Inner;
use crate::manifest::Plugin;
use crate::pipeline::{db_err, Command, Outcome, Tx};
use crate::sandbox::CallInfo;
use crate::util::*;

/// Most originals one volume takes.
pub const MAX_LEAVES: usize = 100_000;
/// Most witnesses one volume keeps.
pub const MAX_WITNESSES: usize = 64;
/// Largest witness (a signature block carrying a card).
const MAX_WITNESS_BYTES: usize = 512 * 1024;

/// A volume as kept here.
#[derive(Debug, Clone)]
pub struct VolumeRow {
    pub id: String,
    pub hash: String,
    pub root: String,
    pub made: i64,
    pub by: String,
    pub leaves: Vec<Leaf>,
    pub witnesses: Vec<Value>,
}

impl VolumeRow {
    fn file(&self) -> ProofFile {
        ProofFile { format: proof::PROOF_FORMAT, hash: self.hash.clone(), made: self.made, by: self.by.clone(), leaves: self.leaves.clone(), root: self.root.clone(), path: None, earlier: None, witnesses: self.witnesses.clone() }
    }
}

/// A volume's id: the first 32 hex digits of `SHA-256(root \n made \n by)`.
pub fn volume_id(root: &str, made: i64, by: &str) -> String {
    crate::identity::sha256_hex(format!("{root}\n{made}\n{by}").as_bytes())[..32].to_string()
}

/// Records a volume (made here or on another computer); its witnesses are merged into those kept.
pub(crate) fn write_volume(c: &Connection, v: &VolumeRow, unit: &str, at: i64) -> rusqlite::Result<()> {
    let leaves = serde_json::to_string(&v.leaves).unwrap_or_else(|_| "[]".into());
    c.prepare_cached("INSERT OR IGNORE INTO proofs (id, hash, root, made, by, count, leaves, witnesses, unit, at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, '[]', ?8, ?9)")?
        .execute(params![v.id, v.hash, v.root, v.made, v.by, v.leaves.len() as i64, leaves, unit, at])?;
    let mut st = c.prepare_cached("INSERT OR IGNORE INTO proof_leaves (digest, proof) VALUES (?1, ?2)")?;
    for l in &v.leaves {
        st.execute(params![l.digest, v.id])?;
    }
    for w in &v.witnesses {
        add_witness(c, &v.id, w)?;
    }
    Ok(())
}

/// Adds a witness to a volume (once). Whether it was new.
pub(crate) fn add_witness(c: &Connection, id: &str, w: &Value) -> rusqlite::Result<bool> {
    let Some(text): Option<String> = c.query_row("SELECT witnesses FROM proofs WHERE id = ?1", [id], |r| r.get(0)).optional()? else { return Ok(false) };
    let mut list: Vec<Value> = serde_json::from_str(&text).unwrap_or_default();
    if list.contains(w) || list.len() >= MAX_WITNESSES {
        return Ok(false);
    }
    list.push(w.clone());
    c.execute("UPDATE proofs SET witnesses = ?2 WHERE id = ?1", params![id, serde_json::to_string(&list).unwrap_or_default()])?;
    Ok(true)
}

/// A volume kept here, and its unit.
pub(crate) fn load(c: &Connection, id: &str) -> rusqlite::Result<Option<(VolumeRow, Option<String>)>> {
    c.query_row("SELECT id, hash, root, made, by, leaves, witnesses, unit FROM proofs WHERE id = ?1", [id], |r| {
        let leaves: String = r.get(5)?;
        let witnesses: String = r.get(6)?;
        Ok((
            VolumeRow { id: r.get(0)?, hash: r.get(1)?, root: r.get(2)?, made: r.get(3)?, by: r.get(4)?, leaves: serde_json::from_str(&leaves).unwrap_or_default(), witnesses: serde_json::from_str(&witnesses).unwrap_or_default() },
            r.get(7)?,
        ))
    })
    .optional()
}

/// The volumes an original is in, oldest first.
pub(crate) fn volumes_of(c: &Connection, digest: &str) -> rusqlite::Result<Vec<VolumeRow>> {
    let ids: Vec<String> = c.prepare_cached("SELECT p.id FROM proof_leaves l JOIN proofs p ON p.id = l.proof WHERE l.digest = ?1 ORDER BY p.made, p.id")?.query_map([digest], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
    let mut out = vec![];
    for id in ids {
        if let Some((v, _)) = load(c, &id)? {
            out.push(v);
        }
    }
    Ok(out)
}

/// Applies a side record `proof` from another computer: a volume (with `leaves`), or witnesses added to one.
pub(crate) fn apply(c: &Connection, d: &Value, unit: &str, at: i64) -> rusqlite::Result<()> {
    let Some(id) = d.get("id").and_then(Value::as_str) else { return Ok(()) };
    let witnesses: Vec<Value> = d.get("witnesses").and_then(Value::as_array).cloned().unwrap_or_default();
    if let Some(leaves) = d.get("leaves") {
        let s = |k: &str| d.get(k).and_then(Value::as_str).unwrap_or_default().to_string();
        let v = VolumeRow { id: id.into(), hash: s("hash"), root: s("root"), made: d.get("made").and_then(Value::as_i64).unwrap_or(0), by: s("by"), leaves: serde_json::from_value(leaves.clone()).unwrap_or_default(), witnesses };
        // Only a volume whose root its leaves give is kept.
        if proof::volume(&v.hash, v.made, &v.by, v.leaves.clone()).is_ok_and(|f| f.root == v.root && f.leaves == v.leaves) {
            write_volume(c, &v, unit, at)?;
        }
        return Ok(());
    }
    for w in &witnesses {
        add_witness(c, id, w)?;
    }
    Ok(())
}

/// 7-0 §8.4 (D631): a row of whom the person takes as a witness (`trusted`), or took off the list.
pub(crate) fn write_trust(c: &Connection, key: &str, kind: &str, name: &str, trusted: bool, at: i64) -> rusqlite::Result<()> {
    c.prepare_cached(
        "INSERT INTO witness_trust (key, kind, name, trusted, at) VALUES (?1, ?2, ?3, ?4, ?5)
         ON CONFLICT (key) DO UPDATE SET kind = excluded.kind, name = excluded.name, trusted = excluded.trusted, at = excluded.at WHERE excluded.at >= witness_trust.at",
    )?
    .execute(params![key, kind, name, trusted as i64, at])?;
    Ok(())
}

/// Applies a side record `trust` from another computer (the later change wins).
pub(crate) fn apply_trust(c: &Connection, d: &Value) -> rusqlite::Result<()> {
    let s = |k: &str| d.get(k).and_then(Value::as_str).unwrap_or_default().to_string();
    let key = s("key");
    if key.is_empty() {
        return Ok(());
    }
    write_trust(c, &key, &s("kind"), &s("name"), d.get("trusted").and_then(Value::as_bool).unwrap_or(false), d.get("at").and_then(Value::as_i64).unwrap_or(0))
}

/// Whether the person takes `key` as a witness (`Some(true)`), took it off (`Some(false)`), or has not said; and the name
/// they know it by.
pub(crate) fn trust_of(c: &Connection, key: &str) -> rusqlite::Result<Option<(bool, String)>> {
    c.query_row("SELECT trusted, name FROM witness_trust WHERE key = ?1", [key], |r| Ok((r.get::<_, i64>(0)? != 0, r.get(1)?))).optional()
}

impl Tx<'_> {
    pub(crate) fn trust(&mut self, key: &str, kind: &str, name: &str, trusted: bool) -> KResult<Outcome> {
        let unit = crate::units::workspace_unit(self.tx).map_err(db_err)?;
        write_trust(self.tx, key, kind, name, trusted, self.at).map_err(db_err)?;
        self.journal.borrow_mut().aux(unit, None, "trust", json!({ "key": key, "kind": kind, "name": name, "trusted": trusted, "at": self.at }));
        self.audit(if trusted { "witness.trust" } else { "witness.distrust" }, key, &json!({ "kind": kind }))?;
        Ok(Outcome { changed: true, ..Default::default() })
    }

    pub(crate) fn volume(&mut self, v: &VolumeRow) -> KResult<Outcome> {
        let unit = crate::units::workspace_unit(self.tx).map_err(db_err)?;
        write_volume(self.tx, v, &unit, self.at).map_err(db_err)?;
        self.journal.borrow_mut().aux(unit, None, "proof", json!({ "id": v.id, "hash": v.hash, "root": v.root, "made": v.made, "by": v.by, "leaves": v.leaves, "witnesses": v.witnesses }));
        self.audit("proof.volume", &v.id, &json!({ "root": v.root, "count": v.leaves.len() }))?;
        Ok(Outcome { changed: true, ..Default::default() })
    }

    pub(crate) fn witness(&mut self, id: &str, w: &Value) -> KResult<Outcome> {
        let unit = crate::units::workspace_unit(self.tx).map_err(db_err)?;
        let added = add_witness(self.tx, id, w).map_err(db_err)?;
        if added {
            self.journal.borrow_mut().aux(unit, None, "proof", json!({ "id": id, "witnesses": [w] }));
            self.audit("proof.witness", id, &json!({ "kind": w.get("kind") }))?;
        }
        Ok(Outcome { changed: added, ..Default::default() })
    }
}

/// What a witness says, for the page: its kind, who, when, whether it checks out and whether this reader takes it.
#[derive(Debug, Clone)]
struct Taken {
    name: String,
    at: i64,
    /// One of this person's own devices: it proves no time to anyone else (7-0 §8.3, D771).
    mine: bool,
    /// The locks its own signature is made with (a `sig`'s `algs`, a postmark's registry key's), for whether they are
    /// retired by now (7-0 §7.6, D800). None for a time-stamp token: its locks are not in the table.
    locks: Vec<String>,
}

impl Inner {
    /// Whether this reader takes a witness's time, and by what name (7-0 §8.4): a valid signature block — checked again
    /// against the cards kept here — of this person (one of their own devices) or of a contact they have checked and not
    /// taken off the list; a postmark or a time-stamp token that checks out, of a registry or service on their list.
    fn taken(&self, w: &WitnessCheck) -> Option<Taken> {
        let Some(signing) = w.signing.as_ref() else {
            if !w.valid() {
                return None;
            }
            let key = w.key.as_deref()?;
            let (trusted, name) = self.read(|c| trust_of(c, key)).ok().flatten()?;
            let locks = if w.kind == proof::POSTMARK { vec![onedesk_formats::keys::alg_of(key).to_string()] } else { vec![] };
            return trusted.then(|| Taken { name: if name.is_empty() { w.name.clone().unwrap_or_else(|| short(key)) } else { name }, at: w.at.unwrap_or_default(), mine: false, locks });
        };
        let s = self.recheck(signing);
        let Signing::Valid { public_key, name, by: Some(b), .. } = &s else { return None };
        let who = self.signed_by(public_key, name);
        let locks = if b.algs.is_empty() { vec!["ed25519".to_string()] } else { b.algs.clone() };
        match who.known.as_str() {
            "self" => Some(Taken { name: b.device_name.clone(), at: w.at?, mine: true, locks }),
            "checked" => {
                let fp = crate::identity::fingerprint(public_key).unwrap_or_default();
                if self.read(|c| trust_of(c, &fp)).ok().flatten().is_some_and(|(t, _)| !t) {
                    return None;
                }
                Some(Taken { name: if b.person_name.is_empty() { name.clone() } else { b.person_name.clone() }, at: w.at?, mine: false, locks })
            }
            _ => None,
        }
    }

    /// The proof an original has here (7-0 §7.6): over every volume it is in, the earliest time a witness this reader
    /// takes gives, this person's own devices left out (7-0 §8.3, D771: they prove no time to anyone else). `bytes`: the original, when here, so each volume's path is checked against it too.
    /// A witness whose own locks are all retired by now counts only when its layer is proven, by a newer layer that
    /// renewed it, to have been there before that day — layer by layer from the oldest up (7-0 §7.6, 7-5 §9.2 item 4,
    /// D800).
    pub(crate) fn proof_of(&self, digest: &str, bytes: Option<&[u8]>) -> KResult<Option<SigningProof>> {
        let vols = self.read(|c| volumes_of(c, digest))?;
        let known = |root: &str| self.known_person(root);
        let table = self.algorithms();
        let mut best: Option<i64> = None;
        let mut by: Vec<String> = vec![];
        let mut layers = 0u32;
        for v in vols {
            let Some(one) = proof::single(&v.file(), digest) else { continue };
            let checks = match bytes {
                Some(b) => match proof::check_item(&proof::to_bytes(&one), b, &known) {
                    Ok(c) => c.layers.into_iter().next().map(|l| l.witnesses).unwrap_or_default(),
                    Err(_) => continue,
                },
                None => proof::check_witnesses(&one, &known),
            };
            let text = String::from_utf8(proof::to_bytes(&one)).unwrap_or_default();
            let original = match bytes {
                Some(b) => Some(b.to_vec()),
                None => self.original_bytes(digest)?,
            };
            let taken: Vec<Taken> = self.standing(&table, &checks, &text, original.as_deref(), 0)?;
            if taken.is_empty() {
                continue;
            }
            layers += 1;
            for t in taken {
                best = Some(best.map_or(t.at, |b| b.min(t.at)));
                if !by.contains(&t.name) {
                    by.push(t.name);
                }
            }
        }
        Ok(best.map(|not_after| SigningProof { not_after, by, layers }))
    }

    /// The witnesses of one layer (`checks`; `text`: that layer's single-item proof) whose time this reader takes: taken
    /// (7-0 §8.4), not this person's own, and not resting on a lock retired by now unless the layer is proven to have
    /// been there before that day (7-0 §7.6, D800).
    fn standing(&self, table: &onedesk_formats::algorithms::Table, checks: &[WitnessCheck], text: &str, original: Option<&[u8]>, depth: usize) -> KResult<Vec<Taken>> {
        let now = now_ms();
        let mut out = vec![];
        for t in checks.iter().filter_map(|w| self.taken(w)).filter(|t| !t.mine) {
            match retired_by(table, &t.locks, now) {
                None => out.push(t),
                Some(from) => {
                    if self.layer_proven_before(table, text, original, from, depth + 1)? {
                        out.push(t);
                    }
                }
            }
        }
        Ok(out)
    }

    /// Whether a layer (its single-item proof `text`) is proven, by a volume that renewed it, to have been there before
    /// `before` (7-0 §7.7): one of that volume's standing witnesses gives an earlier time.
    fn layer_proven_before(&self, table: &onedesk_formats::algorithms::Table, text: &str, original: Option<&[u8]>, before: i64, depth: usize) -> KResult<bool> {
        if depth >= proof::MAX_LAYERS {
            return Ok(false);
        }
        let known = |root: &str| self.known_person(root);
        for (_, v) in self.renewals_of(text, original)? {
            let Some(r) = proof::renewed(&v.file(), text, original) else { continue };
            let checks = proof::check_witnesses(&r, &known);
            let outer = String::from_utf8(proof::to_bytes(&r)).unwrap_or_default();
            if self.standing(table, &checks, &outer, original, depth)?.iter().any(|t| t.at < before) {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// The volumes here that renewed a single-item proof (`text`) of `original`: their leaf is the two together
    /// (D803), or — written before — the proof's digest alone. With the digest the leaf has.
    fn renewals_of(&self, text: &str, original: Option<&[u8]>) -> KResult<Vec<(String, VolumeRow)>> {
        let mut out: Vec<(String, VolumeRow)> = vec![];
        for h in proof::HASHES.iter().copied().chain([proof::TEST_SHA256]).filter(|h| proof::known_hash(h)) {
            let mut ds: Vec<String> = original.and_then(|o| proof::renewal_digest(h, text, o).ok()).into_iter().collect();
            ds.extend(proof::digest(h, text.as_bytes()).ok());
            for d in ds {
                for v in self.read(|c| volumes_of(c, &d))?.into_iter().filter(|v| v.hash == h) {
                    if !out.iter().any(|(_, o)| o.id == v.id) {
                        out.push((d.clone(), v));
                    }
                }
            }
        }
        Ok(out)
    }

    /// An original's bytes (by its SHA-256), when kept here.
    fn original_bytes(&self, digest: &str) -> KResult<Option<Vec<u8>>> {
        let blob: Option<String> = self.read(|c| c.query_row("SELECT blob FROM originals WHERE digest = ?1 LIMIT 1", [digest], |r| r.get(0)).optional())?;
        Ok(blob.and_then(|b| std::fs::read(crate::blobs::path(&self.ws.dir, &b)).ok()))
    }

    /// The original a single-item proof (`text`, renewed any number of times) is of, when kept here: the innermost
    /// layer's leaf, a SHA-256 digest (the kernel makes first layers with SHA-256 only).
    fn original_under(&self, text: &str) -> KResult<Option<Vec<u8>>> {
        let mut cur = text.to_string();
        for _ in 0..proof::MAX_LAYERS {
            let Ok(p) = proof::read(cur.as_bytes()) else { return Ok(None) };
            match p.earlier {
                Some(e) => cur = e,
                None if p.hash == "sha256" && p.leaves.len() == 1 => return self.original_bytes(&p.leaves[0].digest),
                None => return Ok(None),
            }
        }
        Ok(None)
    }

    /// A signing as shown, with the proof of the original it is of: a device revoked after the proven time no longer
    /// marks it (V7, D624).
    pub(crate) fn signing_with_proof(&self, signing: &Signing, digest: &str, bytes: Option<&[u8]>) -> KResult<onedesk_protocol::PluginSigning> {
        let proof = self.proof_of(digest, bytes)?;
        let s = match &proof {
            // D804: a revocation counts from the earlier of its date and when a volume here proves its signed text.
            Some(p) => onedesk_formats::seal::proven_before_with(signing, p.not_after, &|root: &str| self.known_person(root), &|text: &str| {
                let d = crate::blobs::hash(text.as_bytes());
                self.proof_of(&d, Some(text.as_bytes())).ok().flatten().map(|p| p.not_after)
            }),
            None => signing.clone(),
        };
        let mut out = self.plugin_signing(&s);
        if matches!(s, Signing::Valid { .. }) {
            out.proof = proof;
            // With the proof: a retired lock's signature from before that day counts again.
            out.status = "valid".into();
            self.retire(&mut out, &s);
        }
        Ok(out)
    }

    /* ------------------------------------------------------------------ host.evidence */

    pub(crate) async fn host_evidence(&self, plugin: &'static Plugin, info: &CallInfo, op: &str, args: &Value) -> KResult<Value> {
        if !plugin.manifest.requires.evidence {
            return Err(denied("notRequested"));
        }
        // Writing: where the user acted (a run, a command, a page event) or the plugin's own alarm (a scheduled run) —
        // never an AI's call, a pure computation, an event handler, nor a call another plugin made.
        let writing = matches!(op, "volume" | "attest" | "witness" | "export" | "attestFor" | "trust" | "distrust");
        if writing && (info.ai || info.pure || info.event || !info.callers.is_empty()) {
            return Err(denied(if info.ai { "aiRun" } else { "notInRun" }));
        }
        // 7-0 §8.4 (D631): whom the person takes as a witness changes only where they acted, never by an alarm.
        if matches!(op, "trust" | "distrust") && info.scheduled {
            return Err(denied("scheduled"));
        }
        match op {
            "originals" => self.ev_originals(args),
            "status" => self.ev_status(args),
            "trusted" => self.ev_trusted(),
            "trust" | "distrust" => {
                let o = args.get(0).cloned().unwrap_or(Value::Null);
                let s = |k: &str| o.get(k).and_then(Value::as_str).map(|x| x.trim().to_string()).unwrap_or_default();
                let (key, kind) = (s("key"), s("kind"));
                if key.is_empty() || key.len() > 200 || !matches!(kind.as_str(), proof::SIG | proof::POSTMARK | proof::RFC3161) {
                    return Err(invalid_params("key, kind"));
                }
                let name: String = s("name").chars().take(200).collect();
                self.execute(plugin.actor(), Command::Trust { key, kind, name, trusted: op == "trust" }).await?;
                self.ev_trusted()
            }
            // 7-0 §8.4 (D632): this device's signature over someone else's root (a colleague asked; the plugin answers only
            // when its owner switched witnessing for others on). Only the statement is signed: nothing of theirs is kept.
            "attestFor" => {
                let o = args.get(0).cloned().unwrap_or(Value::Null);
                let hash = o.get("hash").and_then(Value::as_str).unwrap_or("sha256");
                let root = o.get("root").and_then(Value::as_str).unwrap_or_default();
                if !proof::known_hash(hash) {
                    return Err(format_error(onedesk_formats::Reason::TooNewAlg(hash.into()).into()));
                }
                if root.len() != 64 || !root.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)) {
                    return Err(invalid_params("root"));
                }
                let sealer = self.sealer(None, proof::ATTEST)?;
                let w = proof::attest(&sealer, hash, root).map_err(format_error)?;
                self.execute(plugin.actor(), Command::Audit { op: "proof.attestFor".into(), object: root.to_string(), summary: json!({ "hash": hash }) }).await?;
                Ok(w)
            }
            "volume" => self.ev_volume(plugin, args).await,
            "attest" => {
                let id = arg_id(args)?;
                let (v, _) = self.read(|c| load(c, &id))?.ok_or_else(|| not_found("volume"))?;
                let sealer = self.sealer(None, proof::ATTEST)?;
                let w = proof::attest(&sealer, &v.hash, &v.root).map_err(format_error)?;
                self.execute(plugin.actor(), Command::Witness { id: id.clone(), witness: w }).await?;
                self.ev_volume_info(&id)
            }
            "witness" => {
                let id = arg_id(args)?;
                let w = args.get(1).cloned().filter(Value::is_object).ok_or_else(|| invalid_params("witness must be an object"))?;
                if serde_json::to_vec(&w).map(|b| b.len()).unwrap_or(usize::MAX) > MAX_WITNESS_BYTES {
                    return Err(invalid("tooLarge"));
                }
                let (v, _) = self.read(|c| load(c, &id))?.ok_or_else(|| not_found("volume"))?;
                // Checked against this volume's root first; one that does not check out, or of a kind not known
                // here, is refused.
                let mut f = v.file();
                f.witnesses = vec![w.clone()];
                let check = proof::check_witnesses(&f, &|root: &str| self.known_person(root)).pop().ok_or_else(|| invalid("badWitness"))?;
                if !check.known_kind() {
                    return Err(invalid("unknownWitness"));
                }
                if !check.valid() {
                    return Err(invalid("badWitness"));
                }
                // 7-0 §8.4 (D631): a registry or a time-stamp service the person's own register asked is on their list
                // from then on (unless they took it off).
                if let (None, Some(key)) = (&check.signing, &check.key) {
                    if self.read(|c| trust_of(c, key))?.is_none() {
                        let name = w.get("name").and_then(Value::as_str).map(String::from).or(check.name.clone()).unwrap_or_default();
                        self.execute(plugin.actor(), Command::Trust { key: key.clone(), kind: check.kind.clone(), name: name.chars().take(200).collect(), trusted: true }).await?;
                    }
                }
                self.execute(plugin.actor(), Command::Witness { id: id.clone(), witness: w }).await?;
                self.ev_volume_info(&id)
            }
            #[cfg(feature = "files")]
            "export" => self.ev_export(plugin, args).await,
            _ => Err(err_p(onedesk_protocol::ErrorCode::UnknownMethod, &[("method", &format!("evidence.{op}"))])),
        }
    }

    /// `evidence.originals({ since?, what?, unproven? })`: the originals kept, oldest first — `digest`, `what`, `ref`,
    /// `at`, `size`, `here`, `volumes` (how many volumes it is in). No bytes.
    fn ev_originals(&self, args: &Value) -> KResult<Value> {
        let o = args.get(0).cloned().unwrap_or(Value::Null);
        let since = o.get("since").and_then(Value::as_i64).unwrap_or(0);
        let whats: Option<Vec<String>> = match o.get("what") {
            None | Some(Value::Null) => None,
            Some(Value::String(s)) => Some(vec![s.clone()]),
            Some(Value::Array(a)) => Some(a.iter().filter_map(Value::as_str).map(String::from).collect()),
            Some(_) => return Err(invalid_params("what")),
        };
        let unproven = o.get("unproven").and_then(Value::as_bool).unwrap_or(false);
        let rows = self.read(|c| {
            let mut st = c.prepare("SELECT o.digest, o.what, o.ref, o.at, o.size, o.blob, (SELECT COUNT(*) FROM proof_leaves l WHERE l.digest = o.digest) FROM originals o WHERE o.at >= ?1 ORDER BY o.at, o.digest, o.what")?;
            let v = st.query_map([since], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, Option<String>>(2)?, r.get::<_, i64>(3)?, r.get::<_, i64>(4)?, r.get::<_, String>(5)?, r.get::<_, i64>(6)?)))?;
            v.collect::<rusqlite::Result<Vec<_>>>()
        })?;
        let out: Vec<Value> = rows
            .into_iter()
            .filter(|r| whats.as_ref().is_none_or(|w| w.contains(&r.1)))
            // An earlier proof kept for a renewing volume is in that volume (under its digest of that volume's `hash`).
            .filter(|r| !unproven || (r.6 == 0 && r.1 != crate::originals::PROOF))
            .map(|(digest, what, reference, at, size, blob, volumes)| json!({ "digest": digest, "what": what, "ref": reference, "at": at, "size": size, "here": crate::blobs::path(&self.ws.dir, &blob).exists(), "volumes": volumes }))
            .collect();
        Ok(Value::Array(out))
    }

    /// `evidence.volume({ digests, hash?, journal? })`: a volume over these originals (each must be kept here); with
    /// `journal`, an account-page summary of each unit this device writes is kept first and goes in too (only one
    /// not in any volume yet). `{ id, root, count }`; no witness yet.
    async fn ev_volume(&self, plugin: &'static Plugin, args: &Value) -> KResult<Value> {
        let o = args.get(0).cloned().unwrap_or(Value::Null);
        let hash = o.get("hash").and_then(Value::as_str).unwrap_or("sha256").to_string();
        if !proof::known_hash(&hash) {
            return Err(format_error(onedesk_formats::Reason::TooNewAlg(hash).into()));
        }
        let mut digests: Vec<String> = o.get("digests").and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_str).map(String::from).collect()).unwrap_or_default();
        if digests.len() > MAX_LEAVES {
            return Err(invalid("tooLarge"));
        }
        // D803: originals go into a first layer by their SHA-256 only; another digest renews (spec §26.3, §28.5).
        if hash != "sha256" && (!digests.is_empty() || o.get("journal").and_then(Value::as_bool) == Some(true)) {
            return Err(invalid("renewOnly"));
        }
        let me = self.person().ok_or_else(|| invalid("noIdentity"))?;
        if o.get("journal").and_then(Value::as_bool) == Some(true) {
            for bytes in self.journal_pages()? {
                let d = self.keep_original_as(plugin.actor(), crate::originals::JOURNAL, None, &bytes, crate::blobs::TYPE_JSON).await?;
                let fresh = self.read(|c| c.query_row("SELECT COUNT(*) FROM proof_leaves WHERE digest = ?1", [&d], |r| r.get::<_, i64>(0)))? == 0;
                if fresh {
                    digests.push(d);
                }
            }
        }
        let mut leaves = vec![];
        // 7-0 §7.7 (D661): renewing — each item of these volumes, as its single-item proof (kept as an original), is a leaf.
        if let Some(ids) = o.get("renew").and_then(Value::as_array) {
            for id in ids.iter().filter_map(Value::as_str) {
                let (v, _) = self.read(|c| load(c, id))?.ok_or_else(|| not_found("volume"))?;
                let f = v.file();
                for l in &f.leaves {
                    let Some(text) = self.item_text(&f, l)? else { continue };
                    // D803: the new digest covers the original too, so the original must be here.
                    let Some(original) = self.original_under(&text)? else { continue };
                    let kept = self.keep_original_as(plugin.actor(), crate::originals::PROOF, None, text.as_bytes(), crate::blobs::TYPE_JSON).await?;
                    leaves.push(Leaf { digest: proof::renewal_digest(&hash, &text, &original).map_err(format_error)?, what: crate::originals::PROOF.into(), reference: Some(kept) });
                }
                if leaves.len() > MAX_LEAVES {
                    return Err(invalid("tooLarge"));
                }
            }
        }
        for d in &digests {
            let row: Option<(String, Option<String>)> = self.read(|c| c.query_row("SELECT what, ref FROM originals WHERE digest = ?1 ORDER BY at LIMIT 1", [d], |r| Ok((r.get(0)?, r.get(1)?))).optional())?;
            let (what, reference) = row.ok_or_else(|| err_p(onedesk_protocol::ErrorCode::NotFound, &[("what", "original"), ("digest", d)]))?;
            leaves.push(Leaf { digest: d.clone(), what, reference });
        }
        if leaves.is_empty() {
            return Err(invalid("empty"));
        }
        let made = now_ms();
        let f = proof::volume(&hash, made, &me.root, leaves).map_err(format_error)?;
        let id = volume_id(&f.root, made, &me.root);
        let v = VolumeRow { id: id.clone(), hash: f.hash, root: f.root.clone(), made, by: me.root, leaves: f.leaves, witnesses: vec![] };
        let count = v.leaves.len();
        self.execute(plugin.actor(), Command::Volume(Box::new(v))).await?;
        Ok(json!({ "id": id, "root": f.root, "count": count }))
    }

    /// The single-item proof text of a leaf of volume `f`: for a renewing layer's leaf the earlier proof (kept as an
    /// original, `ref` its digest) is carried in `earlier`. `None`: the earlier text is not here, or not that leaf's.
    fn item_text(&self, f: &ProofFile, l: &Leaf) -> KResult<Option<String>> {
        let one = if l.what == crate::originals::PROOF {
            let Some(kept) = &l.reference else { return Ok(None) };
            let Some(earlier) = self.kept_text(kept)? else { return Ok(None) };
            let original = self.original_under(&earlier)?;
            proof::renewed(f, &earlier, original.as_deref())
        } else {
            proof::single(f, &l.digest)
        };
        Ok(one.map(|p| String::from_utf8(proof::to_bytes(&p)).unwrap_or_default()))
    }

    /// A kept original's bytes as text (an earlier proof).
    fn kept_text(&self, digest: &str) -> KResult<Option<String>> {
        let blob: Option<String> = self.read(|c| c.query_row("SELECT blob FROM originals WHERE digest = ?1 AND what = ?2 LIMIT 1", rusqlite::params![digest, crate::originals::PROOF], |r| r.get(0)).optional())?;
        Ok(blob.and_then(|b| std::fs::read(crate::blobs::path(&self.ws.dir, &b)).ok()).and_then(|b| String::from_utf8(b).ok()))
    }

    /// Every single-item proof of an original here, the renewed ones too (7-0 §7.7): each volume it is in, then each
    /// renewing volume that took that proof, and so on.
    fn proofs_of(&self, digest: &str) -> KResult<Vec<(String, VolumeRow)>> {
        let mut out = vec![];
        let mut next: Vec<(String, VolumeRow)> = vec![];
        for v in self.read(|c| volumes_of(c, digest))? {
            if let Some(one) = proof::single(&v.file(), digest) {
                next.push((String::from_utf8(proof::to_bytes(&one)).unwrap_or_default(), v));
            }
        }
        let original = self.original_bytes(digest)?;
        for _ in 0..proof::MAX_LAYERS {
            let mut more = vec![];
            for (text, _) in &next {
                for (_, v) in self.renewals_of(text, original.as_deref())? {
                    if let Some(r) = proof::renewed(&v.file(), text, original.as_deref()) {
                        more.push((String::from_utf8(proof::to_bytes(&r)).unwrap_or_default(), v));
                    }
                }
            }
            out.append(&mut next);
            if more.is_empty() {
                break;
            }
            next = more;
        }
        Ok(out)
    }

    /// The account-page summaries of now: for each unit this device has written, `{ hash, n, unit, writer }` (keys in
    /// order, spec §26.1).
    fn journal_pages(&self) -> KResult<Vec<Vec<u8>>> {
        self.read(|c| {
            let writer: Option<String> = c.query_row("SELECT value FROM meta WHERE key = 'journal.writer'", [], |r| r.get(0)).optional()?;
            let Some(writer) = writer else { return Ok(vec![]) };
            let units: Vec<String> = c.prepare("SELECT DISTINCT unit FROM journal WHERE writer = ?1 ORDER BY unit")?.query_map([&writer], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
            let mut out = vec![];
            for u in units {
                if let Some((n, hash)) = crate::journal::chain_end(c, &u, &writer)? {
                    out.push(serde_json::to_vec(&json!({ "hash": hash, "n": n, "unit": u, "writer": writer })).unwrap_or_default());
                }
            }
            Ok(out)
        })
    }

    /// `evidence.status(digest)`: the volumes an original is in and the proof it has (as `SigningProof`);
    /// `evidence.status({ volume })`: one volume, its leaves and its witnesses.
    fn ev_status(&self, args: &Value) -> KResult<Value> {
        // 7-5 §9.3 (D661): the locks and digests in force here and from when each is only verified or retired, so the
        // register can renew before one retires. Read only.
        if args.get(0).and_then(|o| o.get("algorithms")).and_then(Value::as_bool) == Some(true) {
            let t = self.algorithms();
            return Ok(json!({ "items": t.items, "now": now_ms() }));
        }
        if let Some(id) = args.get(0).and_then(|o| o.get("volume")).and_then(Value::as_str) {
            return self.ev_volume_info(id);
        }
        let digest = args.get(0).and_then(Value::as_str).ok_or_else(|| invalid_params("digest must be a string"))?;
        let vols = self.read(|c| volumes_of(c, digest))?;
        let proof = self.proof_of(digest, None)?;
        Ok(json!({
            "digest": digest,
            "volumes": vols.iter().map(|v| json!({ "id": v.id, "root": v.root, "made": v.made, "witnesses": v.witnesses.len() })).collect::<Vec<_>>(),
            "proof": proof,
        }))
    }

    /// A volume for its page: `{ id, hash, root, made, by, count, leaves, witnesses: [{ kind, name, at, valid, taken,
    /// self }] }`.
    fn ev_volume_info(&self, id: &str) -> KResult<Value> {
        let (v, _) = self.read(|c| load(c, id))?.ok_or_else(|| not_found("volume"))?;
        let checks = proof::check_witnesses(&v.file(), &|root: &str| self.known_person(root));
        let witnesses: Vec<Value> = checks
            .iter()
            .map(|w| {
                let taken = self.taken(w);
                // D643 ⑦: a witness whose device was revoked after the time it gave still gives it, said so.
                let (valid, name, mine, key, later) = match w.signing.as_ref().map(|s| self.recheck(s)) {
                    Some(Signing::Valid { public_key, name, by: Some(b), .. }) => {
                        let mine = self.signed_by(&public_key, &name).known == "self";
                        (true, if mine { b.device_name.clone() } else { name }, mine, crate::identity::fingerprint(&public_key), b.revoked_later)
                    }
                    Some(_) => (false, String::new(), false, None, false),
                    // A postmark or a token: the name the person knows it by, else the one it gives.
                    None => {
                        let named = taken.as_ref().map(|t| t.name.clone()).or(w.name.clone()).unwrap_or_default();
                        (w.valid(), named, false, w.key.clone(), false)
                    }
                };
                json!({ "kind": w.kind, "key": key, "name": name, "at": w.at, "valid": valid, "taken": taken.is_some(), "self": mine, "revokedLater": later })
            })
            .collect();
        // 7-0 §8.2: what a witness is asked to sign or stamp — the statement, and its SHA-256 (what a time-stamp
        // service is sent).
        let statement = proof::statement(&v.hash, &v.root);
        let statement_sha256 = onedesk_formats::keys::sha256_hex(statement.as_bytes());
        Ok(json!({ "id": v.id, "hash": v.hash, "root": v.root, "made": v.made, "by": v.by, "count": v.leaves.len(), "leaves": v.leaves, "witnesses": witnesses, "statement": statement, "statementSha256": statement_sha256 }))
    }

    /// `evidence.trusted()`: whom the person takes as a witness — themself, each contact they checked (unless taken off),
    /// and the registries and time-stamp services on their list: `[{ key, kind, name, source, trusted }]`.
    fn ev_trusted(&self) -> KResult<Value> {
        let rows: Vec<(String, String, String, bool)> = self.read(|c| {
            c.prepare("SELECT key, kind, name, trusted FROM witness_trust ORDER BY at, key")?.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get::<_, i64>(3)? != 0)))?.collect()
        })?;
        let mut out = vec![];
        if let Some(me) = self.person() {
            out.push(json!({ "key": me.root, "kind": proof::SIG, "name": me.name, "source": "self", "trusted": true }));
        }
        for r in self.read(|c| crate::store::of_kind(c, crate::store::KIND_CONTACT))? {
            if r.body.get("checked").and_then(Value::as_bool) != Some(true) {
                continue;
            }
            let Some(fp) = r.body.get("fingerprint").and_then(Value::as_str) else { continue };
            let off = rows.iter().any(|(k, _, _, t)| k == fp && !t);
            out.push(json!({ "key": fp, "kind": proof::SIG, "name": r.name, "source": "contact", "trusted": !off }));
        }
        for (key, kind, name, trusted) in rows.into_iter().filter(|(_, k, _, _)| k != proof::SIG) {
            out.push(json!({ "key": key, "kind": kind, "name": name, "source": "added", "trusted": trusted }));
        }
        Ok(Value::Array(out))
    }

    /// `evidence.export(digest, path)`: the original written to `<path>.<odletter|odpack|json>` and its single-item
    /// proof from each volume it is in to `<path>.odproof` (`<path>-2.odproof`, …), in a granted folder.
    #[cfg(feature = "files")]
    async fn ev_export(&self, plugin: &'static Plugin, args: &Value) -> KResult<Value> {
        use std::io::Write as _;
        if !plugin.manifest.requires.files {
            return Err(denied("notRequested"));
        }
        let digest = args.get(0).and_then(Value::as_str).ok_or_else(|| invalid_params("digest must be a string"))?.to_string();
        let stem = args.get(1).and_then(Value::as_str).ok_or_else(|| invalid_params("path must be a string"))?.to_string();
        let (what, blob): (String, String) =
            self.read(|c| c.query_row("SELECT what, blob FROM originals WHERE digest = ?1 ORDER BY at LIMIT 1", [&digest], |r| Ok((r.get(0)?, r.get(1)?))).optional())?.ok_or_else(|| not_found("original"))?;
        let bytes = std::fs::read(crate::blobs::path(&self.ws.dir, &blob)).map_err(|_| invalid("notHere"))?;
        let proofs = self.proofs_of(&digest)?;
        let mut files: Vec<(String, Vec<u8>)> = vec![(format!("{stem}.{}", crate::originals::extension(&what)), bytes)];
        for (i, (one, v)) in proofs.into_iter().enumerate() {
            let base = if i == 0 { stem.clone() } else { format!("{stem}-{}", i + 1) };
            files.push((format!("{base}.odproof"), one.into_bytes()));
            // 7-0 §8.2 (D628): each time-stamp token on its own, beside the statement it stamps, for a reader who checks
            // it with other tools (`openssl ts -verify -data <statement> -in <token> -token_in`).
            let tokens: Vec<Vec<u8>> = v
                .witnesses
                .iter()
                .filter(|w| w.get("kind").and_then(Value::as_str) == Some(proof::RFC3161))
                .filter_map(|w| w.get("token").and_then(Value::as_str).and_then(onedesk_formats::keys::unhex))
                .collect();
            if !tokens.is_empty() {
                files.push((format!("{base}.statement.txt"), proof::statement(&v.hash, &v.root).into_bytes()));
            }
            for (j, t) in tokens.into_iter().enumerate() {
                files.push((if j == 0 { format!("{base}.tst") } else { format!("{base}-{}.tst", j + 1) }, t));
            }
        }
        if files.len() == 1 {
            return Err(invalid("noProof"));
        }
        let mut written = vec![];
        for (raw, data) in files {
            let (grants, raw) = self.files_scope_pub(plugin, &raw)?;
            let path = tokio::task::spawn_blocking(move || -> KResult<String> {
                let mut part = crate::files::part_file(&grants, &raw, false)?;
                let shown = crate::files::resolve(&grants, &raw)?.display().to_string();
                let mut f = part.take_file();
                f.write_all(&data).map_err(internal)?;
                f.sync_all().map_err(internal)?;
                drop(f);
                part.commit(false)?;
                Ok(shown)
            })
            .await
            .map_err(internal)??;
            written.push(path);
        }
        self.execute(plugin.actor(), Command::Audit { op: "proof.export".into(), object: digest.clone(), summary: json!({ "files": written.len() }) }).await?;
        let tokens: Vec<&String> = written.iter().filter(|p| p.ends_with(".tst")).collect();
        let statements: Vec<&String> = written.iter().filter(|p| p.ends_with(".statement.txt")).collect();
        let proof_files: Vec<&String> = written.iter().filter(|p| p.ends_with(".odproof")).collect();
        Ok(json!({ "original": written[0], "proofs": proof_files, "tokens": tokens, "statements": statements }))
    }
}

/// The first 16 hex digits of a key, for a name when none is known.
/// The day from which every one of `locks` is retired by `now` (the latest of their days); `None` when one is not, or
/// there are none to judge.
fn retired_by(table: &onedesk_formats::algorithms::Table, locks: &[String], now: i64) -> Option<i64> {
    let mut from: Option<i64> = None;
    for l in locks {
        let t = table.retired_from(l).filter(|t| *t <= now)?;
        from = Some(from.map_or(t, |f| f.max(t)));
    }
    from
}

fn short(key: &str) -> String {
    key.chars().take(16).collect()
}

fn arg_id(args: &Value) -> KResult<String> {
    args.get(0).and_then(Value::as_str).map(String::from).ok_or_else(|| invalid_params("id must be a string"))
}
