//! Stage 4.5b (docs/blueprint/stages/4-5-web.md §10, §11, D562): what an action needs from the person while it runs
//! against an external system — asking once (a password, a verification code), and the end of a sign-in that went
//! through the external system's own page (OAuth).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_with::skip_serializing_none;
use ts_rs::TS;

use crate::{FieldOption, Label};
use serde_json::Value;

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

/* ---------------------------------------------- stage 4.5b step 2 (§12.1, D563): tables another system pages */

/// Stage 4.5 §12.1 (D563): which rows of a table another system gave — the shell draws a pager.
#[skip_serializing_none]
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[ts(export, optional_fields)]
pub struct TablePaging {
    pub offset: u64,
    pub limit: u32,
    /// Absent when the other system does not say.
    pub total: Option<u64>,
}

/// Stage 4.5 §12.1 (D563): one sort of a server-paged table, first = most important.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[ts(export)]
pub struct TableSort {
    pub column: String,
    pub asc: bool,
}

/// Stage 4.5 §12.1 (D563): the comparisons a filter may use.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum FilterOp {
    Eq,
    Ne,
    In,
    Empty,
    NotEmpty,
    Contains,
    Between,
}

/// Stage 4.5 §12.1 (D563): a column the person may filter on, and how.
#[skip_serializing_none]
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[ts(export, optional_fields)]
pub struct TableFilterable {
    pub column: String,
    pub operators: Vec<FilterOp>,
    /// Values to pick from (for `eq`, `ne`, `in`); free text without.
    pub values: Option<Vec<FieldOption>>,
}

/// Stage 4.5 §12.1 (D563): one condition in force. `value`: absent for `empty` / `notEmpty`, a list of two for
/// `between`, a list for `in`, else text.
#[skip_serializing_none]
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[ts(export, optional_fields)]
pub struct TableFilter {
    pub column: String,
    pub op: FilterOp,
    pub value: Option<Value>,
}
