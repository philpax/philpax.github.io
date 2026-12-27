//! Finds queries that wait for each other. They would otherwise wait for ever.

use std::{sync::Arc, time::Duration};

use parking_lot::Mutex;

use crate::{Revision, node::AnyNode};

/// How long a query waits for another before it is looked at whether that one waits for it. Few
/// queries take this long, so looking costs nothing in most runs.
pub const LONG: Duration = Duration::from_millis(250);

/// The queries that have waited for [`LONG`], each with the one that it waits for.
#[derive(Default)]
pub struct Waits(Mutex<Vec<Wait>>);

pub struct Waiter {
    pub node: Arc<dyn AnyNode>,
    pub revision: Revision,
}

impl Waits {
    /// Notes that a query waits for `on`, until the result is dropped. Every query in a cycle
    /// comes to this, and the last of them finds it closed.
    ///
    /// Panics if `on` waits for the query, directly or through others. The message names them all.
    pub fn enter(&self, waiter: &Waiter, on: Arc<dyn AnyNode>) -> Entered<'_> {
        let wait = Wait {
            by: Arc::clone(&waiter.node),
            on: Arc::clone(&on),
            revision: waiter.revision,
        };
        let cycle = {
            let mut waits = self.0.lock();
            let cycle = path(&waits, &on, waiter);
            waits.push(wait);
            cycle
        };
        let entered = Entered {
            waits: self,
            by: Arc::clone(&waiter.node),
            on,
            revision: waiter.revision,
        };
        if let Some(cycle) = cycle {
            let names: Vec<_> = cycle.iter().map(|node| node.name()).collect();
            panic!(
                "it waits for itself: {} -> {}",
                waiter.node.name(),
                names.join(" -> ")
            );
        }
        entered
    }
}

/// Ends the wait when it is dropped.
pub struct Entered<'a> {
    waits: &'a Waits,
    by: Arc<dyn AnyNode>,
    on: Arc<dyn AnyNode>,
    revision: Revision,
}

impl Drop for Entered<'_> {
    fn drop(&mut self) {
        let mut waits = self.waits.0.lock();
        let ended = waits.iter().position(|wait| {
            wait.revision == self.revision
                && Arc::ptr_eq(&wait.by, &self.by)
                && Arc::ptr_eq(&wait.on, &self.on)
        });
        if let Some(ended) = ended {
            waits.swap_remove(ended);
        }
    }
}

// --- Private implementation details ---

struct Wait {
    by: Arc<dyn AnyNode>,
    on: Arc<dyn AnyNode>,
    revision: Revision,
}

/// The queries from `from` to the waiter, each of which waits for the next.
fn path(waits: &[Wait], from: &Arc<dyn AnyNode>, waiter: &Waiter) -> Option<Vec<Arc<dyn AnyNode>>> {
    let mut seen = vec![Arc::clone(from)];
    let mut paths = vec![vec![Arc::clone(from)]];
    while let Some(path) = paths.pop() {
        let last = path.last().expect("a path has a start");
        if Arc::ptr_eq(last, &waiter.node) {
            return Some(path);
        }
        let of_last =
            |wait: &&Wait| wait.revision == waiter.revision && Arc::ptr_eq(&wait.by, last);
        for wait in waits.iter().filter(of_last) {
            if !seen.iter().any(|node| Arc::ptr_eq(node, &wait.on)) {
                seen.push(Arc::clone(&wait.on));
                paths.push([&path[..], &[Arc::clone(&wait.on)]].concat());
            }
        }
    }
    None
}
