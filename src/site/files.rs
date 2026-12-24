//! What is in files, and when they changed.

use std::{
    collections::HashMap,
    io::Read as _,
    path::{Path, PathBuf},
};

use chrono::DateTime;
use paxsite_engine::{Cx, Input, Level, Query, Source};
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};

use super::{
    inputs::{Dir, EntryKind, FileStamp, Head, Stamp},
    io::{FileState, SiteIo},
};
use crate::{artifacts::hex, git::FileDates};

/// The text of a file, or why there is none.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Text(pub PathBuf);

impl Query for Text {
    type Output = Result<String, String>;

    async fn run(self, cx: Cx<Self>) -> Self::Output {
        if cx.input(Stamp(self.0.clone())).is_none() {
            return Err("there is no such file".to_string());
        }
        let contents = (cx.io::<SiteIo>().read(&self.0)).map_err(|e| e.to_string())?;
        String::from_utf8(contents).map_err(|_| "the file is not UTF-8 text".to_string())
    }
}

/// The SHA-256 of a file in hexadecimal, or `None` if it can't be read.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct FileHash(pub PathBuf);

impl Query for FileHash {
    type Output = Option<String>;

    async fn run(self, cx: Cx<Self>) -> Self::Output {
        let stamp = cx.input(Stamp(self.0.clone()))?;
        if let Some(known) = known(&cx, &self.0, *stamp) {
            return Some(known.hash);
        }
        let io = SiteIo::clone(cx.io());
        // Media can be large.
        cx.blocking(move || {
            let mut file = io.open(&self.0).ok()?;
            let mut hasher = Sha256::new();
            let mut buffer = vec![0; 1 << 16];
            loop {
                match file.read(&mut buffer).ok()? {
                    0 => return Some(hex(&hasher.finalize())),
                    read => hasher.update(&buffer[..read]),
                }
            }
        })
        .await
    }
}

/// Every file under a directory.
pub fn files_in<Q: Query>(cx: &Cx<Q>, directory: &Path) -> Vec<PathBuf> {
    let entries = cx.input(Dir(directory.to_path_buf())).unwrap_or_default();
    let mut files = Vec::new();
    for (name, kind) in entries.iter() {
        let path = directory.join(name);
        match kind {
            EntryKind::Directory => files.extend(files_in(cx, &path)),
            EntryKind::File => files.push(path),
        }
    }
    files
}

/// What [`sources`] reads, for the queries that call it.
pub const SOURCES_LEVEL: Level = Level::above(&[FileHash::LEVEL]);

/// Files for slow work to read. One that isn't there is only an error once it is read.
pub async fn sources<Q: Query>(cx: &Cx<Q>, paths: Vec<PathBuf>) -> Vec<Source> {
    let hashes = cx.all(paths.iter().cloned().map(FileHash)).await;
    paths
        .into_iter()
        .zip(hashes)
        .map(|(path, hash)| Source {
            path,
            hash: Option::clone(&hash).unwrap_or_default(),
        })
        .collect()
}

/// The width and height of an image, or `None` if it isn't one.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ImageSize(pub PathBuf);

impl Query for ImageSize {
    type Output = Option<(u32, u32)>;

    async fn run(self, cx: Cx<Self>) -> Self::Output {
        let format = image::ImageFormat::from_path(&self.0).ok()?;
        let stamp = cx.input(Stamp(self.0.clone()))?;
        if let Some(known) = known(&cx, &self.0, *stamp) {
            return known.image_size;
        }
        // Only its first bytes are read.
        let file = cx.io::<SiteIo>().open(&self.0).ok()?;
        image::ImageReader::with_format(file, format)
            .into_dimensions()
            .ok()
    }
}

/// What was found out about files in earlier runs, so that hundreds of megabytes of media need
/// not be read again. Set once, after the first scan.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct HashIndex;

impl Input for HashIndex {
    type Value = KnownFiles;
}

/// What was found out about a file in an earlier run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KnownFile {
    pub file: FileState,
    pub hash: String,
    /// See [`ImageSize`].
    pub image_size: Option<(u32, u32)>,
}

pub type KnownFiles = HashMap<PathBuf, KnownFile>;

/// When a file was first and last committed, or `None` if it never was, or why Git can't say. An
/// edit doesn't change that, so it only asks again for a new commit.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct GitDates(pub PathBuf);

impl Query for GitDates {
    type Output = Result<Option<FileDates>, String>;

    async fn run(self, cx: Cx<Self>) -> Self::Output {
        // Not whatever is checked out by now, which can be something else for a moment.
        let Some(commit) = cx.input(Head) else {
            return Ok(None);
        };
        let (io, path) = (SiteIo::clone(cx.io()), self.0.clone());
        let dates = cx.blocking(move || io.commit_dates(&path, &commit.id));
        dates.await.map_err(|error| {
            // Read only now, so that saving the file is enough to ask again.
            cx.input(Stamp(self.0));
            format!("{error:#}")
        })
    }
}

/// When a file was first and last committed. For one that never was, both are when it was
/// last modified, and also while Git can't say, which is an error of the site.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Dates(pub PathBuf);

impl Query for Dates {
    type Output = FileDates;
    const LEVEL: Level = Level::above(&[GitDates::LEVEL]);

    async fn run(self, cx: Cx<Self>) -> Self::Output {
        if let Ok(Some(dates)) = &*cx.get(GitDates(self.0.clone())).await {
            return *dates;
        }
        let modified = cx.input(Stamp(self.0)).map(|stamp| stamp.file.modified);
        let modified = modified.unwrap_or(DateTime::UNIX_EPOCH);
        FileDates {
            first_commit: modified,
            last_commit: modified,
        }
    }
}

// --- Private implementation details ---

/// What the index says of a file, if the file is still as it was then. A file that has been
/// reported as changed may only look the same.
fn known<Q: Query>(cx: &Cx<Q>, path: &Path, stamp: FileStamp) -> Option<KnownFile> {
    let index = cx.input(HashIndex)?;
    let known = index.get(path)?;
    (stamp.reports == 0 && known.file == stamp.file).then(|| known.clone())
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::site::testing::{TestSite, settings};

    /// Git can have moved on already, or be about to come back.
    #[tokio::test(flavor = "multi_thread")]
    async fn dates_are_those_of_the_commit_the_site_knows_of() {
        let site = TestSite::fixture();
        let note = PathBuf::from("content/notes/Projects/Engine.md");
        let before = site.get(GitDates(note.clone())).await.unwrap().unwrap();
        let site = TestSite::with(Arc::clone(site.io()), settings(true));
        site.io().commit(9);
        assert_eq!(site.get(GitDates(note.clone())).await, Ok(Some(before)));
        site.rescan_head();
        let after = site.get(GitDates(note)).await.unwrap().unwrap();
        assert_eq!(after.first_commit, before.first_commit);
        assert!(after.last_commit > before.last_commit);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn editing_a_committed_file_does_not_ask_git() {
        let site = TestSite::of(&[("content/a.md", "one"), ("content/b.md", "one")]);
        site.io().commit(1);
        site.rescan_head();
        let path = PathBuf::from("content/a.md");
        let committed = site.get(Dates(path.clone())).await;
        site.ran();

        site.io().write(&path, "two");
        site.rescan([path.clone()]);
        assert_eq!(site.get(Dates(path.clone())).await, committed);
        assert_eq!(site.ran().names(), [""; 0]);

        site.io().commit(2);
        site.rescan_head();
        let dates = site.get(Dates(path)).await;
        assert_eq!(dates.first_commit, committed.first_commit);
        assert!(dates.last_commit > committed.last_commit);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn uncommitted_files_are_dated_by_their_modification() {
        let site = TestSite::of(&[("content/a.md", "one")]);
        let path = PathBuf::from("content/a.md");
        let before = site.get(Dates(path.clone())).await;
        site.io().write(&path, "two");
        site.rescan([path.clone()]);
        let after = site.get(Dates(path)).await;
        assert!(after.first_commit > before.first_commit);
        assert_eq!(after.first_commit, after.last_commit);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn known_files_are_not_read_until_they_change() {
        let site = TestSite::of(&[("static/a.txt", "one")]);
        let path = PathBuf::from("static/a.txt");
        let hash = site.get(FileHash(path.clone())).await.unwrap();
        assert!(hash.starts_with("7692c3ad"));

        let stamp = site.engine().input(&Stamp(path.clone())).unwrap();
        let known = KnownFile {
            file: stamp.file,
            hash: "remembered".into(),
            image_size: None,
        };
        let known = KnownFiles::from([(path.clone(), known)]);
        site.engine().edit(|edit| edit.set(HashIndex, known));
        assert_eq!(
            site.get(FileHash(path.clone())).await.as_deref(),
            Some("remembered")
        );
        // Reported, though nothing about it looks different.
        site.rescan([path.clone()]);
        assert_eq!(site.get(FileHash(path)).await, Some(hash));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn files_that_cannot_be_read_say_why() {
        let site = TestSite::of(&[]);
        site.io().write("static/bytes", [0xff, 0xfe]);
        site.rescan(["static/bytes".into()]);
        assert_eq!(
            site.get(Text("static/bytes".into())).await,
            Err("the file is not UTF-8 text".to_string())
        );
        let gone = PathBuf::from("static/gone.png");
        assert!(site.get(Text(gone.clone())).await.is_err());
        assert_eq!(site.get(FileHash(gone.clone())).await, None);
        assert_eq!(site.get(ImageSize(gone)).await, None);
    }
}
