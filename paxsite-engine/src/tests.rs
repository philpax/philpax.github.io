use std::{
    fmt::Debug,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
        mpsc,
    },
    time::Duration,
};

use parking_lot::Mutex;

use crate::{Engine, Input, Limits, Query};

/// The input the tests edit, by name.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
struct Number(&'static str);

impl Input for Number {
    type Value = u64;
}

/// Declares a query with a tuple of fields, giving `run` the query and its `Cx`.
macro_rules! query {
    ($name:ident($($field:ty),*) -> $output:ty, level $level:literal, |$this:pat_param, $cx:ident| $body:expr) => {
        #[derive(Clone, PartialEq, Eq, Hash, Debug)]
        struct $name($($field),*);

        impl $crate::Query for $name {
            type Output = $output;
            const LEVEL: u32 = $level;

            async fn run(self, cx: $crate::Cx<Self>) -> $output {
                let ($this, $cx) = (self, &cx);
                $body
            }
        }
    };
}

/// An engine that logs which queries run.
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
    fn new(io: impl Send + Sync + 'static) -> Self {
        Self::with_limits(io, Limits::all_cores())
    }

    fn with_limits(io: impl Send + Sync + 'static, limits: Limits) -> Self {
        let log = Arc::new(Mutex::new(Vec::new()));
        let hook = {
            let log = Arc::clone(&log);
            move |query: &dyn Debug| log.lock().push(format!("{query:?}"))
        };
        let engine = Engine::new(io, limits).with_hook(hook);
        Self { engine, log }
    }

    /// The queries that have run since this was last called, sorted.
    fn ran(&self) -> Vec<String> {
        let mut ran = std::mem::take(&mut *self.log.lock());
        ran.sort();
        ran
    }

    /// A query's value, when it can't panic.
    async fn value<Q: Query<Output: Clone + Debug>>(&self, query: Q) -> Q::Output {
        self.ask(query).await.unwrap()
    }

    /// Like [`Self::value`], from a task that is already running.
    fn ask<Q: Query<Output: Clone + Debug>>(&self, query: Q) -> tokio::task::JoinHandle<Q::Output> {
        let engine = self.engine.clone();
        tokio::spawn(async move { (*engine.get(query).await).clone() })
    }
}

/// Holds a thread, not just a task, until it is let go: cancelling can't end this early.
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

impl Holder {
    /// Waits, off the async threads, until something is held.
    async fn reached(&self) {
        tokio::task::block_in_place(|| self.reached.lock().recv_timeout(PATIENCE).unwrap());
    }

    fn release(&self) {
        self.release.send(()).unwrap();
    }
}

#[test]
fn setting_an_equal_value_is_not_a_new_revision() {
    let engine = Logged::new(());
    let first = engine.edit(|edit| edit.set(Number("a"), 1));
    assert_eq!(engine.edit(|edit| edit.set(Number("a"), 1)), first);
    assert_eq!(engine.edit(|edit| edit.remove(Number("b"))), first);
    assert!(engine.edit(|edit| edit.set(Number("a"), 2)) > first);
    assert_eq!(engine.input(&Number("a")).as_deref(), Some(&2));
    engine.edit(|edit| edit.remove(Number("a")));
    assert_eq!(engine.input(&Number("a")), None);
}

#[test]
fn simultaneous_edits_are_both_kept() {
    let engine = Arc::new(Logged::new(()));
    let names = ["a", "b", "c", "d"];
    std::thread::scope(|scope| {
        for name in names {
            let engine = &engine;
            scope.spawn(move || {
                for _ in 0..500 {
                    engine.edit(|edit| {
                        edit.update(Number(name), |n| Some(n.copied().unwrap_or(0) + 1));
                        edit.update(Number("all"), |n| Some(n.copied().unwrap_or(0) + 1));
                    });
                }
            });
        }
    });
    for name in names {
        assert_eq!(engine.input(&Number(name)).as_deref(), Some(&500));
    }
    assert_eq!(engine.input(&Number("all")).as_deref(), Some(&2000));
}

/// Every worker holds one of these until all of them have one. Running them one at a time
/// would never end, but for the time limit.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn queries_requested_together_run_together() {
    query!(Meet(usize) -> bool, level 0, |_, cx| {
        let arrived = cx.io::<AtomicUsize>();
        arrived.fetch_add(1, Ordering::SeqCst);
        let start = std::time::Instant::now();
        while arrived.load(Ordering::SeqCst) < 4 && start.elapsed() < PATIENCE {
            std::thread::yield_now();
        }
        arrived.load(Ordering::SeqCst) == 4
    });
    query!(Together() -> bool, level 1, |_, cx| {
        cx.all((0..4).map(Meet).collect()).await.iter().all(|met| **met)
    });
    assert!(Logged::new(AtomicUsize::new(0)).value(Together()).await);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn simultaneous_requests_share_one_run() {
    query!(Slow() -> u64, level 0, |Slow(), _cx| {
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

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn edit_does_not_wait_for_a_blocked_query() {
    query!(Held() -> u64, level 0, |Held(), cx| {
        let n = cx.input(Number("a")).map_or(0, |n| *n);
        if n == 1 {
            cx.io::<Hold>().wait();
        }
        n
    });
    let (hold, holder) = hold();
    let engine = Logged::new(hold);
    engine.edit(|edit| edit.set(Number("a"), 1));
    let asked = engine.ask(Held());
    holder.reached().await;
    // The query is holding its thread, and this returns all the same.
    engine.edit(|edit| edit.set(Number("a"), 2));
    assert_eq!(engine.value(Held()).await, 2);
    holder.release();
    assert_eq!(asked.await.unwrap(), 2);
}
