//! The output directory: which ones the builder may write to and delete from.

mod sync;

#[cfg(unix)]
use std::fs::{File, TryLockError};
use std::{
    collections::BTreeMap,
    path::{Component, Path, PathBuf},
};

use anyhow::Context as _;

use crate::layout::{OUTPUT, ROOTS, source_directories};

pub use sync::{Contents, Work, Written};

use sync::Files;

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

    /// Makes the directory hold `files`, by their paths in it, and nothing else. `blocking` runs
    /// the work on each of them, which waits for the disk.
    pub async fn write(
        &self,
        files: BTreeMap<PathBuf, Contents>,
        blocking: impl AsyncFn(Work) -> anyhow::Result<bool>,
    ) -> anyhow::Result<Written> {
        let files = Files::new(&self.root, files)?;
        std::fs::create_dir_all(&self.path)
            .with_context(|| format!("failed to create {:?}", self.path))?;
        #[cfg(unix)]
        let _lock = DirectoryLock::take(&self.path)?;
        self.mark()?;
        files.write_to(&self.path, MARKER, blocking).await
    }
}

// --- Private implementation details ---

impl OutputDir {
    /// Makes sure that the directory has its [`MARKER`], if it needs one.
    fn mark(&self) -> anyhow::Result<()> {
        let marker = self.path.join(MARKER);
        if self.is_public || marker.is_file() {
            return Ok(());
        }
        // A build takes a while, and somebody could have put something there meanwhile, or
        // another directory in its place.
        anyhow::ensure!(
            std::fs::read_dir(&self.path)?.next().is_none(),
            "refusing to build into {:?}: somebody put files there since the build began",
            self.path
        );
        let text = "Built by paxsite, which deletes other files here.\n";
        std::fs::write(&marker, text).with_context(|| format!("failed to write {marker:?}"))
    }
}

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
        let written = output.write(files, async |work: Work| work()).await?;
        let Written { written, deleted } = written;
        Ok([written, deleted])
    }

    /// An output directory with nothing in it yet.
    fn output(dir: &TestDir) -> OutputDir {
        let out = dir.path().join("out");
        claim_directory(&dir.path().join("site"), &out).unwrap()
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

    #[cfg(unix)]
    #[tokio::test]
    async fn one_build_at_a_time_writes_to_a_directory() {
        let dir = site();
        let output = output(&dir);
        write(&output, &[("file", "text")]).await;

        let other = File::open(output.path()).unwrap();
        other.try_lock().unwrap();
        let output = claim_directory(&dir.path().join("site"), output.path()).unwrap();
        let error = write_all(&output, BTreeMap::new()).await.unwrap_err();
        assert!(error.to_string().contains("another build"), "{error}");
        assert!(output.path().join("file").exists());
        other.unlock().unwrap();
        assert_eq!(write(&output, &[]).await, [0, 1]);
    }
}
