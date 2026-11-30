//! Parameters and environments: setting, unsetting, acknowledging and renaming a parameter of a
//! node, what an environment shows (its own and inherited values, layer by layer), the list of
//! environments, and the value of one name in an environment.

use std::collections::BTreeSet;

use onedesk_protocol::method2 as M;
use onedesk_protocol::*;

use crate::kernel::Inner;
use crate::params::{self as P, Param};
use crate::pipeline::{Actor, Changes, Command, ParamChange};
use crate::store::{self, Row, KIND_ENV};
use crate::util::*;

impl Inner {
    /// Whether an allow-list parameter (hosts, programs) asks for more than the layers above allow.
    fn restricted_by_upper(&self, name: &str, row: &store::Row, ancestors: &[store::Row]) -> bool {
        #[cfg(feature = "network")]
        if name == crate::policy::NETWORK_ALLOW && self.allow_restricted(row, ancestors) {
            return true;
        }
        let _ = (row, ancestors);
        name == crate::policy::PROCESS_ALLOW && self.process_allow_restricted(row, ancestors)
    }

    fn param_node(&self, id: &str) -> KResult<Row> {
        let r = self.live_row(id)?;
        if !P::is_param_kind(&r.kind) {
            return Err(invalid("notParamNode"));
        }
        Ok(r)
    }

    pub async fn param_command(&self, node: &str, name: &str, ch: ParamChange, basis: Option<i64>, op: &str) -> KResult<()> {
        let row = self.param_node(node)?;
        let mut changes = Changes::default();
        changes.params.insert(name.to_string(), ch);
        // #3: with a basis, the same parameter changed after it is a conflict.
        self.execute(Actor::User, Command::Params { id: row.id, changes, basis, op: op.into() }).await?;
        Ok(())
    }

    /// D472: the own parameter `name` becomes `new_name` with its value and type, as one change (one revision).
    /// Refused: no such own parameter, an empty name or one with spaces or braces, a name the node already sets.
    pub async fn param_rename(&self, p: ParamRenameParams) -> KResult<()> {
        let row = self.param_node(&p.node)?;
        let new_name = p.new_name.trim().to_string();
        if new_name == p.name {
            return Ok(());
        }
        if new_name.is_empty() {
            return Err(invalid("emptyName"));
        }
        if new_name.chars().any(|c| c.is_whitespace() || c == '{' || c == '}') {
            return Err(invalid("badParamName"));
        }
        let own = P::params_of(&row);
        let Some(old) = own.get(&p.name) else { return Err(invalid("notFound")) };
        if own.contains_key(&new_name) {
            return Err(invalid("paramExists"));
        }
        let mut changes = Changes::default();
        changes.params.insert(p.name.clone(), ParamChange::Unset);
        changes.params.insert(new_name, ParamChange::Set { value: old.value.clone(), ty: Some(old.ty) });
        self.execute(Actor::User, Command::Params { id: row.id, changes, basis: p.basis, op: M::PARAMS_RENAME.into() }).await?;
        Ok(())
    }

    fn display_of(&self, p: &Param) -> Option<String> {
        if p.ty != ParamType::Ref {
            return None;
        }
        self.read(|c| store::get(c, &p.value)).ok().flatten().map(|r| r.name)
    }

    pub fn env_view(&self, env_id: &str) -> KResult<Option<EnvView>> {
        let Some(row) = self.read(|c| store::get(c, env_id))? else { return Ok(None) };
        if row.kind != KIND_ENV {
            return Ok(None);
        }
        let ancestors = self.read(|c| store::ancestors(c, &row))?;
        let own = P::params_of(&row);
        let names: BTreeSet<String> =
            ancestors.iter().flat_map(|a| P::params_of(a).into_keys()).chain(own.keys().cloned()).collect();
        let mut params = Vec::new();
        for name in names {
            let inherited = P::inherited(&ancestors, &name);
            let mine = own.get(&name);
            let (eff, src) = match (mine, &inherited) {
                (Some(p), _) => (p.clone(), &row),
                (None, Some((p, s))) => (p.clone(), *s),
                (None, None) => continue,
            };
            let layers = inherited.as_ref().map(|(_, s)| {
                ancestors
                    .iter()
                    .map(|a| EnvLayer {
                        env_id: a.id.clone(),
                        name: a.name.clone(),
                        value: P::get(a, &name).map(|p| p.value),
                        effective: a.id == s.id,
                    })
                    .collect()
            });
            // §4.2: an override records what it overrode; the parent chain is re-read now.
            let changed_upstream = mine.and_then(|m| m.based_on.as_ref()).and_then(|b| {
                let now = inherited.as_ref().map(|(p, _)| p.value.clone()).unwrap_or_default();
                (now != b.value).then(|| UpstreamChange { was: b.value.clone(), now })
            });
            params.push(EnvParam {
                display: self.display_of(&eff),
                param_type: eff.ty,
                value: eff.value.clone(),
                source_id: src.id.clone(),
                source_name: src.name.clone(),
                own: mine.is_some(),
                inherited: inherited.as_ref().map(|(p, s)| InheritedValue { value: p.value.clone(), source_name: s.name.clone() }),
                layers,
                restricted: (mine.is_some() && self.restricted_by_upper(&name, &row, &ancestors)).then(|| Label::Text("restrictedByUpperLayer".into())),
                changed_upstream,
                declared_by: vec![],
                description: None,
                name,
            });
        }
        let mut chain: Vec<NamedRef> = ancestors.iter().map(|a| NamedRef { id: a.id.clone(), name: a.name.clone() }).collect();
        chain.push(NamedRef { id: row.id.clone(), name: row.name.clone() });
        let children = self
            .read(|c| store::children(c, store::TREE_ENV, Some(&row.id), 0, u32::MAX))?
            .into_iter()
            .map(|c| NamedRef { id: c.id, name: c.name })
            .collect();
        Ok(Some(EnvView { id: row.id.clone(), name: row.name.clone(), description: row.description.clone(), chain, params, children, rev: row.rev }))
    }

    pub fn env_options(&self) -> KResult<Vec<EnvOption>> {
        // No cycle guard needed (round 14 review #9): the walk starts at the roots, and a cycle of parents
        // contains no root, so it is never reached from here.
        fn walk(k: &Inner, parent: Option<&str>, depth: u32, out: &mut Vec<EnvOption>) -> KResult<()> {
            for r in k.read(|c| store::children(c, store::TREE_ENV, parent, 0, u32::MAX))? {
                out.push(EnvOption { id: r.id.clone(), name: r.name.clone(), depth });
                walk(k, Some(&r.id), depth + 1, out)?;
            }
            Ok(())
        }
        let mut out = Vec::new();
        walk(self, None, 0, &mut out)?;
        Ok(out)
    }

    pub(crate) fn resolve_param(&self, p: ParamsResolveParams) -> KResult<ResolvedParam> {
        let missing = ResolvedParam { name: p.name.clone(), found: false, value: String::new(), display: String::new(), source_name: String::new() };
        let Some(env) = p.env_id else { return Ok(missing) };
        let Some(row) = self.read(|c| store::get(c, &env))?.filter(|r| r.kind == KIND_ENV) else { return Ok(missing) };
        let mut chain = self.read(|c| store::ancestors(c, &row))?;
        chain.push(row);
        Ok(match P::inherited(&chain, &p.name) {
            Some((v, src)) => ResolvedParam {
                display: self.display_of(&v).unwrap_or_else(|| v.value.clone()),
                name: p.name,
                found: true,
                value: v.value,
                source_name: src.name.clone(),
            },
            None => missing,
        })
    }
}
