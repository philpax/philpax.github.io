//! What the engine has run for the last change.

use std::{
    collections::BTreeSet,
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};

use parking_lot::Mutex;
use paxsite_engine::{Engine, Event};
use tokio::sync::watch;

use crate::util::pluralize;

/// Follows each change from when it is made until there is nothing left to do for it.
#[derive(Default)]
pub struct Log {
    current: Mutex<Option<Change>>,
    /// The last one that has ended.
    last: watch::Sender<Option<Arc<Change>>>,
}

/// A query that has run.
#[derive(Debug, Clone)]
pub struct Ran {
    /// See [`paxsite_engine::NodeInfo::id`].
    pub node: u64,
    pub name: String,
    pub duration: Duration,
    pub has_changed: bool,
}

impl Log {
    /// Tells the engine of a change, and follows it if it makes a difference. If the last one isn't
    /// done, the two are now one.
    pub fn change(&self, engine: &Engine, paths: impl IntoIterator<Item = PathBuf>) {
        // Held meanwhile, so that nothing which runs because of it is missed.
        let mut change = self.current.lock();
        let paths: Vec<_> = paths.into_iter().collect();
        let before = engine.revision();
        if engine.changed(paths.iter().cloned()) == before {
            return;
        }
        let change = change.get_or_insert_with(|| Change {
            paths: BTreeSet::new(),
            start: Instant::now(),
            duration: Duration::ZERO,
            ran: vec![],
            reloaded: 0,
        });
        change.paths.extend(paths);
    }

    pub fn event(&self, event: &Event) {
        if let Event::Ran {
            node,
            query,
            duration,
            has_changed,
        } = event
            && let Some(change) = &mut *self.current.lock()
        {
            change.ran.push(Ran {
                node: *node,
                name: name(*query),
                duration: *duration,
                has_changed: *has_changed,
            });
        }
    }

    pub fn reloaded(&self) {
        if let Some(change) = &mut *self.current.lock() {
            change.reloaded += 1;
        }
    }

    /// Ends the change, if there is one.
    pub fn end(&self) -> Option<Arc<Change>> {
        let mut change = self.current.lock().take()?;
        change.duration = change.start.elapsed();
        let change = Arc::new(change);
        self.last.send_replace(Some(Arc::clone(&change)));
        Some(change)
    }

    /// The last change that has ended, and each one after it.
    pub fn subscribe(&self) -> watch::Receiver<Option<Arc<Change>>> {
        self.last.subscribe()
    }
}

#[derive(Debug)]
pub struct Change {
    pub paths: BTreeSet<PathBuf>,
    start: Instant,
    /// Until there was nothing left to do for it.
    pub duration: Duration,
    /// In the order in which they ended.
    pub ran: Vec<Ran>,
    /// How many open pages.
    pub reloaded: usize,
}

impl Change {
    /// Prints one line, and with `is_verbose` one more for each query.
    pub fn print(&self, is_verbose: bool) {
        let mut paths = self.paths.iter().map(|path| path.display());
        let first = paths.next().map(|path| path.to_string());
        let others = match paths.count() {
            0 => String::new(),
            others => format!(" and {others} more"),
        };
        println!(
            "{}{others}: ran {} {} in {:.1?}, reloaded {} {}",
            first.unwrap_or_default(),
            self.ran.len(),
            pluralize("node", self.ran.len()),
            self.duration,
            self.reloaded,
            pluralize("page", self.reloaded),
        );
        for ran in self.ran.iter().filter(|_| is_verbose) {
            let result = match ran.has_changed {
                true => "changed",
                false => "same",
            };
            println!("  {} {result} in {:.1?}", ran.name, ran.duration);
        }
    }
}

// --- Private implementation details ---

fn name(query: &dyn paxsite_engine::AnyQuery) -> String {
    let arguments = query.arguments().join(", ");
    format!("{}({arguments})", query.about().name)
}
