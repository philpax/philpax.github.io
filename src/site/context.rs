//! What the queries of the site are told of the run, and what can be fetched for it.

use std::path::PathBuf;

use paxsite_atproto::bluesky::{self, PostUrl};
use paxsite_content::Reference;

/// What the site's own queries are told of the run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Fonts {
    /// Whether to use fonts with all of their characters, and not only those on the pages.
    pub are_whole: bool,
}

/// The network.
pub trait Network: Send + Sync + 'static {
    /// Makes sure that a Bluesky post and its media are archived in the directory of the
    /// document that embeds it. If it wasn't, gives the files that now are its archive. Slow.
    fn archive_post(&self, post: &Reference) -> anyhow::Result<Vec<PathBuf>>;
}

/// The real one, for the site at this path.
pub struct RealNetwork(pub PathBuf);

impl Network for RealNetwork {
    fn archive_post(&self, post: &Reference) -> anyhow::Result<Vec<PathBuf>> {
        bluesky::archive_post(&self.0, &post.directory, PostUrl::parse(&post.url)?)
    }
}
