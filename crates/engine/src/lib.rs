//! Runs a program as a graph of async queries over versioned inputs, and re-runs only what
//! an edit affects.
//!
//! A [`Query`] computes a result from files and from other queries, through its [`Cx`].
//! [`Engine::get`] asks for a query's result, and [`Engine::changed`] says which files are not what
//! they were.
//! Slow work whose result is worth keeping on disk is a [`Make`].
//!
//! ```no_run
//! use std::{path::PathBuf, sync::Arc};
//!
//! use paxsite_engine::{Cx, Engine, Limits, LocalDisk, files, query};
//!
//! /// The number of words in a file.
//! #[query]
//! async fn words(cx: &Cx, file: PathBuf) -> usize {
//!     let text = cx.get(files::text(file)).await;
//!     text.as_ref().as_ref().map_or(0, |text| text.split_whitespace().count())
//! }
//!
//! /// The number of words in both files.
//! #[query]
//! async fn total(cx: &Cx) -> usize {
//!     // Both are counted at once.
//!     cx.all([words("a.txt"), words("b.txt")]).await.iter().map(|n| **n).sum()
//! }
//!
//! # tokio::runtime::Runtime::new().unwrap().block_on(async {
//! let disk = Arc::new(LocalDisk { root: ".".into() });
//! let engine = Engine::new(disk, ".cache".into(), Limits::all_cores());
//! println!("{}", engine.get(total()).await.unwrap());
//! // `words("b.txt")` runs again. If its count is the same, `total` does not.
//! engine.changed(["b.txt".into()]);
//! println!("{}", engine.get(total()).await.unwrap());
//! # });
//! ```

// The macro names this crate, also within it.
extern crate self as paxsite_engine;

mod cx;
mod diagnostic;
mod disk;
pub mod files;
mod hash;
mod hashes;
mod make;
mod memory;
mod node;
mod snapshot;
mod subscription;
#[cfg(test)]
mod tests;
mod waits;

use std::path::PathBuf;
use std::sync::Arc;
use std::{any::Any, fmt::Debug, hash::Hash, time::Duration};

use parking_lot::{Mutex, RwLock};
use tokio::sync::{Semaphore, watch};

pub use cx::Cx;
pub use diagnostic::{Diagnostic, Severity};
pub use disk::{Disk, Entries, EntryKind, FileState, LocalDisk, Readable, is_temporary, normalize};
pub use hash::{hex, sha256};
pub use make::{Artifact, Made, Make, Source, artifact_hash};
pub use memory::MemoryDisk;
pub use node::{NodeInfo, Panicked};
pub use paxsite_engine_macros::query;
pub use snapshot::Revision;
pub use subscription::Subscription;

use hashes::KnownHashes;
use make::Makes;
use node::{Nodes, Outcome};
use snapshot::{ReadPaths, Snapshot};
use waits::Waits;

/// Something the engine can compute. The value of the type is the question, such as "the
/// HTML of this page", and [`Query::run`] answers it.
///
/// `run` must depend only on what it reads through its [`Cx`], or its result can go stale
/// without the engine noticing.
pub trait Query: Clone + Eq + Hash + Debug + Send + Sync + 'static {
    /// Compared with the previous result, so that an equal one stops the change there.
    type Output: PartialEq + Send + Sync + 'static;

    const ABOUT: About = About::UNKNOWN;

    /// What tells this node from the others of the query, to show to people.
    fn arguments(&self) -> Vec<String> {
        vec![]
    }

    fn run(self, cx: &Cx) -> impl Future<Output = Self::Output> + Send;
}

/// What a query is called and what it is for. [`macro@query`] takes this from the function.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct About {
    pub name: &'static str,
    /// The path of the module that it is in, such as `paxsite_content::posts`.
    pub module: &'static str,
    pub description: &'static str,
}

impl About {
    const UNKNOWN: Self = Self {
        name: "",
        module: "",
        description: "",
    };
}

/// A query of any type, as passed to the hook of [`Engine::with_hook`]. As a `&dyn Any`, it can be
/// downcast to the query's own type.
pub trait AnyQuery: Any + Debug + Send + Sync {
    fn boxed(&self) -> Box<dyn AnyQuery>;
    fn about(&self) -> About;
    /// See [`Query::arguments`].
    fn arguments(&self) -> Vec<String>;
}

/// Something that the engine does, as passed to the hook of [`Engine::with_hook`].
pub enum Event<'a> {
    /// A query is about to run. A panic in the hook is one of the query.
    Starts { query: &'a dyn AnyQuery },
    Ran {
        /// See [`NodeInfo::id`].
        node: u64,
        query: &'a dyn AnyQuery,
        duration: Duration,
        /// Whether the result is another than before. If not, nothing that reads it runs.
        has_changed: bool,
    },
}

impl<Q: Query> AnyQuery for Q {
    fn boxed(&self) -> Box<dyn AnyQuery> {
        Box::new(self.clone())
    }

    fn about(&self) -> About {
        Q::ABOUT
    }

    fn arguments(&self) -> Vec<String> {
        Query::arguments(self)
    }
}

/// How much blocking work runs at once.
#[derive(Debug, Clone, Copy)]
pub struct Limits {
    /// For [`Engine::blocking`] and [`Cx::blocking`].
    blocking: usize,
    makes: usize,
}

impl Limits {
    /// One of each per core, for a program that has nothing else to do.
    pub fn all_cores() -> Self {
        let cores = cores();
        Self {
            blocking: cores,
            makes: cores,
        }
    }

    /// Slow work on half of the cores, so that an edit finds a free one.
    pub fn half_for_makes() -> Self {
        let cores = cores();
        Self {
            blocking: cores,
            makes: cores.div_ceil(2),
        }
    }
}

fn cores() -> usize {
    std::thread::available_parallelism().map_or(1, usize::from)
}

/// The graph. Clones share it.
#[derive(Clone)]
pub struct Engine {
    shared: Arc<Shared>,
}

type Hook = Box<dyn Fn(Event) + Send + Sync>;

struct Shared {
    /// The newest revision. Replaced by each edit and never changed in place.
    current: RwLock<Arc<Snapshot>>,
    /// Has each new revision.
    revisions: watch::Sender<Revision>,
    nodes: Nodes,
    waits: Waits,
    disk: Arc<dyn Disk>,
    read_paths: Mutex<ReadPaths>,
    known_hashes: KnownHashes,
    contexts: Vec<Box<dyn Any + Send + Sync>>,
    hook: Option<Hook>,
    blocking: Arc<Semaphore>,
    makes: Makes,
}

impl Engine {
    /// What can be done without next time is kept in `cache`: the results of [`Make`]s and the
    /// hashes of files.
    pub fn new(disk: Arc<dyn Disk>, cache: PathBuf, limits: Limits) -> Self {
        let makes = Makes::new(Arc::clone(&disk), cache.clone(), limits.makes.max(1));
        Self {
            shared: Arc::new(Shared {
                current: RwLock::default(),
                revisions: watch::Sender::default(),
                nodes: Nodes::default(),
                waits: Waits::default(),
                disk,
                read_paths: Mutex::default(),
                known_hashes: KnownHashes::load(cache.join("hashes.json")),
                contexts: vec![],
                hook: None,
                blocking: Arc::new(Semaphore::new(limits.blocking.max(1))),
                makes,
            }),
        }
    }

    /// Adds something that the queries get with [`Cx::context`], which finds it by its type.
    ///
    /// # Panics
    ///
    /// If the engine has been cloned.
    pub fn with_context(mut self, context: impl Send + Sync + 'static) -> Self {
        self.before_use().contexts.push(Box::new(context));
        self
    }

    /// Calls `hook` with each [`Event`], for tests and logs.
    ///
    /// # Panics
    ///
    /// If the engine has been cloned.
    pub fn with_hook(mut self, hook: impl Fn(Event) + Send + Sync + 'static) -> Self {
        self.before_use().hook = Some(Box::new(hook));
        self
    }

    fn before_use(&mut self) -> &mut Shared {
        Arc::get_mut(&mut self.shared).expect("an engine is set up before it is shared")
    }

    /// Says that what is at these paths, given from the root of the disk, may no longer be what it
    /// was: files, and directories with everything in them. The queries that read any of it run
    /// again. Returns the newest revision, which is a new one unless nobody has read any of it.
    ///
    /// This never waits for running work. Work for the previous revision stops at its next
    /// `await`.
    pub fn changed(&self, paths: impl IntoIterator<Item = PathBuf>) -> Revision {
        self.change(paths, || {})
    }

    /// Like [`Self::changed`]. `change` makes the change, while no result can be stored.
    fn change(&self, paths: impl IntoIterator<Item = PathBuf>, change: impl FnOnce()) -> Revision {
        let (previous, revision) = {
            let mut current = self.shared.current.write();
            change();
            // A query that reads one of the others from now on finds what is there now.
            let concerns = |path: &PathBuf| self.shared.read_paths.lock().are_concerned_by(path);
            let paths: Vec<_> = paths.into_iter().filter(concerns).collect();
            if paths.is_empty() {
                return current.revision;
            }
            for path in &paths {
                self.shared.known_hashes.forget(path);
            }
            let next = current.after(paths);
            let revision = next.revision;
            (std::mem::replace(&mut *current, Arc::new(next)), revision)
        };
        // After the new revision is in place, so that work which stops here and starts
        // again finds it.
        previous.superseded.cancel();
        self.shared.revisions.send_replace(revision);
        revision
    }

    pub fn revision(&self) -> Revision {
        self.shared.current.read().revision
    }

    /// A query's value in the newest revision. If an edit lands meanwhile, this starts
    /// again, so the value is current when it is returned. Dropping the future stops the
    /// restarts.
    ///
    /// Fails if the query, or one it reads, panicked. The next request runs it again.
    pub async fn get<Q: Query>(&self, query: Q) -> Result<Arc<Q::Output>, Panicked> {
        self.get_with_revision(query).await.1
    }

    /// Like [`Engine::get`], with the revision the answer is for.
    pub async fn get_with_revision<Q: Query>(
        &self,
        query: Q,
    ) -> (Revision, Result<Arc<Q::Output>, Panicked>) {
        loop {
            let snapshot = Arc::clone(&self.shared.current.read());
            let node = self.shared.nodes.get(&query);
            // Waiting for the outcome alone would take until a superseded task gives up its thread.
            let outcome = node.begin(&self.shared, &snapshot).outcome();
            let answer = match snapshot.superseded.run_until_cancelled(outcome).await {
                Some(Outcome::Ready { value, .. }) => Ok(value),
                Some(Outcome::Panicked(panicked)) => Err(panicked),
                // A newer revision is in place before the old one's work stops. If there is
                // none, the runtime is shutting down and would never finish it.
                Some(Outcome::Superseded) | None if self.revision() == snapshot.revision => {
                    Err(Panicked {
                        query: node::query_name(&query),
                        message: "the runtime shut down".to_string(),
                    })
                }
                Some(Outcome::Superseded) | None => continue,
            };
            if self.revision() == snapshot.revision {
                return (snapshot.revision, answer);
            }
        }
    }

    /// What the query and everything that it depends on have reported of one type, with
    /// [`Cx::report`]. In no particular order, and as often as it was reported.
    pub async fn reports<T: Send + Sync + 'static>(
        &self,
        query: impl Query,
    ) -> Result<Vec<Arc<T>>, Panicked> {
        loop {
            let (revision, result) = self.get_with_revision(query.clone()).await;
            result?;
            let node = self.shared.nodes.get(&query);
            let reports = node::reports(node);
            // Otherwise some of the nodes can have moved on.
            if self.revision() == revision {
                return Ok(reports);
            }
        }
    }

    /// Follows the result of a query.
    pub fn subscribe<Q: Query>(&self, query: Q) -> Subscription<Q> {
        Subscription {
            engine: self.clone(),
            query,
            revisions: self.shared.revisions.subscribe(),
            last: None,
        }
    }

    /// Runs short blocking work, such as starting a process, off the async threads. At most
    /// [`Limits::blocking`] run at once.
    pub async fn blocking<T: Send + 'static>(&self, f: impl FnOnce() -> T + Send + 'static) -> T {
        blocking(&self.shared.blocking, f).await
    }

    /// The artifact's file, made now if it isn't in the cache. It belongs to no revision: edits
    /// neither stop it nor wait for it, and it finishes even if this future is dropped. Requests
    /// for the same one at the same time share one run.
    pub async fn make(&self, artifact: Artifact) -> anyhow::Result<Made> {
        self.shared.makes.make(artifact).await
    }

    /// Saves what the next run can use.
    pub fn save(&self) -> anyhow::Result<()> {
        self.shared.known_hashes.save()
    }

    /// Deletes made files that nothing has asked for in `max_age`, and those of all programs but
    /// the few that ran last.
    pub fn prune(&self, max_age: Duration) -> anyhow::Result<()> {
        self.shared.makes.prune(max_age)
    }

    /// Every node that has a result, with what it read.
    pub fn nodes(&self) -> Vec<NodeInfo> {
        self.shared.nodes.list()
    }

    /// Forgets every result that was last current before `revision`, unless it is being
    /// computed. The caller must have asked for everything it wants to keep in `revision`.
    pub fn collect(&self, revision: Revision) {
        self.shared.nodes.collect(revision);
    }
}

/// Runs `f` on tokio's blocking pool. The permit goes with it, so work whose caller is gone
/// still counts until it ends.
async fn blocking<T: Send + 'static>(
    limit: &Arc<Semaphore>,
    f: impl FnOnce() -> T + Send + 'static,
) -> T {
    let permit = Arc::clone(limit)
        .acquire_owned()
        .await
        .expect("the semaphore is never closed");
    let work = tokio::task::spawn_blocking(move || {
        let _permit = permit;
        f()
    });
    match work.await {
        Ok(value) => value,
        Err(error) => match error.try_into_panic() {
            Ok(payload) => std::panic::resume_unwind(payload),
            Err(_) => std::panic::resume_unwind(Box::new("the runtime shut down")),
        },
    }
}
