//! Stage 6.5 §9.3 (D703, D711): one answer each, as with ballots — the voter is ticked off the roll and given a
//! stamped blank ballot with no name on it.
//!
//! - The answering side asks (a signed reply carrying `letter.ballot.ask`, blinded with the call's ballot key, for a
//!   one-time key made here); its answer waits (`ballot_mine.pending`) until the ballot comes, then goes by itself.
//!   The one-time key and the blinding are in the keychain of this device only; both are forgotten once it is used.
//! - The calling side answers a request by itself, on the device that has the call's ballot key: only someone in the
//!   call's range, once, before the due date. Whom it gave one is kept (`ballots_issued`); which answer came with which
//!   ballot cannot be known — the stamp was made on a blinded number. Each ballot is taken once (`ballots_used`).

use onedesk_formats::call::Ballot;
use onedesk_formats::keys::Signer;
use onedesk_formats::package::LetterMeta;
use onedesk_formats::Signing;
use rusqlite::types::Value as Sql;
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};

use crate::kernel::Inner;
use crate::letters::{letter_by_id, letter_with_extra, LetterRow};
use crate::manifest::Plugin;
use crate::packages::{write_package, PackageFile};
use crate::pipeline::{Actor, Command};
use crate::sandbox::CallInfo;
use crate::util::*;

/// A ballot given (`person`) or used (`mark`), here or on another computer (aux `ballot`).
pub fn record(c: &Connection, letter: &str, person: Option<&str>, mark: Option<&str>, at: i64) -> rusqlite::Result<()> {
    if let Some(p) = person {
        c.execute("INSERT OR IGNORE INTO ballots_issued (letter, person, at) VALUES (?1, ?2, ?3)", params![letter, p, at])?;
    }
    if let Some(m) = mark {
        c.execute("INSERT OR IGNORE INTO ballots_used (letter, mark, at) VALUES (?1, ?2, ?3)", params![letter, m, at])?;
    }
    Ok(())
}

/// Whether a ballot of `letter` (by its mark) was used.
pub(crate) fn used(inner: &Inner, letter: &str, mark: &str) -> KResult<bool> {
    inner.read(|c| c.query_row("SELECT EXISTS(SELECT 1 FROM ballots_used WHERE letter = ?1 AND mark = ?2)", params![letter, mark], |r| r.get(0)))
}

/// Where this device stands with the ballot of a letter it received.
pub(crate) enum Mine {
    Ready { key: Box<crate::person::SeedSigner>, sig: String },
    /// Asked (or not yet).
    Waiting,
    Refused(String),
    Used,
}

/// The keychain entry of a ballot this device asked for: the one-time key's seed and the blinding.
fn mine_secret(letter: &str) -> String {
    format!("ballot.mine.{letter}")
}

/// The call a letter (received or sent) carries.
fn call_of(inner: &Inner, letter: &LetterRow) -> KResult<Option<onedesk_formats::call::Call>> {
    Ok(inner.read(|c| letter_with_extra(c, &letter.resource_id))?.and_then(|(_, x)| x.get("call").cloned()).and_then(|c| onedesk_formats::call::read_call(&c).ok()))
}

/// The end of a due date (`YYYY-MM-DD`, UTC), in ms.
pub(crate) fn due_end(due: Option<&str>) -> Option<i64> {
    let d = due?;
    let mut it = d.get(..10)?.split('-');
    let (y, m, dd) = (it.next()?.parse().ok()?, it.next()?.parse().ok()?, it.next()?.parse().ok()?);
    Some((crate::retention::days_from_civil(y, m, dd) + 1) * 24 * 3600 * 1000 - 1)
}

impl Inner {
    /* ------------------------------------------------------------------ the answering side */

    pub(crate) fn ballot_ready(&self, letter: &str) -> KResult<Mine> {
        let row: Option<(String, Option<String>, Option<String>)> =
            self.read(|c| c.query_row("SELECT state, sig, refused FROM ballot_mine WHERE letter = ?1", [letter], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).optional())?;
        Ok(match row {
            Some((st, Some(sig), _)) if st == "ready" => {
                let kept = self.secret_value(&mine_secret(letter))?.and_then(|v| serde_json::from_str::<Value>(&v).ok()).ok_or_else(|| invalid("ballotLost"))?;
                let seed = kept.get("seed").and_then(Value::as_str).and_then(onedesk_formats::keys::unhex).filter(|s| s.len() == 32).ok_or_else(|| invalid("ballotLost"))?;
                let mut s = [0u8; 32];
                s.copy_from_slice(&seed);
                Mine::Ready { key: Box::new(crate::person::SeedSigner::new(s, "")), sig }
            }
            Some((st, _, why)) if st == "refused" => Mine::Refused(why.unwrap_or_default()),
            Some((st, _, _)) if st == "used" => Mine::Used,
            _ => Mine::Waiting,
        })
    }

    /// `letters.ballot(letter)`: where this device stands with a received letter's ballot (`none`, `asked`, `ready`,
    /// `refused` with why, `used`); with `{ post: mailbox }`, asks for one if it has not (§9.3: when the user starts
    /// filling it in).
    pub(crate) async fn ballot_state(&self, info: &CallInfo, resource: &str, route: Option<&Value>) -> KResult<Value> {
        let letter = self.read(|c| crate::letters::letter_by_resource(c, resource))?.filter(|l| l.dir == "in").ok_or_else(|| invalid("notALetter"))?;
        if call_of(self, &letter)?.is_none_or(|c| c.answer.anonymous != "ballot") {
            return Ok(json!({ "state": "none", "needed": false }));
        }
        let row: Option<(String, Option<String>)> = self.read(|c| c.query_row("SELECT state, refused FROM ballot_mine WHERE letter = ?1", [&letter.id], |r| Ok((r.get(0)?, r.get(1)?))).optional())?;
        if row.is_none() {
            if let Some(mb) = route.and_then(|r| r.get("post")).and_then(Value::as_str) {
                if info.pure || info.event {
                    return Err(denied("notInRun"));
                }
                self.ballot_ask(&letter, mb).await?;
                self.ballot_row(&letter.id, None).await?;
                return Ok(json!({ "state": "asked", "needed": true }));
            }
        }
        Ok(match row {
            None => json!({ "state": "none", "needed": true }),
            Some((st, why)) => json!({ "state": st, "refused": why, "needed": true }),
        })
    }

    /// The answer `o` to `letter` waits for its ballot: asked for now if it was not (through the mailbox it goes by).
    pub(crate) async fn ballot_wait(&self, plugin: &'static Plugin, letter: &LetterRow, root: &str, o: &Value) -> KResult<Value> {
        let mailbox = o.get("route").and_then(|r| r.get("post")).and_then(Value::as_str).ok_or_else(|| invalid("ballotNeedsMailbox"))?;
        let pending = json!({ "plugin": plugin.id, "root": root, "options": o });
        let asked: bool = self.read(|c| c.query_row("SELECT EXISTS(SELECT 1 FROM ballot_mine WHERE letter = ?1)", [&letter.id], |r| r.get(0)))?;
        if !asked {
            self.ballot_ask(letter, mailbox).await?;
        }
        self.ballot_row(&letter.id, Some(&pending)).await?;
        Ok(json!({ "waiting": "ballot" }))
    }

    async fn ballot_row(&self, letter: &str, pending: Option<&Value>) -> KResult<()> {
        self.sync_local(vec![(
            "INSERT INTO ballot_mine (letter, state, at, pending) VALUES (?1, 'asked', ?2, ?3) ON CONFLICT(letter) DO UPDATE SET pending = COALESCE(excluded.pending, ballot_mine.pending)".into(),
            vec![Sql::Text(letter.into()), Sql::Integer(now_ms()), pending.map(|p| Sql::Text(p.to_string())).unwrap_or(Sql::Null)],
        )])
        .await
    }

    /// A request for a ballot: a one-time key made here, its message blinded with the call's key; a signed reply to the
    /// caller through `mailbox`.
    async fn ballot_ask(&self, letter: &LetterRow, mailbox: &str) -> KResult<()> {
        let call = call_of(self, letter)?.ok_or_else(|| invalid("notACall"))?;
        let call_key = call.ballot_key.clone().ok_or_else(|| invalid("badCall"))?;
        let (key, seed) = crate::person::SeedSigner::generate("").map_err(|_| internal("one-time key"))?;
        let one = key.public_key();
        let (id, k2) = (letter.id.clone(), one.clone());
        let (ask, kept) = tokio::task::spawn_blocking(move || onedesk_formats::ballot::ask(&call_key, &id, &k2)).await.map_err(internal)?.map_err(format_error)?;
        self.secret_set(&mine_secret(&letter.id), &json!({ "seed": onedesk_formats::keys::hex(&seed), "kept": kept }).to_string(), false).await?;
        let fp = letter.peer_key.as_deref().and_then(crate::identity::fingerprint).ok_or_else(|| crate::letters::no_card(&letter.peer_name))?;
        let meta = LetterMeta { id: new_id(), subject: letter.subject.clone(), in_reply_to: Some(letter.id.clone()), ballot: Some(Ballot::Ask(ask).json()), ..Default::default() };
        self.ballot_send(mailbox, &letter.id, &fp, &letter.peer_name, meta).await?;
        self.execute(Actor::User, Command::Audit { op: "ballot.ask".into(), object: letter.resource_id.clone(), summary: json!({ "letter": letter.id }) }).await?;
        Ok(())
    }

    /// The caller's answer to this device's request: the ballot unblinded and checked, kept; the answer waiting for it
    /// sent (as the plugin asked, without it).
    pub(crate) async fn ballot_back(&self, meta: &LetterMeta, b: Ballot) -> KResult<Value> {
        let letter = self.read(|c| letter_by_id(c, meta.in_reply_to.as_deref().unwrap_or(""), "in"))?.ok_or_else(|| invalid("noLetter"))?;
        let state: Option<(String, Option<String>)> = self.read(|c| c.query_row("SELECT state, pending FROM ballot_mine WHERE letter = ?1", [&letter.id], |r| Ok((r.get(0)?, r.get(1)?))).optional())?;
        let Some((st, pending)) = state.filter(|(s, _)| s == "asked") else { return Ok(json!({ "ballot": "ignored" })) };
        let _ = st;
        let issued = match b {
            Ballot::Issued(i) => i,
            Ballot::Refused(why) => {
                self.ballot_refused(&letter.id, why).await?;
                self.ballot_told(&letter, "refused");
                return Ok(json!({ "ballot": "refused" }));
            }
            _ => return Err(invalid("badBallot")),
        };
        let kept = self.secret_value(&mine_secret(&letter.id))?.and_then(|v| serde_json::from_str::<Value>(&v).ok()).ok_or_else(|| invalid("ballotLost"))?;
        let seed = kept.get("seed").and_then(Value::as_str).and_then(onedesk_formats::keys::unhex).filter(|s| s.len() == 32).ok_or_else(|| invalid("ballotLost"))?;
        let mut s = [0u8; 32];
        s.copy_from_slice(&seed);
        let one = crate::person::SeedSigner::new(s, "").public_key();
        let call_key = call_of(self, &letter)?.and_then(|c| c.ballot_key).unwrap_or_default();
        let blinding = kept.get("kept").and_then(Value::as_str).unwrap_or_default().to_string();
        let id = letter.id.clone();
        let sig = tokio::task::spawn_blocking(move || {
            let sig = onedesk_formats::ballot::finish(&call_key, &id, &one, &blinding, &issued).ok()?;
            onedesk_formats::ballot::check(&call_key, &id, &one, &sig).then_some(sig)
        })
        .await
        .map_err(internal)?;
        // A stamp that does not check: the caller gave a wrong one (§9.3: "the ballot sent is not right").
        let Some(sig) = sig else {
            self.ballot_refused(&letter.id, "badIssue".into()).await?;
            self.ballot_told(&letter, "refused");
            return Ok(json!({ "ballot": "refused" }));
        };
        self.sync_local(vec![("UPDATE ballot_mine SET state = 'ready', sig = ?2, pending = NULL WHERE letter = ?1".into(), vec![Sql::Text(letter.id.clone()), Sql::Text(sig)])]).await?;
        self.ballot_told(&letter, "ready");
        // The answer that waited goes now.
        let mut out = json!({ "ballot": "ready" });
        if let Some(p) = pending.and_then(|p| serde_json::from_str::<Value>(&p).ok()) {
            let plugin = p.get("plugin").and_then(Value::as_str).and_then(|id| self.registry.plugin(id));
            let root = p.get("root").cloned().unwrap_or(Value::Null);
            if let Some(plugin) = plugin {
                let args = json!([root, p.get("options").cloned().unwrap_or(Value::Null)]);
                match Box::pin(self.letters_write(plugin, &CallInfo::default(), &args)).await {
                    Ok(v) => out["sent"] = v,
                    Err(e) => out["error"] = json!({ "code": e.code, "params": e.params }),
                }
            }
        }
        Ok(out)
    }

    async fn ballot_refused(&self, letter: &str, why: String) -> KResult<()> {
        self.sync_local(vec![("UPDATE ballot_mine SET state = 'refused', refused = ?2, pending = NULL WHERE letter = ?1".into(), vec![Sql::Text(letter.into()), Sql::Text(why)])]).await?;
        let _ = self.secret_delete(&mine_secret(letter), false).await;
        Ok(())
    }

    /// The plugin of a received letter is told how its ballot went (`letter.ballot`: `{ letter, state }`).
    fn ballot_told(&self, letter: &LetterRow, state: &str) {
        if let Ok(Some(r)) = self.read(|c| crate::store::get(c, &letter.resource_id)) {
            if let Some((pid, _)) = crate::manifest::Registry::split(&r.kind) {
                self.deliver(pid, crate::letters::EVENT_BALLOT, json!({ "letter": letter.resource_id, "state": state }));
            }
        }
    }

    /// The ballot of `letter` went with an answer: it and its key are forgotten.
    pub(crate) async fn ballot_spent(&self, letter: &str) -> KResult<()> {
        self.sync_local(vec![("UPDATE ballot_mine SET state = 'used', sig = NULL, pending = NULL WHERE letter = ?1".into(), vec![Sql::Text(letter.into())])]).await?;
        let _ = self.secret_delete(&mine_secret(letter), false).await;
        Ok(())
    }

    /* ------------------------------------------------------------------ the calling side */

    /// A request for a ballot of a call sent from here, answered by itself (§9.3 step 2): in range, once, in time — a
    /// stamp on the blinded number; otherwise why not. Only on a device with the call's ballot key (`waitBallotKey`
    /// otherwise: the request stays in the mailbox), only through a mailbox.
    pub(crate) async fn ballot_issue(&self, meta: &LetterMeta, signing: &Signing, name: &str, ask: &str, mailbox: Option<&str>) -> KResult<Value> {
        let letter = self.read(|c| letter_by_id(c, meta.in_reply_to.as_deref().unwrap_or(""), "out"))?.ok_or_else(|| invalid("noLetter"))?;
        let call = call_of(self, &letter)?.filter(|c| c.answer.anonymous == "ballot").ok_or_else(|| invalid("badBallot"))?;
        let mailbox = mailbox.ok_or_else(|| invalid("ballotNeedsMailbox"))?;
        let Signing::Valid { fingerprint, by, .. } = signing else { return Err(invalid("badSignature")) };
        // The person: whose device signed (in an organisation's name or their own), else the root that signed.
        let person = by.as_ref().map(|b| b.person.clone()).unwrap_or_else(|| fingerprint.clone());
        let person_name = by.as_ref().map(|b| b.person_name.clone()).filter(|n| !n.is_empty()).unwrap_or_else(|| name.to_string());
        if self.is_blocked(&person) {
            return Err(invalid("blocked"));
        }
        let secret = self.secret_value(&crate::letters::ballot_secret(&letter.id))?.ok_or_else(|| invalid("waitBallotKey"))?;
        let given: bool = self.read(|c| c.query_row("SELECT EXISTS(SELECT 1 FROM ballots_issued WHERE letter = ?1 AND person = ?2)", params![letter.id, onedesk_formats::identity::canonical(&person)], |r| r.get(0)))?;
        let in_range = match call.who.kind.as_str() {
            "contacts" => self.contact_of(&person).is_some(),
            "list" => call.who.list.iter().any(|p| crate::identity::same(p, &person)),
            "org" => by.as_ref().and_then(|b| b.org.as_deref()).zip(call.who.org.as_deref()).is_some_and(|(a, b)| crate::identity::same(a, b)),
            _ => false,
        };
        let closed = due_end(letter.due.as_deref()).is_some_and(|e| now_ms() > e);
        let answer = if !in_range {
            Ballot::Refused("notInRange".into())
        } else if given {
            Ballot::Refused("alreadyIssued".into())
        } else if closed {
            Ballot::Refused("closed".into())
        } else {
            let ask = ask.to_string();
            let issued = tokio::task::spawn_blocking(move || onedesk_formats::ballot::issue(&secret, &ask)).await.map_err(internal)?.map_err(|_| invalid("badBallot"))?;
            self.execute(Actor::User, Command::Ballot { letter: letter.id.clone(), person: Some(onedesk_formats::identity::canonical(&person)), mark: None }).await?;
            Ballot::Issued(issued)
        };
        let state = if matches!(answer, Ballot::Issued(_)) { "issued" } else { "refused" };
        self.learn_from(signing).await;
        let back = LetterMeta { id: new_id(), subject: letter.subject.clone(), in_reply_to: Some(letter.id.clone()), ballot: Some(answer.json()), ..Default::default() };
        self.ballot_send(mailbox, &letter.id, &person, &person_name, back).await?;
        Ok(json!({ "ballot": state }))
    }

    /// A reply about ballots (`meta`), signed by this person, sealed for `to` (a root) and queued in `mailbox`.
    async fn ballot_send(&self, mailbox: &str, letter: &str, to: &str, to_name: &str, meta: LetterMeta) -> KResult<()> {
        let me = self.me()?.ok_or_else(|| invalid("noIdentity"))?;
        let pkg = PackageFile {
            format: onedesk_formats::package::WRITE_FORMAT,
            publisher: self.ws.id.clone(),
            publisher_name: me.name,
            root: letter.to_string(),
            title: meta.subject.clone(),
            edition: 1,
            printing: 1,
            variant: "reply".into(),
            published_at: now_ms(),
            resources: vec![],
            sealed: vec![],
            publisher_key: None,
            targets: Default::default(),
            signature: None,
            letter: Some(meta),
            requires: vec![],
            starter: false,
            changed: None,
        };
        let who = self.sealer(None, "letters")?;
        let data = write_package(&pkg, &[], Some(&who))?;
        let recipients = self.letter_recipients(&[(to.to_string(), to_name.to_string())])?;
        let r: Vec<onedesk_formats::envelope::Recipient> = recipients.iter().map(|(d, root, k)| onedesk_formats::envelope::Recipient { device: d, root, suite: onedesk_formats::envelope::SUITE, box_key: k }).collect();
        let data = onedesk_formats::envelope::seal(&r, &data).map_err(format_error)?;
        self.letter_to_mailbox(mailbox, &[(to.to_string(), to_name.to_string())], &pkg, data, None).await?;
        Ok(())
    }

    /// For `letters.info` of a call sent: how many ballots were given and used.
    pub(crate) fn ballot_counts(&self, letter: &str) -> KResult<Value> {
        let (issued, used): (i64, i64) = self.read(|c| {
            c.query_row("SELECT (SELECT COUNT(*) FROM ballots_issued WHERE letter = ?1), (SELECT COUNT(*) FROM ballots_used WHERE letter = ?1)", [letter], |r| Ok((r.get(0)?, r.get(1)?)))
        })?;
        Ok(json!({ "issued": issued, "used": used }))
    }

}
