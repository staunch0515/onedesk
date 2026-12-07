//! Stage 6.5 (docs/blueprint/stages/6-5-matching.md §12): what the kernel does for matching and push, knowing no
//! survey, no strategy, no register of its own — only letters.
//!
//! - K2 (D696) `host.letters.receive({ path, publisher, register? })`: a letter to anyone a plugin fetched (a call from a
//!   release place) handed to the kernel to take: only a signed one, to nobody in particular, carrying a call, signed by
//!   `publisher` (the root its subscription confirmed); kept as through any other way, with where it came from.

use serde_json::{json, Value};

use crate::kernel::Inner;
use crate::manifest::Plugin;
use crate::sandbox::CallInfo;
use crate::util::*;
use onedesk_formats::Signing;

impl Inner {
    /// `host.letters.receive` (K2).
    pub(crate) async fn host_letters_receive(&self, plugin: &'static Plugin, info: &CallInfo, args: &Value) -> KResult<Value> {
        if !plugin.manifest.requires.letters.receive {
            return Err(denied("notRequested"));
        }
        // In a run or at the plugin's own alarm (a subscription checked by itself), never while drawing a page.
        if info.pure || info.event {
            return Err(denied("notInRun"));
        }
        let o = args.get(0).cloned().unwrap_or(Value::Null);
        let raw = o.get("path").and_then(Value::as_str).ok_or_else(|| invalid_params("path"))?;
        let publisher = o.get("publisher").and_then(Value::as_str).filter(|p| !p.trim().is_empty()).ok_or_else(|| invalid_params("publisher"))?.to_string();
        let (grants, raw) = self.files_scope_pub(plugin, raw)?;
        let path = crate::files::resolve(&grants, &raw)?;
        let bytes = tokio::task::spawn_blocking(move || -> KResult<Vec<u8>> {
            let meta = std::fs::metadata(&path).map_err(|_| not_found("file"))?;
            if !meta.is_file() || meta.len() > crate::packages::MAX_PACKAGE_BYTES {
                return Err(invalid("badPackage"));
            }
            std::fs::read(&path).map_err(|_| not_found("file"))
        })
        .await
        .map_err(internal)??;
        // Only a letter to anyone: signed, not sealed, no recipients, a call (anything else has its own ways in).
        if onedesk_formats::envelope::header(&bytes).is_ok() || bytes.starts_with(b"%PDF-") {
            return Err(invalid("notACall"));
        }
        let probe = bytes.clone();
        let read = tokio::task::spawn_blocking(move || crate::packages::read_package(&probe)).await.map_err(internal)??;
        let signing = self.recheck(&read.signing);
        let meta = read.pkg.letter.clone().unwrap_or_default();
        if read.pkg.variant != "letter" || !meta.to.is_empty() || meta.call.is_none() {
            return Err(invalid("notACall"));
        }
        // L7: signed by the publisher the subscription confirmed.
        match &signing {
            Signing::Valid { fingerprint, .. } if crate::identity::same(fingerprint, &publisher) => {}
            Signing::Valid { .. } => return Err(invalid("otherPublisher")),
            _ => return Err(invalid("badSignature")),
        }
        let parent = match o.get("register").and_then(Value::as_str).filter(|s| !s.is_empty()) {
            Some(r) => Some(self.filing_register(Some(r))?.id),
            None => self.filing_register(None).ok().map(|r| r.id),
        };
        let via = json!({ "plugin": plugin.id, "publisher": publisher });
        Box::pin(self.letter_bytes_via(bytes, parent, Some(via))).await
    }
}
