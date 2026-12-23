//! Random graphs and edits, checked against an evaluator that recomputes everything.
//!
//! A cell's behaviour is a pure function of the seed, its place and what it has read so far,
//! so the engine and the naive evaluator run the same program. Values are small, so that
//! results are often equal to the ones before, and what a cell reads next depends on what it
//! has read.

use std::{
    collections::HashMap,
    hash::{BuildHasher as _, Hasher as _},
    time::{Duration, Instant},
};

use crate::{Cx, Engine, Input, Limits, Panicked, Query, Revision};

const INPUTS: u64 = 6;
const LEVELS: u64 = 4;
const WIDTH: u64 = 6;

/// Runs a fixed set of seeds. `PAXSITE_ENGINE_SECONDS=600` runs new ones for that long.
#[test]
fn random_graphs_match_a_naive_evaluator() {
    let seconds = std::env::var("PAXSITE_ENGINE_SECONDS")
        .ok()
        .map(|seconds| Duration::from_secs(seconds.parse().unwrap()));
    // Panicking cells are part of the test, and would bury its own output.
    std::panic::set_hook(Box::new(|info| {
        if !info.to_string().contains(CELL_PANIC) {
            eprintln!("{info}");
        }
    }));
    let start = Instant::now();
    let mut seed = if seconds.is_some() { random() } else { 0 };
    let mut seeds = 0;
    while seconds.map_or(seeds < 150, |seconds| start.elapsed() < seconds) {
        run(seed);
        seed = seed.wrapping_add(1);
        seeds += 1;
    }
    if seconds.is_some() {
        println!("{seeds} seeds matched");
    }
}

/// One graph, with edits and requests that overlap.
fn run(seed: u64) {
    let mut rng = Rng(seed);
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1 + rng.below(8) as usize)
        .enable_time()
        .build()
        .unwrap();
    runtime.block_on(async {
        let limits = Limits::all_cores();
        let engine = Engine::new(Seed(seed), "root".into(), "cache".into(), limits);
        let mut inputs = Inputs::new();
        // Every state the inputs have been in.
        let mut history = HashMap::from([(engine.revision(), inputs.clone())]);
        let mut requests = Vec::new();

        for _ in 0..40 {
            match rng.below(10) {
                0..4 => {
                    let changes: Vec<_> = (0..1 + rng.below(3))
                        .map(|_| {
                            let value = rng.below(4);
                            (rng.below(INPUTS), (value < 3).then_some(value))
                        })
                        .collect();
                    for &(input, value) in &changes {
                        match value {
                            Some(value) => inputs.insert(input, value),
                            None => inputs.remove(&input),
                        };
                    }
                    let revision = engine.edit(|edit| {
                        for (input, value) in changes {
                            edit.update(Number(input), move |_| value);
                        }
                    });
                    history.insert(revision, inputs.clone());
                }
                4..8 => {
                    let engine = engine.clone();
                    let (level, index) = (rng.below(LEVELS), rng.below(WIDTH));
                    let before = engine.revision();
                    requests.push((
                        (level, index),
                        before,
                        tokio::spawn(async move { ask(&engine, level, index).await }),
                    ));
                }
                8 => engine.collect(engine.revision()),
                _ => tokio::time::sleep(Duration::from_micros(rng.below(300))).await,
            }
        }

        for ((level, index), before, request) in requests {
            let (revision, answer) = request.await.unwrap();
            assert!(
                revision >= before,
                "seed {seed}: an answer older than its request"
            );
            check(seed, &history[&revision], (level, index), answer);
        }
        // Twice, since the second time everything is there already.
        for _ in 0..2 {
            for level in (0..LEVELS).rev() {
                for index in 0..WIDTH {
                    let (_, answer) = ask(&engine, level, index).await;
                    check(seed, &inputs, (level, index), answer);
                }
            }
        }
    });
}

fn check(seed: u64, inputs: &Inputs, cell: (u64, u64), answer: Result<u64, Panicked>) {
    let expected = Naive {
        seed,
        inputs,
        known: HashMap::new(),
    }
    .value(cell.0, cell.1);
    let answer = answer.map_err(|panicked| panicked.query);
    assert_eq!(
        answer, expected,
        "seed {seed}, cell {cell:?}, inputs {inputs:?}"
    );
}

type Inputs = HashMap<u64, u64>;

/// What a cell does next.
enum Step {
    Input(u64),
    /// Cells of a lower level, all at once.
    All(u64, Vec<u64>),
    TryAll(u64, Vec<u64>),
    Panic,
    Finish(u64),
}

/// The `n`th step of a cell that has read things that hash to `read`.
fn step(seed: u64, level: u64, index: u64, n: u64, read: u64) -> Step {
    let mut rng = Rng(mix(&[seed, level, index, n, read]));
    if n > rng.below(3) {
        return Step::Finish(rng.below(3));
    }
    if rng.below(60) == 0 {
        return Step::Panic;
    }
    if level == 0 || rng.below(4) == 0 {
        return Step::Input(rng.below(INPUTS));
    }
    let of = rng.below(level);
    let cells = (0..1 + rng.below(3)).map(|_| rng.below(WIDTH)).collect();
    match rng.below(4) {
        0 => Step::TryAll(of, cells),
        _ => Step::All(of, cells),
    }
}

const CELL_PANIC: &str = "a cell panicked";
/// What a cell makes of an input that isn't set, and of a cell that panicked.
const MISSING: u64 = 100;
const FAILED: u64 = 101;

/// Recomputes a cell from the inputs, or gives the name of the one that panicked.
struct Naive<'a> {
    seed: u64,
    inputs: &'a Inputs,
    known: HashMap<(u64, u64), Result<u64, String>>,
}

impl Naive<'_> {
    fn value(&mut self, level: u64, index: u64) -> Result<u64, String> {
        if let Some(known) = self.known.get(&(level, index)) {
            return known.clone();
        }
        let value = self.compute(level, index);
        self.known.insert((level, index), value.clone());
        value
    }

    fn compute(&mut self, level: u64, index: u64) -> Result<u64, String> {
        let mut read = 0;
        for n in 0.. {
            match step(self.seed, level, index, n, read) {
                Step::Input(input) => {
                    let value = self.inputs.get(&input).copied().unwrap_or(MISSING);
                    read = mix(&[read, value]);
                }
                Step::All(of, cells) => {
                    for cell in cells {
                        read = mix(&[read, self.value(of, cell)?]);
                    }
                }
                Step::TryAll(of, cells) => {
                    for cell in cells {
                        read = mix(&[read, self.value(of, cell).unwrap_or(FAILED)]);
                    }
                }
                Step::Panic => return Err(format!("Cell{level}({index})")),
                Step::Finish(value) => return Ok(value),
            }
        }
        unreachable!("every cell finishes")
    }
}

#[derive(Clone, PartialEq, Eq, Hash, Debug)]
struct Number(u64);

impl Input for Number {
    type Value = u64;
}

struct Seed(u64);

/// Declares the cells of one level, which can read those of the levels listed.
macro_rules! cells {
    ($name:ident, $level:literal, [$($lower:ident $below:literal),*]) => {
        #[derive(Clone, PartialEq, Eq, Hash, Debug)]
        struct $name(u64);

        impl Query for $name {
            type Output = u64;
            const LEVEL: u32 = $level;

            async fn run(self, cx: Cx<Self>) -> u64 {
                let seed = cx.io::<Seed>().0;
                let mut read = 0;
                for n in 0.. {
                    dawdle().await;
                    match step(seed, $level, self.0, n, read) {
                        Step::Input(input) => {
                            let value = cx.input(Number(input)).map_or(MISSING, |n| *n);
                            read = mix(&[read, value]);
                        }
                        Step::All(of, _cells) => match of {
                            $($below => {
                                let cells = _cells.into_iter().map($lower).collect();
                                for value in cx.all(cells).await {
                                    read = mix(&[read, *value]);
                                }
                            })*
                            _ => unreachable!("level {of} is not below"),
                        },
                        Step::TryAll(of, _cells) => match of {
                            $($below => {
                                let cells = _cells.into_iter().map($lower).collect();
                                for value in cx.try_all(cells).await {
                                    read = mix(&[read, value.map_or(FAILED, |n| *n)]);
                                }
                            })*
                            _ => unreachable!("level {of} is not below"),
                        },
                        Step::Panic => panic!("{CELL_PANIC}"),
                        Step::Finish(value) => return value,
                    }
                }
                unreachable!("every cell finishes")
            }
        }
    };
}

cells!(Cell0, 0, []);
cells!(Cell1, 1, [Cell0 0]);
cells!(Cell2, 2, [Cell0 0, Cell1 1]);
cells!(Cell3, 3, [Cell0 0, Cell1 1, Cell2 2]);

async fn ask(engine: &Engine, level: u64, index: u64) -> (Revision, Result<u64, Panicked>) {
    let (revision, answer) = match level {
        0 => engine.get_with_revision(Cell0(index)).await,
        1 => engine.get_with_revision(Cell1(index)).await,
        2 => engine.get_with_revision(Cell2(index)).await,
        _ => engine.get_with_revision(Cell3(index)).await,
    };
    (revision, answer.map(|value| *value))
}

/// Varies the timing, and nothing else: this is different on every run.
async fn dawdle() {
    match random() % 12 {
        0 => tokio::time::sleep(Duration::from_micros(random() % 200)).await,
        1 | 2 => tokio::task::yield_now().await,
        3 => {
            let start = Instant::now();
            let long = Duration::from_micros(random() % 100);
            while start.elapsed() < long {
                std::hint::spin_loop();
            }
        }
        _ => {}
    }
}

fn random() -> u64 {
    std::hash::RandomState::new().build_hasher().finish()
}

/// SplitMix64.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    fn below(&mut self, limit: u64) -> u64 {
        self.next() % limit
    }
}

fn mix(values: &[u64]) -> u64 {
    values
        .iter()
        .fold(0, |hash, &value| Rng(hash ^ value).next())
}
