//! What the site's slow work has in common: the fonts, images and drawings that the engine
//! makes and keeps in `.cache/artifacts/`.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::LazyLock,
};

use anyhow::Context as _;
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};

/// A version for a [`paxsite_engine::Make`], which changes with the code that makes it.
/// `sources` are the texts of its files, which should have nothing else in them, or an edit to
/// that makes everything again. `crates` are the names of those that decide what comes out,
/// wherever they are in the dependency tree.
///
/// Panics if a crate is not in `Cargo.lock`.
pub fn version(sources: &[&str], crates: &[&str]) -> String {
    let versions = crates.iter().map(|name| {
        let versions = LOCKED.get(*name);
        versions.unwrap_or_else(|| panic!("{name:?} is not in Cargo.lock"))
    });
    let mut hasher = Sha256::new();
    hasher.update((sources.len() as u64).to_le_bytes());
    for part in sources.iter().copied().chain(versions.map(String::as_str)) {
        hasher.update((part.len() as u64).to_le_bytes());
        hasher.update(part);
    }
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

// --- Private implementation details ---

/// The version of each crate that this was built with. Those of one that is there more than once
/// are joined, since only Cargo knows which of them is used where.
static LOCKED: LazyLock<BTreeMap<String, String>> = LazyLock::new(|| {
    #[derive(Deserialize)]
    struct Lockfile {
        package: Vec<Package>,
    }
    #[derive(Deserialize)]
    struct Package {
        name: String,
        version: String,
    }

    let lockfile: Lockfile =
        toml::from_str(include_str!("../Cargo.lock")).expect("Cargo writes valid TOML");
    let mut versions = BTreeMap::<_, String>::new();
    for Package { name, version } in lockfile.package {
        let versions = versions.entry(name).or_default();
        versions.push_str(&version);
        versions.push(' ');
    }
    versions
});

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
            version(&[], &[])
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
            version(&["a", "b"], &[]),
            version(&["ab"], &[]),
            version(&["ab", ""], &[]),
            version(&["a", "b"], &["image"]),
            version(&["a", "b"], &["image", "png"]),
            version(&["a", "b", &LOCKED["image"]], &[]),
        ];
        for (n, version) in versions.iter().enumerate() {
            assert!(!versions[..n].contains(version));
        }
    }

    #[test]
    #[should_panic(expected = "\"imagine\" is not in Cargo.lock")]
    fn a_crate_that_is_not_there_is_an_error() {
        version(&[], &["imagine"]);
    }

    #[test]
    fn everything_that_is_made_names_crates_that_are_there() {
        use crate::{fonts::Font, gardens::Garden, icon::Icon, og_image::Og, previews::Preview};
        for version in [
            Font::version,
            Garden::version,
            Icon::version,
            Og::version,
            Preview::version,
        ] {
            assert_eq!(version(), version());
        }
    }
}
