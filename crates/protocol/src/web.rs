//! Stage 4.5b (docs/blueprint/stages/4-5-web.md §10, §11, D562): what an action needs from the person while it runs
//! against an external system — asking once (a password, a verification code), and the end of a sign-in that went
//! through the external system's own page (OAuth).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_with::skip_serializing_none;
use ts_rs::TS;

use crate::Label;

pub mod method_s45 {
    /// The person's answer to a `run.ask` event (or that they cancelled). Params `RunAnswerParams`, result null.
    pub const RUN_ANSWER: &str = "run.answer";
    /// The external system sent the browser back to the host's callback address; the main process passes on what
    /// came with it. Params `OauthCallbackParams`, result null.
    pub const OAUTH_CALLBACK: &str = "oauth.callback";
}

pub mod topic_s45 {
    /// A running action asks the person for a few values (`RunAsk`), sent to the window that started the run only.
    pub const RUN_ASK: &str = "run.ask";
    /// The question needs no answer any more (the sign-in page sent the browser back, the run ended). Payload
    /// `{ "id": … }`.
    pub const RUN_ASK_CLOSED: &str = "run.askClosed";
}

/// One question of a run (`host.ui.ask`, or the host's own for a second verification step).
#[skip_serializing_none]
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, optional_fields)]
pub struct RunAsk {
    pub id: String,
    pub run: String,
    pub title: Label,
    pub message: Option<Label>,
    pub fields: Vec<AskField>,
    /// A sign-in page of the external system to open (`network.oauth`): the window shows a button that opens it in a
    /// new tab and waits; `run.askClosed` follows when the browser came back.
    pub url: Option<String>,
}

#[skip_serializing_none]
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, optional_fields)]
pub struct AskField {
    /// The name `{{once:<name>}}` uses (secret fields) or the key in the answer the plugin gets (others).
    pub name: String,
    pub label: Label,
    /// The value never reaches the plugin: it is kept for this run only and put into requests as `{{once:<name>}}`.
    pub secret: Option<bool>,
    /// `text` (default), `password`, or `code` (a one-time verification code).
    pub kind: Option<String>,
}

#[skip_serializing_none]
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, optional_fields)]
pub struct RunAnswerParams {
    pub ask: String,
    /// Absent: cancelled.
    pub values: Option<BTreeMap<String, String>>,
}

#[skip_serializing_none]
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, optional_fields)]
pub struct OauthCallbackParams {
    pub state: String,
    pub code: Option<String>,
    pub error: Option<String>,
}
