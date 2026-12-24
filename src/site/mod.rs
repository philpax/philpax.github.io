//! The site as a graph: its files are the inputs, and everything made from them is a query.
//!
//! Queries read files, Git and the network only through [`SiteIo`], and each such read is
//! covered by an input that changes when the answer would.

mod bundles;
mod cards;
mod checks;
mod documents;
mod feeds;
mod files;
mod fonts;
mod gardens;
mod images;
mod inputs;
mod io;
mod links;
mod listings;
mod music;
mod outputs;
mod pages;
#[cfg(test)]
mod random;
mod served;
mod summaries;
#[cfg(test)]
mod testing;
#[cfg(test)]
mod tests;

use std::{
    collections::{BTreeMap, BTreeSet},
    fmt::Debug,
    path::{Path, PathBuf},
    sync::Arc,
};

use paxsite_content::{
    CONTENT_DIR,
    bluesky::{SHARED_AVATAR_DIRECTORY, archive_path},
};
use paxsite_engine::{Engine, Limits, Panicked, Revision};

use links::{BlueskyPost, MissingMedia};
use listings::AllEmbeds;

use crate::{
    diagnostics::Diagnostic,
    resolved::{Embed, Reference},
};

pub use bundles::{Script, Sheet};
pub use cards::OgImages;
pub use checks::SiteReport;
pub use feeds::Feed;
pub use files::{FileHash, KnownFiles};
pub use fonts::{FontCut, Stylesheet, WantedFonts};
pub use gardens::Gardens;
pub use images::{Icons, Previews};
pub use inputs::{
    Dir, EntryKind, FileStamp, FileState, HashIndex, Head, HeadCommit, ROOTS, Settings,
    SiteSettings, Stamp, Unreadable, concerns_sources,
};
#[cfg(test)]
pub use io::Readable;
pub use io::{Disk, Io, SiteIo};
pub use outputs::{Artifact, FileHashes, Output, Outputs};
pub use pages::{Page, Pages, Rendered};
pub use served::{FilesVersion, IsIncomplete, Served, ServedPage, SiteState, WholeSite};
#[cfg(test)]
pub use testing::{FIXTURE_SHARES, TestSite};

/// The graph of a site, with the site's files as they were when it was last told to look.
pub struct Site {
    engine: Engine,
    io: Arc<dyn Io>,
}

impl Site {
    /// Reads which files there are, without opening any. `root` is the site's, and `on_query`
    /// is called with each query that runs.
    pub fn scan(
        io: Arc<dyn Io>,
        root: &Path,
        settings: SiteSettings,
        limits: Limits,
        on_query: impl Fn(&dyn Debug) + Send + Sync + 'static,
    ) -> (Self, Scanner) {
        let engine = Engine::new(
            SiteIo(Arc::clone(&io)),
            root.to_path_buf(),
            root.join(CACHE_DIRECTORY),
            limits,
        )
        .with_hook(on_query);
        engine.edit(|edit| {
            edit.set(Settings, settings);
            let roots = inputs::ROOTS.iter().map(PathBuf::from);
            inputs::rescan(&engine, &*io, roots, false, edit);
        });
        let mut scanner = Scanner {
            engine: engine.clone(),
            io: Arc::clone(&io),
        };
        scanner.rescan_head();
        (Self { engine, io }, scanner)
    }

    pub fn engine(&self) -> &Engine {
        &self.engine
    }

    /// Fetches every embedded Bluesky post that isn't archived, checks the archives of the
    /// others, and looks again at those that changed. Gives what went wrong, apart from what the
    /// graph reports by itself.
    pub async fn fetch_posts(&self, scanner: &mut Scanner) -> Result<Vec<Diagnostic>, Panicked> {
        let mut embeds = BTreeMap::clone(&*self.engine.get(AllEmbeds).await?);
        for post in embeds.keys().cloned().collect::<Vec<_>>() {
            let is_invalid = matches!(
                &*self.engine.get(BlueskyPost(post.clone())).await?,
                Embed::Invalid(_)
            );
            let missing = self.engine.get(MissingMedia(post.clone())).await?;
            if is_invalid || !missing.is_empty() {
                embeds.remove(&post);
            }
        }
        let io = Arc::clone(&self.io);
        // One after another, since posts by one author share a picture.
        let archive = move || {
            let archived = embeds.iter().map(|(post, document)| {
                let failed = |error| Diagnostic::error(document, format!("{error:#}"));
                let error = io.archive_post(post).err().map(failed);
                let archive = archive_path(&post.directory, &post.url).ok();
                let state = archive.map(|archive| (io.stamp(&archive).ok(), archive));
                (error, state)
            });
            archived.collect::<Vec<_>>()
        };

        let mut errors = Vec::new();
        let mut changed = BTreeSet::new();
        for (error, archive) in self.engine.blocking(archive).await {
            errors.extend(error);
            if let Some((state, archive)) = archive {
                let before = self.engine.input(&Stamp(archive.clone()));
                if state != before.map(|stamp| stamp.file) {
                    changed.extend(archive.parent().map(Path::to_path_buf));
                    changed.insert(Path::new(CONTENT_DIR).join(SHARED_AVATAR_DIRECTORY));
                }
            }
        }
        scanner.rescan(changed);
        Ok(errors)
    }

    /// What fetches one Bluesky post into the archive. It can take long, and is not limited like
    /// the blocking work of queries, which would have to wait for it. The graph has to be told
    /// of the new files.
    pub fn post_fetcher(
        &self,
        post: Reference,
    ) -> impl FnOnce() -> anyhow::Result<()> + Send + use<> {
        let io = Arc::clone(&self.io);
        move || io.archive_post(&post)
    }
}

/// Tells a site's graph what has changed on disk. A site has only one, and using it takes `&mut`,
/// since two looks at once could each miss what the other found.
pub struct Scanner {
    engine: Engine,
    io: Arc<dyn Io>,
}

impl Scanner {
    /// Looks again at paths that may have changed, given from the site root, and at whatever
    /// is in those that are directories. Each file counts as changed, even if its size and
    /// its time are the same: two quick saves can share both.
    pub fn rescan(&mut self, paths: impl IntoIterator<Item = PathBuf>) -> Revision {
        self.engine
            .edit(|edit| inputs::rescan(&self.engine, &*self.io, paths, true, edit))
    }

    /// Looks again at which commit is checked out.
    pub fn rescan_head(&mut self) -> Revision {
        let head = self.io.head();
        self.engine.edit(|edit| edit.update(Head, |_| head))
    }
}

/// Where slow results and remembered facts are kept, from the site root.
pub const CACHE_DIRECTORY: &str = ".cache";

/// The levels of the queries. Each can only read those of a lower level.
mod level {
    /// Read files, Git or nothing.
    pub const FILE: u32 = 0;
    pub const DATES: u32 = FILE + 1;
    /// Read the text of one file.
    pub const RAW: u32 = FILE + 1;
    pub const BODY: u32 = RAW + 1;
    /// Read one document's Markdown.
    pub const FACT: u32 = BODY + 1;
    /// Reads which notes there are.
    pub const TREE: u32 = RAW + 2;
    pub const SUMMARY: u32 = FACT + 1;
    /// Read many documents' summaries.
    pub const COLLECTION: u32 = SUMMARY + 1;
    pub const LIST: u32 = COLLECTION + 1;
    pub const PAGE: u32 = LIST + 3;
    pub const REPORT: u32 = PAGE + 3;
}
