//! How the graph reaches the world outside it.

use std::{
    fs::File,
    io::{BufRead, BufReader, Error, ErrorKind, Read as _, Result, Seek},
    path::{Path, PathBuf},
    sync::Arc,
};

use chrono::{DateTime, Utc};
use paxsite_content::{
    CONTENT_DIR,
    bluesky::{self, PostUrl},
};
use serde::{Deserialize, Serialize};

use crate::{
    git::{self, FileDates, HeadCommit},
    markdown::Reference,
};

/// Everything the graph reads that isn't an input. Paths are given from the site root.
pub trait Io: Send + Sync + 'static {
    /// The site root, for slow work, which reads its files by itself, and for the cache.
    fn root(&self) -> &Path;

    /// The names of what is in a directory, in no particular order.
    fn list(&self, directory: &Path) -> Result<Vec<String>>;

    fn stamp(&self, file: &Path) -> Result<FileState>;

    fn open(&self, file: &Path) -> Result<Box<dyn Readable>>;

    /// The commit that is checked out, if the site is in a repository.
    fn head(&self) -> Option<HeadCommit>;

    /// When a file was first and last committed as of a commit, if it ever was. Slow: it starts
    /// a process.
    fn commit_dates(&self, file: &Path, commit: &str) -> anyhow::Result<Option<FileDates>>;

    /// Makes sure that a Bluesky post and its media are archived in the directory of the
    /// document that embeds it. If it wasn't, gives the files that now are its archive. Slow.
    fn archive_post(&self, post: &Reference) -> anyhow::Result<Vec<PathBuf>>;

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

/// What the file system says of a file, without opening it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileState {
    pub size: u64,
    pub modified: DateTime<Utc>,
    /// When anything about the file last changed, in seconds and nanoseconds, and its number on
    /// the disk. One file can be given the size and the time of another, but not these. Zero
    /// where the system doesn't have them.
    pub changed: (i64, i64),
    pub number: u64,
}

/// The real world.
pub struct Disk {
    /// The site root.
    pub root: PathBuf,
}

impl Disk {
    /// The site in the current directory. Messages name its files as if they were given from
    /// there.
    pub fn here() -> Self {
        Self { root: ".".into() }
    }
}

impl Io for Disk {
    fn root(&self) -> &Path {
        &self.root
    }

    fn list(&self, directory: &Path) -> Result<Vec<String>> {
        let mut names = Vec::new();
        for entry in std::fs::read_dir(self.root.join(directory))? {
            let entry = entry?;
            let name = entry.file_name().into_string().map_err(|name| {
                let error = format!("the name {name:?} in it is not UTF-8 text");
                Error::new(ErrorKind::InvalidData, error)
            })?;
            if entry.file_type()?.is_symlink() && self.leads_back(directory, &name) {
                let error = format!("the link {name:?} in it leads back to a directory it is in");
                return Err(Error::other(error));
            }
            names.push(name);
        }
        Ok(names)
    }

    fn stamp(&self, file: &Path) -> Result<FileState> {
        let path = self.root.join(file);
        let metadata = std::fs::metadata(&path).map_err(|error| {
            let is_link = path.symlink_metadata().is_ok_and(|link| link.is_symlink());
            // Not a directory if a part of the way there is a file.
            let is_nothing =
                [ErrorKind::NotFound, ErrorKind::NotADirectory].contains(&error.kind());
            match is_nothing && is_link {
                true => Error::other("it is a link that leads nowhere"),
                false => error,
            }
        })?;
        if !metadata.is_file() {
            // Reading a pipe, for one, could take for ever.
            return Err(Error::other("it is not a file"));
        }
        #[cfg(unix)]
        let (changed, number) = {
            use std::os::unix::fs::MetadataExt as _;
            ((metadata.ctime(), metadata.ctime_nsec()), metadata.ino())
        };
        #[cfg(not(unix))]
        let (changed, number) = ((0, 0), 0);
        Ok(FileState {
            size: metadata.len(),
            modified: metadata.modified()?.into(),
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

    fn commit_dates(&self, file: &Path, commit: &str) -> anyhow::Result<Option<FileDates>> {
        git::file_dates(&self.root, file, commit)
    }

    fn archive_post(&self, post: &Reference) -> anyhow::Result<Vec<PathBuf>> {
        let content = self.root.join(CONTENT_DIR);
        let directory = self.root.join(&post.directory);
        let files = bluesky::archive_post(&content, &directory, PostUrl::parse(&post.url)?)?;
        let from_root = |file: PathBuf| Ok(file.strip_prefix(&self.root)?.to_path_buf());
        files.into_iter().map(from_root).collect()
    }
}

// --- Private implementation details ---

impl Disk {
    /// Whether a link in `directory` leads to a directory on the way to it, so that following it
    /// would never end.
    fn leads_back(&self, directory: &Path, link: &str) -> bool {
        let Ok(target) = self.root.join(directory).join(link).canonicalize() else {
            return false;
        };
        directory.ancestors().any(|above| {
            let above = self.root.join(above).canonicalize();
            above.is_ok_and(|above| above == target)
        })
    }
}

#[cfg(all(test, unix))]
mod tests {
    use paxsite_testing::TestDir;
    use std::{
        os::unix::fs::symlink,
        time::{Duration, SystemTime},
    };

    use super::*;

    fn disk(directory: &TestDir) -> Disk {
        Disk {
            root: directory.path().to_path_buf(),
        }
    }

    /// A blocking client, which posts are fetched with, panics if it is made on a thread that
    /// runs async tasks.
    #[tokio::test(flavor = "multi_thread")]
    async fn blocking_work_can_make_a_blocking_client() {
        let limits = paxsite_engine::Limits::all_cores();
        let engine = paxsite_engine::Engine::new((), "".into(), "".into(), limits);
        let client = || reqwest::blocking::Client::builder().build().is_ok();
        assert!(engine.blocking(client).await);
    }

    #[test]
    fn a_file_put_in_place_of_another_is_told_apart() {
        let directory = TestDir::new("replaced");
        let (disk, root) = (disk(&directory), directory.path());
        // From before 1970, which has to be saved like any other time.
        let time = SystemTime::UNIX_EPOCH - Duration::from_millis(1500);
        let write = |name: &str, text: &str| {
            std::fs::write(root.join(name), text).unwrap();
            let file = File::options().write(true).open(root.join(name)).unwrap();
            file.set_modified(time).unwrap();
        };
        write("file", "one");
        let before = disk.stamp(Path::new("file")).unwrap();
        assert_eq!(disk.stamp(Path::new("file")).unwrap(), before);
        let saved = serde_json::to_string(&before).unwrap();
        assert_eq!(serde_json::from_str::<FileState>(&saved).unwrap(), before);

        write("other", "two");
        std::fs::rename(root.join("other"), root.join("file")).unwrap();
        let after = disk.stamp(Path::new("file")).unwrap();
        assert_eq!((after.size, after.modified), (before.size, before.modified));
        assert_ne!(after.number, before.number);
        // Written in place, it keeps its number.
        std::thread::sleep(Duration::from_millis(20));
        write("file", "six");
        let last = disk.stamp(Path::new("file")).unwrap();
        assert_eq!((last.modified, last.number), (after.modified, after.number));
        assert_ne!(last.changed, after.changed);
    }

    #[test]
    fn what_is_neither_a_file_nor_absent_is_an_error() {
        let directory = TestDir::new("odd");
        let (disk, root) = (disk(&directory), directory.path());
        std::fs::write(root.join("file"), "").unwrap();
        for (link, target) in [
            ("gone", "nowhere"),
            ("through", "file/more"),
            ("self", "self"),
        ] {
            symlink(target, root.join(link)).unwrap();
        }
        let socket = std::os::unix::net::UnixListener::bind(root.join("socket")).unwrap();
        for name in ["gone", "through", "self", "socket"] {
            let kind = disk.stamp(Path::new(name)).unwrap_err().kind();
            let absent = [ErrorKind::NotFound, ErrorKind::NotADirectory];
            assert!(!absent.contains(&kind), "{name}: {kind:?}");
        }
        drop(socket);
        let kind = |name: &str| disk.stamp(Path::new(name)).unwrap_err().kind();
        assert_eq!(kind("nothing"), ErrorKind::NotFound);
        assert_eq!(kind("file/more"), ErrorKind::NotADirectory);
    }

    #[test]
    fn links_that_lead_back_are_not_followed() {
        let directory = TestDir::new("loops");
        let (disk, root) = (disk(&directory), directory.path());
        for name in ["a", "b", "c"] {
            std::fs::create_dir(root.join(name)).unwrap();
        }
        symlink("../b", root.join("a/b")).unwrap();
        assert_eq!(disk.list(Path::new("a")).unwrap(), ["b"]);
        assert_eq!(disk.list(Path::new("a/b")).unwrap(), [""; 0]);
        symlink("../a", root.join("b/a")).unwrap();
        assert_eq!(disk.list(Path::new("a")).unwrap(), ["b"]);
        assert!(disk.list(Path::new("a/b")).is_err());
        symlink(".", root.join("c/here")).unwrap();
        assert!(disk.list(Path::new("c")).is_err());
    }
}
