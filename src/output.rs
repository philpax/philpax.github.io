//! The output directory: which directories the builder may delete from, and clearing it.

use std::path::{Component, Path, PathBuf};

use anyhow::Context as _;

/// Marks a directory the builder created, or claimed while it was empty. It is not part
/// of the site, so clearing keeps it.
pub const MARKER: &str = ".paxsite-output";

/// A directory the builder may write to and delete from.
#[derive(Debug, PartialEq, Eq)]
pub struct OutputDir {
    path: PathBuf,
    needs_marker: bool,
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
    anyhow::ensure!(
        root.join(SITE_FILE).is_file(),
        "{root:?} is not the site's root: it has no {SITE_FILE}"
    );
    let path = resolve(&root.join(out))?;

    anyhow::ensure!(
        !root.starts_with(&path),
        "refusing to build into {path:?}: it contains the site"
    );
    for source in ["content", "static", "assets", ".git"] {
        let directory = root.join(source);
        anyhow::ensure!(
            !path.starts_with(directory.canonicalize().unwrap_or(directory)),
            "refusing to build into {path:?}: it is inside {source}/"
        );
    }

    if path == root.join(DEFAULT) {
        anyhow::ensure!(
            path.is_dir() || !path.exists(),
            "{path:?} is not a directory"
        );
        return Ok(OutputDir {
            path,
            needs_marker: false,
        });
    }

    let needs_marker = match std::fs::read_dir(&path) {
        Ok(mut entries) => {
            let marked = path.join(MARKER).is_file();
            anyhow::ensure!(
                marked || entries.next().is_none(),
                "refusing to build into {path:?}: it is not empty and paxsite did not create it"
            );
            !marked
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => true,
        Err(error) => return Err(error).with_context(|| format!("failed to read {path:?}")),
    };
    Ok(OutputDir { path, needs_marker })
}

/// Where the site is built unless told otherwise, from the site root.
pub const DEFAULT: &str = "public";

impl OutputDir {
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Creates the directory if it is missing, and marks it as the builder's.
    pub fn prepare(&self) -> anyhow::Result<()> {
        std::fs::create_dir_all(&self.path)
            .with_context(|| format!("failed to create {:?}", self.path))?;
        if self.needs_marker {
            let marker = self.path.join(MARKER);
            std::fs::write(
                &marker,
                "Built by paxsite, which deletes other files here.\n",
            )
            .with_context(|| format!("failed to write {marker:?}"))?;
        }
        Ok(())
    }

    /// Removes everything but the marker. The directory itself stays, so that a server
    /// can keep serving from it.
    pub fn clear(&self) -> anyhow::Result<()> {
        for entry in std::fs::read_dir(&self.path)? {
            let entry = entry?;
            if entry.file_name() == MARKER {
                continue;
            }
            // The entry's own type: a symlink to a directory is removed, not followed.
            let path = entry.path();
            if entry.file_type()?.is_dir() {
                std::fs::remove_dir_all(&path)
            } else {
                std::fs::remove_file(&path)
            }
            .with_context(|| format!("failed to remove {path:?}"))?;
        }
        Ok(())
    }
}

// --- Private implementation details ---

/// A file only this site has. Directory names would not do: `content`, `static`, `assets`
/// and `public` are also a Hugo site's.
const SITE_FILE: &str = "assets/styles/site/site.css";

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
    use super::*;
    use crate::test_dir::TestDir;

    /// A site root with the directories that hold sources.
    fn site() -> TestDir {
        let dir = TestDir::new("output");
        for source in ["content", "static", "assets", ".git", "src"] {
            std::fs::create_dir_all(dir.path().join("site").join(source)).unwrap();
        }
        std::fs::write(dir.path().join("site/src/main.rs"), "").unwrap();
        std::fs::create_dir_all(dir.path().join("site/assets/styles/site")).unwrap();
        std::fs::write(dir.path().join("site").join(SITE_FILE), "").unwrap();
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
    }

    #[test]
    fn refuses_the_public_directory_of_another_project() {
        let dir = site();
        let other = dir.path().join("other");
        for name in ["content", "static", "assets", "public"] {
            std::fs::create_dir_all(other.join(name)).unwrap();
        }
        std::fs::write(other.join("public/important"), "keep").unwrap();
        let error = claim_directory(&other, Path::new(DEFAULT)).unwrap_err();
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

    #[test]
    fn claims_public_and_empty_and_marked_directories() {
        let dir = site();
        let root = dir.path().join("site");

        std::fs::create_dir(root.join("public")).unwrap();
        std::fs::write(root.join("public/old.html"), "").unwrap();
        let public = claim_directory(&root, Path::new(DEFAULT)).unwrap();
        public.prepare().unwrap();
        assert!(!public.path().join(MARKER).exists());

        for out in ["out", "new/nested"] {
            let path = dir.path().join(out);
            let claimed = claim_directory(&root, &path).unwrap();
            assert!(!path.exists(), "claiming writes nothing");
            claimed.prepare().unwrap();
            std::fs::write(path.join("index.html"), "").unwrap();
            std::fs::create_dir(path.join("blog")).unwrap();

            let again = claim_directory(&root, &path).unwrap();
            again.clear().unwrap();
            let left: Vec<_> = std::fs::read_dir(&path)
                .unwrap()
                .map(|entry| entry.unwrap().file_name())
                .collect();
            assert_eq!(left, [MARKER]);
        }
    }
}
