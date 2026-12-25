use std::{marker::PhantomData, panic::resume_unwind, sync::Arc};

use parking_lot::Mutex;

use crate::{
    Input, Query, Shared,
    inputs::Snapshot,
    node::{Begun, Outcome, Panicked, Read, Reads, stop},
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
    /// A query's value. If that query panicked, so does this one.
    ///
    /// It must be of a lower level than this one, or the program doesn't build. Here a query reads
    /// itself, which its level can't list:
    ///
    /// ```compile_fail
    /// #[derive(Clone, PartialEq, Eq, Hash, Debug)]
    /// struct Loop;
    /// impl paxsite_engine::Query for Loop {
    ///     type Output = ();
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
    ) -> Self {
        Self {
            shared,
            snapshot,
            reads,
            query: PhantomData,
        }
    }

    /// Starts each query that has no current value.
    fn begin<Q: Query>(&self, queries: impl IntoIterator<Item = Q>) -> Vec<Begun<Q::Output>> {
        const {
            assert!(
                Q::LEVEL.0 < C::LEVEL.0,
                "a query reads another that is not in its `LEVEL`: add it to `Level::above(..)`"
            )
        };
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
        match begun.outcome().await {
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
