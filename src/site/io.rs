//! How the graph reaches the world outside it.

use std::{
    fs::File,
    io::{BufRead, BufReader, Read as _, Result, Seek},
    path::{Path, PathBuf},
    sync::Arc,
    time::SystemTime,
};

use paxsite_content::{CONTENT_DIR, FileDates, bluesky::ensure_posts_cached};

use super::inputs::{EntryKind, HeadCommit};
use crate::{git, resolved::Reference};

/// Everything the graph reads that isn't an input. Paths are given from the site root.
pub trait Io: Send + Sync + 'static {
    /// A directory's entries, in no particular order. Links count as what they point to.
    fn list(&self, directory: &Path) -> Result<Vec<(String, EntryKind)>>;

    /// A file's size and when it was last modified.
    fn stamp(&self, file: &Path) -> Result<(u64, SystemTime)>;

    fn open(&self, file: &Path) -> Result<Box<dyn Readable>>;

    /// The commit that is checked out, if the site is in a repository.
    fn head(&self) -> Option<HeadCommit>;

    /// When a file was first and last committed, if it ever was. Slow: it starts a process.
    fn commit_dates(&self, file: &Path) -> Option<FileDates>;

    /// Makes sure that a Bluesky post and its media are archived in the directory of the
    /// document that embeds it, and fetches what isn't. Slow.
    fn archive_post(&self, post: &Reference) -> anyhow::Result<()>;

    fn read(&self, file: &Path) -> Result<Vec<u8>> {
        let mut contents = Vec::new();
        self.open(file)?.read_to_end(&mut contents)?;
        Ok(contents)
    }
}

pub trait Readable: BufRead + Seek + Send {}
impl<T: BufRead + Seek + Send> Readable for T {}

/// What the site's engine is made with, for queries to reach through `cx.io()`.
#[derive(Clone)]
pub struct SiteIo(pub Arc<dyn Io>);

impl std::ops::Deref for SiteIo {
    type Target = dyn Io;
    fn deref(&self) -> &Self::Target {
        &*self.0
    }
}

/// The real world.
pub struct Disk {
    /// The site root.
    pub root: PathBuf,
}

impl Io for Disk {
    fn list(&self, directory: &Path) -> Result<Vec<(String, EntryKind)>> {
        let mut entries = Vec::new();
        for entry in std::fs::read_dir(self.root.join(directory))? {
            let entry = entry?;
            let kind = entry.file_type()?;
            // A link that leads nowhere is not there.
            let kind = match kind.is_symlink() {
                true => match std::fs::metadata(entry.path()) {
                    Ok(metadata) => metadata.file_type(),
                    Err(_) => continue,
                },
                false => kind,
            };
            let kind = match kind.is_dir() {
                true => EntryKind::Directory,
                false => EntryKind::File,
            };
            if let Ok(name) = entry.file_name().into_string() {
                entries.push((name, kind));
            }
        }
        Ok(entries)
    }

    fn stamp(&self, file: &Path) -> Result<(u64, SystemTime)> {
        let metadata = std::fs::metadata(self.root.join(file))?;
        Ok((metadata.len(), metadata.modified()?))
    }

    fn open(&self, file: &Path) -> Result<Box<dyn Readable>> {
        Ok(Box::new(BufReader::new(File::open(self.root.join(file))?)))
    }

    fn head(&self) -> Option<HeadCommit> {
        git::head(&self.root)
    }

    fn commit_dates(&self, file: &Path) -> Option<FileDates> {
        git::file_dates(&self.root, file)
    }

    fn archive_post(&self, post: &Reference) -> anyhow::Result<()> {
        let content = self.root.join(CONTENT_DIR);
        let directory = self.root.join(&post.directory);
        ensure_posts_cached(&content, &[(post.url.clone(), directory)])?;
        Ok(())
    }
}
