//! What the site's slow work has in common: the fonts, images and drawings that the engine
//! makes and keeps in `.cache/artifacts/`.

use std::path::{Path, PathBuf};

use anyhow::Context as _;
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};

/// A version for a [`paxsite_engine::Make`], which changes with the code that makes it.
/// `sources` are the texts of its files. `dependencies` is a number to raise by hand whenever
/// upgrading a library could change what it draws or writes, since that shows in no source.
pub fn version(sources: &[&str], dependencies: u32) -> String {
    let mut hasher = Sha256::new();
    for source in sources {
        hasher.update((source.len() as u64).to_le_bytes());
        hasher.update(source);
    }
    hasher.update(dependencies.to_le_bytes());
    hex(&hasher.finalize())
}

/// A file that slow work reads. A result is made again when the file changes, since this is
/// part of what identifies it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Source {
    /// From the site root.
    pub path: PathBuf,
    /// Its SHA-256 when the work was asked for, or empty if it wasn't there.
    pub hash: String,
}

impl Source {
    pub fn is_missing(&self) -> bool {
        self.hash.is_empty()
    }

    /// Reads the file. Fails if it has changed since the work was asked for, or the result
    /// would be kept as if it were made from the earlier contents.
    pub fn read(&self, root: &Path) -> anyhow::Result<Vec<u8>> {
        let contents = std::fs::read(root.join(&self.path))
            .with_context(|| format!("failed to read {:?}", self.path))?;
        anyhow::ensure!(
            sha256(&contents) == self.hash,
            "{:?} changed while it was in use",
            self.path
        );
        Ok(contents)
    }
}

/// The SHA-256 of `contents` in hexadecimal.
pub fn sha256(contents: &[u8]) -> String {
    hex(&Sha256::digest(contents))
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use paxsite_engine::{Artifact, Engine, Limits, Make};
    use paxsite_testing::TestDir;

    use super::*;

    #[derive(Debug, PartialEq, Serialize)]
    struct Copy(Source);

    impl Make for Copy {
        const KIND: &'static str = "copy";
        const EXTENSION: &'static str = "txt";

        fn version() -> String {
            version(&[], 0)
        }

        fn make(&self, root: &Path) -> anyhow::Result<Vec<u8>> {
            self.0.read(root)
        }
    }

    #[tokio::test]
    async fn changed_source_is_not_saved_under_the_old_key() {
        let directory = TestDir::new("artifacts");
        let root = directory.path().to_path_buf();
        let engine = Engine::new((), root.clone(), root.join("cache"), Limits::all_cores());
        std::fs::write(root.join("a"), "before").unwrap();
        let copy = Artifact::new(Copy(Source {
            path: "a".into(),
            hash: sha256(b"before"),
        }));

        std::fs::write(root.join("a"), "after").unwrap();
        let error = engine.make(copy.clone()).await.unwrap_err();
        assert!(format!("{error:#}").contains("changed"), "{error:#}");
        std::fs::write(root.join("a"), "before").unwrap();
        let made = engine.make(copy).await.unwrap();
        assert_eq!(std::fs::read(made.path).unwrap(), b"before");
    }

    #[test]
    fn a_version_changes_with_each_part() {
        let versions = [
            version(&["a", "b"], 0),
            version(&["ab"], 0),
            version(&["ab", ""], 0),
            version(&["a", "b"], 1),
        ];
        for (n, version) in versions.iter().enumerate() {
            assert!(!versions[..n].contains(version));
        }
    }
}
