//! The last versions without errors, which are served until the errors are mended.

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
    /// Does nothing if `rendered` has errors.
    pub fn keep(&self, path: &Path, rendered: &Arc<Rendered>) {
        if rendered.text.is_some() {
            let rendered = Arc::clone(rendered);
            self.0.lock().rendered.insert(path.to_path_buf(), rendered);
        }
    }

    /// Keeps which outputs there are, and forgets what was at any other path. None may be missing
    /// because of an error.
    pub fn keep_outputs(&self, outputs: &Arc<BTreeMap<PathBuf, Output>>) {
        let mut kept = self.0.lock();
        kept.rendered.retain(|path, _| outputs.contains_key(path));
        kept.outputs = Arc::clone(outputs);
    }

    /// `rendered`, or if it has errors, the last at its path without. If there is none, `rendered`
    /// as it is.
    pub fn keep_or_last(&self, path: &Path, rendered: Arc<Rendered>) -> Arc<Rendered> {
        self.keep(path, &rendered);
        match rendered.text {
            Some(_) => rendered,
            None => self.rendered(path).unwrap_or(rendered),
        }
    }

    /// The last at a path without errors, so it always has a text.
    pub fn rendered(&self, path: &Path) -> Option<Arc<Rendered>> {
        self.0.lock().rendered.get(path).cloned()
    }

    pub fn outputs(&self) -> Arc<BTreeMap<PathBuf, Output>> {
        Arc::clone(&self.0.lock().outputs)
    }
}

// --- Private implementation details ---

#[derive(Default)]
struct Kept {
    rendered: HashMap<PathBuf, Arc<Rendered>>,
    outputs: Arc<BTreeMap<PathBuf, Output>>,
}
