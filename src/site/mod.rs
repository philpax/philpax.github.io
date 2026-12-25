//! The site as a graph: its files are the inputs, and everything made from them is a query.
//!
//! Queries read files, Git and the network only through [`SiteIo`], and each such read is
//! covered by an input that changes when the answer would.

mod attachments;
mod bundles;
mod cards;
mod catalogue;
mod checks;
mod documents;
mod embeds;
mod feeds;
mod files;
mod fonts;
mod gardens;
mod icons;
mod inputs;
mod io;
mod links;
mod listings;
mod music;
mod notes;
mod outputs;
mod pages;
mod posts;
mod previews;
#[cfg(test)]
mod random;
mod resolve;
mod served;
mod summaries;
mod tags;
#[cfg(test)]
mod testing;
#[cfg(test)]
mod tests;

use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

use paxsite_engine::{AnyQuery, Engine, Limits, Revision};

use crate::layout;

pub use bundles::{Script, Sheet};
pub use cards::OgImages;
pub use checks::SiteReport;
pub use feeds::Feed;
pub use files::{FileHash, HashIndex, KnownFiles};
pub use fonts::{FontCut, Stylesheet, WantedFonts};
pub use gardens::Gardens;
pub use icons::Icons;
pub use inputs::{
    Dir, EntryKind, Head, Settings, SiteSettings, Stamp, Unreadable, concerns_sources,
};
pub use io::{Disk, Io, SiteIo};
#[cfg(test)]
pub use io::{FileState, Readable};
pub use outputs::{FileHashes, Output, Outputs, Rendered, TextOutput};
pub use pages::{Page, Pages};
pub use previews::Previews;
pub use served::{FilesVersion, IsIncomplete, Served, ServedPage, SiteState, WholeSite};
#[cfg(test)]
pub use testing::TestSite;

/// The graph of a site, with the site's files as they were when it was last told to look.
pub struct Site {
    engine: Engine,
    io: Arc<dyn Io>,
}

impl Site {
    /// Reads which files there are, without opening any. `on_query` is called with each query
    /// that runs.
    pub fn scan(
        io: Arc<dyn Io>,
        settings: SiteSettings,
        limits: Limits,
        on_query: impl Fn(&dyn AnyQuery) + Send + Sync + 'static,
    ) -> (Self, Scanner) {
        let engine = Engine::new(
            SiteIo(Arc::clone(&io)),
            io.root().to_path_buf(),
            io.root().join(layout::CACHE),
            limits,
        )
        .with_hook(on_query);
        engine.edit(|edit| {
            edit.set(Settings, settings);
            let roots = layout::ROOTS.iter().map(PathBuf::from);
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

    pub fn root(&self) -> &Path {
        self.io.root()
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
