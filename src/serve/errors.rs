//! What is wrong with the site, as the terminal and the open pages are told of it.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    sync::Arc,
};

use parking_lot::Mutex;
use paxsite_content::Location;
use paxsite_engine::Artifact;

use super::live::{Browsers, News};
use crate::{
    diagnostics::Diagnostic,
    markdown::Reference,
    site::{Output, ServedPage, SiteState},
};

/// Everything that is known to be wrong. Whatever finds an error only adds it here, and it is
/// printed once, with the rest.
#[derive(Default)]
pub struct Errors(Mutex<Known>);

impl Errors {
    /// Takes in what a check of the whole site found, and forgets the failures that no longer
    /// concern it.
    pub fn checked(&self, site: &SiteState) {
        let mut known = self.0.lock();
        known.site = Arc::clone(&site.diagnostics);
        (known.failed).retain(|path, (artifact, _)| is_wanted(&site.outputs, path, artifact));
        (known.posts).retain(|post, _| site.missing_posts.contains_key(post));
    }

    /// Takes in that the site couldn't be checked.
    pub fn not_checked(&self, error: Diagnostic) {
        self.0.lock().site = Arc::new(vec![error]);
    }

    /// Takes in that the slow work for an output was done. Gives whether that is news.
    pub fn made(&self, path: &Path) -> bool {
        self.0.lock().failed.remove(path).is_some()
    }

    /// Takes in that the slow work for an output failed. Gives whether that is news.
    pub fn not_made(&self, path: &Path, artifact: &Artifact, error: &anyhow::Error) -> bool {
        let failure = (artifact.clone(), Diagnostic::failed_to_make(path, error));
        let mut known = self.0.lock();
        let before = known.failed.insert(path.to_path_buf(), failure.clone());
        before != Some(failure)
    }

    /// Takes in why there are no new fonts, or that there is no reason any more.
    pub fn fonts_cut(&self, error: Option<Diagnostic>) {
        self.0.lock().fonts = error;
    }

    /// Takes in why a Bluesky post couldn't be fetched, or that it was.
    pub fn post_fetched(&self, post: Reference, error: Option<Diagnostic>) {
        let posts = &mut self.0.lock().posts;
        match error {
            Some(error) => posts.insert(post, error),
            None => posts.remove(&post),
        };
    }

    /// Prints everything, unless it is what was last printed.
    pub fn print(&self) {
        let mut known = self.0.lock();
        let all = known.all();
        if known.printed == all {
            return;
        }
        for diagnostic in &all {
            eprintln!("{diagnostic}");
        }
        let has_errors = |all: &BTreeSet<Diagnostic>| all.iter().any(Diagnostic::is_error);
        if has_errors(&known.printed) && !has_errors(&all) {
            eprintln!("The site has no errors");
        }
        known.printed = all;
    }

    /// Shows what is wrong on every open copy of a page.
    pub fn tell(&self, browsers: &Browsers, path: &Path, page: &ServedPage) {
        // Held until they have been told, or older news could come last.
        let known = self.0.lock();
        browsers.tell(path, &known.about(page));
    }
}

/// Whether the output at a path is still made by this work.
pub fn is_wanted(outputs: &BTreeMap<PathBuf, Output>, path: &Path, artifact: &Artifact) -> bool {
    matches!(outputs.get(path), Some(Output::Made(wanted)) if wanted == artifact)
}

// --- Private implementation details ---

#[derive(Default)]
struct Known {
    /// What the last check of the site found.
    site: Arc<Vec<Diagnostic>>,
    /// The slow work that failed, by the output it was for.
    failed: BTreeMap<PathBuf, (Artifact, Diagnostic)>,
    fonts: Option<Diagnostic>,
    /// By the post that couldn't be fetched.
    posts: BTreeMap<Reference, Diagnostic>,
    printed: BTreeSet<Diagnostic>,
}

impl Known {
    fn all(&self) -> BTreeSet<Diagnostic> {
        let failed = self.failed.values().map(|(_, error)| error);
        let all = self.site.iter().chain(failed);
        all.chain(&self.fonts)
            .chain(self.posts.values())
            .cloned()
            .collect()
    }

    /// What a page says: its own errors and those of the site, and how many other documents have.
    fn about(&self, page: &ServedPage) -> News {
        let own: BTreeSet<_> = page.rendered.diagnostics.iter().cloned().collect();
        let is_elsewhere = |error: &&Diagnostic| {
            !own.contains(*error)
                && error.source != page.source
                && (error.source.as_ref()).is_some_and(|source| Location::of(source).is_some())
        };
        let all = &self.all() | &own;
        let errors = all.iter().filter(|error| error.is_error());
        let (elsewhere, mut here): (Vec<_>, Vec<_>) = errors.partition(is_elsewhere);
        // The page's own come first.
        here.sort_by_key(|error| !own.contains(*error) && error.source != page.source);
        News::Errors {
            here: here.iter().map(ToString::to_string).collect(),
            elsewhere: elsewhere.len(),
        }
    }
}
