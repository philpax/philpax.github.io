//! What the development server needs to know of a page and of the site.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Component, Path, PathBuf},
    sync::Arc,
};

use paxsite_engine::{Cx, Level, Query, artifact_hash};

use super::{
    FileHashes, Gardens, OgImages, Output, Outputs, Page, Pages, Script, SiteReport, Stylesheet,
    Unreadable, WantedFonts,
    documents::Raw,
    files::{FileHash, KnownFiles},
    links::BlueskyPost,
    listings::{AllEmbeds, DocumentPaths},
    outputs::Artifact,
    pages::Rendered,
    summaries::TagsFile,
};
use crate::{
    artifacts::sha256,
    diagnostics::Diagnostic,
    fonts::Font,
    resolved::{Embed, Reference},
};

/// The page at a path in the output, or the one that says there is none. Its version comes with
/// it, since asking for the two apart could give an old page the version of a new one, and the
/// browser that got it would never hear that it is out of date.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Served(pub PathBuf);

#[derive(Debug, Clone, PartialEq)]
pub struct ServedPage {
    /// Whether there is a page at the path.
    pub is_there: bool,
    pub rendered: Arc<Rendered>,
    /// The document it shows, if it shows one.
    pub source: Option<PathBuf>,
    /// Changes whenever the page looks or behaves differently: with its HTML, the stylesheet,
    /// the script, and the local files that any of them uses. If one of them has an error, that
    /// doesn't say what is served in its place.
    pub version: String,
}

impl ServedPage {
    /// A page of which there is nothing but an error.
    pub fn failed(error: Diagnostic) -> Self {
        let mut version = Version::default();
        version.add(&error.to_string());
        let rendered = Rendered {
            diagnostics: vec![error],
            ..Rendered::default()
        };
        Self {
            is_there: true,
            rendered: Arc::new(rendered),
            source: None,
            version: version.finish(),
        }
    }
}

impl Query for Served {
    type Output = ServedPage;
    const LEVEL: Level = Level::above(&[
        Pages::LEVEL,
        Page::LEVEL,
        BundleVersion::LEVEL,
        FileVersion::LEVEL,
    ]);

    async fn run(self, cx: Cx<Self>) -> Self::Output {
        let page = cx.get(Pages).await.get(&self.0).cloned();
        let is_there = page.is_some();
        let source = match &page {
            Some(Page::Document(path)) => Some(path.clone()),
            _ => None,
        };
        // The bundles need every output there is, which can be looked up while the page renders.
        let (rendered, bundles) = futures_util::join!(
            cx.get(page.unwrap_or(Page::NotFound)),
            cx.get(BundleVersion)
        );

        let mut version = Version::default();
        match &rendered.text {
            Some(html) => {
                version.add(html);
                let directory = self.0.parent().unwrap_or(Path::new(""));
                let files = local_files(html, &HTML_URLS, directory);
                version.add_files(&cx, files).await;
            }
            None => version.add(&format!("{:?}", rendered.diagnostics)),
        }
        version.add(&bundles);
        ServedPage {
            is_there,
            rendered,
            source,
            version: version.finish(),
        }
    }
}

/// Identifies the contents of files in the output, for a page or a sheet that isn't the one in the
/// graph any more.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct FilesVersion(BTreeSet<PathBuf>);

impl FilesVersion {
    /// Of those that the page at `path` in the output uses.
    pub fn of_page(html: &str, path: &Path) -> Self {
        let directory = path.parent().unwrap_or(Path::new(""));
        Self(local_files(html, &HTML_URLS, directory))
    }

    pub fn of_sheet(css: &str) -> Self {
        Self(local_files(css, &CSS_URLS, Path::new("")))
    }
}

impl Query for FilesVersion {
    type Output = String;
    const LEVEL: Level = Level::above(&[FileVersion::LEVEL]);

    async fn run(self, cx: Cx<Self>) -> Self::Output {
        let mut version = Version::default();
        version.add_files(&cx, self.0).await;
        version.finish()
    }
}

/// Everything about the site. Whoever has asked for this has asked for the whole graph, apart
/// from what is only there for pages that are open.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct WholeSite;

#[derive(Debug, Clone, PartialEq)]
pub struct SiteState {
    pub diagnostics: Arc<Vec<Diagnostic>>,
    /// See [`IsIncomplete`].
    pub is_complete: bool,
    pub outputs: Arc<BTreeMap<PathBuf, Output>>,
    /// Those that the pages ask for now.
    pub fonts: Arc<Vec<Font>>,
    pub hashes: Arc<KnownFiles>,
    /// The embedded posts without an archive, each with a document that embeds it.
    pub missing_posts: BTreeMap<Reference, PathBuf>,
}

impl Query for WholeSite {
    type Output = SiteState;
    const LEVEL: Level = Level::above(&[
        AllEmbeds::LEVEL,
        BlueskyPost::LEVEL,
        Outputs::LEVEL,
        SiteReport::LEVEL,
        IsIncomplete::LEVEL,
        WantedFonts::LEVEL,
        FileHashes::LEVEL,
    ]);

    async fn run(self, cx: Cx<Self>) -> Self::Output {
        let missing_posts = async {
            let embeds = cx.get(AllEmbeds).await;
            let posts = cx.all(embeds.keys().cloned().map(BlueskyPost));
            let posts = embeds.iter().zip(posts.await);
            let missing = posts.filter(|(_, post)| **post == Embed::Missing);
            missing
                .map(|((post, document), _)| (post.clone(), document.clone()))
                .collect()
        };
        // All at once, and what everything else waits for first.
        let (outputs, diagnostics, is_incomplete, fonts, hashes, missing_posts) = futures_util::join!(
            cx.get(Outputs),
            cx.get(SiteReport),
            cx.get(IsIncomplete),
            cx.get(WantedFonts),
            cx.get(FileHashes),
            missing_posts
        );
        SiteState {
            diagnostics,
            is_complete: !*is_incomplete,
            outputs,
            fonts,
            hashes,
            missing_posts,
        }
    }
}

/// Whether there can be outputs missing, because something that decides which there are can't be
/// read: a directory, a document, whose tags and embeds are then not known, the tags, a garden or
/// the colours of the preview images.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct IsIncomplete;

impl Query for IsIncomplete {
    type Output = bool;
    const LEVEL: Level = Level::above(&[
        DocumentPaths::LEVEL,
        Raw::LEVEL,
        TagsFile::LEVEL,
        Gardens::LEVEL,
        OgImages::LEVEL,
    ]);

    async fn run(self, cx: Cx<Self>) -> Self::Output {
        let paths = cx.get(DocumentPaths).await;
        let documents = cx.all(paths.iter().cloned().map(Raw)).await;
        cx.input(Unreadable).is_some()
            || documents.iter().any(|document| document.is_err())
            || cx.get(TagsFile).await.error.is_some()
            || !cx.get(Gardens).await.errors.is_empty()
            || cx.get(OgImages).await.is_err()
    }
}

// --- Private implementation details ---

/// Identifies the stylesheet and the script, with the files that the sheet uses. One that has
/// an error is left out: the last good one goes on being served.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct BundleVersion;

impl Query for BundleVersion {
    type Output = String;
    const LEVEL: Level = Level::above(&[Stylesheet::LEVEL, Script::LEVEL, FileVersion::LEVEL]);

    async fn run(self, cx: Cx<Self>) -> Self::Output {
        let mut version = Version::default();
        if let Ok(sheet) = &*cx.get(Stylesheet).await {
            version.add(sheet);
            let files = local_files(sheet, &CSS_URLS, Path::new(""));
            version.add_files(&cx, files).await;
        }
        if let Ok(script) = &*cx.get(Script).await {
            version.add(script);
        }
        version.finish()
    }
}

/// Identifies the contents of a file in the output, given its path there. `None` if there is no
/// such file, or if it is one that other queries make.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct FileVersion(PathBuf);

impl Query for FileVersion {
    type Output = Option<String>;
    const LEVEL: Level = Level::above(&[Outputs::LEVEL, FileHash::LEVEL]);

    async fn run(self, cx: Cx<Self>) -> Self::Output {
        match cx.get(Outputs).await.get(&self.0)? {
            Output::File(path) => Option::clone(&*cx.get(FileHash(path.clone())).await),
            Output::Artifact(artifact) => match artifact {
                Artifact::Font(make) => artifact_hash(make),
                Artifact::Preview(make) => artifact_hash(make),
                Artifact::Og(make) => artifact_hash(make),
                Artifact::Icon(make) => artifact_hash(make),
                Artifact::Garden(make) => artifact_hash(make),
            }
            .ok(),
            _ => None,
        }
    }
}

/// The parts of a version, which are hashed together.
#[derive(Default)]
struct Version(String);

impl Version {
    fn add(&mut self, part: &str) {
        self.0.push_str(&sha256(part.as_bytes()));
    }

    async fn add_files<Q: Query>(&mut self, cx: &Cx<Q>, files: BTreeSet<PathBuf>) {
        let versions = cx.all(files.into_iter().map(FileVersion)).await;
        for version in versions {
            self.add(version.as_deref().unwrap_or_default());
        }
    }

    fn finish(self) -> String {
        sha256(self.0.as_bytes())[..16].to_string()
    }
}

/// What comes before a URL, and what ends it.
type Delimiters = (&'static str, &'static [char]);

const HTML_URLS: [Delimiters; 3] = [
    (" src=\"", &['"']),
    (" href=\"", &['"']),
    (" poster=\"", &['"']),
];
const CSS_URLS: [Delimiters; 1] = [("url(", &[')'])];

/// The files of the site that `text` names, by their paths in the output, for a page or a sheet
/// in `directory`. Links to pages are left out.
fn local_files(text: &str, delimiters: &[Delimiters], directory: &Path) -> BTreeSet<PathBuf> {
    let mut files = BTreeSet::new();
    for (start, end) in delimiters {
        // Many times quicker than `str::split`, for pages of a quarter of a megabyte.
        for at in memchr::memmem::find_iter(text.as_bytes(), start) {
            let rest = &text[at + start.len()..];
            let url = rest.split(*end).next().unwrap_or_default();
            let url = url.trim_matches(['"', '\'']);
            let path = url.split(['?', '#']).next().unwrap_or_default();
            let name = path.rsplit('/').next().unwrap_or_default();
            if name.contains('.') && !url.contains("://") && !url.starts_with("data:") {
                files.extend(output_path(path, directory));
            }
        }
    }
    files
}

/// The path in the output that a URL's path leads to from `directory`.
fn output_path(path: &str, directory: &Path) -> Option<PathBuf> {
    let path = path.replace("&amp;", "&");
    let path = percent_encoding::percent_decode_str(&path)
        .decode_utf8()
        .ok()?;
    let from_root = match path.strip_prefix('/') {
        Some(path) => PathBuf::from(path),
        None => directory.join(&*path),
    };
    let path = paxsite_content::normalize_path(&from_root);
    let mut parts = path.components();
    parts
        .all(|part| matches!(part, Component::Normal(_)))
        .then_some(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::site::testing::TestSite;

    const POST: &str = "blog/first-post/index.html";

    #[test]
    fn local_files_are_found_wherever_they_are_named() {
        let html = r#"<a href="/blog/"> <a href="wide.png"><img src="./a%20b.png" alt="c.png">
            <video poster="../x&amp;y.jpg"> <script src="/scripts.js?v=1"> <a href="notes/">
            <img src="https://example.com/no.png"> <img src="data:image/png;base64,a.b">
            <a href="../../../../top.txt">"#;
        let files = local_files(html, &HTML_URLS, Path::new("blog/post"));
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
        let files = local_files(css, &CSS_URLS, Path::new(""));
        assert_eq!(files, set(&["fonts/a.b.woff2", "margins/a.svg"]));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_version_follows_everything_the_page_uses() {
        let site = TestSite::fixture();
        let version = async || site.get(Served(POST.into())).await.version;
        let mut versions = vec![version().await];
        let mut expect_new = async |what: &str, is_new: bool| {
            let now = version().await;
            assert_eq!(!versions.contains(&now), is_new, "{what}");
            versions.push(now);
        };
        let append = |path: &str, more: &str| {
            let text = site.io().text(path);
            site.save(path, text + more);
        };

        append("content/notes/Projects/Tools/Hammer.md", "\n\nMore.\n");
        expect_new("another document", false).await;
        append("content/blog/first-post/index.md", "\n\nMore.\n");
        expect_new("its text", true).await;
        append("assets/styles/site/page.css", "\n.more { color: red; }\n");
        expect_new("the stylesheet", true).await;
        append("assets/scripts/website.js", "\nwindow.more = 1;\n");
        expect_new("the script", true).await;
        site.save("content/blog/first-post/small.png", "another image");
        expect_new("an image", true).await;
        let gardens = site.io().text("assets/source/gardens.toml");
        site.save(
            "assets/source/gardens.toml",
            gardens.replace("0.55", "0.45"),
        );
        expect_new("a garden", true).await;
        site.save("assets/scripts/website.js", "let a = ;");
        expect_new("a broken script", true).await;
        site.save("assets/scripts/website.js", "let a = = ;");
        expect_new("a script that is still broken", false).await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_missing_page_changes_once_it_is_there() {
        let site = TestSite::fixture();
        let served = async || site.get(Served("notes/new/index.html".into())).await;
        let before = served().await;
        assert!(!before.is_there && before.rendered.text.is_some());
        site.save("content/notes/New.md", "Text.\n\n<!-- more -->\n");
        let after = served().await;
        assert!(after.is_there && after.version != before.version);
    }
}
