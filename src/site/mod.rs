//! The site as a graph: its files are the inputs, and everything made from them is a query.
//!
//! Queries read files, Git and the network only through [`SiteIo`], and each such read is
//! covered by an input that changes when the answer would.

mod bundles;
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
mod summaries;
#[cfg(test)]
mod testing;
#[cfg(test)]
mod tests;

use std::{
    fmt::Debug,
    path::{Path, PathBuf},
    sync::Arc,
};

use inputs::Scan;
use paxsite_engine::{Edit, Engine, Limits, Revision};

pub use bundles::{Script, Sheet};
pub use checks::SiteReport;
pub use feeds::Feed;
pub use files::Text;
pub use fonts::{FontCut, Stylesheet, WantedFonts};
pub use gardens::Gardens;
pub use images::{Icons, OgImages, Previews};
pub use inputs::{
    Dir, EntryKind, FileStamp, HashIndex, Head, HeadCommit, Settings, SiteSettings, Stamp,
    Unreadable,
};
pub use io::{Disk, Io, SiteIo};
pub use outputs::{Artifact, Output, Outputs};
pub use pages::{Page, Pages, Rendered};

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
    ) -> Self {
        let engine = Engine::new(
            SiteIo(Arc::clone(&io)),
            root.to_path_buf(),
            root.join(CACHE_DIRECTORY),
            limits,
        )
        .with_hook(on_query);
        let site = Self { engine, io };
        site.engine.edit(|edit| {
            edit.set(Settings, settings);
            let mut scan = site.look(edit, false);
            for root in inputs::ROOTS {
                scan.path(Path::new(root));
            }
        });
        site.rescan_head();
        site
    }

    pub fn engine(&self) -> &Engine {
        &self.engine
    }

    /// Looks again at paths that may have changed, given from the site root, and at whatever
    /// is in those that are directories. Each file counts as changed, even if its size and
    /// its time are the same: two quick saves can share both.
    pub fn rescan(&self, paths: impl IntoIterator<Item = PathBuf>) -> Revision {
        self.engine.edit(|edit| {
            let mut scan = self.look(edit, true);
            for path in paths {
                scan.path(&path);
            }
        })
    }

    /// Looks again at which commit is checked out.
    pub fn rescan_head(&self) -> Revision {
        let head = self.io.head();
        self.engine.edit(|edit| edit.update(Head, |_| head))
    }

    fn look<'a>(&'a self, edit: &'a mut Edit, again: bool) -> Scan<'a> {
        Scan {
            engine: &self.engine,
            io: &*self.io,
            edit,
            again,
        }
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
