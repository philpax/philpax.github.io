//! Working out where a path leads, without looking at the disk.

use std::path::{Component, Path, PathBuf};

/// `path` with its `.` and `..` resolved. It goes no higher than where it starts.
pub fn normalize(path: &Path) -> PathBuf {
    let mut components = Vec::new();
    for component in path.components() {
        match component {
            Component::ParentDir => _ = components.pop(),
            Component::CurDir => {}
            component => components.push(component),
        }
    }
    components.iter().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_are_normalized() {
        for (path, expected) in [
            ("a/b/../c/d.md", "a/c/d.md"),
            ("a/./b/c.md", "a/b/c.md"),
            ("a/b/c/../../d.md", "a/d.md"),
            ("a/../../b.md", "b.md"),
        ] {
            assert_eq!(normalize(Path::new(path)), Path::new(expected));
        }
    }
}
