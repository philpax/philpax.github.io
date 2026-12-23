//! How the graph reaches the world outside it.

use std::{
    fs::File,
    io::{BufRead, BufReader, Error, ErrorKind, Read as _, Result, Seek},
    path::{Path, PathBuf},
    sync::Arc,
};

use paxsite_content::{CONTENT_DIR, FileDates, bluesky::ensure_posts_cached};

use super::inputs::{EntryKind, FileState, HeadCommit};
use crate::{git, resolved::Reference};

/// Everything the graph reads that isn't an input. Paths are given from the site root.
pub trait Io: Send + Sync + 'static {
    /// A directory's entries, in no particular order. Links count as what they point to, and as
    /// files if that is nothing.
    fn list(&self, directory: &Path) -> Result<Vec<(String, EntryKind)>>;

    fn stamp(&self, file: &Path) -> Result<FileState>;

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
            let is_directory = match kind.is_symlink() {
                true => std::fs::metadata(entry.path()).is_ok_and(|target| target.is_dir()),
                false => kind.is_dir(),
            };
            let kind = match is_directory {
                true => EntryKind::Directory,
                false => EntryKind::File,
            };
            let name = entry.file_name().into_string().map_err(|name| {
                let error = format!("the name {name:?} in it is not UTF-8 text");
                Error::new(ErrorKind::InvalidData, error)
            })?;
            entries.push((name, kind));
        }
        Ok(entries)
    }

    fn stamp(&self, file: &Path) -> Result<FileState> {
        let path = self.root.join(file);
        let metadata = std::fs::metadata(&path).map_err(|error| {
            let is_link = path.symlink_metadata().is_ok_and(|link| link.is_symlink());
            match error.kind() == ErrorKind::NotFound && is_link {
                true => Error::other("it is a link that leads nowhere"),
                false => error,
            }
        })?;
        #[cfg(unix)]
        let (changed, number) = {
            use std::os::unix::fs::MetadataExt as _;
            ((metadata.ctime(), metadata.ctime_nsec()), metadata.ino())
        };
        #[cfg(not(unix))]
        let (changed, number) = ((0, 0), 0);
        Ok(FileState {
            size: metadata.len(),
            modified: metadata.modified()?,
            changed,
            number,
        })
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
