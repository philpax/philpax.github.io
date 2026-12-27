//! What the queries of the site reach besides files, and what they are told of the run.

use std::{path::Path, path::PathBuf, sync::Arc};

use chrono::{DateTime, Utc};
use paxsite_content::bluesky::{self, PostUrl};
use paxsite_engine::{Cx, query};

use crate::{
    git::{self, FileDates, HeadCommit},
    markdown::Reference,
};

/// What the site's engine is made with. It stays the same for as long as the engine runs.
pub struct Context {
    pub settings: Settings,
    pub outside: Arc<dyn Outside>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Settings {
    pub drafts: bool,
    /// The time to give as the site's if it isn't in a repository.
    pub started: DateTime<Utc>,
    /// Whether to use fonts with all of their characters, and not only those on the pages.
    pub whole_fonts: bool,
}

/// The repository that the site is in, and the network.
pub trait Outside: Send + Sync + 'static {
    /// The commit that is checked out, if the site is in a repository.
    fn head(&self) -> Option<HeadCommit>;

    /// When a file was first and last committed as of a commit, if it ever was. Slow: it starts
    /// a process.
    fn commit_dates(&self, file: &Path, commit: &str) -> anyhow::Result<Option<FileDates>>;

    /// Makes sure that a Bluesky post and its media are archived in the directory of the
    /// document that embeds it. If it wasn't, gives the files that now are its archive. Slow.
    fn archive_post(&self, post: &Reference) -> anyhow::Result<Vec<PathBuf>>;
}

/// The real ones, for the site at this path.
pub struct RealOutside(pub PathBuf);

impl Outside for RealOutside {
    fn head(&self) -> Option<HeadCommit> {
        git::head(&self.0)
    }

    fn commit_dates(&self, file: &Path, commit: &str) -> anyhow::Result<Option<FileDates>> {
        git::file_dates(&self.0, file, commit)
    }

    fn archive_post(&self, post: &Reference) -> anyhow::Result<Vec<PathBuf>> {
        bluesky::archive_post(&self.0, &post.directory, PostUrl::parse(&post.url)?)
    }
}

pub fn settings(cx: &Cx) -> &Settings {
    &cx.context::<Context>().settings
}

pub fn outside(cx: &Cx) -> &Arc<dyn Outside> {
    &cx.context::<Context>().outside
}

/// The commit that is checked out, which dates the site.
#[query]
pub async fn head(cx: &Cx) -> Option<HeadCommit> {
    cx.depends_on(Path::new(git::HEAD));
    outside(cx).head()
}

/// The date that the site gives as its own: that of the checked-out commit, if there is one.
pub async fn generation_date(cx: &Cx) -> DateTime<Utc> {
    let head = cx.get(head()).await;
    head.as_ref()
        .as_ref()
        .map_or(settings(cx).started, |head| head.time)
}
