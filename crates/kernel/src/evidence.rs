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

impl Tx<'_> {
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
}

impl Inner {
    /// Whether this reader takes a witness's time, and by what name (7-0 §8.4, for now only `sig`): a valid signature
    /// block — checked again against the cards kept here — of this person (one of their own devices) or of a contact
    /// they have checked.
    fn taken(&self, w: &WitnessCheck) -> Option<Taken> {
        let s = self.recheck(w.signing.as_ref()?);
        let Signing::Valid { public_key, name, by: Some(b), .. } = &s else { return None };
        let who = self.signed_by(public_key, name);
        match who.known.as_str() {
            "self" => Some(Taken { name: b.device_name.clone(), at: w.at? }),
            "checked" => Some(Taken { name: if b.person_name.is_empty() { name.clone() } else { b.person_name.clone() }, at: w.at? }),
            _ => None,
        }
    }

    /// The proof an original has here (7-0 §7.6): over every volume it is in, the earliest time a witness this reader
    /// takes gives. `bytes`: the original, when here, so each volume's path is checked against it too.
    pub(crate) fn proof_of(&self, digest: &str, bytes: Option<&[u8]>) -> KResult<Option<SigningProof>> {
        let vols = self.read(|c| volumes_of(c, digest))?;
        let known = |root: &str| self.known_person(root);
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
            let taken: Vec<Taken> = checks.iter().filter_map(|w| self.taken(w)).collect();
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

    /// A signing as shown, with the proof of the original it is of: a device revoked after the proven time no longer
    /// marks it (V7, D624).
    pub(crate) fn signing_with_proof(&self, signing: &Signing, digest: &str, bytes: Option<&[u8]>) -> KResult<onedesk_protocol::PluginSigning> {
        let proof = self.proof_of(digest, bytes)?;
        let s = match &proof {
            Some(p) => onedesk_formats::seal::proven_before(signing, p.not_after, &|root: &str| self.known_person(root)),
            None => signing.clone(),
        };
        let mut out = self.plugin_signing(&s);
        if matches!(s, Signing::Valid { .. }) {
            out.proof = proof;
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
        let writing = matches!(op, "volume" | "attest" | "witness" | "export");
        if writing && (info.ai || info.pure || info.event || !info.callers.is_empty()) {
            return Err(denied(if info.ai { "aiRun" } else { "notInRun" }));
        }
        match op {
            "originals" => self.ev_originals(args),
            "status" => self.ev_status(args),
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
                let check = proof::check_witnesses(&f, &|root: &str| self.known_person(root)).pop();
                match check {
                    Some(WitnessCheck { signing: Some(Signing::Valid { .. }), .. }) => {}
                    Some(WitnessCheck { signing: None, .. }) => return Err(invalid("unknownWitness")),
                    _ => return Err(invalid("badWitness")),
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
            .filter(|r| !unproven || r.6 == 0)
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
        if !proof::HASHES.contains(&hash.as_str()) {
            return Err(err_p(onedesk_protocol::ErrorCode::Invalid, &[("reason", "tooNew"), ("what", "alg"), ("name", &hash)]));
        }
        let mut digests: Vec<String> = o.get("digests").and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_str).map(String::from).collect()).unwrap_or_default();
        if digests.len() > MAX_LEAVES {
            return Err(invalid("tooLarge"));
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
                let (valid, name, mine) = match w.signing.as_ref().map(|s| self.recheck(s)) {
                    Some(Signing::Valid { public_key, name, by: Some(b), .. }) => {
                        let mine = self.signed_by(&public_key, &name).known == "self";
                        (true, if mine { b.device_name.clone() } else { name }, mine)
                    }
                    _ => (false, String::new(), false),
                };
                json!({ "kind": w.kind, "name": name, "at": w.at, "valid": valid, "taken": taken.is_some(), "self": mine })
            })
            .collect();
        Ok(json!({ "id": v.id, "hash": v.hash, "root": v.root, "made": v.made, "by": v.by, "count": v.leaves.len(), "leaves": v.leaves, "witnesses": witnesses }))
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
        let vols = self.read(|c| volumes_of(c, &digest))?;
        let mut files: Vec<(String, Vec<u8>)> = vec![(format!("{stem}.{}", crate::originals::extension(&what)), bytes)];
        for (i, v) in vols.iter().enumerate() {
            let Some(one) = proof::single(&v.file(), &digest) else { continue };
            let name = if i == 0 { format!("{stem}.odproof") } else { format!("{stem}-{}.odproof", i + 1) };
            files.push((name, proof::to_bytes(&one)));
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
        Ok(json!({ "original": written[0], "proofs": written[1..] }))
    }
}

fn arg_id(args: &Value) -> KResult<String> {
    args.get(0).and_then(Value::as_str).map(String::from).ok_or_else(|| invalid_params("id must be a string"))
}
