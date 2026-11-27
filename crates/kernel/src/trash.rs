//! Deleted resources: listing them, putting one back, removing one for good.

use onedesk_protocol::*;

use crate::kernel::Inner;
use crate::pipeline::{Actor, Command};
use crate::store::{self, Row, TREE_PLUGIN_STATE};
use crate::util::*;

impl Inner {
    pub fn list_deleted(&self) -> KResult<Vec<Resource>> {
        self.read(store::deleted_tops)?.iter().map(|r| self.resource(r)).collect()
    }

    pub async fn undelete(&self, id: &str) -> KResult<()> {
        let row = self.deleted_row(id)?;
        // §7.6: rows bound to a version that is gone need a version that can take them over.
        let batch = store::delete_batch_rows(self, &row)?;
        for r in &batch {
            if let (Some(v), Some((pid, _))) = (r.plugin_version.as_deref(), crate::manifest::Registry::split(&r.kind)) {
                if self.registry.version(pid, v).is_none() && !self.registry.plugin(pid).is_some_and(|p| p.upgrades_from(v)) {
                    return Err(invalid("needsVersion"));
                }
            }
        }
        let out = self.execute(Actor::User, Command::Undelete { id: id.into() }).await?;
        self.rebind_missing(&out.rows).await?;
        Ok(())
    }

    pub async fn purge(&self, id: &str) -> KResult<()> {
        self.deleted_row(id)?;
        let out = self.execute(Actor::User, Command::Purge { id: id.into() }).await?;
        // D306: secrets the resources owned (`<id>.<field>`) go too.
        let ids: Vec<String> = out.rows.iter().map(|r| r.id.clone()).collect();
        self.delete_owned_secrets(&ids).await;
        Ok(())
    }

    fn deleted_row(&self, id: &str) -> KResult<Row> {
        let r = self.read(|c| store::get_any(c, id))?.ok_or_else(|| not_found("resource"))?;
        if r.tree.as_deref() == Some(TREE_PLUGIN_STATE) {
            return Err(not_found("resource"));
        }
        if r.deleted_at.is_none() {
            return Err(invalid("notDeleted"));
        }
        Ok(r)
    }
}
