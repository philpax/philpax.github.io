//! Working out where paths and URLs lead, without looking at the disk.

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

/// The path in the output of what the path of a URL leads to, from a page or a sheet in
/// `directory`. Like in a browser, `..` goes no higher than the root. `None` if it can't be the
/// path of a file.
pub fn output_path(url_path: &str, directory: &Path) -> Option<PathBuf> {
    let path = percent_encoding::percent_decode_str(url_path);
    let path = path.decode_utf8().ok()?;
    let mut from_root = match path.strip_prefix('/') {
        Some(path) => PathBuf::from(path),
        None => directory.join(&*path),
    };
    if path.is_empty() || path.ends_with('/') {
        from_root.push(INDEX);
    }
    let path = normalize(&from_root);
    let mut parts = path.components();
    parts
        .all(|part| matches!(part, Component::Normal(_)))
        .then_some(path)
}

/// The file in the output that the URL of a directory shows.
pub const INDEX: &str = "index.html";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn urls_lead_to_files_of_the_output() {
        let from_post = |url: &str| output_path(url, Path::new("blog/post"));
        for (url, expected) in [
            ("/", "index.html"),
            ("/notes/a/", "notes/a/index.html"),
            ("/notes/a", "notes/a"),
            ("a%20b.png", "blog/post/a b.png"),
            ("../other/", "blog/other/index.html"),
            ("/../../%2e%2e/top.txt", "top.txt"),
        ] {
            assert_eq!(
                from_post(url).as_deref(),
                Some(Path::new(expected)),
                "{url}"
            );
        }
        assert_eq!(from_post("/%ff"), None);
        assert_eq!(from_post("//etc/hosts"), None);
    }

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
