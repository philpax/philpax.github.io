//! Runs a program as a graph of async queries over versioned inputs, and re-runs only what
//! an edit affects.
//!
//! An [`Input`] is a value the program is given.
//! A [`Query`] computes a value from inputs and other queries, through its [`Cx`].
//! [`Engine::edit`] changes inputs
//! and [`Engine::get`] asks for a query's value.
//! Slow work whose result is worth keeping on disk is a [`Make`].
//!
//! ```
//! use paxsite_engine::{Cx, Engine, Input, Level, Limits, Query};
//!
//! /// The text of a file.
//! #[derive(Clone, PartialEq, Eq, Hash, Debug)]
//! struct Text(&'static str);
//! impl Input for Text {
//!     type Value = String;
//! }
//!
//! #[derive(Clone, PartialEq, Eq, Hash, Debug)]
//! struct Words(&'static str);
//! impl Query for Words {
//!     type Output = usize;
//!     async fn run(self, cx: Cx<Self>) -> usize {
//!         cx.input(Text(self.0)).map_or(0, |text| text.split_whitespace().count())
//!     }
//! }
//!
//! #[derive(Clone, PartialEq, Eq, Hash, Debug)]
//! struct Total;
//! impl Query for Total {
//!     type Output = usize;
//!     const LEVEL: Level = Level::above(&[Words::LEVEL]);
//!     async fn run(self, cx: Cx<Self>) -> usize {
//!         // Both are counted at once.
//!         cx.all([Words("a"), Words("b")]).await.iter().map(|n| **n).sum()
//!     }
//! }
//!
//! # tokio::runtime::Runtime::new().unwrap().block_on(async {
//! let engine = Engine::new((), ".".into(), ".cache".into(), Limits::all_cores());
//! engine.edit(|edit| {
//!     edit.set(Text("a"), "one two".to_string());
//!     edit.set(Text("b"), "three".to_string());
//! });
//! assert_eq!(*engine.get(Total).await.unwrap(), 3);
//! // `Words("b")` runs again. Its count is the same, so `Total` does not.
//! engine.edit(|edit| edit.set(Text("b"), "four".to_string()));
//! assert_eq!(*engine.get(Total).await.unwrap(), 3);
//! # });
//! ```

mod cx;
mod inputs;
mod make;
mod node;
#[cfg(test)]
mod tests;

use std::path::PathBuf;
use std::sync::Arc;
use std::{any::Any, fmt::Debug, hash::Hash};

use parking_lot::RwLock;
use tokio::sync::Semaphore;

pub use cx::Cx;
pub use inputs::{Edit, Input, Revision};
pub use make::{Artifact, Made, Make, Source, artifact_hash};
pub use node::Panicked;

use inputs::Snapshot;
use make::Makes;
use node::{Nodes, Outcome};

/// Something the engine can compute. The value of the type is the question, such as "the
/// HTML of this page", and [`Query::run`] answers it.
///
/// `run` must depend only on what it reads through its [`Cx`], or its result can go stale
/// without the engine noticing.
pub trait Query: Clone + Eq + Hash + Debug + Send + Sync + 'static {
    /// Compared with the previous result, so that an equal one stops the change there.
    type Output: PartialEq + Send + Sync + 'static;

    /// Above the levels of the queries it reads, which rules out cycles (see [`Level::above`]).
    /// One that reads only inputs can leave this out.
    const LEVEL: Level = Level::above(&[]);

    fn run(self, cx: Cx<Self>) -> impl Future<Output = Self::Output> + Send;
}

/// A query of any type, as [`Engine::with_hook`] gives it: `&dyn Any` leads to the query itself.
pub trait AnyQuery: Any + Debug + Send + Sync {
    fn boxed(&self) -> Box<dyn AnyQuery>;
}

impl<Q: Query> AnyQuery for Q {
    fn boxed(&self) -> Box<dyn AnyQuery> {
        Box::new(self.clone())
    }
}

/// How far up the graph a query is. It is never written as a number: it follows from what the
/// query reads.
#[derive(Debug, Clone, Copy)]
pub struct Level(u32);

impl Level {
    /// The level of a query that reads those with the levels `reads`. A function that reads for
    /// the queries that call it can have a level too, for them to list:
    ///
    /// ```
    /// # use paxsite_engine::{Cx, Level, Query};
    /// # #[derive(Clone, PartialEq, Eq, Hash, Debug)]
    /// # struct Title;
    /// # impl Query for Title {
    /// #     type Output = ();
    /// #     async fn run(self, _: Cx<Self>) {}
    /// # }
    /// const HEADING_LEVEL: Level = Level::above(&[Title::LEVEL]);
    /// async fn heading<Q: Query>(cx: &Cx<Q>) {
    ///     cx.get(Title).await;
    /// }
    ///
    /// # #[derive(Clone, PartialEq, Eq, Hash, Debug)]
    /// # struct Page;
    /// impl Query for Page {
    ///     type Output = ();
    ///     const LEVEL: Level = Level::above(&[HEADING_LEVEL]);
    ///     async fn run(self, cx: Cx<Self>) {
    ///         heading(&cx).await;
    ///     }
    /// }
    /// ```
    pub const fn above(reads: &[Level]) -> Level {
        let mut level = 0;
        let mut n = 0;
        // A `for` loop can't run in a constant.
        while n < reads.len() {
            if level <= reads[n].0 {
                level = reads[n].0 + 1;
            }
            n += 1;
        }
        Level(level)
    }
}

/// How much blocking work runs at once.
#[derive(Debug, Clone, Copy)]
pub struct Limits {
    /// For [`Engine::blocking`] and [`Cx::blocking`].
    blocking: usize,
    /// For [`Engine::make`].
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

/// The graph and its inputs. Clones share both.
#[derive(Clone)]
pub struct Engine {
    shared: Arc<Shared>,
}

/// Reports a query about to run.
type Hook = Box<dyn Fn(&dyn AnyQuery) + Send + Sync>;

struct Shared {
    /// The newest revision. Replaced by each edit and never changed in place.
    current: RwLock<Arc<Snapshot>>,
    nodes: Nodes,
    io: Box<dyn Any + Send + Sync>,
    hook: Option<Hook>,
    blocking: Arc<Semaphore>,
    makes: Makes,
}

impl Engine {
    /// `io` is what queries reach the outside world through, with [`Cx::io`].
    /// [`Make`]s find their sources under `root`, and their results are kept under `cache`.
    pub fn new(
        io: impl Send + Sync + 'static,
        root: PathBuf,
        cache: PathBuf,
        limits: Limits,
    ) -> Self {
        Self {
            shared: Arc::new(Shared {
                current: RwLock::default(),
                nodes: Nodes::default(),
                io: Box::new(io),
                hook: None,
                blocking: Arc::new(Semaphore::new(limits.blocking.max(1))),
                makes: Makes::new(root, cache, limits.makes.max(1)),
            }),
        }
    }

    /// Calls `hook` with each query that runs, just before it does. For tests and logs.
    ///
    /// # Panics
    ///
    /// If the engine has been cloned.
    pub fn with_hook(mut self, hook: impl Fn(&dyn AnyQuery) + Send + Sync + 'static) -> Self {
        Arc::get_mut(&mut self.shared)
            .expect("the hook is set before the engine is shared")
            .hook = Some(Box::new(hook));
        self
    }

    /// Changes inputs. Returns the newest revision: a new one, or the current one if every
    /// value set was already the input's.
    ///
    /// This never waits for running work. Work for the previous revision stops at its next
    /// `await`.
    pub fn edit(&self, f: impl FnOnce(&mut Edit)) -> Revision {
        let mut edit = Edit::default();
        f(&mut edit);
        let (previous, revision) = {
            let mut current = self.shared.current.write();
            let Some(next) = current.edited(edit) else {
                return current.revision;
            };
            let revision = next.revision;
            (std::mem::replace(&mut *current, Arc::new(next)), revision)
        };
        // After the new revision is in place, so that work which stops here and starts
        // again finds it.
        previous.superseded.cancel();
        revision
    }

    /// The newest revision.
    pub fn revision(&self) -> Revision {
        self.shared.current.read().revision
    }

    /// An input's newest value.
    pub fn input<I: Input>(&self, input: &I) -> Option<Arc<I::Value>> {
        let snapshot = Arc::clone(&self.shared.current.read());
        snapshot.value(input)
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
            // The token too, since a superseded task ends only once it lets go of its thread.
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

    /// Deletes made files that no run has asked for in `max_age`.
    pub fn prune(&self, max_age: std::time::Duration) -> anyhow::Result<()> {
        self.shared.makes.prune(max_age)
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
