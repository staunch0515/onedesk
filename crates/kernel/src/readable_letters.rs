//! Readable letters (stage 6 readable-letter design §9, public specification §25, D594, D595): a letter to anyone, signed
//! as usual, embedded in a PDF people can read without OneDesk. The kernel signs the letter and embeds it; the pages
//! people read are laid out by the window that started the run (`letter.layoutReadable` → `letter.readablePdf`), the
//! same way a run asks the person something (`ui.ask`). A readable letter is a wrapping of a letter: nothing here knows
//! a plugin.

use std::collections::{BTreeMap, HashMap};
use std::sync::Mutex;
use std::time::Duration;

use onedesk_formats::package::ReadPackage;
use onedesk_formats::{readable, Signing};
use onedesk_protocol::method_s7::{LETTER_CHECK_FILE, LETTER_READABLE_PDF};
use onedesk_protocol::topic_s7::LETTER_LAYOUT_READABLE;
use onedesk_protocol::{ErrorCode, LetterCheckFileParams, ReadableCheck, ReadableLayout, ReadablePage, ReadablePdfParams, ReadableSigner};
use serde_json::{json, Value};
use tokio::sync::oneshot;

use crate::kernel::{parse, Inner};
use crate::sandbox::CallInfo;
use crate::util::{denied, err_p, internal, invalid, invalid_params, not_found, KResult};

/// How long the window may take to lay out the pages.
const LAYOUT_WAIT: Duration = Duration::from_secs(120);

type Answer = Result<Vec<u8>, String>;

/// Layouts asked of a window, waiting for its PDF.
#[derive(Default)]
pub(crate) struct Waits(Mutex<HashMap<String, (String, oneshot::Sender<Answer>)>>);

/// What the pages people read show, all of it from the signed letter (§25.2): its subject, who signed it, its check
/// number, and each attached page as kept (`letter.kept`); a page with nothing kept, its name only.
pub(crate) fn layout_of(id: &str, read: &ReadPackage, code: String) -> ReadableLayout {
    let meta = read.pkg.letter.clone().unwrap_or_default();
    let (name, fingerprint, by, at) = match &read.signing {
        Signing::Valid { name, fingerprint, by, .. } => {
            let member = by.as_ref().filter(|b| b.org.is_some()).map(|b| b.person_name.clone());
            (name.clone(), fingerprint.clone(), member, by.as_ref().map(|b| b.at).unwrap_or(read.pkg.published_at))
        }
        _ => (read.pkg.publisher_name.clone(), String::new(), None, read.pkg.published_at),
    };
    let pages = read
        .pkg
        .resources
        .iter()
        .filter(|r| r.parent.as_deref() == Some(read.pkg.root.as_str()))
        .map(|r| {
            let kept = meta.kept.iter().find(|k| k.get("page").and_then(Value::as_str) == Some(r.id.as_str()));
            let facts: BTreeMap<String, String> = kept
                .and_then(|k| k.get("facts"))
                .and_then(Value::as_object)
                .map(|f| f.iter().filter_map(|(k, v)| v.as_str().map(|s| (k.clone(), s.to_string()))).collect())
                .unwrap_or_default();
            let text = kept.and_then(|k| k.get("text")).and_then(Value::as_str).unwrap_or_default().to_string();
            ReadablePage { name: r.name.clone(), facts, text }
        })
        .collect();
    ReadableLayout { id: id.to_string(), subject: meta.subject, signer: ReadableSigner { name, fingerprint, by, at }, code, pages }
}

impl Inner {
    /// The pages people read, laid out by the window that started the run: the PDF's bytes.
    pub(crate) async fn layout_readable(&self, info: &CallInfo, mut layout: ReadableLayout) -> KResult<Vec<u8>> {
        if info.run_id.is_none() || info.event {
            return Err(denied("notInRun"));
        }
        let client = info.client.clone().ok_or_else(|| denied("noWindow"))?;
        let id = crate::util::new_id();
        layout.id = id.clone();
        let (tx, rx) = oneshot::channel();
        self.readable_waits.0.lock().unwrap().insert(id.clone(), (client.clone(), tx));
        struct Forget<'a>(&'a Inner, &'a str);
        impl Drop for Forget<'_> {
            fn drop(&mut self) {
                self.0.readable_waits.0.lock().unwrap().remove(self.1);
            }
        }
        let _forget = Forget(self, &id);
        self.emit(LETTER_LAYOUT_READABLE, Some(serde_json::to_value(&layout).map_err(internal)?), Some(client));
        let _hold = info.hold.enter_wait();
        match tokio::time::timeout(LAYOUT_WAIT, rx).await {
            Ok(Ok(Ok(pdf))) => Ok(pdf),
            // The web version cannot make a PDF of a page (§9.4).
            Ok(Ok(Err(why))) if why == "notHere" => Err(denied("notHere")),
            Ok(Ok(Err(_))) => Err(invalid("layoutFailed")),
            _ => Err(err_p(ErrorCode::Invalid, &[("reason", "timeout")])),
        }
    }

    pub(crate) async fn handle_readable(&self, client: Option<String>, m: &str, params: Value) -> KResult<Value> {
        match m {
            LETTER_READABLE_PDF => {
                let p: ReadablePdfParams = parse(params)?;
                let (_, tx) = {
                    let mut waits = self.readable_waits.0.lock().unwrap();
                    match waits.get(&p.id) {
                        None => return Err(not_found("layout")),
                        Some((c, _)) if client.as_deref() != Some(c.as_str()) => return Err(denied("notYourAsk")),
                        Some(_) => waits.remove(&p.id).expect("present"),
                    }
                };
                let answer = match (p.pdf, p.error) {
                    (Some(b), _) => crate::blobs::unbase64(&b).ok_or_else(|| invalid_params("pdf")).map(Ok)?,
                    (None, e) => Err(e.unwrap_or_else(|| "failed".into())),
                };
                let _ = tx.send(answer);
                Ok(Value::Null)
            }
            LETTER_CHECK_FILE => {
                let p: LetterCheckFileParams = parse(params)?;
                let path = p.path.clone();
                let bytes = tokio::task::spawn_blocking(move || read_any(&path)).await.map_err(internal)??;
                let out = tokio::task::spawn_blocking(move || check_bytes(&bytes)).await.map_err(internal)?;
                let (read, code) = match out {
                    Ok(v) => v,
                    Err(reason) => return Ok(json!(ReadableCheck { ok: false, reason: Some(reason), layout: None, revoked_later: None, checked: None })),
                };
                // The cards kept here count too (V6, V7 with what this workspace knows, §25.4 C5 done locally).
                let signing = self.recheck(&read.signing);
                let (ok, reason) = match &signing {
                    Signing::Valid { .. } => (true, None),
                    Signing::Invalid { why } => (false, Some(why.code().to_string())),
                    Signing::Unsigned => (false, Some("badSignature".to_string())),
                };
                let revoked_later = matches!(&signing, Signing::Valid { by: Some(b), .. } if b.revoked_later);
                let known = match &signing {
                    Signing::Valid { public_key, .. } => self.signed_by(public_key, "").known,
                    _ => String::new(),
                };
                let layout = layout_of("", &ReadPackage { signing, ..read }, code);
                Ok(json!(ReadableCheck { ok, reason, layout: Some(layout), revoked_later: Some(revoked_later), checked: Some(known == "checked" || known == "self") }))
            }
            _ => Err(err_p(ErrorCode::UnknownMethod, &[("method", m)])),
        }
    }
}

/// A PDF (up to [`readable::MAX_PDF_BYTES`]) or a letter file.
fn read_any(path: &str) -> KResult<Vec<u8>> {
    let meta = std::fs::metadata(path).map_err(|_| not_found("file"))?;
    if !meta.is_file() || meta.len() as usize > readable::MAX_PDF_BYTES {
        return Err(invalid("tooBig"));
    }
    std::fs::read(path).map_err(|_| not_found("file"))
}

/// C1 to C4 (§25.4) of a readable letter, or C2 to C4 of a letter file as it is: the letter read and its check number,
/// or the reason code of the first check that failed.
pub(crate) fn check_bytes(bytes: &[u8]) -> Result<(ReadPackage, String), String> {
    if bytes.starts_with(b"%PDF-") || !bytes.starts_with(b"PK") {
        return readable::check(bytes).map(|c| (c.letter, c.code)).map_err(|e| e.reason.code().to_string());
    }
    let read = onedesk_formats::package::read(bytes).map_err(|e| if e.reason.is_too_new() { e.reason.code().to_string() } else { "badPackage".to_string() })?;
    if read.pkg.variant != "letter" {
        return Err("badPackage".into());
    }
    match &read.signing {
        Signing::Valid { .. } => {}
        Signing::Unsigned => return Err("badSignature".into()),
        Signing::Invalid { why } => return Err(why.code().to_string()),
    }
    if read.pkg.letter.as_ref().is_none_or(|l| !l.to.is_empty()) {
        return Err("notReadable".into());
    }
    let code = readable::code(bytes);
    Ok((read, code))
}
