mod making;
mod random;
mod reading;
mod telling;

use std::{
    any::Any,
    collections::HashMap,
    fmt::Debug,
    path::Path,
    sync::{
        Arc,
        atomic::AtomicBool,
        atomic::{AtomicUsize, Ordering},
        mpsc,
    },
    time::Duration,
};

use parking_lot::Mutex;

use crate::{Cx, Engine, Event, Limits, LocalDisk, Query, Revision};

/// The context of each engine here. The numbers stand for files, by their names.
struct World {
    numbers: Mutex<HashMap<String, u64>>,
    /// What else a test needs.
    more: Box<dyn Any + Send + Sync>,
}

fn number(cx: &Cx, name: &str) -> Option<u64> {
    cx.depends_on(Path::new(name));
    cx.context::<World>().numbers.lock().get(name).copied()
}

fn more<T: 'static>(cx: &Cx) -> &T {
    cx.context::<World>().more.downcast_ref().unwrap()
}

/// An engine without files, and with numbers that [`set`] sets.
fn engine(more: impl Send + Sync + 'static, limits: Limits) -> Engine {
    let world = World {
        numbers: Mutex::default(),
        more: Box::new(more),
    };
    let nowhere = LocalDisk {
        root: "nowhere".into(),
    };
    Engine::new(Arc::new(nowhere), "nowhere".into(), limits).with_context(world)
}

impl Engine {
    /// Begins a new revision, in which nothing that anyone needs has changed.
    fn next_revision(&self) -> Revision {
        let path = Path::new("(only to begin a revision)");
        self.shared.read_paths.lock().insert(path);
        self.changed([path.into()])
    }

    /// Sets numbers, or removes them, all in one revision.
    fn set(&self, numbers: impl IntoIterator<Item = (impl ToString, Option<u64>)>) -> Revision {
        let numbers = numbers.into_iter();
        let numbers: Vec<_> = numbers.map(|(name, n)| (name.to_string(), n)).collect();
        let names: Vec<_> = numbers.iter().map(|(name, _)| name.into()).collect();
        self.change(names, || {
            let world: &World = self.shared.contexts[0].downcast_ref().unwrap();
            let mut all = world.numbers.lock();
            for (name, number) in numbers {
                match number {
                    Some(number) => all.insert(name, number),
                    None => all.remove(&name),
                };
            }
        })
    }
}

/// Declares a query with a tuple of fields, giving `run` the query and its `Cx`.
macro_rules! query {
    ($name:ident($($field:ty),*) -> $output:ty, |$this:pat_param, $cx:ident| $body:expr) => {
        #[derive(Clone, PartialEq, Eq, Hash, Debug)]
        struct $name($($field),*);

        impl $crate::Query for $name {
            type Output = $output;

            async fn run(self, cx: &$crate::Cx) -> $output {
                let ($this, $cx) = (self, cx);
                $body
            }
        }
    };
}

struct Logged {
    engine: Engine,
    log: Arc<Mutex<Vec<String>>>,
}

impl std::ops::Deref for Logged {
    type Target = Engine;
    fn deref(&self) -> &Engine {
        &self.engine
    }
}

impl Logged {
    fn new(more: impl Send + Sync + 'static) -> Self {
        Self::with_limits(more, Limits::all_cores())
    }

    fn with_limits(more: impl Send + Sync + 'static, limits: Limits) -> Self {
        let log = Arc::new(Mutex::new(Vec::new()));
        let hook = {
            let log = Arc::clone(&log);
            move |event: Event| {
                if let Event::Starts { query } = event {
                    log.lock().push(format!("{query:?}"));
                }
            }
        };
        let engine = engine(more, limits).with_hook(hook);
        Self { engine, log }
    }

    /// The queries that have run since this was last called, sorted.
    fn ran(&self) -> Vec<String> {
        let mut ran = std::mem::take(&mut *self.log.lock());
        ran.sort();
        ran
    }

    async fn value<Q: Query<Output: Clone + Debug>>(&self, query: Q) -> Q::Output {
        self.ask(query).await.unwrap()
    }

    /// Asks in a task of its own, so that the test can go on while the query runs.
    fn ask<Q: Query<Output: Clone + Debug>>(&self, query: Q) -> tokio::task::JoinHandle<Q::Output> {
        let engine = self.engine.clone();
        tokio::spawn(async move { (*engine.get(query).await.unwrap()).clone() })
    }
}

/// Holds a thread, not just a task, until it is let go: cancelling can't end this early.
#[derive(Debug)]
struct Hold {
    reached: Mutex<mpsc::Sender<()>>,
    release: Mutex<mpsc::Receiver<()>>,
}

struct Holder {
    reached: Mutex<mpsc::Receiver<()>>,
    release: mpsc::Sender<()>,
}

fn hold() -> (Hold, Holder) {
    let (reached, was_reached) = mpsc::channel();
    let (release, was_released) = mpsc::channel();
    (
        Hold {
            reached: Mutex::new(reached),
            release: Mutex::new(was_released),
        },
        Holder {
            reached: Mutex::new(was_reached),
            release,
        },
    )
}

const PATIENCE: Duration = Duration::from_secs(20);

impl Hold {
    fn wait(&self) {
        self.reached.lock().send(()).unwrap();
        self.release.lock().recv_timeout(PATIENCE).unwrap();
    }
}

/// Holds only the first to arrive.
struct HoldOnce {
    hold: Hold,
    held: AtomicBool,
}

impl HoldOnce {
    fn new(hold: Hold) -> Self {
        Self {
            hold,
            held: AtomicBool::new(false),
        }
    }

    fn wait(&self) {
        if !self.held.swap(true, Ordering::SeqCst) {
            self.hold.wait();
        }
    }
}

impl Holder {
    /// Waits, off the async threads, until something is held.
    async fn reached(&self) {
        tokio::task::block_in_place(|| self.reached.lock().recv_timeout(PATIENCE).unwrap());
    }

    fn release(&self) {
        self.release.send(()).unwrap();
    }
}

/// What nobody has read can change without a new revision.
#[tokio::test(flavor = "multi_thread")]
async fn only_what_was_read_makes_a_new_revision() {
    let engine = Logged::new(());
    let first = engine.set([("a", Some(1))]);
    assert_eq!(engine.value(Read("a")).await, 1);
    assert_eq!(engine.set([("b", Some(1))]), first);
    assert!(engine.set([("a", Some(2))]) > first);
    assert_eq!(engine.value(Read("a")).await, 2);
    // Reading something that isn't there counts.
    assert_eq!(engine.value(Read("c")).await, 0);
    engine.set([("c", Some(3))]);
    assert_eq!(engine.value(Read("c")).await, 3);
}

#[tokio::test(flavor = "multi_thread")]
async fn simultaneous_changes_are_all_noticed() {
    query!(Sum() -> u64, |Sum(), cx| {
        cx.all(["a", "b", "c", "d"].map(Read)).await.iter().map(|n| **n).sum()
    });
    let engine = Logged::new(());
    engine.value(Sum()).await;
    std::thread::scope(|scope| {
        for name in ["a", "b", "c", "d"] {
            let engine = &engine;
            scope.spawn(move || {
                for n in 1..=200 {
                    engine.set([(name, Some(n))]);
                }
            });
        }
    });
    assert_eq!(engine.value(Sum()).await, 800);
}

query!(Read(&'static str) -> u64, |Read(name), cx| {
    number(cx, name).unwrap_or(0)
});

/// Every worker holds one of these until all of them have one. Running them one at a time
/// would never end, but for the time limit.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn queries_requested_together_run_together() {
    query!(Meet(usize) -> bool, |_, cx| {
        let arrived = more::<AtomicUsize>(cx);
        arrived.fetch_add(1, Ordering::SeqCst);
        let start = std::time::Instant::now();
        while arrived.load(Ordering::SeqCst) < 4 && start.elapsed() < PATIENCE {
            std::thread::yield_now();
        }
        arrived.load(Ordering::SeqCst) == 4
    });
    query!(Together() -> bool, |_, cx| {
        cx.all((0..4).map(Meet)).await.iter().all(|met| **met)
    });
    assert!(Logged::new(AtomicUsize::new(0)).value(Together()).await);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn simultaneous_requests_share_one_run() {
    query!(Slow() -> u64, |Slow(), _cx| {
        tokio::time::sleep(Duration::from_millis(20)).await;
        1
    });
    let engine = Logged::new(());
    let requests: Vec<_> = (0..20).map(|_| engine.ask(Slow())).collect();
    for request in requests {
        assert_eq!(request.await.unwrap(), 1);
    }
    assert_eq!(engine.ran(), ["Slow"]);
}

query!(Parity(&'static str) -> u64, |Parity(name), cx| {
    *cx.get(Read(name)).await % 2
});
query!(Describe(&'static str) -> String, |Describe(name), cx| {
    match *cx.get(Parity(name)).await {
        0 => "even".to_string(),
        _ => "odd".to_string(),
    }
});

#[tokio::test(flavor = "multi_thread")]
async fn equal_result_stops_the_spread() {
    let engine = Logged::new(());
    engine.set([("a", Some(1))]);
    assert_eq!(engine.value(Describe("a")).await, "odd");
    assert_eq!(
        engine.ran(),
        ["Describe(\"a\")", "Parity(\"a\")", "Read(\"a\")"]
    );

    // Nothing it read changed.
    engine.next_revision();
    assert_eq!(engine.value(Describe("a")).await, "odd");
    assert_eq!(engine.ran(), [""; 0]);

    // The number changed, but not its parity.
    engine.set([("a", Some(3))]);
    assert_eq!(engine.value(Describe("a")).await, "odd");
    assert_eq!(engine.ran(), ["Parity(\"a\")", "Read(\"a\")"]);

    engine.set([("a", Some(4))]);
    assert_eq!(engine.value(Describe("a")).await, "even");
    assert_eq!(engine.ran().len(), 3);
}

/// Many queries read one that reads much, and is out of date. Only the first may look at all that
/// it read. This counts how often anything is looked up.
#[tokio::test(flavor = "multi_thread", worker_threads = 1)]
async fn stale_query_is_looked_into_once() {
    query!(Common() -> u64, |_, cx| {
        (0..200).filter_map(|n| number(cx, &n.to_string())).map(|n| n % 2).sum()
    });
    query!(Reader(u64) -> u64, |Reader(n), cx| *cx.get(Common()).await + n);
    query!(Readers() -> u64, |_, cx| {
        cx.all((0..200).map(Reader)).await.iter().map(|n| **n).sum()
    });
    let engine = Logged::new(());
    engine.set([("199", Some(0))]);
    engine.value(Readers()).await;
    engine.set([("199", Some(1))]);
    engine.value(Readers()).await;
    let lookups = &engine.shared.current.read().lookups;
    let lookups = lookups.load(Ordering::Relaxed);
    // Once to find it out of date, and once before running it.
    assert!((200..=2 * 200).contains(&lookups), "{lookups}");
}

query!(Either() -> u64, |Either(), cx| {
    match *cx.get(Read("which")).await {
        0 => *cx.get(Read("a")).await,
        _ => *cx.get(Read("b")).await,
    }
});

#[tokio::test(flavor = "multi_thread")]
async fn changed_reads_are_followed() {
    let engine = Logged::new(());
    engine.set([("a", Some(10)), ("b", Some(20))]);
    assert_eq!(engine.value(Either()).await, 10);
    engine.set([("which", Some(1))]);
    assert_eq!(engine.value(Either()).await, 20);
    engine.ran();

    // It reads `b` now, and no longer reads `a`.
    engine.set([("a", Some(11))]);
    assert_eq!(engine.value(Either()).await, 20);
    assert_eq!(engine.ran(), [""; 0]);
    engine.set([("b", Some(21))]);
    assert_eq!(engine.value(Either()).await, 21);
}

/// An edit changes both which number is wanted and the number that no longer is. Checking
/// in order finds the first, and never runs the second.
#[tokio::test(flavor = "multi_thread")]
async fn dropped_reads_are_not_requested() {
    let engine = Logged::new(());
    engine.set([("a", Some(10))]);
    assert_eq!(engine.value(Either()).await, 10);
    engine.ran();
    engine.set([("which", Some(1)), ("a", Some(11))]);
    assert_eq!(engine.value(Either()).await, 0);
    assert_eq!(engine.ran(), ["Either", "Read(\"b\")", "Read(\"which\")"]);
}

/// A run for an old revision ends after a newer one is answered. Kept, its result would
/// replace the newer one, and an edit back to it would then look like no change.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn late_result_does_not_replace_a_newer_one() {
    query!(HeldOnce() -> u64, |HeldOnce(), cx| {
        let n = number(cx, "a").unwrap();
        more::<HoldOnce>(cx).wait();
        n
    });
    query!(ReadsHeld() -> u64, |ReadsHeld(), cx| *cx.get(HeldOnce()).await + 100);
    let (hold, holder) = hold();
    let engine = Logged::new(HoldOnce::new(hold));
    engine.set([("a", Some(1))]);
    let asked = engine.ask(HeldOnce());
    holder.reached().await;
    engine.set([("a", Some(2))]);
    assert_eq!(engine.value(ReadsHeld()).await, 102);
    // Otherwise it would ask again, which would repair the damage.
    asked.abort();
    holder.release();
    tokio::time::sleep(Duration::from_millis(50)).await;
    engine.set([("a", Some(1))]);
    assert_eq!(engine.value(ReadsHeld()).await, 101);
}

/// A change and its undo, with the task for the change held until the undo is answered.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn neither_an_edit_nor_get_waits_for_a_superseded_query() {
    query!(HeldAtOne() -> u64, |HeldAtOne(), cx| {
        let n = number(cx, "a").unwrap();
        if n == 1 {
            more::<Hold>(cx).wait();
        }
        n
    });
    let (hold, holder) = hold();
    let engine = Logged::new(hold);
    engine.set([("a", Some(0))]);
    assert_eq!(engine.value(HeldAtOne()).await, 0);

    engine.set([("a", Some(1))]);
    let asked = engine.ask(HeldAtOne());
    holder.reached().await;
    engine.set([("a", Some(0))]);
    // The superseded task still holds its thread.
    let answer = tokio::time::timeout(PATIENCE / 2, asked).await;
    assert_eq!(answer.expect("it waited").unwrap(), 0);
    holder.release();
}

/// With one thread, everything a query asks for at once waits in a queue. An edit made
/// meanwhile must empty that queue rather than work through it.
#[tokio::test(flavor = "multi_thread", worker_threads = 1)]
async fn queued_superseded_queries_never_run() {
    query!(Queued(u64) -> u64, |Queued(n), cx| {
        more::<HoldOnce>(cx).wait();
        n
    });
    query!(Queue() -> u64, |Queue(), cx| {
        cx.all((0..200).map(Queued)).await.iter().map(|n| **n).sum()
    });
    let (hold, holder) = hold();
    let engine = Logged::new(HoldOnce::new(hold));
    let asked = engine.ask(Queue());
    holder.reached().await;
    engine.next_revision();
    holder.release();
    assert_eq!(asked.await.unwrap(), 199 * 200 / 2);
    // Two of `Queue`, all 200 for the new revision, and only the held one for the old.
    assert_eq!(engine.ran().len(), 2 + 200 + 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn blocking_limit_counts_cancelled_work() {
    query!(Blocks() -> u64, |Blocks(), cx| {
        let n = number(cx, "a").unwrap();
        if n == 1 {
            let hold = Arc::clone(more::<Arc<Hold>>(cx));
            cx.blocking(move || hold.wait()).await;
        }
        n
    });
    let (hold, holder) = hold();
    let mut limits = Limits::all_cores();
    limits.blocking = 1;
    let engine = Logged::with_limits(Arc::new(hold), limits);
    engine.set([("a", Some(1))]);
    let asked = engine.ask(Blocks());
    holder.reached().await;
    engine.set([("a", Some(2))]);
    // The query has stopped waiting for its work, which is still running.
    assert_eq!(asked.await.unwrap(), 2);

    let started = Arc::new(AtomicBool::new(false));
    let next = {
        let (engine, started) = (engine.engine.clone(), Arc::clone(&started));
        tokio::spawn(async move {
            engine
                .blocking(move || started.store(true, Ordering::SeqCst))
                .await
        })
    };
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert!(!started.load(Ordering::SeqCst), "two ran at once");
    holder.release();
    next.await.unwrap();
    assert!(started.load(Ordering::SeqCst));
}

query!(Checked(&'static str) -> u64, |Checked(name), cx| {
    let n = number(cx, name).unwrap_or(0);
    assert!(n != 13, "unlucky");
    n
});
query!(
    ReadsChecked(&'static str) -> u64,
    |ReadsChecked(name), cx| *cx.get(Checked(name)).await + 1
);

#[tokio::test(flavor = "multi_thread")]
async fn panic_reaches_the_caller() {
    let engine = Logged::new(());
    engine.set([("a", Some(13))]);
    // The query that panicked is named, not the one that was asked for.
    let panicked = engine.get(ReadsChecked("a")).await.unwrap_err();
    assert_eq!(panicked.query, "Checked(\"a\")");
    assert_eq!(panicked.message, "unlucky");
    // The rest of the engine is unaffected.
    assert_eq!(engine.value(ReadsChecked("b")).await, 1);
}

/// Nothing that the reader read has changed since it saw the panic, yet it has to run again.
#[tokio::test(flavor = "multi_thread")]
async fn a_panic_that_went_away_by_itself_is_forgotten() {
    query!(FailsOnce() -> u64, |FailsOnce(), cx| {
        assert!(more::<AtomicBool>(cx).swap(true, Ordering::SeqCst), "the first time");
        1
    });
    query!(SeesFailure() -> bool, |SeesFailure(), cx| {
        cx.try_all([FailsOnce()]).await[0].is_err()
    });
    let engine = Logged::new(AtomicBool::new(false));
    assert!(engine.value(SeesFailure()).await);
    assert_eq!(engine.value(FailsOnce()).await, 1);
    engine.next_revision();
    assert!(!engine.value(SeesFailure()).await);
}

/// Two that read each other, and one that reads itself. Whoever asked gets an error that names
/// every query in the cycle, and nobody waits for ever.
#[tokio::test(flavor = "multi_thread")]
async fn a_cycle_is_an_error() {
    query!(Chicken() -> u64, |Chicken(), cx| *cx.get(Egg()).await);
    query!(Egg() -> u64, |Egg(), cx| {
        match number(cx, "a").is_some() {
            true => 1,
            false => *cx.get(Chicken()).await,
        }
    });
    query!(Itself() -> u64, |Itself(), cx| *cx.get(Itself()).await);
    let engine = Logged::new(());
    let ask = async |cycle: [&str; 2]| {
        let asked = tokio::time::timeout(PATIENCE, engine.get(Chicken())).await;
        let error = asked.expect("it waited for ever").unwrap_err().to_string();
        assert!(cycle.iter().any(|cycle| error.contains(cycle)), "{error}");
    };
    ask(["Chicken -> Egg -> Chicken", "Egg -> Chicken -> Egg"]).await;
    let asked = tokio::time::timeout(PATIENCE, engine.get(Itself())).await;
    let error = asked.expect("it waited for ever").unwrap_err();
    assert_eq!(error.message, "it waits for itself: Itself -> Itself");

    // An edit can open the cycle, and close it again.
    engine.set([("a", Some(1))]);
    assert_eq!(engine.value(Chicken()).await, 1);
    engine.set([("a", None)]);
    ask(["Chicken -> Egg -> Chicken", "Egg -> Chicken -> Egg"]).await;
}

/// The query itself is fine, but comparing its output with the last one panics.
#[tokio::test(flavor = "multi_thread")]
async fn panic_outside_the_query_reaches_the_caller() {
    #[derive(Debug, Clone)]
    struct Incomparable;
    impl PartialEq for Incomparable {
        fn eq(&self, _: &Self) -> bool {
            panic!("not comparable")
        }
    }
    query!(Compared() -> Incomparable, |_, cx| {
        number(cx, "a");
        Incomparable
    });
    let engine = Logged::new(());
    engine.value(Compared()).await;
    engine.set([("a", Some(1))]);
    let asked = tokio::time::timeout(PATIENCE, engine.get(Compared())).await;
    assert_eq!(asked.unwrap().unwrap_err().message, "not comparable");
}

#[test]
fn get_ends_when_its_runtime_does() {
    query!(Forever() -> u64, |_, _cx| std::future::pending().await);
    let engine = Logged::new(());
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let handle = runtime.handle().clone();
    let (ended, has_ended) = mpsc::channel();
    let asking = engine.engine.clone();
    std::thread::spawn(move || {
        let answer = handle.block_on(asking.get(Forever()));
        ended.send(answer.unwrap_err().message).unwrap();
    });
    while engine.ran().is_empty() {
        std::thread::yield_now();
    }
    runtime.shutdown_background();
    let message = has_ended.recv_timeout(PATIENCE).unwrap();
    assert_eq!(message, "the runtime shut down");
}

#[tokio::test(flavor = "multi_thread")]
async fn collect_forgets_what_was_not_asked_for() {
    let engine = Logged::new(());
    assert_eq!(engine.value(Describe("a")).await, "even");
    assert_eq!(engine.value(Describe("b")).await, "even");
    engine.next_revision();
    let (revision, _) = engine.get_with_revision(Describe("a")).await;
    engine.collect(revision);
    engine.ran();
    assert_eq!(engine.value(Describe("a")).await, "even");
    assert_eq!(engine.ran(), [""; 0]);
    assert_eq!(engine.value(Describe("b")).await, "even");
    assert_eq!(engine.ran().len(), 3);
}

/// An edit lands between asking for everything and collecting. Nothing has been verified in
/// the newest revision yet, and all of it is still wanted.
#[tokio::test(flavor = "multi_thread")]
async fn collect_after_an_edit_keeps_the_graph() {
    let engine = Logged::new(());
    let (revision, _) = engine.get_with_revision(Describe("a")).await;
    engine.next_revision();
    engine.collect(revision);
    engine.ran();
    assert_eq!(engine.value(Describe("a")).await, "even");
    assert_eq!(engine.ran(), [""; 0]);
}

/// The parity of a number.
#[crate::query]
async fn number_parity(cx: &crate::Cx, name: &'static str) -> bool {
    number(cx, name).is_some_and(|n| n % 2 == 1)
}

/// How many of the numbers are odd, counted
/// anew each time. Not how many there are.
#[crate::query]
async fn odd_numbers(cx: &crate::Cx) -> usize {
    let parities = cx.all([number_parity("a"), number_parity("b")]).await;
    parities.iter().filter(|is_odd| ***is_odd).count()
}

/// The macro describes a query, and the engine says which nodes there are and what ran.
#[tokio::test(flavor = "multi_thread")]
async fn nodes_and_events_can_be_shown() {
    let log = Arc::new(Mutex::new(Vec::new()));
    let hook = {
        let log = Arc::clone(&log);
        move |event: Event| {
            if let Event::Ran {
                node,
                query,
                has_changed,
                ..
            } = event
            {
                log.lock().push((node, query.about().name, has_changed));
            }
        }
    };
    let engine = engine((), Limits::all_cores()).with_hook(hook);
    engine.set([("a", Some(1))]);
    assert_eq!(*engine.get(odd_numbers()).await.unwrap(), 1);

    let mut nodes = engine.nodes();
    nodes.sort_by_key(|node| (node.about.name, node.arguments.clone()));
    let names: Vec<_> = (nodes.iter())
        .map(|node| (node.about.name, node.arguments.join(" ")))
        .collect();
    assert_eq!(
        names,
        [
            ("number parity", "\"a\"".to_string()),
            ("number parity", "\"b\"".to_string()),
            ("odd numbers", String::new()),
        ]
    );
    let [a, b, odd] = [&nodes[0], &nodes[1], &nodes[2]];
    let mut reads = vec![a.id, b.id];
    reads.sort_unstable();
    assert_eq!(odd.reads, reads);
    assert!(a.reads.is_empty());
    let about = odd.about;
    assert_eq!(about.module, "paxsite_engine::tests");
    assert_eq!(
        about.description,
        "How many of the numbers are odd, counted anew each time"
    );

    log.lock().clear();
    engine.set([("a", Some(3))]);
    engine.get(odd_numbers()).await.unwrap();
    assert_eq!(*log.lock(), [(a.id, "number parity", false)]);
    engine.set([("b", Some(3))]);
    engine.get(odd_numbers()).await.unwrap();
    let ran = log.lock().split_off(1);
    assert_eq!(
        ran,
        [(b.id, "number parity", true), (odd.id, "odd numbers", true)]
    );
}
