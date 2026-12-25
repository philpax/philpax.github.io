//! Links between documents: where they lead, and which are broken.

use std::{
    collections::{BTreeSet, HashMap},
    path::PathBuf,
};

use paxsite_content::{md::Node, normalize_path};
use paxsite_engine::{Cx, Level, Query};

use super::{
    catalogue::Catalogue,
    documents::{Declaration, Declared, DocumentBody, DocumentFile, Raw},
    inputs::{Settings, Stamp},
};
use crate::{
    diagnostics::Diagnostic,
    markdown::{self, Reference, Url},
    route::Route,
};

/// The page that shows a document. `None` if there is no such page: nothing is there, it's a
/// draft on a site without them, or it only redirects.
///
/// A published post can't link to any of those by mistake, because the link is then broken.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct LinkTarget(pub DocumentFile);

impl Query for LinkTarget {
    type Output = Option<Route>;
    const LEVEL: Level = Level::above(&[Declared::LEVEL]);

    async fn run(self, cx: Cx<Self>) -> Self::Output {
        cx.input(Stamp(self.0.path().to_path_buf()))?;
        match &*cx.get(Declared(self.0.clone())).await {
            Ok(Declaration::Document(metadata)) if metadata.draft => {
                cx.input(Settings).filter(|settings| settings.drafts)?;
            }
            Ok(Declaration::Redirect(_)) => return None,
            // One that can't be read has a page, which says why.
            Ok(Declaration::Document(_)) | Err(_) => {}
        }
        Some(self.0.route())
    }
}

/// The page that a note redirects to, or why there is none.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct RedirectTarget(pub DocumentFile);

impl Query for RedirectTarget {
    type Output = Result<Route, String>;
    const LEVEL: Level = Level::above(&[Declared::LEVEL, LinkTarget::LEVEL]);

    async fn run(self, cx: Cx<Self>) -> Self::Output {
        let Ok(Declaration::Redirect(target)) = &*cx.get(Declared(self.0.clone())).await else {
            return Err("it does not redirect".to_string());
        };
        if target.contains('#') {
            return Err(format!(
                "it redirects to {target:?}, but can only lead to a whole page"
            ));
        }
        let page = match linked_document(&self.0, target) {
            Some(document) => Option::clone(&*cx.get(LinkTarget(document)).await),
            None => None,
        };
        page.ok_or_else(|| format!("it redirects to {target:?}, where there is no page"))
    }
}

/// The fragments that links to a document can have, or `None` if it can't be read.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Anchors(pub DocumentFile);

impl Query for Anchors {
    type Output = Option<BTreeSet<String>>;
    const LEVEL: Level = Level::above(&[Raw::LEVEL, DocumentBody::LEVEL]);

    async fn run(self, cx: Cx<Self>) -> Self::Output {
        cx.get(Raw(self.0.clone())).await.as_ref().as_ref().ok()?;
        let body = cx.get(DocumentBody(self.0)).await;
        Some(markdown::Anchors::of(&body.root).into_all().collect())
    }
}

/// The links in a document that lead to no page, or to no heading of one.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct LinkErrors(pub DocumentFile);

impl Query for LinkErrors {
    type Output = Vec<Diagnostic>;
    const LEVEL: Level = Level::above(&[
        Links::LEVEL,
        LinkTarget::LEVEL,
        DocumentUrls::LEVEL,
        Anchors::LEVEL,
    ]);

    async fn run(self, cx: Cx<Self>) -> Self::Output {
        let mut errors = Vec::new();
        for url in cx.get(Links(self.0.clone())).await.iter() {
            if let Some(error) = link_error(&cx, &self.0, url).await {
                errors.push(Diagnostic::error(self.0.path(), error));
            }
        }
        errors
    }
}

/// The file that a relative URL leads to, from the site root.
pub fn linked_file(reference: &Reference) -> PathBuf {
    let path = reference.url.split('#').next().unwrap_or_default();
    let path = percent_encoding::percent_decode_str(path).decode_utf8_lossy();
    normalize_path(&reference.directory.join(&*path))
}

// --- Private implementation details ---

/// The URL of every link in a document, as it is written.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct Links(DocumentFile);

impl Query for Links {
    type Output = Vec<String>;
    const LEVEL: Level = Level::above(&[DocumentBody::LEVEL]);

    async fn run(self, cx: Cx<Self>) -> Self::Output {
        let body = cx.get(DocumentBody(self.0)).await;
        let links = body.root.descendants().filter_map(|node| match node {
            Node::Link(link) => Some(link.url.clone()),
            _ => None,
        });
        links.collect()
    }
}

/// Each document by its page's URL.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct DocumentUrls;

impl Query for DocumentUrls {
    type Output = HashMap<String, DocumentFile>;
    const LEVEL: Level = Level::above(&[Catalogue::LEVEL]);

    async fn run(self, cx: Cx<Self>) -> Self::Output {
        let documents = cx.get(Catalogue).await;
        let documents = documents.all();
        documents
            .map(|document| (document.location().url_path(), document.clone()))
            .collect()
    }
}

/// The document that a relative URL in another one leads to, if one can be there.
fn linked_document(from: &DocumentFile, url: &str) -> Option<DocumentFile> {
    DocumentFile::at(&linked_file(&Reference {
        directory: from.directory().to_path_buf(),
        url: url.to_string(),
    }))
}

/// What is wrong with the link to `url` in a document, if anything is.
async fn link_error<Q: Query>(cx: &Cx<Q>, from: &DocumentFile, url: &str) -> Option<String> {
    let (target, fragment) = match Url::of(url) {
        Url::Document { fragment, .. } => {
            let target = linked_document(from, url);
            let page = match &target {
                Some(target) => Option::clone(&*cx.get(LinkTarget(target.clone())).await),
                None => None,
            };
            if page.is_none() {
                return Some(format!("broken .md link '{url}'"));
            }
            (target?, fragment?)
        }
        Url::Fragment(fragment) => (from.clone(), fragment),
        Url::Site { path, fragment } => {
            let fragment = fragment?;
            // Anything else that is served has no headings that are known.
            (cx.get(DocumentUrls).await.get(path)?.clone(), fragment)
        }
        Url::External | Url::File { .. } => return None,
    };
    if fragment.is_empty() {
        return None;
    }
    let anchors = cx.get(Anchors(target.clone())).await;
    if Option::as_ref(&anchors)?.contains(fragment) {
        return None;
    }
    let page = target.location().url_path();
    Some(format!("broken anchor '{url}' → '{page}#{fragment}'"))
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;
    use crate::site::testing::{TestSite, document, report, settings};

    #[tokio::test(flavor = "multi_thread")]
    async fn links_lead_to_pages_that_are_published() {
        let site = TestSite::fixture();
        let target = async |path: &str| {
            let target = site.get(LinkTarget(document(path))).await;
            target.map(|page| page.url())
        };
        for (path, url) in [
            // Shown on the front page.
            ("content/about.md", Some("/")),
            ("content/notes/index.md", Some("/notes/")),
            (
                "content/notes/Projects/Engine.md",
                Some("/notes/projects/engine/"),
            ),
            (
                "content/blog/unfinished/index.md",
                Some("/blog/unfinished/"),
            ),
            // A redirect, and no file at all.
            ("content/notes/Projects/Motor.md", None),
            ("content/notes/Projects/Gone.md", None),
        ] {
            assert_eq!(target(path).await.as_deref(), url, "{path}");
        }
        site.engine()
            .edit(|edit| edit.set(Settings, settings(false)));
        assert_eq!(target("content/blog/unfinished/index.md").await, None);

        site.save("content/notes/Projects/Engine.md", "+++\nnonsense\n+++\n");
        assert!(target("content/notes/Projects/Engine.md").await.is_some());
    }

    #[test]
    fn a_link_can_escape_the_characters_of_a_path() {
        let file = |url: &str| {
            linked_file(&Reference {
                directory: "content/notes/A".into(),
                url: url.into(),
            })
        };
        assert_eq!(
            file("../Two%20words.md#a%20b"),
            Path::new("content/notes/Two words.md")
        );
        assert_eq!(file("./b.png"), Path::new("content/notes/A/b.png"));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn links_and_anchors_are_found_anywhere_in_the_body() {
        let (a, b) = ("content/notes/A.md", "content/notes/B.md");
        let site = TestSite::of(&[
            (
                a,
                "[a](b.md) text.\n\n<!-- more -->\n\n# One `two`\n\n- [c](#one-two)",
            ),
            (b, "+++\nnonsense\n+++\n"),
        ]);
        assert_eq!(site.get(Links(document(a))).await, ["b.md", "#one-two"]);
        let anchors = BTreeSet::from(["one-two".to_string()]);
        assert_eq!(site.get(Anchors(document(a))).await, Some(anchors));
        // Not known, rather than none.
        assert_eq!(site.get(Anchors(document(b))).await, None);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn links_are_checked_against_pages_and_their_headings() {
        let site = TestSite::fixture();
        site.save(
            "content/notes/Deep/A.md",
            "<!-- more -->\n\n# One `two`\n\n## Three",
        );
        site.save(
            "content/notes/Deep/B.md",
            "<!-- more -->\n\n# Here\n\n\
             [a](A.md) [b](A.md#one-two) [c](../Deep/A.md#three) [d](#here) \
             [e](/notes/deep/a/#three) [f](../../blog/first-post/index.md) \
             [g](https://example.com/A.md#gone) [h](/styles.css#gone) [i](A.md#)\n\n\
             [j](Gone.md) [k](A.md#gone) [l](#gone) [m](/notes/deep/a/#gone) \
             [n](../A.md#three)",
        );
        assert_eq!(
            report(&site).await,
            [
                "broken .md link '../A.md#three'",
                "broken .md link 'Gone.md'",
                "broken anchor '#gone' → '/notes/deep/b/#gone'",
                "broken anchor '/notes/deep/a/#gone' → '/notes/deep/a/#gone'",
                "broken anchor 'A.md#gone' → '/notes/deep/a/#gone'",
            ]
            .map(|error| format!("error: content/notes/Deep/B.md: {error}"))
        );
        // Which headings it has is no longer known, so links to them are left alone.
        site.save("content/notes/Deep/A.md", "+++\nnonsense\n+++\n");
        let mut found = report(&site).await;
        assert!(
            found
                .remove(0)
                .starts_with("error: content/notes/Deep/A.md: ")
        );
        assert_eq!(
            found,
            [
                "broken .md link '../A.md#three'",
                "broken .md link 'Gone.md'",
                "broken anchor '#gone' → '/notes/deep/b/#gone'",
            ]
            .map(|error| format!("error: content/notes/Deep/B.md: {error}"))
        );
    }
}
