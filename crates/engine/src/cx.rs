use std::{any::type_name, io, panic::resume_unwind, path::Path, sync::Arc};

use parking_lot::Mutex;

use crate::{
    Artifact, Entries, FileState, Made, Query, Readable, Shared,
    hashes::KnownHashes,
    node::{Begun, Outcome, Panicked, Read, Reads, stop},
    snapshot::Snapshot,
    waits::Waiter,
};

/// The world as a query sees it: the files and the other queries, all in one revision.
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

    /// What is in a directory. The path is given from the root of the disk, as in the other
    /// functions here that read. This query runs again when it changes. [`crate::files`] has
    /// queries for what is mostly wanted of a file.
    pub fn list(&self, directory: &Path) -> io::Result<Entries> {
        self.depends_on(directory);
        self.shared.disk.list(directory)
    }

    pub fn state(&self, file: &Path) -> io::Result<FileState> {
        self.depends_on(file);
        self.shared.disk.state(file)
    }

    pub fn open(&self, file: &Path) -> io::Result<Box<dyn Readable>> {
        self.depends_on(file);
        self.shared.disk.open(file)
    }

    /// Runs this query again once [`crate::Engine::changed`] is told of `path`. For whatever is
    /// read by other means than those above, which has to come after this.
    pub fn depends_on(&self, path: &Path) {
        self.stop_if_superseded();
        self.shared.read_paths.lock().insert(path);
        self.reads.lock().list.push(Read::Path(path.to_path_buf()));
    }

    /// What the engine was given of this type (see [`crate::Engine::with_context`]). It must not
    /// change, or the queries that use it go stale.
    ///
    /// # Panics
    ///
    /// If the engine was given nothing of this type.
    pub fn context<T: Send + Sync + 'static>(&self) -> &T {
        let mut contexts = self.shared.contexts.iter();
        let context = contexts.find_map(|context| context.downcast_ref());
        context.unwrap_or_else(|| panic!("the engine has no {}", type_name::<T>()))
    }

    /// Keeps `report` with the result of this query, for [`crate::Engine::reports`]: what is wrong
    /// with a file, or anything else that whoever asked for the site should know. The queries that
    /// read this one don't see it.
    pub fn report<T: Send + Sync + 'static>(&self, report: T) {
        self.reads.lock().reports.push(Arc::new(report));
    }

    /// Whether this query has reported anything of this type that is as asked for.
    pub fn has_reported<T: Send + Sync + 'static>(&self, is_it: impl Fn(&T) -> bool) -> bool {
        let reads = self.reads.lock();
        let mut reports = reads
            .reports
            .iter()
            .filter_map(|report| report.downcast_ref());
        reports.any(is_it)
    }

    /// The file that a [`Make`](crate::Make) gives (see [`crate::Engine::make`]). An edit stops
    /// this query and not the work. If that fails, this query runs again in the next revision,
    /// whatever changes.
    pub async fn make(&self, make: impl Into<Artifact>) -> anyhow::Result<Made> {
        self.stop_if_superseded();
        let made = self.shared.makes.make(make.into()).await;
        self.reads.lock().is_tentative |= made.is_err();
        made
    }

    /// Runs short blocking work off the async threads (see [`crate::Engine::blocking`]).
    pub async fn blocking<T: Send + 'static>(&self, f: impl FnOnce() -> T + Send + 'static) -> T {
        self.stop_if_superseded();
        crate::blocking(&self.shared.blocking, f).await
    }

    pub(crate) fn known_hashes(&self) -> &KnownHashes {
        &self.shared.known_hashes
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

    /// Waits for a query. A panic is recorded in [`Reads::is_tentative`], even if this query goes on
    /// without the value.
    async fn finish<O>(&self, begun: Begun<O>) -> Result<Arc<O>, Panicked> {
        match begun.outcome_for(&self.waiter, &self.shared.waits).await {
            Outcome::Ready { value, .. } => Ok(value),
            Outcome::Panicked(panicked) => {
                self.reads.lock().is_tentative = true;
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
