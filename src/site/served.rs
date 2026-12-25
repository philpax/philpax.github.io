//! What the development server needs to know of a page and of the site.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    sync::Arc,
};

use paxsite_engine::{Cx, Level, Query};

use super::{
    embeds::MissingPosts,
    files::KnownFiles,
    fonts::WantedFonts,
    outputs::{Output, Page, Rendered, TextOutput},
    pages::Pages,
    published::{FileHashes, IsComplete, Outputs},
    report::SiteReport,
};
use crate::{
    artifacts::sha256, diagnostics::Diagnostic, fonts::Font, markdown::Reference,
    paths::output_path,
};

/// The page at a path in the output, or the one that says there is none.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Served(pub PathBuf);

#[derive(Debug, Clone, PartialEq)]
pub struct ServedPage {
    /// `false` if this is the page that says there is none.
    pub is_there: bool,
    pub rendered: Arc<Rendered>,
    /// `None` if the page has errors. It comes with the page because an edit could fall between
    /// two queries, and then a browser would never hear that its page is out of date.
    pub sent: Option<Sent>,
    /// The document that the page shows, if any.
    pub source: Option<PathBuf>,
}

impl ServedPage {
    pub fn failed(error: Diagnostic) -> Self {
        Self {
            is_there: true,
            rendered: Arc::new(Rendered::failed(error)),
            sent: None,
            source: None,
        }
    }
}

impl Query for Served {
    type Output = ServedPage;
    const LEVEL: Level = Level::above(&[Pages::LEVEL, Page::LEVEL]);

    async fn run(self, cx: Cx<Self>) -> Self::Output {
        let page = cx.get(Pages).await.get(&self.0).cloned();
        let is_there = page.is_some();
        let source = match &page {
            Some(Page::Document(file)) => Some(file.path().to_path_buf()),
            _ => None,
        };
        let rendered = cx.get(page.unwrap_or(Page::NotFound)).await;
        let sent = rendered.text.as_ref().map(|html| Sent::of(html, &self.0));
        ServedPage {
            is_there,
            rendered,
            sent,
            source,
        }
    }
}

/// Tells one text that a browser is sent from another, and has what the browser loads because of
/// it.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Sent {
    pub hash: String,
    /// The files of the site that it names, by their paths in the output. Links to pages are left
    /// out.
    pub names: BTreeSet<PathBuf>,
}

impl Sent {
    /// `path` is that of the text in the output, where its relative URLs start.
    pub fn of(text: &str, path: &Path) -> Self {
        Self {
            hash: sha256(text.as_bytes()),
            names: local_files(text, path.parent().unwrap_or(Path::new(""))),
        }
    }
}

/// The [`Sent`] of a text at a path in the output. `None` if the text has errors.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct SentText(pub TextOutput, pub PathBuf);

impl Query for SentText {
    type Output = Option<Sent>;
    const LEVEL: Level = Level::above(&[TextOutput::LEVEL]);

    async fn run(self, cx: Cx<Self>) -> Self::Output {
        let rendered = cx.get(self.0).await;
        let text = rendered.text.as_ref()?;
        Some(Sent::of(text, &self.1))
    }
}

/// Everything about the site. Asking for this runs every query but those that only an open page
/// needs.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct WholeSite;

#[derive(Debug, Clone, PartialEq)]
pub struct SiteState {
    pub diagnostics: Arc<Vec<Diagnostic>>,
    /// See [`IsComplete`].
    pub is_complete: bool,
    pub outputs: Arc<BTreeMap<PathBuf, Output>>,
    /// What the pages need now, whatever has been cut.
    pub fonts: Arc<Vec<Font>>,
    pub hashes: Arc<KnownFiles>,
    /// The embedded posts without an archive, each with a document that embeds it.
    pub missing_posts: Arc<BTreeMap<Reference, PathBuf>>,
}

impl Query for WholeSite {
    type Output = SiteState;
    const LEVEL: Level = Level::above(&[
        MissingPosts::LEVEL,
        Outputs::LEVEL,
        SiteReport::LEVEL,
        IsComplete::LEVEL,
        WantedFonts::LEVEL,
        FileHashes::LEVEL,
    ]);

    async fn run(self, cx: Cx<Self>) -> Self::Output {
        // All at once, beginning with what the others wait for.
        let (outputs, diagnostics, is_complete, fonts, hashes, missing_posts) = futures_util::join!(
            cx.get(Outputs),
            cx.get(SiteReport),
            cx.get(IsComplete),
            cx.get(WantedFonts),
            cx.get(FileHashes),
            cx.get(MissingPosts)
        );
        SiteState {
            diagnostics,
            is_complete: *is_complete,
            outputs,
            fonts,
            hashes,
            missing_posts,
        }
    }
}

// --- Private implementation details ---

/// What comes before a URL, and what ends it: in HTML, and in CSS.
const URLS: [(&str, char); 4] = [
    (" src=\"", '"'),
    (" href=\"", '"'),
    (" poster=\"", '"'),
    ("url(", ')'),
];

/// Finds [`Sent::names`] in a text that is in `directory` in the output.
fn local_files(text: &str, directory: &Path) -> BTreeSet<PathBuf> {
    let mut files = BTreeSet::new();
    for (start, end) in URLS {
        // Many times quicker than `str::split`, for pages of a quarter of a megabyte.
        for at in memchr::memmem::find_iter(text.as_bytes(), start) {
            let rest = &text[at + start.len()..];
            let url = rest.split(end).next().unwrap_or_default();
            let url = url.trim_matches(['"', '\'']);
            let path = url.split(['?', '#']).next().unwrap_or_default();
            let name = path.rsplit('/').next().unwrap_or_default();
            if name.contains('.') && !url.contains("://") && !url.starts_with("data:") {
                files.extend(output_path(&path.replace("&amp;", "&"), directory));
            }
        }
    }
    files
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::site::testing::TestSite;

    #[test]
    fn local_files_are_found_wherever_they_are_named() {
        let html = r#"<a href="/blog/"> <a href="wide.png"><img src="./a%20b.png" alt="c.png">
            <video poster="../x&amp;y.jpg"> <script src="/scripts.js?v=1"> <a href="notes/">
            <img src="https://example.com/no.png"> <img src="data:image/png;base64,a.b">
            <a href="../../../../top.txt">"#;
        let files = local_files(html, Path::new("blog/post"));
        let set = |paths: &[&str]| paths.iter().map(PathBuf::from).collect::<BTreeSet<_>>();
        let expected = [
            "blog/post/a b.png",
            "blog/post/wide.png",
            "blog/x&y.jpg",
            "scripts.js",
        ];
        // A browser goes no higher than the root.
        assert_eq!(files, set(&[&expected[..], &["top.txt"]].concat()));

        let css = "a{b:url('/margins/a.svg')}@font-face{src:url(/fonts/a.b.woff2) format('woff2')}";
        let files = local_files(css, Path::new(""));
        assert_eq!(files, set(&["fonts/a.b.woff2", "margins/a.svg"]));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_missing_page_changes_once_it_is_there() {
        let site = TestSite::fixture();
        let served = async || site.get(Served("notes/new/index.html".into())).await;
        let before = served().await;
        assert!(!before.is_there && before.rendered.text.is_some());
        site.save("content/notes/New.md", "Text.\n\n<!-- more -->\n");
        let after = served().await;
        assert!(after.is_there && after.sent != before.sent);
    }
}
