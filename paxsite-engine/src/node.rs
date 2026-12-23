//! Each query's latest result: sharing it, checking it and computing it.
//!
//! Two rules keep revisions apart. A query only reads values that are current in its own
//! revision. And a result is only kept if its revision is still the newest: a later one may
//! have discarded what it was built on, and keeping it would let a later check trust it.

use std::{
    any::{Any, TypeId},
    panic::{AssertUnwindSafe, resume_unwind},
    sync::Arc,
};

use dashmap::DashMap;
use futures_util::FutureExt as _;
use parking_lot::Mutex;
use tokio::sync::watch;

use crate::{Cx, Query, Revision, Shared, inputs::Snapshot};

/// Every node, by type of query and then by query.
#[derive(Default)]
pub(crate) struct Nodes(DashMap<TypeId, Arc<dyn AnyNodes>>);

type NodesOf<Q> = DashMap<Q, Arc<Node<Q>>>;

impl Nodes {
    pub fn get<Q: Query>(&self, query: &Q) -> Arc<Node<Q>> {
        // Cloned out, so that neither map stays locked.
        let nodes = Arc::clone(
            &self
                .0
                .entry(TypeId::of::<Q>())
                .or_insert_with(|| Arc::new(NodesOf::<Q>::new())),
        );
        let nodes: &NodesOf<Q> = nodes
            .as_any()
            .downcast_ref()
            .expect("nodes are kept under their query's type");
        if let Some(node) = nodes.get(query) {
            return Arc::clone(&node);
        }
        let node = nodes
            .entry(query.clone())
            .or_insert_with(|| Arc::new(Node::new(query.clone())));
        Arc::clone(&node)
    }
}

trait AnyNodes: Send + Sync {
    fn as_any(&self) -> &dyn Any;
}

impl<Q: Query> AnyNodes for NodesOf<Q> {
    fn as_any(&self) -> &dyn Any {
        self
    }
}

pub(crate) struct Node<Q: Query> {
    query: Q,
    /// Never held across an `await`, nor while taking another node's.
    state: Mutex<State<Q::Output>>,
}

struct State<O> {
    memo: Option<Memo<O>>,
    /// The tasks computing this, at most one for each revision.
    running: Vec<Running<O>>,
}

/// A result. It was current in `verified_at`, and is until something it read changes.
struct Memo<O> {
    value: Arc<O>,
    verified_at: Revision,
}

struct Running<O> {
    revision: Revision,
    outcome: Receiver<O>,
}

type Receiver<O> = watch::Receiver<Option<Outcome<O>>>;

/// How asking for a query in one revision ends.
pub(crate) enum Outcome<O> {
    Ready {
        value: Arc<O>,
    },
    /// There is a newer revision, and nothing more to learn in this one.
    Superseded,
}

impl<O> Clone for Outcome<O> {
    fn clone(&self) -> Self {
        match self {
            Outcome::Ready { value } => Outcome::Ready {
                value: Arc::clone(value),
            },
            Outcome::Superseded => Outcome::Superseded,
        }
    }
}

/// A query that has been asked for: answered already, or being computed.
pub(crate) enum Begun<O> {
    Now(Outcome<O>),
    Later(Receiver<O>),
}

impl<O> Begun<O> {
    pub async fn outcome(self) -> Outcome<O> {
        match self {
            Begun::Now(outcome) => outcome,
            Begun::Later(mut receiver) => match receiver.wait_for(Option::is_some).await {
                Ok(outcome) => outcome.clone().expect("it was waited for"),
                Err(_) => panic!("the query panicked"),
            },
        }
    }
}

impl<Q: Query> Node<Q> {
    fn new(query: Q) -> Self {
        Self {
            query,
            state: Mutex::new(State {
                memo: None,
                running: Vec::new(),
            }),
        }
    }

    /// Asks for this query's value in the snapshot's revision. If it has to be computed,
    /// that starts now, as a task that everyone asking in this revision shares.
    pub fn begin(
        self: &Arc<Self>,
        shared: &Arc<Shared>,
        snapshot: &Arc<Snapshot>,
    ) -> Begun<Q::Output> {
        let revision = snapshot.revision;
        // One lock covers looking for a value, looking for a task and registering a new
        // one, so no request falls between them.
        let (task, receiver) = {
            let mut state = self.state.lock();
            if let Some(outcome) = state.settled(revision) {
                return Begun::Now(outcome);
            }
            if let Some(running) = state.running.iter().find(|r| r.revision == revision) {
                return Begun::Later(running.outcome.clone());
            }
            let (sender, receiver) = watch::channel(None);
            state.running.push(Running {
                revision,
                outcome: receiver.clone(),
            });
            let task = Task {
                node: Arc::clone(self),
                revision,
                sender,
                outcome: None,
            };
            (task, receiver)
        };
        tokio::spawn(task.run(Arc::clone(shared), Arc::clone(snapshot)));
        Begun::Later(receiver)
    }

    async fn compute(&self, shared: &Arc<Shared>, snapshot: &Arc<Snapshot>) -> Outcome<Q::Output> {
        if let Some(hook) = &shared.hook {
            hook(&self.query);
        }
        let cx = Cx::new(Arc::clone(shared), Arc::clone(snapshot));
        let query = self.query.clone();
        match AssertUnwindSafe(async move { query.run(cx).await })
            .catch_unwind()
            .await
        {
            Ok(value) => self.store(shared, snapshot.revision, value),
            Err(payload) if payload.is::<Stop>() => Outcome::Superseded,
            Err(payload) => resume_unwind(payload),
        }
    }

    /// Keeps a result, if its revision is still the newest.
    fn store(&self, shared: &Shared, revision: Revision, value: Q::Output) -> Outcome<Q::Output> {
        let mut state = self.state.lock();
        if shared.current.read().revision != revision {
            return Outcome::Superseded;
        }
        let value = Arc::new(value);
        let previous = state.memo.replace(Memo {
            value: Arc::clone(&value),
            verified_at: revision,
        });
        let outcome = Outcome::Ready { value };
        // The old value can be large, so it is dropped outside the lock.
        drop(state);
        drop(previous);
        outcome
    }
}

impl<O> State<O> {
    /// The answer in `revision`, if there is one without computing anything.
    fn settled(&self, revision: Revision) -> Option<Outcome<O>> {
        let memo = self.memo.as_ref()?;
        if memo.verified_at > revision {
            return Some(Outcome::Superseded);
        }
        (memo.verified_at == revision).then(|| Outcome::Ready {
            value: Arc::clone(&memo.value),
        })
    }
}

/// One node being computed in one revision. However it ends, dropping this takes it off the
/// node's list and wakes everyone waiting.
struct Task<Q: Query> {
    node: Arc<Node<Q>>,
    revision: Revision,
    sender: watch::Sender<Option<Outcome<Q::Output>>>,
    outcome: Option<Outcome<Q::Output>>,
}

impl<Q: Query> Task<Q> {
    async fn run(mut self, shared: Arc<Shared>, snapshot: Arc<Snapshot>) {
        self.outcome = Some(self.node.compute(&shared, &snapshot).await);
    }
}

impl<Q: Query> Drop for Task<Q> {
    fn drop(&mut self) {
        self.node
            .state
            .lock()
            .running
            .retain(|running| running.revision != self.revision);
        // Dropping the sender passes the panic on to those waiting.
        if std::thread::panicking() {
            return;
        }
        let outcome = self.outcome.take().unwrap_or(Outcome::Superseded);
        self.sender.send_replace(Some(outcome));
    }
}

/// What a query unwinds with when its revision is superseded.
struct Stop;

/// Ends the running query, whose result would be thrown away.
pub(crate) fn stop() -> ! {
    resume_unwind(Box::new(Stop))
}
