use std::sync::Arc;

use tokio::sync::watch;

use crate::{Engine, Panicked, Query, Revision};

/// Follows the result of a query. See [`Engine::subscribe`].
pub struct Subscription<Q: Query> {
    pub(crate) engine: Engine,
    pub(crate) query: Q,
    pub(crate) revisions: watch::Receiver<Revision>,
    pub(crate) last: Option<Result<Arc<Q::Output>, Panicked>>,
}

impl<Q: Query> Subscription<Q> {
    /// The result, as soon as it is another than this last gave. The first time that is any. No
    /// result is missed for good if this is dropped early.
    pub async fn next(&mut self) -> Result<Arc<Q::Output>, Panicked> {
        loop {
            // Before asking, so that a revision which begins meanwhile is looked at too.
            self.revisions.borrow_and_update();
            let result = self.engine.get(self.query.clone()).await;
            if self.last.as_ref() != Some(&result) {
                self.last = Some(result.clone());
                return result;
            }
            if self.revisions.changed().await.is_err() {
                unreachable!("the engine is here, and has the sender");
            }
        }
    }
}
