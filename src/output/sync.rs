//! Makes a directory hold exactly the files it is meant to, and writes only those that differ.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs::File,
    io::{ErrorKind, Read},
    path::{Component, Path, PathBuf},
    sync::Arc,
};

use anyhow::Context as _;
use futures_util::future::join_all;
use sha2::{Digest as _, Sha256};

use crate::artifacts;

/// Everything that a directory should hold.
pub struct Files {
    /// What the paths of copies start from.
    root: PathBuf,
    /// By their paths in the directory.
    contents: BTreeMap<PathBuf, Contents>,
    /// The directories that the files are in, each after its parent.
    directories: BTreeSet<PathBuf>,
}

/// The work on one file, which waits for the disk. Returns whether the file had to be written.
pub type Work = Box<dyn FnOnce() -> anyhow::Result<bool> + Send>;

impl Files {
    /// `contents` are by path in the directory, and the paths of copies start from `root`. Fails if
    /// a path leads out of the directory, or is both a file and a directory.
    pub fn new(root: &Path, contents: BTreeMap<PathBuf, Contents>) -> anyhow::Result<Self> {
        Ok(Self {
            root: root.to_path_buf(),
            directories: directories_of(&contents)?,
            contents,
        })
    }

    /// Makes `directory` hold these files, and deletes everything else in it except a file called
    /// `kept` at its top. A file that is already right is left alone. `blocking` runs the work on
    /// each file. When this returns, all of that work has ended, even if some of it failed. If any
    /// did, nothing is deleted.
    ///
    /// Whatever is in a file's place is replaced and never written through, since it could be a
    /// symlink to a source.
    pub async fn write_to(
        self,
        directory: &Path,
        kept: &str,
        blocking: impl AsyncFn(Work) -> anyhow::Result<bool>,
    ) -> anyhow::Result<Written> {
        for inside in &self.directories {
            create_directory(&directory.join(inside))?;
        }
        let files = Arc::new(self);
        let writes = files.contents.keys().map(|path| {
            let (files, path, full) = (Arc::clone(&files), path.clone(), directory.join(path));
            blocking(Box::new(move || {
                write_file(&full, &files.contents[&path], &files.root)
            }))
        });
        let written: anyhow::Result<Vec<_>> = join_all(writes).await.into_iter().collect();
        Ok(Written {
            written: written?.into_iter().filter(|written| *written).count(),
            deleted: files.delete_others(directory, Path::new(""), kept)?,
        })
    }
}

#[derive(Debug, Clone)]
pub enum Contents {
    Text(String),
    /// A copy of one of the site's own files.
    Copy {
        /// From the site root.
        path: PathBuf,
        /// Its SHA-256 when the site was checked. If the file has changed since, writing the copy
        /// fails.
        hash: String,
    },
    /// A copy of a file that was made for the site, which can be anywhere.
    Made(PathBuf),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Written {
    pub written: usize,
    pub deleted: usize,
}

// --- Private implementation details ---

fn directories_of(files: &BTreeMap<PathBuf, Contents>) -> anyhow::Result<BTreeSet<PathBuf>> {
    let mut directories = BTreeSet::new();
    for path in files.keys() {
        let mut parts = path.components();
        anyhow::ensure!(
            parts.all(|part| matches!(part, Component::Normal(_))),
            "{path:?} is not a path inside the site"
        );
        let above = path.ancestors().skip(1);
        directories.extend(
            above
                .filter(|path| *path != Path::new(""))
                .map(Path::to_path_buf),
        );
    }
    for path in &directories {
        anyhow::ensure!(
            !files.contains_key(path),
            "the site has both a file and a directory at {path:?}"
        );
    }
    Ok(directories)
}

/// Makes a directory at `path`, in place of anything else there.
fn create_directory(path: &Path) -> anyhow::Result<()> {
    match path.symlink_metadata() {
        Ok(metadata) if metadata.is_dir() => return Ok(()),
        Ok(_) => remove(path)?,
        Err(error) if error.kind() == ErrorKind::NotFound => {}
        Err(error) => return Err(error).with_context(|| format!("failed to look at {path:?}")),
    }
    std::fs::create_dir(path).with_context(|| format!("failed to create {path:?}"))
}

/// Writes a file, in place of anything else there. Returns `false` if it was already right.
fn write_file(path: &Path, contents: &Contents, root: &Path) -> anyhow::Result<bool> {
    let context = || format!("failed to write {path:?}");
    let existing = path.symlink_metadata().ok();
    if let Some(existing) = &existing
        && existing.is_file()
        && holds(path, existing.len(), contents, root).with_context(context)?
    {
        return Ok(false);
    }

    // Write beside it and then rename, since a rename replaces a symlink and doesn't follow it. The
    // temporary name has a hash in it because the file's own name can already be as long as the
    // system allows.
    let name = path.file_name().context("a file has a name")?;
    let name = &artifacts::sha256(name.as_encoded_bytes())[..16];
    let temporary = path.with_file_name(format!("{TEMPORARY}{name}"));
    if temporary.symlink_metadata().is_ok() {
        remove(&temporary)?;
    }
    let written = contents.open(root).and_then(|source| match source {
        Opened::Text(text) => std::fs::write(&temporary, text).with_context(context),
        // The copy doesn't get the source's permissions, which say who can edit the source.
        Opened::File(mut source) => {
            let mut file = File::create(&temporary).with_context(context)?;
            std::io::copy(&mut source, &mut file).with_context(context)?;
            source.finish()
        }
    });
    if written.is_err() {
        let _ = std::fs::remove_file(&temporary);
    }
    written?;
    if existing.is_some_and(|existing| existing.is_dir()) {
        remove(path)?;
    }
    std::fs::rename(&temporary, path).with_context(context)?;
    Ok(true)
}

/// The start of the name of a file that is being written.
const TEMPORARY: &str = ".paxsite-new-";

/// `size` is that of the file at `path`.
fn holds(path: &Path, size: u64, contents: &Contents, root: &Path) -> anyhow::Result<bool> {
    let mut file = File::open(path)?;
    match contents.open(root)? {
        Opened::Text(text) => {
            Ok(size == text.len() as u64 && same(&mut file, &mut text.as_bytes())?)
        }
        Opened::File(mut source) => {
            if size != source.file.metadata()?.len() || !same(&mut file, &mut source)? {
                return Ok(false);
            }
            source.finish()?;
            Ok(true)
        }
    }
}

impl Contents {
    fn open(&self, root: &Path) -> anyhow::Result<Opened<'_>> {
        let (name, path, hash) = match self {
            Self::Text(text) => return Ok(Opened::Text(text)),
            Self::Copy { path, hash } => (path, &root.join(path), Some(hash.as_str())),
            Self::Made(path) => (path, path, None),
        };
        Ok(Opened::File(Source {
            name,
            hash,
            file: File::open(path).with_context(|| format!("failed to read {name:?}"))?,
            hasher: Sha256::new(),
        }))
    }
}

enum Opened<'a> {
    Text(&'a str),
    File(Source<'a>),
}

/// A file that is hashed as it is read.
struct Source<'a> {
    /// What error messages call it.
    name: &'a Path,
    /// The hash that it must have. `None` for a file that was made for the site, which nobody
    /// edits.
    hash: Option<&'a str>,
    file: File,
    hasher: Sha256,
}

impl Source<'_> {
    /// Checks the hash of what was read, which has to be the whole file by now.
    fn finish(self) -> anyhow::Result<()> {
        let is_right = |hash| artifacts::hex(&self.hasher.finalize()) == hash;
        anyhow::ensure!(
            self.hash.is_none_or(is_right),
            "{:?} changed while the site was being built",
            self.name
        );
        Ok(())
    }
}

impl Read for Source<'_> {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        let read = self.file.read(buffer)?;
        self.hasher.update(&buffer[..read]);
        Ok(read)
    }
}

fn same(a: &mut impl Read, b: &mut impl Read) -> std::io::Result<bool> {
    let (mut in_a, mut in_b) = (vec![0; CHUNK], vec![0; CHUNK]);
    loop {
        let read = read_chunk(a, &mut in_a)?;
        if read != read_chunk(b, &mut in_b)? || in_a[..read] != in_b[..read] {
            return Ok(false);
        }
        if read < CHUNK {
            return Ok(true);
        }
    }
}

const CHUNK: usize = 1 << 16;

/// Fills `buffer`, unless the file ends first. Returns how much was read.
fn read_chunk(from: &mut impl Read, buffer: &mut [u8]) -> std::io::Result<usize> {
    let mut filled = 0;
    while filled < buffer.len() {
        match from.read(&mut buffer[filled..]) {
            Ok(0) => break,
            Ok(read) => filled += read,
            Err(error) if error.kind() == ErrorKind::Interrupted => {}
            Err(error) => return Err(error),
        }
    }
    Ok(filled)
}

impl Files {
    /// Deletes everything in `directory` that isn't one of these files, or a file called `kept` at
    /// its top. `inside` is the path in it to start from. Returns how many files were deleted.
    fn delete_others(&self, directory: &Path, inside: &Path, kept: &str) -> anyhow::Result<usize> {
        let full = directory.join(inside);
        let mut deleted = 0;
        for entry in std::fs::read_dir(&full).with_context(|| format!("failed to read {full:?}"))? {
            let entry = entry?;
            let path = inside.join(entry.file_name());
            // The entry's own type: a symlink to a directory is removed, not followed.
            if entry.file_type()?.is_dir() {
                deleted += self.delete_others(directory, &path, kept)?;
                if !self.directories.contains(&path) {
                    remove(&directory.join(path))?;
                }
            } else if !self.contents.contains_key(&path) && path != Path::new(kept) {
                remove(&directory.join(path))?;
                deleted += 1;
            }
        }
        Ok(deleted)
    }
}

/// Removes whatever is at `path`, without following it if it is a symlink.
fn remove(path: &Path) -> anyhow::Result<()> {
    path.symlink_metadata()
        .and_then(|metadata| match metadata.is_dir() {
            true => std::fs::remove_dir_all(path),
            false => std::fs::remove_file(path),
        })
        .with_context(|| format!("failed to remove {path:?}"))
}

#[cfg(test)]
#[allow(clippy::disallowed_methods)]
mod tests {
    use paxsite_testing::TestDir;

    use super::*;

    /// A directory to write to, and a site to copy from.
    struct Output {
        directory: TestDir,
    }

    impl Output {
        fn new() -> Self {
            let output = Self {
                directory: TestDir::new("sync"),
            };
            std::fs::create_dir_all(output.site("content")).unwrap();
            std::fs::create_dir(output.path()).unwrap();
            output
        }

        fn path(&self) -> PathBuf {
            self.directory.path().join("out")
        }

        fn site(&self, name: &str) -> PathBuf {
            self.directory.path().join("site").join(name)
        }

        /// A copy of the site's file of this name, as it is now.
        fn copy(&self, name: &str) -> Contents {
            Contents::Copy {
                path: name.into(),
                hash: artifacts::sha256(&std::fs::read(self.site(name)).unwrap()),
            }
        }
    }

    /// Returns how many files were written and deleted.
    async fn write(output: &Output, files: &[(&str, &str)]) -> [usize; 2] {
        let files = files.iter().map(|(path, text)| {
            let contents = Contents::Text(text.to_string());
            (path.into(), contents)
        });
        write_all(output, files.collect()).await.unwrap()
    }

    async fn write_all(
        output: &Output,
        files: BTreeMap<PathBuf, Contents>,
    ) -> anyhow::Result<[usize; 2]> {
        let files = Files::new(&output.site(""), files)?;
        let blocking = async |work: Work| tokio::task::spawn_blocking(work).await.unwrap();
        let Written { written, deleted } = files.write_to(&output.path(), "", blocking).await?;
        Ok([written, deleted])
    }

    #[tokio::test]
    async fn only_what_differs_is_written() {
        let output = Output::new();
        let read = |path: &str| std::fs::read_to_string(output.path().join(path)).unwrap();
        let files = [
            ("a.html", "one"),
            ("b/c/d.html", "two"),
            ("b/e.html", "three"),
        ];
        assert_eq!(write(&output, &files).await, [3, 0]);
        assert_eq!(write(&output, &files).await, [0, 0]);

        // One change keeps the length of its file, and the other doesn't.
        let files = [
            ("a.html", "eno"),
            ("b/c/d.html", "twofold"),
            ("b/e.html", "three"),
        ];
        assert_eq!(write(&output, &files).await, [2, 0]);
        assert_eq!(
            (read("a.html"), read("b/c/d.html")),
            ("eno".into(), "twofold".into())
        );
        assert_eq!(write(&output, &files[..1]).await, [0, 2]);
        assert!(!output.path().join("b").exists());
    }

    #[tokio::test]
    async fn copies_are_compared_to_the_end() {
        let output = Output::new();
        let source = output.site("source");
        let files = || BTreeMap::from([("copy".into(), output.copy("source"))]);
        let mut contents = vec![0; 3 * CHUNK];
        std::fs::write(&source, &contents).unwrap();
        assert_eq!(write_all(&output, files()).await.unwrap(), [1, 0]);
        assert_eq!(write_all(&output, files()).await.unwrap(), [0, 0]);
        *contents.last_mut().unwrap() = 1;
        std::fs::write(&source, &contents).unwrap();
        assert_eq!(write_all(&output, files()).await.unwrap(), [1, 0]);
        assert_eq!(std::fs::read(output.path().join("copy")).unwrap(), contents);
    }

    /// Neither depends on the working directory, which for these tests isn't the site.
    #[tokio::test]
    async fn copies_are_from_the_site_and_made_files_from_anywhere() {
        let output = Output::new();
        std::fs::write(output.site("content/a"), "from the site").unwrap();
        let made = output.directory.path().join("made");
        std::fs::write(&made, "from elsewhere").unwrap();
        let files = [
            ("a".into(), output.copy("content/a")),
            ("b".into(), Contents::Made(made)),
        ];
        write_all(&output, files.into()).await.unwrap();
        let read = |name: &str| std::fs::read_to_string(output.path().join(name)).unwrap();
        assert_eq!(
            (read("a"), read("b")),
            ("from the site".into(), "from elsewhere".into())
        );
    }

    /// `public/` can hold links that an earlier version of the builder left there, which lead
    /// to the sources.
    #[cfg(unix)]
    #[tokio::test]
    async fn symlink_is_replaced_not_followed() {
        use std::os::unix::fs::symlink;

        let output = Output::new();
        let sources = output.site("content");
        std::fs::write(sources.join("same"), "text").unwrap();
        std::fs::write(sources.join("source"), "source").unwrap();
        std::fs::create_dir(sources.join("folder")).unwrap();
        std::fs::write(sources.join("folder/kept"), "kept").unwrap();
        let link = |to: &str, name: &str| symlink(sources.join(to), output.path().join(name));
        link("same", "same").unwrap();
        link("source", "changed").unwrap();
        link("folder", "folder").unwrap();
        link("folder", "unused").unwrap();

        let files = [
            ("same", "text"),
            ("changed", "text"),
            ("folder/new", "text"),
        ];
        write(&output, &files).await;
        for (path, text) in files {
            let path = output.path().join(path);
            assert!(path.symlink_metadata().unwrap().is_file());
            assert_eq!(std::fs::read_to_string(path).unwrap(), text);
        }
        assert!(output.path().join("unused").symlink_metadata().is_err());
        assert_eq!(
            std::fs::read_to_string(sources.join("source")).unwrap(),
            "source"
        );
        let folder = std::fs::read_dir(sources.join("folder")).unwrap();
        assert_eq!(folder.count(), 1);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn dangling_symlink_is_replaced() {
        let output = Output::new();
        let gone = output.site("content/gone");
        let temporary = format!("{TEMPORARY}{}", &artifacts::sha256(b"file")[..16]);
        for name in ["file", "directory", &temporary] {
            std::os::unix::fs::symlink(&gone, output.path().join(name)).unwrap();
        }
        write(&output, &[("file", "a"), ("directory/file", "b")]).await;
        assert!(!gone.exists());
        assert!(output.path().join(temporary).symlink_metadata().is_err());
        assert_eq!(
            std::fs::read(output.path().join("directory/file")).unwrap(),
            b"b"
        );
    }

    #[tokio::test]
    async fn file_and_directory_swap() {
        let output = Output::new();
        write(&output, &[("a", "file"), ("b/c/d", "file")]).await;
        write(&output, &[("a/b", "file"), ("b", "file")]).await;
        assert_eq!(std::fs::read(output.path().join("a/b")).unwrap(), b"file");
        assert_eq!(std::fs::read(output.path().join("b")).unwrap(), b"file");

        for outside in ["../out", "/out", "a/../../out"] {
            let files = [(outside.into(), Contents::Text(String::new()))];
            assert!(write_all(&output, files.into()).await.is_err(), "{outside}");
        }
        assert_eq!(std::fs::read(output.path().join("b")).unwrap(), b"file");

        // A path can't be both a file and a directory. Nothing is touched if one is.
        let both = [("a", "one"), ("a/b", "two")]
            .map(|(path, text)| (PathBuf::from(path), Contents::Text(text.to_string())));
        assert!(write_all(&output, both.into()).await.is_err());
        assert_eq!(std::fs::read(output.path().join("a/b")).unwrap(), b"file");
    }

    #[tokio::test]
    async fn long_names_are_written() {
        let output = Output::new();
        let name = "n".repeat(255);
        assert_eq!(write(&output, &[(&name, "text")]).await, [1, 0]);
        assert_eq!(write(&output, &[(&name, "other")]).await, [1, 0]);
    }

    #[tokio::test]
    async fn a_source_that_changed_since_it_was_checked_is_not_published() {
        let output = Output::new();
        let source = output.site("source");
        std::fs::write(&source, "whole").unwrap();
        let files = BTreeMap::from([("copy".into(), output.copy("source"))]);
        write_all(&output, files.clone()).await.unwrap();
        let read = || std::fs::read_to_string(output.path().join("copy")).unwrap();

        // Even if the output already holds the source's new text.
        for (now, before) in [("wh", "whole"), ("wh", "wh")] {
            std::fs::write(&source, now).unwrap();
            std::fs::write(output.path().join("copy"), before).unwrap();
            let error = write_all(&output, files.clone()).await.unwrap_err();
            let expected = "\"source\" changed while the site was being built";
            assert!(format!("{error:#}").ends_with(expected), "{error:#}");
            assert_eq!(read(), before);
        }
        // No temporary file is left either.
        let left = std::fs::read_dir(output.path()).unwrap();
        assert_eq!(left.count(), 1);
    }

    /// Another build can use the directory as soon as this one has ended, so nothing may still be
    /// writing to it. The old files stay, because the new site isn't complete.
    #[tokio::test(flavor = "multi_thread")]
    async fn nothing_is_written_after_a_failure_or_deleted() {
        let output = Output::new();
        write(&output, &[("old", "text")]).await;
        let mut files: BTreeMap<_, _> = (0..500)
            .map(|n| (format!("{n}").into(), Contents::Text("text".repeat(5000))))
            .collect();
        let gone = Contents::Copy {
            path: "gone".into(),
            hash: String::new(),
        };
        files.insert("0 gone".into(), gone);
        assert!(write_all(&output, files).await.is_err());
        let names = || -> BTreeSet<_> {
            let entries = std::fs::read_dir(output.path()).unwrap();
            entries.map(|entry| entry.unwrap().file_name()).collect()
        };
        let after = names();
        std::thread::sleep(std::time::Duration::from_millis(200));
        assert_eq!(names(), after);
        assert!(after.contains(std::ffi::OsStr::new("old")));
        assert_eq!(after.len(), 501);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_copy_does_not_have_the_permissions_of_its_source() {
        use std::os::unix::fs::PermissionsExt as _;

        let output = Output::new();
        let source = output.site("private");
        std::fs::write(&source, "text").unwrap();
        std::fs::set_permissions(&source, std::fs::Permissions::from_mode(0o400)).unwrap();
        let files = BTreeMap::from([("copy".into(), output.copy("private"))]);
        write_all(&output, files).await.unwrap();
        let mode = output.path().join("copy").metadata().unwrap().permissions();
        assert_ne!(mode.mode() & 0o777, 0o400);
    }

    #[tokio::test]
    async fn the_file_to_keep_is_kept_and_not_counted() {
        let output = Output::new();
        for name in ["kept", "other", "inside/kept"] {
            let path = output.path().join(name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, "").unwrap();
        }
        let (root, out) = (output.site(""), output.path());
        let files = Files::new(&root, BTreeMap::new()).unwrap();
        let written = files.write_to(&out, "kept", async |work: Work| work());
        let expected = Written {
            written: 0,
            deleted: 2,
        };
        assert_eq!(written.await.unwrap(), expected);
        assert!(output.path().join("kept").exists());
    }
}
