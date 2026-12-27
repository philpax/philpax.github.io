//! Links between documents: where they lead, and which are broken.

use std::{
    collections::{BTreeSet, HashMap},
    path::PathBuf,
};

use paxsite_content::md::Node;
use paxsite_engine::{Cx, files, query};

use super::{
    catalogue::catalogue,
    context::settings,
    documents::{Declaration, DocumentFile, declared, document_body},
};
use crate::{
    diagnostics::Diagnostic,
    markdown::{self, Reference, Url},
    route::Route,
};

/// The page that shows a document. `None` if there is no such page: nothing is there, it's a
/// draft on a site without them, or it only redirects. Links to any of those are broken.
#[query]
pub async fn link_target(cx: &Cx, document: DocumentFile) -> Option<Route> {
    let is_there = *cx.get(files::exists(document.path())).await;
    let has_page = match &*cx.get(declared(&document)).await {
        Some(Declaration::Document(metadata)) => !metadata.draft || settings(cx).drafts,
        Some(Declaration::Redirect(_)) => false,
        // One that can't be read has a page all the same.
        None => is_there,
    };
    has_page.then(|| document.route())
}

/// The page that a note redirects to, or `None` if there is no such page.
#[query]
pub async fn redirect_target(cx: &Cx, document: DocumentFile) -> Option<Route> {
    let declared = cx.get(declared(&document)).await;
    let Some(Declaration::Redirect(target)) = &*declared else {
        return None;
    };
    let mut page = None;
    let error = match linked_document(&document, target) {
        _ if target.contains('#') => "but can only lead to a whole page",
        linked => {
            if let Some(linked) = linked {
                page = Option::clone(&*cx.get(link_target(linked)).await);
            }
            "where there is no page"
        }
    };
    if page.is_none() {
        let error = format!("it redirects to {target:?}, {error}");
        cx.report(Diagnostic::error(document.path(), error));
    }
    page
}

/// The fragments that links to a document can have, or `None` if it can't be read.
#[query]
pub async fn anchors(cx: &Cx, document: DocumentFile) -> Option<BTreeSet<String>> {
    cx.get(declared(&document)).await.as_ref().as_ref()?;
    let body = cx.get(document_body(document)).await;
    Some(markdown::Anchors::of(&body.root).into_all().collect())
}

/// Reports the links in a document that lead to no page, or to no heading of one.
#[query]
pub async fn checked_links(cx: &Cx, document: DocumentFile) -> () {
    for url in cx.get(links(&document)).await.iter() {
        if let Some(error) = link_error(cx, &document, url).await {
            cx.report(Diagnostic::error(document.path(), error));
        }
    }
}

/// The file that a relative URL leads to, from the site root.
pub fn linked_file(reference: &Reference) -> PathBuf {
    let path = reference.url.split('#').next().unwrap_or_default();
    let path = percent_encoding::percent_decode_str(path).decode_utf8_lossy();
    crate::paths::normalize(&reference.directory.join(&*path))
}

// --- Private implementation details ---

/// The URL of every link in a document, as it is written.
#[query]
async fn links(cx: &Cx, document: DocumentFile) -> Vec<String> {
    let body = cx.get(document_body(document)).await;
    let links = body.root.descendants().filter_map(|node| match node {
        Node::Link(link) => Some(link.url.clone()),
        _ => None,
    });
    links.collect()
}

/// The document at each URL.
#[query]
async fn document_urls(cx: &Cx) -> HashMap<String, DocumentFile> {
    let documents = cx.get(catalogue()).await;
    let documents = documents.all();
    documents
        .map(|document| (document.location().url_path(), document.clone()))
        .collect()
}

/// The document that a relative URL in another one leads to, if one can be there.
fn linked_document(from: &DocumentFile, url: &str) -> Option<DocumentFile> {
    DocumentFile::at(&linked_file(&Reference {
        directory: from.directory().to_path_buf(),
        url: url.to_string(),
    }))
}

async fn link_error(cx: &Cx, from: &DocumentFile, url: &str) -> Option<String> {
    let (target, fragment) = match Url::of(url) {
        Url::Document { fragment, .. } => {
            let target = linked_document(from, url);
            let page = match &target {
                Some(target) => Option::clone(&*cx.get(link_target(target)).await),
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
            // The headings of other pages, such as a tag's, aren't known.
            (cx.get(document_urls()).await.get(path)?.clone(), fragment)
        }
        Url::External | Url::File { .. } => return None,
    };
    if fragment.is_empty() {
        return None;
    }
    let anchors = cx.get(anchors(&target)).await;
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
    use crate::site::tests::{TestSite, report};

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
