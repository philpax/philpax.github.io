//! The hashes of files, which are kept for the next run: the site has hundreds of megabytes of
//! media.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
};

use anyhow::Context as _;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};

use crate::{FileState, make::write_whole};

pub(crate) struct KnownHashes {
    /// Where they are saved.
    path: PathBuf,
    known: Mutex<Known>,
}

impl KnownHashes {
    /// Begins with those that an earlier run has saved, if they can be read.
    pub fn load(path: PathBuf) -> Self {
        let saved = std::fs::read(&path).ok();
        let saved = saved.and_then(|saved| serde_json::from_slice(&saved).ok());
        let known = Known {
            earlier: saved.unwrap_or_default(),
            ..Known::default()
        };
        Self {
            path,
            known: Mutex::new(known),
        }
    }

    /// The hash of a file, if it is still in the state in which it was hashed.
    pub fn get(&self, path: &Path, state: FileState) -> Option<String> {
        let mut known = self.known.lock();
        if let Some(earlier) = known.earlier.remove(path) {
            known.current.insert(path.to_path_buf(), earlier);
        }
        let known = known.current.get(path)?;
        (known.state == state).then(|| known.hash.clone())
    }

    pub fn insert(&self, path: PathBuf, state: FileState, hash: String) {
        let mut known = self.known.lock();
        known.current.insert(path, KnownFile { state, hash });
        known.has_news = true;
    }

    /// Forgets what is at `changed` or below. A file can have changed and look the same.
    pub fn forget(&self, changed: &Path) {
        let mut known = self.known.lock();
        known.earlier.retain(|path, _| !path.starts_with(changed));
        known.current.retain(|path, _| !path.starts_with(changed));
    }

    /// Saves those that this run has used, if any is new.
    pub fn save(&self) -> anyhow::Result<()> {
        let json = {
            let mut known = self.known.lock();
            if !std::mem::take(&mut known.has_news) {
                return Ok(());
            }
            serde_json::to_vec(&known.current)?
        };
        write_whole(&self.path, &json).context("failed to save the hashes of files")
    }
}

// --- Private implementation details ---

#[derive(Default)]
struct Known {
    /// From an earlier run, and not used in this one. They can be of files that are gone.
    earlier: HashMap<PathBuf, KnownFile>,
    current: HashMap<PathBuf, KnownFile>,
    /// Whether something in `current` has not been saved.
    has_news: bool,
}

#[derive(Serialize, Deserialize)]
struct KnownFile {
    state: FileState,
    hash: String,
}
