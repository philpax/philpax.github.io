//! What the development server needs to know of a page.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    sync::Arc,
};

use paxsite_engine::{Cx, files::file_hash, query, sha256};

use super::{
    outputs::{File, Output, Page, Rendered, TextOutput, outputs},
    pages::pages,
};
use crate::paths::output_path;

#[derive(Debug, Clone, PartialEq, Default)]
pub struct ServedPage {
    /// `false` if this is the page that says there is none.
    pub is_there: bool,
    /// The document that the page shows, if any.
    pub source: Option<PathBuf>,
    pub rendered: Arc<Rendered>,
    /// The files that a browser loads for it, by their paths in the output, each with its
    /// [`file_version`].
    pub files: BTreeMap<PathBuf, Option<String>>,
}

/// The page at a path in the output, or the one that says there is none.
#[query]
pub async fn served(cx: &Cx, path: PathBuf) -> ServedPage {
    let pages = cx.get(pages()).await;
    let page = pages.get(&path).and_then(File::as_page).cloned();
    let is_there = page.is_some();
    let source = match &page {
        Some(Page::Document(file)) => Some(file.path().to_path_buf()),
        _ => None,
    };
    let rendered = cx.get(page.unwrap_or(Page::NotFound)).await;
    let html = rendered.text.as_deref().unwrap_or_default();
    ServedPage {
        is_there,
        source,
        files: files_of(cx, html, &path).await,
        rendered: Arc::clone(&rendered),
    }
}

/// Tells one version of a file in the output from another. For the stylesheet, that includes the
/// files that it loads. `None` if the file has errors, and empty if there is no such file.
#[query]
pub async fn file_version(cx: &Cx, path: PathBuf) -> Option<String> {
    let outputs = cx.get(outputs()).await;
    Some(match outputs.get(&path) {
        Some(Output::File(source)) => {
            Result::clone(&*cx.get(file_hash(source)).await).unwrap_or_default()
        }
        Some(Output::Made(artifact)) => artifact.hash().unwrap_or_default(),
        Some(Output::Text(text @ (TextOutput::Stylesheet | TextOutput::Script))) => {
            let rendered = cx.get(text.clone()).await;
            let text = rendered.text.as_ref()?;
            let files = files_of(cx, text, &path).await;
            let files = files.into_values().map(Option::unwrap_or_default);
            version(text, files)
        }
        // Pages and feeds are only linked to.
        Some(Output::Text(_)) | None => String::new(),
    })
}

/// The version of a text, given those of the files that it loads.
pub fn version(text: &str, files: impl IntoIterator<Item = String>) -> String {
    let mut parts = vec![sha256(text.as_bytes())];
    parts.extend(files);
    sha256(parts.join(" ").as_bytes())[..16].to_string()
}

// --- Private implementation details ---

/// `path` is that of the text in the output, where its relative URLs start.
async fn files_of(cx: &Cx, text: &str, path: &Path) -> BTreeMap<PathBuf, Option<String>> {
    let names = local_files(text, path.parent().unwrap_or(Path::new("")));
    let versions = cx.all(names.iter().map(file_version)).await;
    let versions = versions.iter().map(|version| Option::clone(version));
    names.into_iter().zip(versions).collect()
}

/// What comes before a URL, and what ends it: in HTML, and in CSS.
const URLS: [(&str, char); 4] = [
    (" src=\"", '"'),
    (" href=\"", '"'),
    (" poster=\"", '"'),
    ("url(", ')'),
];

/// Finds the files of the site that a text in `directory` in the output names. Links to pages are left
/// out.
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
    use crate::site::tests::TestSite;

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
        let new = async || site.get(served("notes/new/index.html")).await;
        let before = new().await;
        assert!(!before.is_there && before.rendered.text.is_some());
        site.save("content/notes/New.md", "Text.\n\n<!-- more -->\n");
        let after = new().await;
        assert!(after.is_there && after.rendered != before.rendered);
    }
}
