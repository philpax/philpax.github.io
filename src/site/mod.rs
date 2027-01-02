//! The site as a graph: everything made from its files is a query.
//!
//! What a query finds wrong with a file, it reports as a [`Diagnostic`]. [`everything`] depends on
//! all that the site has, so whatever is reported below it is all that is wrong with the site.

mod attachments;
mod bundles;
mod context;
mod embeds;
mod feeds;
mod fonts;
mod gardens;
mod icons;
pub mod layout;
mod music;
mod outputs;
mod pages;
mod paths;
mod previews;
mod route;
mod share_images;
mod sitemap;
mod static_files;
#[cfg(test)]
pub mod tests;

use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use paxsite_atproto::bluesky::MissingPost;
use paxsite_content::{Settings, catalogue, checked_links, tags::checked_tags};
use paxsite_engine::{Cx, Diagnostic, Disk, Engine, Event, Limits, files::file_hash, query};

use crate::util;
use gardens::checked_garden_names;

pub use context::{Fonts, Network, RealNetwork};
pub use music::{most_listened, music};
pub use outputs::{File, Output, Page, Rendered, TextOutput, outputs, rendered_text};
pub use pages::{pages, rendered_page};
pub use paths::OutputPath;
pub use previews::needs_preview;
pub use route::{Asset, Route, absolute};

/// Missing Bluesky post URLs and the source paths of the documents that embed them.
pub type MissingPosts = BTreeMap<String, BTreeSet<PathBuf>>;

/// The graph of a site.
pub struct Site {
    engine: Engine,
    disk: Arc<dyn Disk>,
    network: Arc<dyn Network>,
}

impl Site {
    /// Reads nothing yet. `on_event` is called with all that the engine does.
    pub fn new(
        disk: Arc<dyn Disk>,
        network: Arc<dyn Network>,
        settings: Settings,
        fonts: Fonts,
        limits: Limits,
        on_event: impl Fn(Event) + Send + Sync + 'static,
    ) -> Self {
        let cache = disk.root().join(layout::CACHE);
        let engine = Engine::new(Arc::clone(&disk), cache, limits)
            .with_context(settings)
            .with_context(fonts);
        Self {
            engine: engine.with_hook(on_event),
            disk,
            network,
        }
    }

    pub fn engine(&self) -> &Engine {
        &self.engine
    }

    pub fn root(&self) -> &Path {
        self.disk.root()
    }

    /// Whatever isn't here yet can be fetched with this.
    pub fn network(&self) -> &Arc<dyn Network> {
        &self.network
    }

    /// Everything that is wrong with what a query gives: errors first, and each once.
    pub async fn problems(&self, query: impl paxsite_engine::Query) -> BTreeSet<Diagnostic> {
        match self.engine.reports::<Diagnostic>(query).await {
            Ok(found) => found.iter().map(|found| Diagnostic::clone(found)).collect(),
            Err(panicked) => BTreeSet::from([Diagnostic::general(panicked)]),
        }
    }

    /// The embedded posts that have no archive, grouped by URL.
    pub async fn missing_posts(&self) -> MissingPosts {
        let reports = self.engine.reports::<MissingPost>(everything()).await;
        let mut missing = MissingPosts::new();
        for post in reports.unwrap_or_default() {
            missing
                .entry(post.url.clone())
                .or_default()
                .insert(post.document.clone());
        }
        missing
    }

    /// Saves what the next run can use, and deletes slow results that nothing has used for long.
    /// The site is fine without this, so what goes wrong is a warning.
    pub async fn tidy(&self) {
        let engine = self.engine.clone();
        let tidied = self
            .engine
            .blocking(move || [engine.save(), engine.prune(UNUSED)]);
        for error in tidied.await.into_iter().filter_map(Result::err) {
            util::warn(format!("{error:#}"));
        }
    }
}

/// Everything that the site has, brought up to date.
///
/// Most of what can be wrong is found by going through every output. Only what no output shows is
/// asked for by name.
#[query]
pub async fn everything(cx: &Cx) -> () {
    let (outputs, documents) = futures_util::join!(cx.get(outputs()), cx.get(catalogue()));
    let texts = outputs.values().filter_map(|output| match output {
        Output::Text(text) => Some(text.clone()),
        Output::Made(_) | Output::File(_) => None,
    });
    for text in cx.try_all(texts.map(rendered_text)).await {
        if let Err(panicked) = text {
            cx.report(Diagnostic::general(panicked));
        }
    }
    // Anything else that is wrong with these shows only once they are made.
    let sources: BTreeSet<_> = outputs.values().flat_map(Output::sources).collect();
    let hashes = cx.all(sources.iter().map(|path| file_hash(*path))).await;
    for (path, hash) in sources.into_iter().zip(hashes) {
        if let Err(error) = &*hash {
            cx.report(Diagnostic::error(path, error.to_string()));
        }
    }
    let links = cx.all(documents.all().map(checked_links));
    futures_util::join!(
        links,
        cx.get(checked_tags()),
        cx.get(checked_garden_names()),
        cx.get(music())
    );
}

// --- Private implementation details ---

/// How long slow results are kept that no run has used.
const UNUSED: Duration = Duration::from_secs(30 * 24 * 60 * 60);
