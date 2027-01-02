//! The errors of the site, which are printed and shown on open pages.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
    sync::Arc,
};

use parking_lot::Mutex;
use paxsite_content::Location;
use paxsite_engine::{Artifact, Diagnostic, Made};
use tokio::sync::watch;

use super::{Server, live::News};
use crate::{
    site::{MissingPosts, Output, OutputPath, outputs},
    util,
};

/// Every known error. Whatever finds one adds it here instead of printing it, so that it is
/// printed once, with the rest.
#[derive(Default)]
pub struct Errors {
    known: Mutex<Known>,
    /// Has all of them, each time that they change.
    all: watch::Sender<Arc<BTreeSet<Diagnostic>>>,
}

impl Errors {
    pub fn subscribe(&self) -> watch::Receiver<Arc<BTreeSet<Diagnostic>>> {
        self.all.subscribe()
    }

    /// Replaces what the last check of the site found, and forgets failures that no longer concern
    /// it.
    pub fn checked(
        &self,
        found: BTreeSet<Diagnostic>,
        outputs: &BTreeMap<OutputPath, Output>,
        missing: &MissingPosts,
    ) {
        self.change(|known| {
            known.site = found;
            (known.failed).retain(|path, failed| is_wanted(outputs, path, &failed.artifact));
            known.posts.retain(|url, _| missing.contains_key(url));
            known.missing.clone_from(missing);
        });
    }

    /// `error` is why a post couldn't be fetched, if it couldn't.
    pub fn post_fetched(&self, url: String, error: Option<String>) {
        self.change(|known| match error {
            Some(error) => _ = known.posts.insert(url, error),
            None => _ = known.posts.remove(&url),
        });
    }

    /// Prints every error if there are others than before.
    fn change(&self, change: impl FnOnce(&mut Known)) {
        let mut known = self.known.lock();
        change(&mut known);
        let all = known.all();
        let before = self.all.borrow().clone();
        if *before == all {
            return;
        }
        for diagnostic in &all {
            eprintln!("{diagnostic}");
        }
        let has_errors = |all: &BTreeSet<Diagnostic>| all.iter().any(Diagnostic::is_error);
        if has_errors(&before) && !has_errors(&all) {
            eprintln!("The site has no errors");
        }
        self.all.send_replace(Arc::new(all));
    }
}

/// What a page shows of the errors: those of its document and of the whole site, and how many there
/// are in other documents. `source` is its document, if it has one.
pub fn news(all: &BTreeSet<Diagnostic>, source: Option<&Path>) -> News {
    let is_elsewhere = |error: &&Diagnostic| {
        let of = error.source.as_deref();
        of != source && of.is_some_and(|of| Location::of(of).is_some())
    };
    let errors = all.iter().filter(|error| error.is_error());
    let (elsewhere, mut here): (Vec<_>, Vec<_>) = errors.partition(is_elsewhere);
    // The page's own come first.
    here.sort_by_key(|error| error.source.as_deref() != source);
    News::Errors {
        here: here.iter().map(ToString::to_string).collect(),
        elsewhere: elsewhere.len(),
    }
}

impl Server {
    /// Makes the output at `path`. If that fails, it is an error of the site until it no longer
    /// does.
    pub async fn make(&self, path: &OutputPath, artifact: &Artifact) -> anyhow::Result<Made> {
        let engine = self.site.engine();
        let made = engine.make(artifact.clone()).await;
        // It is no error if its source has been replaced meanwhile.
        let outputs = engine.get(outputs()).await.unwrap_or_default();
        let error = made.as_ref().err();
        let error = error.filter(|_| is_wanted(&outputs, path, artifact));
        self.errors.change(|known| match error {
            Some(error) => {
                let failed = Failed {
                    artifact: artifact.clone(),
                    error: util::failed_to_make(path, error),
                };
                known.failed.insert(path.clone(), failed);
            }
            None => _ = known.failed.remove(path),
        });
        made
    }
}

// --- Private implementation details ---

#[derive(Default)]
struct Known {
    /// What the last check of the site found.
    site: BTreeSet<Diagnostic>,
    /// The slow work that failed, by the output it was for.
    failed: BTreeMap<OutputPath, Failed>,
    /// The missing posts in the last site check.
    missing: MissingPosts,
    /// Fetch failures by URL.
    posts: BTreeMap<String, String>,
}

struct Failed {
    artifact: Artifact,
    error: Diagnostic,
}

impl Known {
    fn all(&self) -> BTreeSet<Diagnostic> {
        let failed = self.failed.values().map(|failed| &failed.error);
        let posts = self.posts.iter().flat_map(|(url, error)| {
            self.missing
                .get(url)
                .into_iter()
                .flatten()
                .map(|document| Diagnostic::error(document, error.clone()))
        });
        self.site
            .iter()
            .chain(failed)
            .cloned()
            .chain(posts)
            .collect()
    }
}

/// Whether the output at a path is still made by this work.
fn is_wanted(
    outputs: &BTreeMap<OutputPath, Output>,
    path: &OutputPath,
    artifact: &Artifact,
) -> bool {
    matches!(outputs.get(path), Some(Output::Made(wanted)) if wanted == artifact)
}
