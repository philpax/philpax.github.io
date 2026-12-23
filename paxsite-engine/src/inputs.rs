//! Inputs and their revisions.

use std::{
    any::{Any, TypeId},
    collections::HashMap,
    fmt::Debug,
    hash::Hash,
    sync::Arc,
};

use tokio_util::sync::CancellationToken;

/// A value the graph is given rather than computes. The value of the type names it, such as
/// "the entries of this directory".
pub trait Input: Clone + Eq + Hash + Debug + Send + Sync + 'static {
    /// Compared with the current value when it is set, so that an equal one is no change.
    type Value: PartialEq + Send + Sync + 'static;
}

/// A state of the inputs. Later ones are greater.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct Revision(u64);

/// Changes to make to the inputs, all in one revision.
#[derive(Default)]
pub struct Edit {
    changes: Vec<Change>,
}

impl Edit {
    pub fn set<I: Input>(&mut self, input: I, value: I::Value) {
        self.update(input, |_| Some(value));
    }

    pub fn remove<I: Input>(&mut self, input: I) {
        self.update(input, |_| None);
    }

    /// Sets an input to what `f` makes of its current value, or removes it. `f` runs while
    /// the inputs are locked, so it must be quick and must not use the engine.
    pub fn update<I: Input>(
        &mut self,
        input: I,
        f: impl FnOnce(Option<&I::Value>) -> Option<I::Value> + 'static,
    ) {
        self.changes.push(Box::new(|inputs, revision| {
            inputs.update(input, f, revision)
        }));
    }
}

/// The inputs as they were in one revision.
#[derive(Default)]
pub(crate) struct Snapshot {
    pub revision: Revision,
    inputs: Inputs,
    /// Cancelled once a newer revision is in place.
    pub superseded: CancellationToken,
}

impl Snapshot {
    pub fn value<I: Input>(&self, input: &I) -> Option<Arc<I::Value>> {
        self.inputs.entry(input)?.value.clone()
    }

    /// The revision an input was last set, changed or removed in; the first if it never was.
    pub fn changed_at<I: Input>(&self, input: &I) -> Revision {
        self.inputs
            .entry(input)
            .map_or(Revision::default(), |entry| entry.changed_at)
    }

    /// The next revision, or `None` if the edit changes nothing.
    pub fn edited(&self, edit: Edit) -> Option<Snapshot> {
        let revision = Revision(self.revision.0 + 1);
        let mut inputs = self.inputs.clone();
        let mut changed = false;
        for change in edit.changes {
            changed |= change(&mut inputs, revision);
        }
        changed.then(|| Snapshot {
            revision,
            inputs,
            superseded: CancellationToken::new(),
        })
    }
}

// --- Private implementation details ---

/// Makes one change in the given revision. Returns whether the value differs.
type Change = Box<dyn FnOnce(&mut Inputs, Revision) -> bool>;

/// A [`Table`] for each type of input. Cloning is cheap, and a table is only copied when a
/// clone changes it.
#[derive(Clone, Default)]
struct Inputs(HashMap<TypeId, Arc<dyn Any + Send + Sync>>);

type Table<I> = HashMap<I, Entry<<I as Input>::Value>>;

/// A removed input keeps its entry, so that queries that read it notice.
struct Entry<V> {
    value: Option<Arc<V>>,
    changed_at: Revision,
}

impl<V> Clone for Entry<V> {
    fn clone(&self) -> Self {
        Self {
            value: self.value.clone(),
            changed_at: self.changed_at,
        }
    }
}

impl Inputs {
    fn entry<I: Input>(&self, input: &I) -> Option<&Entry<I::Value>> {
        table::<I>(self.0.get(&TypeId::of::<I>())?).get(input)
    }

    fn update<I: Input>(
        &mut self,
        input: I,
        f: impl FnOnce(Option<&I::Value>) -> Option<I::Value>,
        revision: Revision,
    ) -> bool {
        let current = self.entry(&input).and_then(|entry| entry.value.as_deref());
        let value = f(current);
        if current == value.as_ref() {
            return false;
        }
        let shared = self
            .0
            .entry(TypeId::of::<I>())
            .or_insert_with(|| Arc::new(Table::<I>::new()));
        if Arc::get_mut(shared).is_none() {
            *shared = Arc::new(table::<I>(shared).clone());
        }
        Arc::get_mut(shared)
            .and_then(|table| table.downcast_mut::<Table<I>>())
            .expect("the table was just copied")
            .insert(
                input,
                Entry {
                    value: value.map(Arc::new),
                    changed_at: revision,
                },
            );
        true
    }
}

fn table<I: Input>(shared: &Arc<dyn Any + Send + Sync>) -> &Table<I> {
    shared
        .downcast_ref()
        .expect("each table is kept under its input's type")
}
