//! The paths of published files, and the URLs that lead to them.

use std::{
    fmt,
    path::{Path, PathBuf},
};

use paxsite_engine::normalize;

/// The path of a published file, from the root of the output. Sources have plain paths, which start
/// from the root of the site.
#[derive(Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct OutputPath(PathBuf);

impl OutputPath {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self(path.into())
    }

    /// The file at one of the site's own URLs, which start from the root and aren't escaped.
    pub fn at(url: &str) -> Self {
        let mut path = PathBuf::from(url.trim_start_matches('/'));
        if url.is_empty() || url.ends_with('/') {
            path.push(INDEX);
        }
        Self(normalize(&path))
    }

    /// The file that the path of a URL leads to, if this file has the URL in it. As in a browser,
    /// `..` goes no higher than the root. `None` if it can't be the path of a file of the site.
    pub fn linked(&self, url: &str) -> Option<Self> {
        let url = percent_encoding::percent_decode_str(url);
        let url = url.decode_utf8().ok()?;
        match url.strip_prefix('/') {
            Some(rest) => (!rest.starts_with('/')).then(|| Self::at(&url)),
            None => Some(Self::at(&self.beside(&*url).0.to_string_lossy())),
        }
    }

    /// The file that a browser asks for by the path of a URL.
    pub fn requested(url: &str) -> Option<Self> {
        Self::at("/").linked(url)
    }

    /// A file by its path from the directory that this one is in.
    pub fn beside(&self, path: impl AsRef<Path>) -> Self {
        Self(self.0.with_file_name("").join(path))
    }

    pub fn as_path(&self) -> &Path {
        &self.0
    }
}

/// As the URL that leads to it.
impl fmt::Display for OutputPath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let path = self.0.to_string_lossy();
        let shown = match path.strip_suffix(INDEX) {
            Some(directory) if directory.is_empty() || directory.ends_with('/') => directory,
            _ => &path,
        };
        write!(f, "/{shown}")
    }
}

impl fmt::Debug for OutputPath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}

impl From<&OutputPath> for OutputPath {
    fn from(path: &OutputPath) -> Self {
        path.clone()
    }
}

impl From<OutputPath> for PathBuf {
    fn from(path: OutputPath) -> Self {
        path.0
    }
}

// --- Private implementation details ---

/// The file that the URL of a directory shows.
const INDEX: &str = "index.html";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn urls_lead_to_files_of_the_output() {
        let post = OutputPath::at("/blog/post/");
        for (url, expected) in [
            ("/", "index.html"),
            ("/notes/a/", "notes/a/index.html"),
            ("/notes/a", "notes/a"),
            ("a%20b.png", "blog/post/a b.png"),
            ("../other/", "blog/other/index.html"),
            ("", "blog/post/index.html"),
            ("/../../%2e%2e/top.txt", "top.txt"),
            ("../../../../top.txt", "top.txt"),
        ] {
            assert_eq!(post.linked(url), Some(OutputPath::new(expected)), "{url}");
        }
        assert_eq!(post.linked("/%ff"), None);
        assert_eq!(post.linked("//etc/hosts"), None);
    }

    #[test]
    fn files_are_shown_by_their_urls() {
        for url in [
            "/",
            "/notes/a/",
            "/notes/a",
            "/a/other-index.html",
            "/404.html",
        ] {
            assert_eq!(OutputPath::at(url).to_string(), url);
        }
    }
}
