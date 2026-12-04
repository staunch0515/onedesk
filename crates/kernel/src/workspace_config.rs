//! Workspace configuration: values kept as parameters of the configuration nodes (the deepest
//! node that defines a name wins).

use onedesk_protocol::*;

use crate::kernel::Inner;
use crate::params::{self as P, Param};
use crate::pipeline::{Actor, Command, ParamChange};
use crate::store::{self, Row, KIND_CONFIG};
use crate::util::*;

impl Inner {
    /// The deepest configuration node defining `name` (child overrides parent, §6.2).
    fn config_holder(&self, name: &str) -> KResult<Option<(Row, Param)>> {
        let mut best: Option<(usize, Row, Param)> = None;
        for r in self.read(|c| store::of_kind(c, KIND_CONFIG))? {
            if let Some(p) = P::get(&r, name) {
                let depth = self.read(|c| store::ancestors(c, &r))?.len();
                if best.as_ref().is_none_or(|(d, _, _)| depth > *d) {
                    best = Some((depth, r, p));
                }
            }
        }
        Ok(best.map(|(_, r, p)| (r, p)))
    }

    /// `host.params.config` (round 15): the value and the name of the node that holds it.
    pub(crate) fn config_param(&self, name: &str) -> KResult<Option<(String, String)>> {
        Ok(self.config_holder(name)?.map(|(r, p)| (r.name, p.value)))
    }

    /// Stage 6 (D591): the workspace's interface language (`ui.language`), when one is set and looks like a locale.
    pub(crate) fn ui_locale(&self) -> Option<String> {
        let l = self.config_param(crate::policy::UI_LANGUAGE).ok().flatten().map(|(_, v)| v)?;
        crate::kernel::valid_locale(Some(l.as_str())).map(String::from)
    }

    /// The language of a call: the one it was made in, else the workspace's.
    pub(crate) fn call_locale(&self, info: &crate::sandbox::CallInfo) -> Option<String> {
        info.locale.clone().or_else(|| self.ui_locale())
    }

    pub(crate) fn get_config(&self, p: KResult<ConfigGetParams>) -> KResult<Option<String>> {
        Ok(self.config_holder(&p?.name)?.map(|(_, p)| p.value))
    }

    pub(crate) async fn set_config(&self, p: ConfigSetParams) -> KResult<()> {
        // Stage 5 §11.2 (同-8): a workspace waiting to join holds nothing of its own — its configuration comes from the
        // other computer. A setting the interface keeps meanwhile is not made into a configuration here (that would
        // stop the join: "not empty").
        let joining: bool = self.read(|c| c.query_row("SELECT EXISTS(SELECT 1 FROM meta WHERE key = 'sync.joining')", [], |r| r.get(0)))?;
        if joining && self.config_holder(&p.name)?.is_none() && self.read(|c| store::children(c, store::TREE_CONFIG, None, 0, 1))?.is_empty() {
            return Ok(());
        }
        let node = match self.config_holder(&p.name)? {
            Some((r, _)) => r.id,
            None => match self.read(|c| store::children(c, store::TREE_CONFIG, None, 0, 1))?.into_iter().next() {
                Some(r) => r.id,
                // #8: every root was deleted; make a new one rather than failing.
                None => self
                    .execute(
                        Actor::Core,
                        Command::Create(crate::pipeline::NewResource {
                            kind: KIND_CONFIG.into(),
                            tree: None,
                            parent: None,
                            name: store::DEFAULT_CONFIG_NAME.into(),
                            description: String::new(),
                            tags: vec![],
                            body: JsonMap::new(),
                            plugin_version: None,
                        }),
                    )
                    .await?
                    .id
                    .ok_or_else(|| internal("no id"))?,
            },
        };
        self.param_command(&node, &p.name, ParamChange::Set { value: p.value, ty: None }, None, "params.set").await
    }
}
