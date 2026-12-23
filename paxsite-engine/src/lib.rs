//! Runs a program as a graph of async queries over versioned inputs, and re-runs only what
//! an edit affects.
//!
//! An [`Input`] is a value the program is given.
//! A [`Query`] computes a value from inputs and other queries, through its [`Cx`].
//! [`Engine::edit`] changes inputs
//! and [`Engine::get`] asks for a query's value.

mod cx;
mod inputs;
mod node;
#[cfg(test)]
mod tests;

use std::sync::Arc;
use std::{any::Any, fmt::Debug, hash::Hash};

use parking_lot::RwLock;
use tokio::sync::Semaphore;

pub use cx::Cx;
pub use inputs::{Edit, Input, Revision};
pub use node::Panicked;

use inputs::Snapshot;
use node::{Nodes, Outcome};

/// Something the engine can compute. The value of the type is the question, such as "the
/// HTML of this page", and [`Query::run`] answers it.
///
/// `run` must depend only on what it reads through its [`Cx`], or its result can go stale
/// without the engine noticing.
pub trait Query: Clone + Eq + Hash + Debug + Send + Sync + 'static {
    /// Compared with the previous result, so that an equal one stops the change there.
    type Output: PartialEq + Send + Sync + 'static;

    /// A query can only read queries of a lower level, which rules out cycles.
    const LEVEL: u32;

    fn run(self, cx: Cx<Self>) -> impl Future<Output = Self::Output> + Send;
}

/// How much blocking work runs at once.
#[derive(Debug, Clone, Copy)]
pub struct Limits {
    /// For [`Engine::blocking`] and [`Cx::blocking`].
    pub blocking: usize,
}

impl Limits {
    /// One of each per core, for a program that has nothing else to do.
    pub fn all_cores() -> Self {
        let cores = cores();
        Self { blocking: cores }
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
type Hook = Box<dyn Fn(&dyn Debug) + Send + Sync>;

struct Shared {
    /// The newest revision. Replaced by each edit and never changed in place.
    current: RwLock<Arc<Snapshot>>,
    nodes: Nodes,
    io: Box<dyn Any + Send + Sync>,
    hook: Option<Hook>,
    blocking: Arc<Semaphore>,
}

impl Engine {
    /// `io` is what queries reach the outside world through, with [`Cx::io`].
    pub fn new(io: impl Send + Sync + 'static, limits: Limits) -> Self {
        Self {
            shared: Arc::new(Shared {
                current: RwLock::default(),
                nodes: Nodes::default(),
                io: Box::new(io),
                hook: None,
                blocking: Arc::new(Semaphore::new(limits.blocking.max(1))),
            }),
        }
    }

    /// Calls `hook` with each query that runs, just before it does. For tests and logs.
    ///
    /// # Panics
    ///
    /// If the engine has been cloned.
    pub fn with_hook(mut self, hook: impl Fn(&dyn Debug) + Send + Sync + 'static) -> Self {
        Arc::get_mut(&mut self.shared)
            .expect("the hook is set before the engine is shared")
            .hook = Some(Box::new(hook));
        self
    }

    /// Changes inputs. Returns the newest revision: a new one, or the current one if every
    /// value set was already the input's.
    ///
    /// This never waits for running work. Work for the previous revision
    /// stops at its next `await`.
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
            // The runtime is shutting down, which drops this future too.
            Err(_) => std::future::pending().await,
        },
    }
}
