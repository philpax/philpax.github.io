//! Runs a program as a graph of async queries over versioned inputs, and re-runs only what
//! an edit affects.
//!
//! An [`Input`] is a value the program is given.
//! [`Engine::edit`] changes inputs
//! and gives them a new [`Revision`].

mod inputs;
#[cfg(test)]
mod tests;

use std::sync::Arc;

use parking_lot::RwLock;

pub use inputs::{Edit, Input, Revision};

use inputs::Snapshot;

/// The graph and its inputs. Clones share both.
#[derive(Clone)]
pub struct Engine {
    shared: Arc<Shared>,
}

struct Shared {
    /// The newest revision. Replaced by each edit and never changed in place.
    current: RwLock<Arc<Snapshot>>,
}

impl Engine {
    #[expect(
        clippy::new_without_default,
        reason = "it is given what queries need next"
    )]
    pub fn new() -> Self {
        Self {
            shared: Arc::new(Shared {
                current: RwLock::default(),
            }),
        }
    }

    /// Changes inputs. Returns the newest revision: a new one, or the current one if every
    /// value set was already the input's.
    ///
    /// This never waits for running work. Work for the previous revision
    /// finishes, but its result is not kept.
    pub fn edit(&self, f: impl FnOnce(&mut Edit)) -> Revision {
        let mut edit = Edit::default();
        f(&mut edit);
        let mut current = self.shared.current.write();
        if let Some(next) = current.edited(edit) {
            *current = Arc::new(next);
        }
        current.revision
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
}
