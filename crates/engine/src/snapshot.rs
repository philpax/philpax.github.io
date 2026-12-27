use std::{
    collections::{BTreeSet, HashMap},
    ops::Bound,
    path::{Path, PathBuf},
};

use tokio_util::sync::CancellationToken;

/// A state of the world outside. Later ones are greater.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct Revision(u64);

/// What has changed outside as of one revision: only where, and never what.
#[derive(Default)]
pub(crate) struct Snapshot {
    pub revision: Revision,
    /// The last change of what is at a path itself.
    paths: HashMap<PathBuf, Revision>,
    /// The last change at a path and at everything below it.
    trees: HashMap<PathBuf, Revision>,
    /// Cancelled once a newer revision is in place.
    pub superseded: CancellationToken,
    /// How often [`Self::changed_at`] was called.
    #[cfg(test)]
    pub lookups: std::sync::atomic::AtomicUsize,
}

impl Snapshot {
    /// The revision in which what is at `path` last changed. The first, if it never did.
    pub fn changed_at(&self, path: &Path) -> Revision {
        #[cfg(test)]
        self.lookups
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let trees = path.ancestors().filter_map(|above| self.trees.get(above));
        let changes = trees.chain(self.paths.get(path));
        changes.max().copied().unwrap_or_default()
    }

    /// The next revision, in which everything at `changed` has changed.
    pub fn after(&self, changed: impl IntoIterator<Item = PathBuf>) -> Self {
        let revision = Revision(self.revision.0 + 1);
        let (mut paths, mut trees) = (self.paths.clone(), self.trees.clone());
        for path in changed {
            // It can have come or gone, which changes the directory's list.
            if let Some(directory) = path.parent() {
                paths.insert(directory.to_path_buf(), revision);
            }
            trees.insert(path, revision);
        }
        Self {
            revision,
            paths,
            trees,
            ..Self::default()
        }
    }
}

/// Every path that a query has read, whether or not anything was there.
#[derive(Default)]
pub(crate) struct ReadPaths(BTreeSet<PathBuf>);

impl ReadPaths {
    pub fn insert(&mut self, path: &Path) {
        if !self.0.contains(path) {
            self.0.insert(path.to_path_buf());
        }
    }

    /// Whether a change at `path` can matter to any query.
    pub fn are_concerned_by(&self, path: &Path) -> bool {
        // Whatever is below a path comes right after it, but for others that begin with its name.
        let after = (Bound::Included(path), Bound::Unbounded);
        let mut after = self.0.range::<Path, _>(after);
        let is_near = |read: &&PathBuf| {
            (read.as_os_str().as_encoded_bytes()).starts_with(path.as_os_str().as_encoded_bytes())
        };
        path.parent().is_some_and(|parent| self.0.contains(parent))
            || after
                .by_ref()
                .take_while(is_near)
                .any(|read| read.starts_with(path))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_change_reaches_the_path_what_is_below_it_and_its_directory() {
        let first = Snapshot::default();
        let next = first.after(["a/b".into()]);
        for (path, has_changed) in [
            ("a/b", true),
            ("a/b/c/d", true),
            ("a", true),
            ("", false),
            ("a/c", false),
            ("a/bc", false),
        ] {
            let changed_at = next.changed_at(Path::new(path));
            assert_eq!(changed_at == next.revision, has_changed, "{path}");
        }
        let last = next.after(["x".into()]);
        assert_eq!(last.changed_at(Path::new("a/b")), next.revision);
    }

    #[test]
    fn only_changes_near_what_was_read_concern_anyone() {
        let mut read = ReadPaths::default();
        for path in ["a/b c/file", "a/b/file", "list"] {
            read.insert(Path::new(path));
        }
        for (path, concerns) in [
            ("a/b/file", true),
            ("a/b", true),
            ("a", true),
            ("list/new", true),
            ("a/b/file/below", true),
            ("a/b/other", false),
            ("a/c", false),
            ("li", false),
        ] {
            assert_eq!(read.are_concerned_by(Path::new(path)), concerns, "{path}");
        }
    }
}
