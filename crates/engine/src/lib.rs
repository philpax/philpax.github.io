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
//! use paxsite_engine::{Cx, Engine, Input, Limits, query};
//!
//! /// The text of a file.
//! #[derive(Clone, PartialEq, Eq, Hash, Debug)]
//! struct Text(&'static str);
//! impl Input for Text {
//!     type Value = String;
//! }
//!
//! /// The number of words in a file.
//! #[query]
//! async fn words(cx: &Cx, file: &'static str) -> usize {
//!     cx.input(Text(file)).map_or(0, |text| text.split_whitespace().count())
//! }
//!
//! /// The number of words in all files.
//! #[query]
//! async fn total(cx: &Cx) -> usize {
//!     // Both are counted at once.
//!     cx.all([words("a"), words("b")]).await.iter().map(|n| **n).sum()
//! }
//!
//! # tokio::runtime::Runtime::new().unwrap().block_on(async {
//! let engine = Engine::new((), ".".into(), ".cache".into(), Limits::all_cores());
//! engine.edit(|edit| {
//!     edit.set(Text("a"), "one two".to_string());
//!     edit.set(Text("b"), "three".to_string());
//! });
//! assert_eq!(*engine.get(total()).await.unwrap(), 3);
//! // `words("b")` runs again. Its count is the same, so `total` does not.
//! engine.edit(|edit| edit.set(Text("b"), "four".to_string()));
//! assert_eq!(*engine.get(total()).await.unwrap(), 3);
//! # });
//! ```

// The macro names this crate, also within it.
extern crate self as paxsite_engine;

mod cx;
mod inputs;
mod make;
mod node;
#[cfg(test)]
mod tests;
mod waits;

use std::path::PathBuf;
use std::sync::Arc;
use std::{any::Any, fmt::Debug, hash::Hash, time::Duration};

use parking_lot::RwLock;
use tokio::sync::Semaphore;

pub use cx::Cx;
pub use inputs::{Edit, Input, Revision};
pub use make::{Artifact, Made, Make, Source, artifact_hash};
pub use node::{NodeInfo, Panicked};
pub use paxsite_engine_macros::query;

use inputs::Snapshot;
use make::Makes;
use node::{Nodes, Outcome};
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

/// The graph and its inputs. Clones share both.
#[derive(Clone)]
pub struct Engine {
    shared: Arc<Shared>,
}

type Hook = Box<dyn Fn(Event) + Send + Sync>;

struct Shared {
    /// The newest revision. Replaced by each edit and never changed in place.
    current: RwLock<Arc<Snapshot>>,
    nodes: Nodes,
    waits: Waits,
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
                waits: Waits::default(),
                io: Box::new(io),
                hook: None,
                blocking: Arc::new(Semaphore::new(limits.blocking.max(1))),
                makes: Makes::new(root, cache, limits.makes.max(1)),
            }),
        }
    }

    /// Calls `hook` with each [`Event`], for tests and logs.
    ///
    /// # Panics
    ///
    /// If the engine has been cloned.
    pub fn with_hook(mut self, hook: impl Fn(Event) + Send + Sync + 'static) -> Self {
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

    pub fn revision(&self) -> Revision {
        self.shared.current.read().revision
    }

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

    /// Deletes made files that nothing has asked for in `max_age`, in this process or another.
    pub fn prune(&self, max_age: std::time::Duration) -> anyhow::Result<()> {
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
