//! What there was before something went wrong, to serve until it is mended.

use std::{
    collections::{BTreeMap, HashMap},
    path::{Path, PathBuf},
    sync::Arc,
};

use parking_lot::Mutex;

use crate::site::{Output, Rendered};

#[derive(Default)]
pub struct LastGood(Mutex<Kept>);

impl LastGood {
    /// Keeps what a page, a feed, the stylesheet or the script is now, unless it has errors.
    pub fn keep(&self, path: &Path, rendered: &Arc<Rendered>) {
        if rendered.text.is_some() {
            let rendered = Arc::clone(rendered);
            self.0.lock().rendered.insert(path.to_path_buf(), rendered);
        }
    }

    /// Keeps which outputs there are, now that none is missing because of an error, and forgets
    /// what was at any other path.
    pub fn keep_outputs(&self, outputs: &Arc<BTreeMap<PathBuf, Output>>) {
        let mut kept = self.0.lock();
        kept.rendered.retain(|path, _| outputs.contains_key(path));
        if kept.outputs != *outputs {
            kept.outputs = Arc::clone(outputs);
            kept.generation += 1;
        }
    }

    /// `rendered`, or what was at its path before it had errors. If there is nothing, its errors
    /// are all there is.
    pub fn keep_or_last(&self, path: &Path, rendered: Arc<Rendered>) -> Arc<Rendered> {
        self.keep(path, &rendered);
        match rendered.text {
            Some(_) => rendered,
            None => self.rendered(path).unwrap_or(rendered),
        }
    }

    /// The last at a path without errors. It always has a text.
    pub fn rendered(&self, path: &Path) -> Option<Arc<Rendered>> {
        self.0.lock().rendered.get(path).cloned()
    }

    pub fn output(&self, path: &Path) -> Option<Output> {
        self.0.lock().outputs.get(path).cloned()
    }

    /// How many times there have been other outputs than before.
    pub fn generation(&self) -> u64 {
        self.0.lock().generation
    }
}

// --- Private implementation details ---

#[derive(Default)]
struct Kept {
    rendered: HashMap<PathBuf, Arc<Rendered>>,
    outputs: Arc<BTreeMap<PathBuf, Output>>,
    generation: u64,
}
