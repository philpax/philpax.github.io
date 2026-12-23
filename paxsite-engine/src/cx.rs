//! What a running query reads through.

use std::{marker::PhantomData, sync::Arc};

use parking_lot::Mutex;

use crate::{
    Input, Query, Shared,
    inputs::Snapshot,
    node::{Outcome, Panicked, Read, Reads, stop},
};

/// The world as the query `C` sees it: the inputs and the other queries, all in one
/// revision.
///
/// Once a newer revision exists, every read stops the query. It is as if the read never
/// returned, so a query needs no code for it.
pub struct Cx<C: Query> {
    shared: Arc<Shared>,
    snapshot: Arc<Snapshot>,
    reads: Arc<Mutex<Reads>>,
    query: PhantomData<fn() -> C>,
}

impl<C: Query> Cx<C> {
    /// A query's value.
    /// If it panicked, so does this query.
    ///
    /// The query must be of a lower level, or the program doesn't build:
    ///
    /// ```compile_fail
    /// #[derive(Clone, PartialEq, Eq, Hash, Debug)]
    /// struct Loop;
    /// impl paxsite_engine::Query for Loop {
    ///     type Output = ();
    ///     const LEVEL: u32 = 1;
    ///     async fn run(self, cx: paxsite_engine::Cx<Self>) {
    ///         cx.get(Loop).await;
    ///     }
    /// }
    /// let limits = paxsite_engine::Limits::all_cores();
    /// let engine = paxsite_engine::Engine::new((), ".".into(), ".cache".into(), limits);
    /// let runtime = tokio::runtime::Runtime::new().unwrap();
    /// runtime.block_on(engine.get(Loop));
    /// ```
    pub async fn get<Q: Query>(&self, query: Q) -> Arc<Q::Output> {
        let mut values = self.all(vec![query]).await;
        values.pop().expect("one value for one query")
    }

    /// The values of several queries, in order. They all start at once.
    pub async fn all<Q: Query>(&self, queries: Vec<Q>) -> Vec<Arc<Q::Output>> {
        let mut values = Vec::with_capacity(queries.len());
        for begun in self.begin(queries) {
            match begun.outcome().await {
                Outcome::Ready { value, .. } => values.push(value),
                // Not reported a second time: the panic hook ran for the original.
                Outcome::Panicked(panicked) => {
                    // For a query that catches this and gives a value all the same.
                    self.reads.lock().saw_panic = true;
                    std::panic::resume_unwind(Box::new(panicked))
                }
                Outcome::Superseded => stop(),
            }
        }
        values
    }

    /// Like [`Cx::all`], but a query that panicked gives an error in its place. This query
    /// then runs again in the next revision, whatever changes.
    pub async fn try_all<Q: Query>(
        &self,
        queries: Vec<Q>,
    ) -> Vec<Result<Arc<Q::Output>, Panicked>> {
        let mut values = Vec::with_capacity(queries.len());
        for begun in self.begin(queries) {
            values.push(match begun.outcome().await {
                Outcome::Ready { value, .. } => Ok(value),
                Outcome::Panicked(panicked) => {
                    self.reads.lock().saw_panic = true;
                    Err(panicked)
                }
                Outcome::Superseded => stop(),
            });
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
    ) -> Self {
        Self {
            shared,
            snapshot,
            reads,
            query: PhantomData,
        }
    }

    /// Starts each query that has no current value.
    fn begin<Q: Query>(&self, queries: Vec<Q>) -> Vec<crate::node::Begun<Q::Output>> {
        const {
            assert!(
                Q::LEVEL < C::LEVEL,
                "a query can only read queries of a lower level"
            )
        };
        self.stop_if_superseded();
        let nodes: Vec<_> = queries
            .iter()
            .map(|query| self.shared.nodes.get(query))
            .collect();
        // Recorded before they are awaited, in the order they were asked for.
        self.reads.lock().list.push(Read::queries(&nodes));
        nodes
            .iter()
            .map(|node| node.begin(&self.shared, &self.snapshot))
            .collect()
    }

    fn stop_if_superseded(&self) {
        if self.snapshot.superseded.is_cancelled() {
            stop();
        }
    }
}
