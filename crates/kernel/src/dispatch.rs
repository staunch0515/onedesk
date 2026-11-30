//! Protocol methods whose implementations live in several modules: the method name → the
//! function that answers it. `handle2` is the group the kernel tries last (parameters and
//! environments, workspace configuration, history, deleted resources, favorites, search, audit);
//! `handle5` answers `METHODS5` (references, embeds, workspace export / import, a run's export).
//! Nothing is implemented here.

use onedesk_protocol::method2 as M;
use onedesk_protocol::method5 as M5;
use onedesk_protocol::*;
use serde_json::Value;

use crate::kernel::{parse, Inner};
use crate::pipeline::ParamChange;
use crate::util::*;

/// The methods `handle5` answers.
pub const METHODS5: &[&str] =
    &[M5::REFS_OUTGOING, M5::REFS_INCOMING, M5::RESOURCE_EMBED, M5::RESOURCE_EMBED_ACT, M5::REFS_SUGGEST, M5::REFS_REWRITE, M5::PARAMS_KNOWN, M5::WORKSPACE_EXPORT, M5::WORKSPACE_IMPORT_PREVIEW, M5::WORKSPACE_IMPORT, M5::RUN_EXPORT];

impl Inner {
    /// Round-2 methods; `None` = not one of them.
    pub async fn handle2(&self, client: Option<String>, m: &str, params: Value) -> Option<KResult<Value>> {
        let _ = client;
        Some(match m {
            M::WORKSPACE_GET_CONFIG => self.get_config(parse(params)).and_then(to_value),
            M::WORKSPACE_SET_CONFIG => match parse::<ConfigSetParams>(params) {
                Ok(p) => self.set_config(p).await.map(|_| Value::Null),
                Err(e) => Err(e),
            },
            M::PARAMS_ENV => parse::<EnvIdParams>(params).and_then(|p| self.env_view(&p.env_id)).and_then(to_value),
            M::PARAMS_ENV_OPTIONS => self.env_options().and_then(to_value),
            M::PARAMS_RESOLVE => parse::<ParamsResolveParams>(params).and_then(|p| self.resolve_param(p)).and_then(to_value),
            M::PARAMS_SET => match parse::<ParamSetParams>(params) {
                Ok(p) => {
                    let ch = ParamChange::Set { value: p.value, ty: p.param_type };
                    self.param_command(&p.node, &p.name, ch, p.basis, "params.set").await.map(|_| Value::Null)
                }
                Err(e) => Err(e),
            },
            M::PARAMS_UNSET | M::PARAMS_ACKNOWLEDGE => match parse::<ParamNameParams>(params) {
                Ok(p) => {
                    let ch = if m == M::PARAMS_UNSET { ParamChange::Unset } else { ParamChange::Acknowledge };
                    self.param_command(&p.node, &p.name, ch, p.basis, m).await.map(|_| Value::Null)
                }
                Err(e) => Err(e),
            },
            M::PARAMS_RENAME => match parse::<ParamRenameParams>(params) {
                Ok(p) => self.param_rename(p).await.map(|_| Value::Null),
                Err(e) => Err(e),
            },
            M::RESOURCE_HISTORY => parse::<ResourceIdParams>(params).and_then(|p| self.history(&p.id)).and_then(to_value),
            M::RESOURCE_RESTORE => match parse::<ResourceRestoreParams>(params) {
                Ok(p) => self.restore_entry(&p.id, &p.entry_id).await.map(|_| Value::Null),
                Err(e) => Err(e),
            },
            M::RESOURCE_LIST_DELETED => self.list_deleted().and_then(to_value),
            M::RESOURCE_UNDELETE => match parse::<ResourceIdParams>(params) {
                Ok(p) => self.undelete(&p.id).await.map(|_| Value::Null),
                Err(e) => Err(e),
            },
            M::RESOURCE_PURGE => match parse::<ResourceIdParams>(params) {
                Ok(p) => self.purge(&p.id).await.map(|_| Value::Null),
                Err(e) => Err(e),
            },
            M::RESOURCE_SET_FAVORITE => match parse::<SetFavoriteParams>(params) {
                Ok(p) => self.set_favorite(&p.id, p.favorite).await.map(|_| Value::Null),
                Err(e) => Err(e),
            },
            M::SEARCH_QUERY => parse::<SearchQueryParams>(params).and_then(|p| self.search(p)).and_then(to_value),
            M::AUDIT_LIST => parse::<AuditFilter>(params).and_then(|f| self.audit_list(f)).and_then(to_value),
            M::AUDIT_FACETS => self.audit_facets().and_then(to_value),
            _ => return None,
        })
    }

    pub async fn handle5(&self, m: &str, params: Value) -> Option<KResult<Value>> {
        Some(match m {
            M5::REFS_OUTGOING => parse::<RefsParams>(params).and_then(|p| self.refs_outgoing(&p.id)).and_then(to_value),
            M5::REFS_INCOMING => parse::<RefsParams>(params).and_then(|p| self.refs_incoming(&p.id)).and_then(to_value),
            M5::REFS_SUGGEST => parse::<RefsSuggestParams>(params).and_then(|p| self.refs_suggest(p)).and_then(to_value),
            M5::REFS_REWRITE => match parse::<RefsRewriteParams>(params) {
                Ok(p) => self.refs_rewrite(p).await.and_then(to_value),
                Err(e) => Err(e),
            },
            M5::RESOURCE_EMBED => match parse::<ResourceEmbedParams>(params) {
                Ok(p) => self.resource_embed(p).await.and_then(to_value),
                Err(e) => Err(e),
            },
            M5::RESOURCE_EMBED_ACT => match parse::<ResourceEmbedActParams>(params) {
                Ok(p) => self.resource_embed_act(p).await.and_then(to_value),
                Err(e) => Err(e),
            },
            M5::PARAMS_KNOWN => to_value(crate::policy::known()),
            #[cfg(feature = "transfer")]
            M5::WORKSPACE_EXPORT => match parse::<WorkspaceFolderParams>(params) {
                Ok(p) => self.export(&p.folder).await.and_then(to_value),
                Err(e) => Err(e),
            },
            #[cfg(feature = "transfer")]
            M5::WORKSPACE_IMPORT_PREVIEW => parse::<WorkspaceFolderParams>(params).and_then(|p| self.import_preview(&p.folder)).and_then(to_value),
            #[cfg(feature = "transfer")]
            M5::WORKSPACE_IMPORT => match parse::<ImportParams>(params) {
                Ok(p) => self.import(p).await.and_then(to_value),
                Err(e) => Err(e),
            },
            #[cfg(feature = "transfer")]
            M5::RUN_EXPORT => match parse::<RunExportParams>(params) {
                Ok(p) => self.run_export(p).await.and_then(to_value),
                Err(e) => Err(e),
            },
            _ => return None,
        })
    }
}
