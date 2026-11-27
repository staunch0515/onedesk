//! What the kernel keeps about a resource beside its content (`resource_meta`): favorite, and
//! when it was last used.

use onedesk_protocol::*;

use crate::kernel::Inner;
use crate::pipeline::{Actor, Command};
use crate::store;
use crate::util::*;

impl Inner {
    pub async fn set_favorite(&self, id: &str, favorite: bool) -> KResult<()> {
        self.execute(Actor::User, Command::Meta { id: id.into(), favorite: Some(favorite), touch: false }).await?;
        self.emit(format!("{}{}", topic::TREE, store::TREE_FAVORITES), None, None);
        self.emit(format!("{}{id}", topic::RESOURCE), None, None);
        Ok(())
    }

    /// `page.resolve` of a resource counts as one use (search ranking).
    pub async fn touch(&self, id: &str) {
        let _ = self.pipeline.execute(Actor::User, Command::Meta { id: id.into(), favorite: None, touch: true }).await;
    }
}
