//! Each query's latest result: sharing it, checking it and computing it.
//!
//! Two rules keep revisions apart. A query only reads values that are current in its own
//! revision. And a result is only kept if its revision is still the newest: a later one may
//! have discarded what it was built on, and keeping it would let a later check trust it.

use std::{
    any::{Any, TypeId},
    collections::HashSet,
    panic::{AssertUnwindSafe, resume_unwind},
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::Instant,
};

use dashmap::DashMap;
use futures_util::FutureExt as _;
use parking_lot::Mutex;
use tokio::{sync::watch, time::timeout};

use crate::{
    About, Cx, Event, Query, Revision, Shared,
    snapshot::Snapshot,
    waits::{LONG, Waiter, Waits},
};

/// Names the query that panicked, which can be one that the requested query reads. Requests also
/// end in this when the runtime shuts down.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Panicked {
    /// The query, as `Debug` shows it.
    pub(crate) query: String,
    pub(crate) message: String,
}

impl std::fmt::Display for Panicked {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} panicked: {}", self.query, self.message)
    }
}

impl std::error::Error for Panicked {}

/// A node as others can see it: a query with its arguments, and what it read when it last ran.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NodeInfo {
    /// Stays the same for as long as the engine keeps the node.
    pub id: u64,
    pub about: About,
    /// See [`Query::arguments`].
    pub arguments: Vec<String>,
    /// The ids of the nodes that it read.
    pub reads: Vec<u64>,
}

/// Every node, by type of query and then by query.
#[derive(Default)]
pub(crate) struct Nodes(DashMap<TypeId, Arc<dyn AnyNodes>>);

type NodesOf<Q> = DashMap<Q, Arc<Node<Q>>>;

impl Nodes {
    pub fn get<Q: Query>(&self, query: &Q) -> Arc<Node<Q>> {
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

    pub fn collect(&self, revision: Revision) {
        for nodes in self.all() {
            nodes.collect(revision);
        }
    }

    pub fn list(&self) -> Vec<NodeInfo> {
        let nodes = self.all().into_iter().flat_map(|nodes| nodes.list());
        nodes.filter_map(|node| node.info()).collect()
    }

    fn all(&self) -> Vec<Arc<dyn AnyNodes>> {
        self.0.iter().map(|nodes| Arc::clone(&nodes)).collect()
    }
}

trait AnyNodes: Send + Sync {
    fn as_any(&self) -> &dyn Any;
    fn collect(&self, revision: Revision);
    fn list(&self) -> Vec<Arc<dyn AnyNode>>;
}

impl<Q: Query> AnyNodes for NodesOf<Q> {
    fn as_any(&self) -> &dyn Any {
        self
    }

    fn collect(&self, revision: Revision) {
        // Dropped at the end, since freeing large results would keep the map locked.
        let mut forgotten = Vec::new();
        self.retain(|_, node| {
            let state = node.state.lock();
            let keep = !state.running.is_empty()
                || (state.memo.as_ref()).is_some_and(|memo| memo.verified_at >= revision);
            if !keep {
                forgotten.push(Arc::clone(node));
            }
            keep
        });
    }

    fn list(&self) -> Vec<Arc<dyn AnyNode>> {
        let nodes = self.iter();
        nodes
            .map(|node| Arc::clone(node.value()) as Arc<dyn AnyNode>)
            .collect()
    }
}

pub(crate) struct Node<Q: Query> {
    id: u64,
    query: Q,
    /// Never held across an `await`, nor while taking another node's.
    state: Mutex<State<Q::Output>>,
}

struct State<O> {
    memo: Option<Memo<O>>,
    /// The last revision in which the memo was found not to be current. Many queries can read
    /// one that is out of date, and only the first has to look at what it read.
    stale_in: Option<Revision>,
    /// The tasks computing this, at most one for each revision.
    running: Vec<Running<O>>,
}

/// A result. It was current in `verified_at`, and is until something it read changes.
struct Memo<O> {
    value: Arc<O>,
    verified_at: Revision,
    /// The revision in which the value last became a different one.
    changed_at: Revision,
    reads: Arc<Reads>,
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
        changed_at: Revision,
    },
    Panicked(Panicked),
    /// There is a newer revision, so this one gets no answer.
    Superseded,
}

impl<O> Clone for Outcome<O> {
    fn clone(&self) -> Self {
        match self {
            Outcome::Ready { value, changed_at } => Outcome::Ready {
                value: Arc::clone(value),
                changed_at: *changed_at,
            },
            Outcome::Panicked(panicked) => Outcome::Panicked(panicked.clone()),
            Outcome::Superseded => Outcome::Superseded,
        }
    }
}

/// A query that has been asked for: answered already, or being computed.
pub(crate) enum Begun<O> {
    Now(Outcome<O>),
    Later {
        node: Arc<dyn AnyNode>,
        outcome: Receiver<O>,
    },
}

impl<O> Begun<O> {
    pub async fn outcome(self) -> Outcome<O> {
        match self {
            Begun::Now(outcome) => outcome,
            Begun::Later { mut outcome, .. } => received(&mut outcome).await,
        }
    }

    /// Like [`Self::outcome`], for a query that needs it. Panics if the two wait for each other.
    pub async fn outcome_for(self, waiter: &Waiter, waits: &Waits) -> Outcome<O> {
        let (node, mut outcome) = match self {
            Begun::Now(outcome) => return outcome,
            Begun::Later { node, outcome } => (node, outcome),
        };
        if let Ok(outcome) = timeout(LONG, received(&mut outcome)).await {
            return outcome;
        }
        let _entered = waits.enter(waiter, node);
        received(&mut outcome).await
    }
}

async fn received<O>(outcome: &mut Receiver<O>) -> Outcome<O> {
    match outcome.wait_for(Option::is_some).await {
        Ok(outcome) => outcome.clone().expect("it was waited for"),
        Err(_) => Outcome::Superseded,
    }
}

/// What a run has read, in order.
#[derive(Default)]
pub(crate) struct Reads {
    pub list: Vec<Read>,
    /// Whether an error took the place of something that was asked for. It may go away with no
    /// edit to anything here, so such a result is only good for its own revision.
    pub is_tentative: bool,
    /// What the query has said with [`Cx::report`].
    pub reports: Vec<Arc<dyn Any + Send + Sync>>,
}

/// Everything of one type that a node and those below it have reported.
pub(crate) fn reports<T: Send + Sync + 'static>(node: Arc<dyn AnyNode>) -> Vec<Arc<T>> {
    let mut seen = HashSet::from([node.id()]);
    let mut nodes = vec![node];
    let mut found = Vec::new();
    while let Some(node) = nodes.pop() {
        let Some(reads) = node.reads() else {
            continue;
        };
        for report in &reads.reports {
            found.extend(Arc::clone(report).downcast::<T>().ok());
        }
        for read in &reads.list {
            if let Read::Queries(below) = read {
                let new = below.iter().filter(|node| seen.insert(node.id()));
                nodes.extend(new.map(Arc::clone));
            }
        }
    }
    found
}

pub(crate) enum Read {
    Path(PathBuf),
    /// Queries that were asked for together, and so can be checked together.
    Queries(Vec<Arc<dyn AnyNode>>),
}

impl Read {
    pub fn queries<Q: Query>(nodes: &[Arc<Node<Q>>]) -> Self {
        Read::Queries(
            nodes
                .iter()
                .map(|node| Arc::clone(node) as Arc<dyn AnyNode>)
                .collect(),
        )
    }
}

pub(crate) trait AnyNode: Send + Sync {
    /// The query, as `Debug` shows it.
    fn name(&self) -> String;
    fn id(&self) -> u64;
    /// What it read when it last ran. `None` if it has no result.
    fn reads(&self) -> Option<Arc<Reads>>;
    /// `None` if it has no result.
    fn info(&self) -> Option<NodeInfo>;

    fn check(&self, snapshot: &Snapshot) -> Check;

    /// Starts this node, waits for it, and says when its value last changed. A panic counts as a
    /// change.
    fn begin_check(
        self: Arc<Self>,
        shared: &Arc<Shared>,
        snapshot: &Arc<Snapshot>,
        waiter: Waiter,
    ) -> futures_util::future::BoxFuture<'static, Check>;
}

impl<Q: Query> AnyNode for Node<Q> {
    fn name(&self) -> String {
        query_name(&self.query)
    }

    fn id(&self) -> u64 {
        self.id
    }

    fn reads(&self) -> Option<Arc<Reads>> {
        Some(Arc::clone(&self.state.lock().memo.as_ref()?.reads))
    }

    fn info(&self) -> Option<NodeInfo> {
        let read = self.reads()?;
        let nodes = read.list.iter().flat_map(|read| match read {
            Read::Queries(nodes) => &nodes[..],
            Read::Path(_) => &[],
        });
        let mut reads: Vec<_> = nodes.map(|node| node.id()).collect();
        reads.sort_unstable();
        reads.dedup();
        Some(NodeInfo {
            id: self.id,
            about: Q::ABOUT,
            arguments: self.query.arguments(),
            reads,
        })
    }

    fn check(&self, snapshot: &Snapshot) -> Check {
        Node::check(self, snapshot)
    }

    fn begin_check(
        self: Arc<Self>,
        shared: &Arc<Shared>,
        snapshot: &Arc<Snapshot>,
        waiter: Waiter,
    ) -> futures_util::future::BoxFuture<'static, Check> {
        let begun = self.begin(shared, snapshot);
        let shared = Arc::clone(shared);
        Box::pin(async move {
            match begun.outcome_for(&waiter, &shared.waits).await {
                Outcome::Ready { changed_at, .. } => Check::Current { changed_at },
                Outcome::Panicked(_) => Check::Stale,
                Outcome::Superseded => Check::Superseded,
            }
        })
    }
}

/// Whether a node's value is current in some revision.
pub(crate) enum Check {
    Current {
        changed_at: Revision,
    },
    /// It has no value, or something it read changed or might have.
    Stale,
    /// The node has moved on to a newer revision.
    Superseded,
}

impl<Q: Query> Node<Q> {
    fn new(query: Q) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        Self {
            id: NEXT.fetch_add(1, Ordering::Relaxed),
            query,
            state: Mutex::new(State {
                memo: None,
                stale_in: None,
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
        // This marks a current value as verified in this revision, which `settled` looks for.
        self.check(snapshot);

        let (task, receiver) = {
            let mut state = self.state.lock();
            if let Some(outcome) = state.settled(revision) {
                return Begun::Now(outcome);
            }
            if let Some(running) = state.running.iter().find(|r| r.revision == revision) {
                return self.later(running.outcome.clone());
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
        self.later(receiver)
    }

    fn later(self: &Arc<Self>, outcome: Receiver<Q::Output>) -> Begun<Q::Output> {
        Begun::Later {
            node: Arc::clone(self) as Arc<dyn AnyNode>,
            outcome,
        }
    }

    fn waiter(self: &Arc<Self>, snapshot: &Snapshot) -> Waiter {
        Waiter {
            node: Arc::clone(self) as Arc<dyn AnyNode>,
            revision: snapshot.revision,
        }
    }

    /// Finds whether the value is current by looking at what it read, and at what that read
    /// in turn, without starting anything. Either answer is marked on the node, so it is
    /// looked into once in each revision however many read it.
    fn check(&self, snapshot: &Snapshot) -> Check {
        let check = self.look_into(snapshot);
        if matches!(check, Check::Stale) {
            // A run that ends meanwhile does no harm: its result is verified in this revision,
            // and `look_into` checks for that before it looks at `stale_in`.
            self.state.lock().stale_in = Some(snapshot.revision);
        }
        check
    }

    fn look_into(&self, snapshot: &Snapshot) -> Check {
        let revision = snapshot.revision;
        let (reads, since) = {
            let state = self.state.lock();
            let Some(memo) = &state.memo else {
                return Check::Stale;
            };
            if memo.verified_at > revision {
                return Check::Superseded;
            }
            if memo.verified_at == revision {
                return Check::Current {
                    changed_at: memo.changed_at,
                };
            }
            if state.stale_in == Some(revision) {
                return Check::Stale;
            }
            (Arc::clone(&memo.reads), memo.verified_at)
        };
        if reads.is_tentative {
            return Check::Stale;
        }
        for read in &reads.list {
            match read {
                Read::Path(path) => {
                    if snapshot.changed_at(path) > since {
                        return Check::Stale;
                    }
                }
                Read::Queries(nodes) => {
                    for node in nodes {
                        match node.check(snapshot) {
                            Check::Current { changed_at } if changed_at <= since => {}
                            Check::Current { .. } | Check::Stale => return Check::Stale,
                            Check::Superseded => return Check::Superseded,
                        }
                    }
                }
            }
        }
        self.mark_verified(revision)
    }

    /// Marks the value as current in `revision`, once nothing that it was computed from has
    /// changed. A run that replaced it meanwhile did so in this revision or a newer one, since
    /// only results for the newest are kept, so what is there now is right as well.
    fn mark_verified(&self, revision: Revision) -> Check {
        let mut state = self.state.lock();
        let memo = state.memo.as_mut().expect("a value is only ever replaced");
        if memo.verified_at > revision {
            return Check::Superseded;
        }
        memo.verified_at = revision;
        Check::Current {
            changed_at: memo.changed_at,
        }
    }

    /// Like [`Self::check`], but brings what the value read up to date first, by running it
    /// if need be. What was asked for together runs together. Otherwise this goes in order,
    /// and stops at the first change, since the query might not ask for the rest again.
    async fn check_by_running(
        self: &Arc<Self>,
        shared: &Arc<Shared>,
        snapshot: &Arc<Snapshot>,
    ) -> Check {
        let (reads, since) = {
            let state = self.state.lock();
            let Some(memo) = &state.memo else {
                return Check::Stale;
            };
            (Arc::clone(&memo.reads), memo.verified_at)
        };
        if reads.is_tentative {
            return Check::Stale;
        }
        for read in &reads.list {
            match read {
                Read::Path(path) => {
                    if snapshot.changed_at(path) > since {
                        return Check::Stale;
                    }
                }
                Read::Queries(nodes) => {
                    let begun: Vec<_> = nodes
                        .iter()
                        .map(|node| {
                            Arc::clone(node).begin_check(shared, snapshot, self.waiter(snapshot))
                        })
                        .collect();
                    for begun in begun {
                        match begun.await {
                            Check::Current { changed_at } if changed_at <= since => {}
                            Check::Current { .. } | Check::Stale => return Check::Stale,
                            Check::Superseded => return Check::Superseded,
                        }
                    }
                }
            }
        }
        self.mark_verified(snapshot.revision)
    }

    async fn compute(
        self: &Arc<Self>,
        shared: &Arc<Shared>,
        snapshot: &Arc<Snapshot>,
    ) -> Outcome<Q::Output> {
        match self.check_by_running(shared, snapshot).await {
            Check::Current { .. } => {
                let state = self.state.lock();
                return state
                    .settled(snapshot.revision)
                    .unwrap_or(Outcome::Superseded);
            }
            Check::Stale => {}
            Check::Superseded => return Outcome::Superseded,
        }

        if let Some(hook) = &shared.hook {
            hook(Event::Starts { query: &self.query });
        }
        let start = Instant::now();
        let reads = Arc::new(Mutex::new(Reads::default()));
        let cx = Cx::new(
            Arc::clone(shared),
            Arc::clone(snapshot),
            Arc::clone(&reads),
            self.waiter(snapshot),
        );
        let value = self.query.clone().run(&cx).await;
        let duration = start.elapsed();
        let reads = std::mem::take(&mut *reads.lock());
        let outcome = self.store(shared, snapshot.revision, value, reads);
        if let (Some(hook), Outcome::Ready { changed_at, .. }) = (&shared.hook, &outcome) {
            hook(Event::Ran {
                node: self.id,
                query: &self.query,
                duration,
                has_changed: *changed_at == snapshot.revision,
            });
        }
        outcome
    }

    /// What a panic in [`Self::compute`] means for whoever is waiting.
    fn unwound(&self, payload: Box<dyn Any + Send>) -> Outcome<Q::Output> {
        if payload.is::<Stop>() {
            return Outcome::Superseded;
        }
        Outcome::Panicked(match payload.downcast::<Panicked>() {
            // From a query that this one read.
            Ok(panicked) => *panicked,
            Err(payload) => Panicked {
                query: query_name(&self.query),
                message: panic_message(&*payload),
            },
        })
    }

    /// Keeps a result, if its revision is still the newest.
    fn store(
        &self,
        shared: &Shared,
        revision: Revision,
        value: Q::Output,
        reads: Reads,
    ) -> Outcome<Q::Output> {
        let mut state = self.state.lock();
        if shared.current.read().revision != revision {
            return Outcome::Superseded;
        }
        let (value, changed_at) = match &state.memo {
            Some(memo) if *memo.value == value => (Arc::clone(&memo.value), memo.changed_at),
            _ => (Arc::new(value), revision),
        };
        let previous = state.memo.replace(Memo {
            value: Arc::clone(&value),
            verified_at: revision,
            changed_at,
            reads: Arc::new(reads),
        });
        let outcome = Outcome::Ready { value, changed_at };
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
            changed_at: memo.changed_at,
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
        // Around everything, not only the query's own code: comparing its output can panic
        // too, and a task that ended without an outcome would be asked for again forever.
        let work = AssertUnwindSafe(self.node.compute(&shared, &snapshot)).catch_unwind();
        // This looks at the token before it starts the work, so the hundreds of tasks that
        // can be waiting for a thread when an edit lands end at once.
        self.outcome = match snapshot.superseded.run_until_cancelled(work).await {
            Some(Ok(outcome)) => Some(outcome),
            Some(Err(payload)) => Some(self.node.unwound(payload)),
            None => None,
        };
    }
}

impl<Q: Query> Drop for Task<Q> {
    fn drop(&mut self) {
        self.node
            .state
            .lock()
            .running
            .retain(|running| running.revision != self.revision);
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

/// The query as `Debug` shows it, unless that is what panics.
pub(crate) fn query_name<Q: Query>(query: &Q) -> String {
    std::panic::catch_unwind(AssertUnwindSafe(|| format!("{query:?}")))
        .unwrap_or_else(|_| std::any::type_name::<Q>().to_string())
}

fn panic_message(payload: &(dyn Any + Send)) -> String {
    if let Some(message) = payload.downcast_ref::<&str>() {
        message.to_string()
    } else if let Some(message) = payload.downcast_ref::<String>() {
        message.clone()
    } else {
        "no message".to_string()
    }
}
