use std::{panic::resume_unwind, sync::Arc};

use parking_lot::Mutex;

use crate::{
    Input, Query, Shared,
    inputs::Snapshot,
    node::{Begun, Outcome, Panicked, Read, Reads, stop},
    waits::Waiter,
};

/// The world as a query sees it: the inputs and the other queries, all in one revision.
///
/// Once a newer revision exists, every read stops the query. It is as if the read never
/// returned, so a query needs no code for it.
pub struct Cx {
    shared: Arc<Shared>,
    snapshot: Arc<Snapshot>,
    reads: Arc<Mutex<Reads>>,
    /// The query that this was made for.
    waiter: Waiter,
}

impl Cx {
    /// A query's value. If that query panicked, so does this one. This one also panics if the
    /// other waits for it, directly or through others.
    pub async fn get<Q: Query>(&self, query: Q) -> Arc<Q::Output> {
        let mut values = self.all([query]).await;
        values.pop().expect("one value for one query")
    }

    /// The values of several queries, in order. They all start at once.
    pub async fn all<Q: Query>(&self, queries: impl IntoIterator<Item = Q>) -> Vec<Arc<Q::Output>> {
        let mut values = Vec::new();
        for begun in self.begin(queries) {
            let value = self.finish(begun).await;
            // `resume_unwind` skips the panic hook, which already ran for the original panic.
            values.push(value.unwrap_or_else(|panicked| resume_unwind(Box::new(panicked))));
        }
        values
    }

    /// Like [`Cx::all`], but a query that panicked gives an error in its place. This query
    /// then runs again in the next revision, whatever changes.
    pub async fn try_all<Q: Query>(
        &self,
        queries: impl IntoIterator<Item = Q>,
    ) -> Vec<Result<Arc<Q::Output>, Panicked>> {
        let mut values = Vec::new();
        for begun in self.begin(queries) {
            values.push(self.finish(begun).await);
        }
        values
    }

    /// An input's value, or `None` if it was never set or has been removed.
    pub fn input<I: Input>(&self, input: I) -> Option<Arc<I::Value>> {
        self.stop_if_superseded();
        let value = self.snapshot.value(&input);
        self.reads.lock().list.push(Read::input(input));
        value
    }

    /// What the engine was made with. Whatever is read through it must be covered by an
    /// input that changes when it does.
    ///
    /// # Panics
    ///
    /// If the engine was made with another type.
    pub fn io<T: Send + Sync + 'static>(&self) -> &T {
        self.shared
            .io
            .downcast_ref()
            .expect("the engine was made with this type")
    }

    /// Runs short blocking work off the async threads (see [`crate::Engine::blocking`]).
    pub async fn blocking<T: Send + 'static>(&self, f: impl FnOnce() -> T + Send + 'static) -> T {
        self.stop_if_superseded();
        crate::blocking(&self.shared.blocking, f).await
    }

    pub(crate) fn new(
        shared: Arc<Shared>,
        snapshot: Arc<Snapshot>,
        reads: Arc<Mutex<Reads>>,
        waiter: Waiter,
    ) -> Self {
        Self {
            shared,
            snapshot,
            reads,
            waiter,
        }
    }

    /// Starts each query that has no current value.
    fn begin<Q: Query>(&self, queries: impl IntoIterator<Item = Q>) -> Vec<Begun<Q::Output>> {
        self.stop_if_superseded();
        let nodes: Vec<_> = queries
            .into_iter()
            .map(|query| self.shared.nodes.get(&query))
            .collect();
        self.reads.lock().list.push(Read::queries(&nodes));
        nodes
            .iter()
            .map(|node| node.begin(&self.shared, &self.snapshot))
            .collect()
    }

    /// Waits for a query. A panic is recorded in [`Reads::saw_panic`], even if this query goes on
    /// without the value.
    async fn finish<O>(&self, begun: Begun<O>) -> Result<Arc<O>, Panicked> {
        match begun.outcome_for(&self.waiter, &self.shared.waits).await {
            Outcome::Ready { value, .. } => Ok(value),
            Outcome::Panicked(panicked) => {
                self.reads.lock().saw_panic = true;
                Err(panicked)
            }
            Outcome::Superseded => stop(),
        }
    }

    fn stop_if_superseded(&self) {
        if self.snapshot.superseded.is_cancelled() {
            stop();
        }
    }
}
