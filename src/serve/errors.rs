//! What is wrong with the site, as the terminal and the open pages are told of it, and what is
//! served in place of whatever can't be made.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    path::{Path, PathBuf},
    sync::Arc,
};

use futures_util::future::join_all;
use paxsite_content::Location;
use paxsite_engine::Made;

use super::{Server, live::News};
use crate::{
    diagnostics::{Diagnostic, Severity},
    resolved::Reference,
    site::{Artifact, IsIncomplete, Output, Outputs, Rendered, Served, ServedPage, SiteState},
};

/// Everything that is known to be wrong.
#[derive(Default)]
pub struct Errors {
    /// What the last check of the site found.
    pub site: Arc<Vec<Diagnostic>>,
    /// The slow work that failed, by the output it was for, with the reason.
    pub failed: BTreeMap<PathBuf, (Artifact, String)>,
    /// Why there are no new fonts.
    pub fonts: Option<String>,
    /// The Bluesky posts that couldn't be fetched.
    pub posts: BTreeMap<Reference, Diagnostic>,
    printed: BTreeSet<Diagnostic>,
}

/// What there was before something went wrong.
#[derive(Default)]
pub struct LastGood {
    pages: HashMap<PathBuf, Arc<Rendered>>,
    /// The stylesheet, the script and the feeds.
    texts: HashMap<PathBuf, String>,
    outputs: Arc<BTreeMap<PathBuf, Output>>,
}

impl Server {
    /// The page at a path in the output. If a query panicked, that is an error of the page.
    pub async fn served(&self, path: &Path) -> Arc<ServedPage> {
        let page = self.site.engine().get(Served(path.to_path_buf())).await;
        page.unwrap_or_else(|panicked| Arc::new(ServedPage::failed(general(panicked))))
    }

    /// Makes what is served at `path`, and remembers whether that failed.
    pub async fn make(&self, path: &Path, artifact: &Artifact) -> anyhow::Result<Made> {
        let engine = self.site.engine();
        let made = artifact.clone().make(engine).await;
        let is_wanted = async || {
            let outputs = engine.get(Outputs).await.unwrap_or_default();
            outputs.get(path) == Some(&Output::Artifact(artifact.clone()))
        };
        let is_news = match &made {
            Ok(_) => self.errors.lock().failed.remove(path).is_some(),
            // Its source can have been replaced meanwhile, and that is no error.
            Err(_) if !is_wanted().await => false,
            Err(error) => {
                let failure = (artifact.clone(), format!("{error:#}"));
                let before = (self.errors.lock().failed).insert(path.to_path_buf(), failure);
                before.is_none()
            }
        };
        if is_news {
            self.tell_everyone().await;
        }
        made
    }

    /// Prints what is wrong, and shows it on every open page, wherever that has changed.
    pub async fn tell_everyone(&self) {
        self.errors.lock().print();
        join_all(self.browsers.paths().into_iter().map(async |path| {
            let page = self.served(&path).await;
            self.tell(&path, &page);
        }))
        .await;
    }

    /// Shows what is wrong on every open copy of a page.
    pub fn tell(&self, path: &Path, page: &ServedPage) {
        // Held until they have been told, or older news could come last.
        let errors = self.errors.lock();
        self.browsers.tell(path, &errors.about(page));
    }

    /// Keeps what a complete site has for when it no longer is.
    pub async fn remember_site(&self, site: &SiteState) {
        for (path, output) in site.outputs.iter() {
            match output {
                Output::Page(page) => {
                    if let Ok(page) = self.site.engine().get(page.clone()).await {
                        self.remember_page(path, &page);
                    }
                }
                Output::Stylesheet | Output::Script | Output::Feed(_) => {
                    if let Ok(Some(text)) = self.text(output).await {
                        let _ = self.or_last_good(path, text);
                    }
                }
                _ => {}
            }
        }
        if site.is_complete {
            let mut good = self.good.lock();
            good.pages.retain(|path, _| site.outputs.contains_key(path));
            good.texts.retain(|path, _| site.outputs.contains_key(path));
            good.outputs = Arc::clone(&site.outputs);
        }
    }

    pub fn remember_page(&self, path: &Path, page: &Arc<Rendered>) {
        if page.text.is_some() {
            let page = Arc::clone(page);
            self.good.lock().pages.insert(path.to_path_buf(), page);
        }
    }

    /// What was last at the path of a page that has errors, or that is missing because of an
    /// error elsewhere.
    pub async fn last_good_page(&self, path: &Path, page: &ServedPage) -> Option<Arc<Rendered>> {
        let has_errors = page.rendered.text.is_none();
        let is_missed = has_errors || self.is_incomplete().await;
        let last = is_missed.then(|| self.good.lock().pages.get(path).cloned());
        last.flatten()
    }

    /// `text`, or what it was before it had an error.
    pub fn or_last_good(
        &self,
        path: &Path,
        text: Result<String, String>,
    ) -> Result<String, String> {
        let mut good = self.good.lock();
        match text {
            Ok(text) => {
                good.texts.insert(path.to_path_buf(), text.clone());
                Ok(text)
            }
            Err(error) => good.texts.get(path).cloned().ok_or(error),
        }
    }

    /// What was at a path where there is nothing now, if that is because of an error.
    pub async fn missed_output(&self, path: &Path) -> Option<Output> {
        let is_missed = self.is_incomplete().await;
        let last = is_missed.then(|| self.good.lock().outputs.get(path).cloned());
        last.flatten()
    }
}

/// An error that no one file is to blame for.
pub fn general(error: impl ToString) -> Diagnostic {
    Diagnostic {
        severity: Severity::Error,
        source: None,
        message: error.to_string(),
    }
}

// --- Private implementation details ---

impl Server {
    async fn is_incomplete(&self) -> bool {
        // If even this panics, something is missing.
        let is_incomplete = self.site.engine().get(IsIncomplete).await;
        is_incomplete.map_or(true, |is_incomplete| *is_incomplete)
    }
}

impl Errors {
    fn all(&self) -> BTreeSet<Diagnostic> {
        let mut all: BTreeSet<_> = self.site.iter().cloned().collect();
        for (path, (_, error)) in &self.failed {
            all.insert(general(format!(
                "failed to make {}: {error}",
                path.display()
            )));
        }
        all.extend(self.fonts.as_ref().map(general));
        all.extend(self.posts.values().cloned());
        all
    }

    /// Prints everything, unless it is what was last printed.
    fn print(&mut self) {
        let all = self.all();
        if self.printed == all {
            return;
        }
        for diagnostic in &all {
            eprintln!("{diagnostic}");
        }
        let has_errors = |all: &BTreeSet<Diagnostic>| all.iter().any(Diagnostic::is_error);
        if has_errors(&self.printed) && !has_errors(&all) {
            eprintln!("The site has no errors");
        }
        self.printed = all;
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
