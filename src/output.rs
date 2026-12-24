//! The output directory: which directories the builder may delete from, and making one hold
//! exactly the site.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{File, TryLockError},
    io::{ErrorKind, Read},
    path::{Component, Path, PathBuf},
    sync::Arc,
};

use anyhow::Context as _;
use futures_util::future::join_all;
use paxsite_engine::Engine;
use sha2::{Digest as _, Sha256};

use crate::{
    artifacts,
    layout::{OUTPUT, ROOTS, source_directories},
};

/// Marks a directory the builder created, or claimed while it was empty. It is not part
/// of the site, but it is kept.
pub const MARKER: &str = ".paxsite-output";

/// A directory the builder may write to and delete from.
#[derive(Debug, PartialEq, Eq)]
pub struct OutputDir {
    /// The site's, with no symlinks in it. Copies are given from here.
    root: PathBuf,
    path: PathBuf,
    /// Whether it is the site's own `public/`, which has no [`MARKER`].
    is_public: bool,
}

/// Checks that the builder may own `out`, without writing anything. `root` is the site's.
///
/// The builder deletes whatever it did not write, so it refuses any directory that holds
/// the site or its sources, and any that it cannot tell is its own: one that is not empty,
/// is not the site's `public/` and has no [`MARKER`]. It also refuses a `root` that is not
/// the site's, since another project's `public/` is not the builder's.
pub fn claim_directory(root: &Path, out: &Path) -> anyhow::Result<OutputDir> {
    let root = root
        .canonicalize()
        .with_context(|| format!("failed to find the site root {root:?}"))?;
    // Some of them would not do: a Hugo site has `content`, `static` and `assets` too.
    if let Some(missing) = ROOTS.iter().find(|name| !root.join(name).is_dir()) {
        anyhow::bail!("{root:?} is not the site's root: it has no {missing}");
    }
    let path = resolve(&root.join(out))?;

    anyhow::ensure!(
        !root.starts_with(&path),
        "refusing to build into {path:?}: it contains the site"
    );
    for source in source_directories().into_iter().chain([".git"]) {
        let directory = root.join(source);
        anyhow::ensure!(
            !path.starts_with(directory.canonicalize().unwrap_or(directory)),
            "refusing to build into {path:?}: it is inside {source}/"
        );
    }

    if path == root.join(OUTPUT) {
        anyhow::ensure!(
            path.is_dir() || !path.exists(),
            "{path:?} is not a directory"
        );
        return Ok(OutputDir {
            root,
            path,
            is_public: true,
        });
    }

    match std::fs::read_dir(&path) {
        Ok(mut entries) => anyhow::ensure!(
            path.join(MARKER).is_file() || entries.next().is_none(),
            "refusing to build into {path:?}: it is not empty and paxsite did not create it"
        ),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(error).with_context(|| format!("failed to read {path:?}")),
    }
    Ok(OutputDir {
        root,
        path,
        is_public: false,
    })
}

impl OutputDir {
    #[cfg(test)]
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Makes the directory hold `files`, by their paths in it, and nothing else. A file that
    /// is already right is left alone.
    ///
    /// Nothing is ever written through what is there: a symlink could lead to a source.
    pub async fn write(
        &self,
        engine: &Engine,
        files: BTreeMap<PathBuf, Contents>,
    ) -> anyhow::Result<Written> {
        let directories = directories_of(&files)?;
        std::fs::create_dir_all(&self.path)
            .with_context(|| format!("failed to create {:?}", self.path))?;
        #[cfg(unix)]
        let _lock = DirectoryLock::take(&self.path)?;
        let marker = self.path.join(MARKER);
        if !self.is_public && !marker.is_file() {
            // A build takes a while, and somebody could have put something there meanwhile, or
            // another directory in its place.
            anyhow::ensure!(
                std::fs::read_dir(&self.path)?.next().is_none(),
                "refusing to build into {:?}: somebody put files there since the build began",
                self.path
            );
            std::fs::write(
                &marker,
                "Built by paxsite, which deletes other files here.\n",
            )
            .with_context(|| format!("failed to write {marker:?}"))?;
        }
        // Each comes after the one it is in.
        for directory in &directories {
            create_directory(&self.path.join(directory))?;
        }

        let files = Arc::new(files);
        let writes = files.keys().map(async |path| {
            let (files, path) = (Arc::clone(&files), path.clone());
            let (out, root) = (self.path.join(&path), self.root.clone());
            engine
                .blocking(move || write_file(&out, &files[&path], &root))
                .await
        });
        // All of them have to end before the lock goes, whether or not one fails.
        let written: anyhow::Result<Vec<_>> = join_all(writes).await.into_iter().collect();
        Ok(Written {
            written: written?.into_iter().filter(|written| *written).count(),
            deleted: delete_others(&self.path, Path::new(""), &files, &directories)?,
        })
    }
}

/// What a file is to hold.
#[derive(Debug, Clone)]
pub enum Contents {
    Text(String),
    /// The same as a file of the site.
    Copy {
        /// From the site root.
        path: PathBuf,
        /// Its SHA-256 when the site was checked, since it could have changed by now.
        hash: Option<String>,
    },
    /// The same as a file that was made for the site, wherever that is.
    Made(PathBuf),
}

/// How much [`OutputDir::write`] had to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Written {
    pub written: usize,
    pub deleted: usize,
}

// --- Private implementation details ---

/// Keeps other builds from writing to a directory until this is dropped, or the process ends.
#[cfg(unix)]
struct DirectoryLock(File);

#[cfg(unix)]
impl DirectoryLock {
    fn take(directory: &Path) -> anyhow::Result<Self> {
        let file = File::open(directory)?;
        match file.try_lock() {
            Ok(()) => Ok(Self(file)),
            Err(TryLockError::WouldBlock) => {
                anyhow::bail!("another build is writing to {directory:?}")
            }
            Err(TryLockError::Error(error)) => Err(error.into()),
        }
    }
}

#[cfg(unix)]
impl Drop for DirectoryLock {
    /// Closing the file is not enough: a process that is just being started has it open too,
    /// until it runs its own program.
    fn drop(&mut self) {
        _ = self.0.unlock();
    }
}

/// The directories that `files` are in, each after the one it is in itself.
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

/// Writes a file, in place of anything else there. `false` if it was already right. `root` is
/// where copies are given from.
fn write_file(path: &Path, contents: &Contents, root: &Path) -> anyhow::Result<bool> {
    let context = || format!("failed to write {path:?}");
    let existing = path.symlink_metadata().ok();
    if let Some(existing) = &existing
        && existing.is_file()
        && holds(path, existing.len(), contents, root).with_context(context)?
    {
        return Ok(false);
    }

    // Beside it, and then renamed: a rename replaces a symlink and doesn't follow it.
    // Its name can already be as long as a name can be.
    let name = path.file_name().context("a file has a name")?;
    let name = &artifacts::sha256(name.as_encoded_bytes())[..16];
    let temporary = path.with_file_name(format!("{TEMPORARY}{name}"));
    if temporary.symlink_metadata().is_ok() {
        remove(&temporary)?;
    }
    let written = contents.open(root).and_then(|source| match source {
        Opened::Text(text) => std::fs::write(&temporary, text).with_context(context),
        // Without the source's permissions, which say who can edit it.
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

/// Whether the file at `path`, of this size, holds `contents`.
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
            Self::Copy { path, hash } => (path, &root.join(path), hash.as_deref()),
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

/// [`Contents`] that are being read.
enum Opened<'a> {
    Text(&'a str),
    File(Source<'a>),
}

/// A file that is being copied, and hashed on the way.
struct Source<'a> {
    /// What messages call it.
    name: &'a Path,
    /// What its hash has to be.
    hash: Option<&'a str>,
    file: File,
    hasher: Sha256,
}

impl Source<'_> {
    /// Checks that what was read, which has to be all of it, is what was asked for.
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

/// Fills `buffer` unless the end comes first. Gives how much was read.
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

/// Deletes everything in `directory`, given from `root`, that is not one of `files` or
/// `directories`. Gives how many files that was.
fn delete_others(
    root: &Path,
    directory: &Path,
    files: &BTreeMap<PathBuf, Contents>,
    directories: &BTreeSet<PathBuf>,
) -> anyhow::Result<usize> {
    let full = root.join(directory);
    let mut deleted = 0;
    for entry in std::fs::read_dir(&full).with_context(|| format!("failed to read {full:?}"))? {
        let entry = entry?;
        let path = directory.join(entry.file_name());
        // The entry's own type: a symlink to a directory is removed, not followed.
        if entry.file_type()?.is_dir() {
            deleted += delete_others(root, &path, files, directories)?;
            if !directories.contains(&path) {
                remove(&root.join(path))?;
            }
        } else if !files.contains_key(&path) && path != Path::new(MARKER) {
            remove(&root.join(path))?;
            deleted += 1;
        }
    }
    Ok(deleted)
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

/// `path` with every symlink and `..` resolved. Unlike `canonicalize`, its last
/// components may not exist yet.
fn resolve(path: &Path) -> anyhow::Result<PathBuf> {
    let mut resolved = PathBuf::new();
    for component in path.components() {
        match component {
            Component::ParentDir => {
                resolved.pop();
            }
            Component::CurDir => {}
            Component::Normal(name) => {
                resolved.push(name);
                if resolved.symlink_metadata().is_ok() {
                    resolved = resolved
                        .canonicalize()
                        .with_context(|| format!("failed to resolve {resolved:?}"))?;
                }
            }
            Component::Prefix(_) | Component::RootDir => resolved.push(component),
        }
    }
    Ok(resolved)
}

#[cfg(test)]
mod tests {
    use paxsite_testing::TestDir;

    use super::*;

    /// The same as what is in the site's file of this name now.
    fn copy(dir: &TestDir, name: &str) -> Contents {
        let contents = std::fs::read(dir.path().join("site").join(name)).unwrap();
        Contents::Copy {
            path: name.into(),
            hash: Some(artifacts::sha256(&contents)),
        }
    }

    /// A site root with the directories that hold sources.
    fn site() -> TestDir {
        let dir = TestDir::new("output");
        for source in ROOTS.iter().chain(&[".git", "src"]) {
            std::fs::create_dir_all(dir.path().join("site").join(source)).unwrap();
        }
        std::fs::write(dir.path().join("site/src/main.rs"), "").unwrap();
        dir
    }

    #[test]
    fn refuses_site_root_and_parents() {
        let dir = site();
        let root = dir.path().join("site");
        for out in [
            ".",
            "..",
            "../..",
            "/",
            "src/..",
            "content",
            "content/blog",
            "static/out",
            "assets",
            ".git/out",
            "public/../content",
        ] {
            assert!(claim_directory(&root, Path::new(out)).is_err(), "{out}");
        }
        assert!(claim_directory(&root, dir.path()).is_err());
        assert!(!root.join("content/blog").exists());
        for source in ROOTS {
            for out in [root.join(source), root.join(source).join("new")] {
                let error = claim_directory(&root, &out).unwrap_err().to_string();
                assert!(error.contains("it is inside"), "{error}");
            }
        }
    }

    #[test]
    fn refuses_the_public_directory_of_another_project() {
        let dir = site();
        let other = dir.path().join("other");
        for name in ["content", "static", "assets", "public"] {
            std::fs::create_dir_all(other.join(name)).unwrap();
        }
        std::fs::write(other.join("public/important"), "keep").unwrap();
        let error = claim_directory(&other, Path::new(OUTPUT)).unwrap_err();
        assert!(error.to_string().contains("not the site's root"), "{error}");
        assert!(other.join("public/important").exists());
    }

    #[cfg(unix)]
    #[test]
    fn refuses_a_directory_inside_symlinked_sources() {
        let dir = site();
        let root = dir.path().join("site");
        let elsewhere = dir.path().join("elsewhere");
        std::fs::rename(root.join("content"), &elsewhere).unwrap();
        std::os::unix::fs::symlink(&elsewhere, root.join("content")).unwrap();
        assert!(claim_directory(&root, &elsewhere.join("new")).is_err());
        assert!(claim_directory(&root, Path::new("content/new")).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn refuses_a_symlink_to_the_sources() {
        let dir = site();
        let root = dir.path().join("site");
        std::os::unix::fs::symlink(root.join("content"), root.join("public")).unwrap();
        assert!(claim_directory(&root, Path::new("public")).is_err());
        std::os::unix::fs::symlink(&root, dir.path().join("link")).unwrap();
        assert!(claim_directory(&root, &dir.path().join("link")).is_err());
        std::os::unix::fs::symlink(dir.path().join("gone"), dir.path().join("dangling")).unwrap();
        assert!(claim_directory(&root, &dir.path().join("dangling")).is_err());
    }

    #[test]
    fn refuses_unowned_directory() {
        let dir = site();
        let root = dir.path().join("site");
        let theirs = dir.path().join("theirs");
        std::fs::create_dir(&theirs).unwrap();
        std::fs::write(theirs.join("important"), "keep").unwrap();
        assert!(claim_directory(&root, &theirs).is_err());
        assert_eq!(
            std::fs::read_to_string(theirs.join("important")).unwrap(),
            "keep"
        );
        assert!(claim_directory(&root, &theirs.join("important")).is_err());
        assert!(!theirs.join(MARKER).exists());
    }

    #[tokio::test]
    async fn claims_public_and_empty_and_marked_directories() {
        let dir = site();
        let root = dir.path().join("site");

        std::fs::create_dir(root.join("public")).unwrap();
        std::fs::write(root.join("public/old.html"), "").unwrap();
        let public = claim_directory(&root, Path::new(OUTPUT)).unwrap();
        assert_eq!(write(&public, &[]).await, [0, 1]);
        assert!(!public.path().join(MARKER).exists());

        for out in ["out", "new/nested"] {
            let path = dir.path().join(out);
            let claimed = claim_directory(&root, &path).unwrap();
            assert!(!path.exists(), "claiming writes nothing");
            write(&claimed, &[("index.html", "a"), ("blog/index.html", "b")]).await;

            let again = claim_directory(&root, &path).unwrap();
            assert_eq!(write(&again, &[]).await, [0, 2]);
            let left: Vec<_> = std::fs::read_dir(&path)
                .unwrap()
                .map(|entry| entry.unwrap().file_name())
                .collect();
            assert_eq!(left, [MARKER]);
        }
    }

    /// Writes files with these texts. Gives how many were written and deleted.
    async fn write(output: &OutputDir, files: &[(&str, &str)]) -> [usize; 2] {
        let files = files.iter().map(|(path, text)| {
            let contents = Contents::Text(text.to_string());
            (path.into(), contents)
        });
        write_all(output, files.collect()).await.unwrap()
    }

    async fn write_all(
        output: &OutputDir,
        files: BTreeMap<PathBuf, Contents>,
    ) -> anyhow::Result<[usize; 2]> {
        let limits = paxsite_engine::Limits::all_cores();
        let engine = Engine::new((), "".into(), "".into(), limits);
        let Written { written, deleted } = output.write(&engine, files).await?;
        Ok([written, deleted])
    }

    /// An output directory with nothing in it yet.
    fn output(dir: &TestDir) -> OutputDir {
        let out = dir.path().join("out");
        claim_directory(&dir.path().join("site"), &out).unwrap()
    }

    #[tokio::test]
    async fn only_what_differs_is_written() {
        let dir = site();
        let output = output(&dir);
        let read = |path: &str| std::fs::read_to_string(output.path().join(path)).unwrap();
        let files = [
            ("a.html", "one"),
            ("b/c/d.html", "two"),
            ("b/e.html", "three"),
        ];
        assert_eq!(write(&output, &files).await, [3, 0]);
        assert_eq!(write(&output, &files).await, [0, 0]);

        // The same length, then a different one, and then one less.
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
        let dir = site();
        let output = output(&dir);
        let source = dir.path().join("site/source");
        let files = || BTreeMap::from([("copy".into(), copy(&dir, "source"))]);
        let mut contents = vec![0; 3 * CHUNK];
        std::fs::write(&source, &contents).unwrap();
        assert_eq!(write_all(&output, files()).await.unwrap(), [1, 0]);
        assert_eq!(write_all(&output, files()).await.unwrap(), [0, 0]);
        *contents.last_mut().unwrap() = 1;
        std::fs::write(&source, &contents).unwrap();
        assert_eq!(write_all(&output, files()).await.unwrap(), [1, 0]);
        assert_eq!(std::fs::read(output.path().join("copy")).unwrap(), contents);
    }

    /// Wherever the process was started, which for these tests isn't in the site.
    #[tokio::test]
    async fn copies_are_from_the_site_and_made_files_from_anywhere() {
        let dir = site();
        let output = output(&dir);
        std::fs::write(dir.path().join("site/content/a"), "from the site").unwrap();
        let made = dir.path().join("made");
        std::fs::write(&made, "from elsewhere").unwrap();
        let files = [
            ("a".into(), copy(&dir, "content/a")),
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

        let dir = site();
        let output = output(&dir);
        write(&output, &[]).await;
        let sources = dir.path().join("site/content");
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
        let dir = site();
        let output = output(&dir);
        write(&output, &[]).await;
        let gone = dir.path().join("site/content/gone");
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
        let dir = site();
        let output = output(&dir);
        write(&output, &[("a", "file"), ("b/c/d", "file")]).await;
        write(&output, &[("a/b", "file"), ("b", "file")]).await;
        assert_eq!(std::fs::read(output.path().join("a/b")).unwrap(), b"file");
        assert_eq!(std::fs::read(output.path().join("b")).unwrap(), b"file");

        for outside in ["../out", "/out", "a/../../out"] {
            let files = [(outside.into(), Contents::Text(String::new()))];
            assert!(write_all(&output, files.into()).await.is_err(), "{outside}");
        }
        assert_eq!(std::fs::read(output.path().join("b")).unwrap(), b"file");

        // Not both at once, and then nothing is touched.
        let both = [("a", "one"), ("a/b", "two")]
            .map(|(path, text)| (PathBuf::from(path), Contents::Text(text.to_string())));
        assert!(write_all(&output, both.into()).await.is_err());
        assert_eq!(std::fs::read(output.path().join("a/b")).unwrap(), b"file");
    }

    #[tokio::test]
    async fn long_names_are_written() {
        let dir = site();
        let output = output(&dir);
        let name = "n".repeat(255);
        assert_eq!(write(&output, &[(&name, "text")]).await, [1, 0]);
        assert_eq!(write(&output, &[(&name, "other")]).await, [1, 0]);
    }

    #[tokio::test]
    async fn what_was_put_there_during_the_build_is_kept() {
        let dir = site();
        let output = output(&dir);
        let theirs = output.path().join("important");
        std::fs::create_dir_all(output.path()).unwrap();
        std::fs::write(&theirs, "keep").unwrap();
        assert!(write_all(&output, BTreeMap::new()).await.is_err());
        assert!(theirs.exists());
    }

    /// It has no marker, and what is in it was put there by somebody.
    #[tokio::test]
    async fn another_directory_in_its_place_is_kept() {
        let dir = site();
        let output = output(&dir);
        write(&output, &[("file", "text")]).await;
        let output = claim_directory(&dir.path().join("site"), output.path()).unwrap();
        std::fs::remove_dir_all(output.path()).unwrap();
        std::fs::create_dir(output.path()).unwrap();
        let theirs = output.path().join("important");
        std::fs::write(&theirs, "keep").unwrap();
        assert!(write_all(&output, BTreeMap::new()).await.is_err());
        assert!(theirs.exists());
    }

    #[tokio::test]
    async fn a_source_that_changed_since_it_was_checked_is_not_published() {
        let dir = site();
        let output = output(&dir);
        let source = dir.path().join("site/source");
        std::fs::write(&source, "whole").unwrap();
        let files = BTreeMap::from([("copy".into(), copy(&dir, "source"))]);
        write_all(&output, files.clone()).await.unwrap();
        let read = || std::fs::read_to_string(output.path().join("copy")).unwrap();

        // Whether or not the output already holds what it is now.
        for (now, before) in [("wh", "whole"), ("wh", "wh")] {
            std::fs::write(&source, now).unwrap();
            std::fs::write(output.path().join("copy"), before).unwrap();
            let error = write_all(&output, files.clone()).await.unwrap_err();
            let expected = "\"source\" changed while the site was being built";
            assert!(format!("{error:#}").ends_with(expected), "{error:#}");
            assert_eq!(read(), before);
        }
        // Nothing half done is left either.
        let left = std::fs::read_dir(output.path()).unwrap();
        assert_eq!(left.count(), 2);
    }

    /// The directory is another build's as soon as this one has ended. What there was before is
    /// still there: the site that would have taken its place isn't whole.
    #[tokio::test(flavor = "multi_thread")]
    async fn nothing_is_written_after_a_failure_or_deleted() {
        let dir = site();
        let output = output(&dir);
        write(&output, &[("old", "text")]).await;
        let mut files: BTreeMap<_, _> = (0..500)
            .map(|n| (format!("{n}").into(), Contents::Text("text".repeat(5000))))
            .collect();
        let gone = Contents::Copy {
            path: "gone".into(),
            hash: None,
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
        assert_eq!(after.len(), 502);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn one_build_at_a_time_writes_to_a_directory() {
        use std::os::unix::fs::PermissionsExt as _;

        let dir = site();
        let output = output(&dir);
        let source = dir.path().join("site/private");
        std::fs::write(&source, "text").unwrap();
        std::fs::set_permissions(&source, std::fs::Permissions::from_mode(0o400)).unwrap();
        let files = || BTreeMap::from([("copy".into(), copy(&dir, "private"))]);
        write_all(&output, files()).await.unwrap();
        let mode = output.path().join("copy").metadata().unwrap().permissions();
        assert_ne!(mode.mode() & 0o777, 0o400);

        let other = File::open(output.path()).unwrap();
        other.try_lock().unwrap();
        let output = claim_directory(&dir.path().join("site"), output.path()).unwrap();
        let error = write_all(&output, files()).await.unwrap_err();
        assert!(error.to_string().contains("another build"), "{error}");
        other.unlock().unwrap();
        write_all(&output, files()).await.unwrap();
    }
}
