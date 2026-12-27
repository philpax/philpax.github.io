//! Links between documents: where they lead, and which are broken.

use std::{
    collections::{BTreeSet, HashMap},
    path::PathBuf,
};

use paxsite_engine::{Cx, Diagnostic, files, normalize, query};

use crate::{
    DocumentFile, Location,
    catalogue::catalogue,
    context::settings,
    documents::{Declaration, declared, document_body},
    tree::{self, Node},
};

/// A URL as a document in `directory` writes it. Several documents can be rendered on one
/// page, and the same URL means something else in each directory.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Reference {
    pub directory: PathBuf,
    pub url: String,
}

/// A URL in a document, classified only by how it is written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Url<'a> {
    /// Another site, or something that is no page at all, such as an email address.
    External,
    /// A place on the same page: `#part`. An empty URL is an empty fragment.
    Fragment(&'a str),
    /// The file of another document: `../a/index.md#part`.
    Document {
        path: &'a str,
        fragment: Option<&'a str>,
    },
    /// Anything else from the root of the site: `/blog/#part`.
    Site {
        path: &'a str,
        fragment: Option<&'a str>,
    },
    /// Anything else from the directory of the document: `image.png`.
    File { path: &'a str },
}

impl<'a> Url<'a> {
    pub fn of(url: &'a str) -> Self {
        let (path, fragment) = match url.split_once('#') {
            Some((path, fragment)) => (path, Some(fragment)),
            None => (url, None),
        };
        let has_scheme = path.split_once(':').is_some_and(|(scheme, _)| {
            scheme.starts_with(|c: char| c.is_ascii_alphabetic())
                && scheme
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || "+-.".contains(c))
        });
        if has_scheme || path.starts_with("//") {
            Self::External
        } else if path.is_empty() {
            Self::Fragment(fragment.unwrap_or_default())
        } else if path.ends_with(".md") {
            Self::Document { path, fragment }
        } else if path.starts_with('/') {
            Self::Site { path, fragment }
        } else {
            Self::File { path }
        }
    }
}

/// The page that shows a document. `None` if there is no such page: nothing is there, it's a
/// draft on a site without them, or it only redirects. Links to any of those are broken.
#[query]
pub async fn link_target(cx: &Cx, document: DocumentFile) -> Option<Location> {
    let is_there = *cx.get(files::exists(document.path())).await;
    let has_page = match &*cx.get(declared(&document)).await {
        Some(Declaration::Document(metadata)) => !metadata.draft || settings(cx).drafts,
        Some(Declaration::Redirect(_)) => false,
        // One that can't be read has a page all the same.
        None => is_there,
    };
    has_page.then(|| document.location().clone())
}

/// The page that a note redirects to, or `None` if there is no such page.
#[query]
pub async fn redirect_target(cx: &Cx, document: DocumentFile) -> Option<Location> {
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
    Some(tree::Anchors::of(&body.root).into_all().collect())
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
    normalize(&reference.directory.join(&*path))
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
    use crate::testing::TestContent;

    #[test]
    fn urls_are_told_apart_by_how_they_are_written() {
        let part = Some("part");
        for (url, expected) in [
            ("https://example.com/a.md#part", Url::External),
            ("//example.com/a.png", Url::External),
            // `.md` is also Moldova's domain.
            ("mailto:someone@example.md", Url::External),
            ("tel:123", Url::External),
            ("data:image/png;base64,a", Url::External),
            ("", Url::Fragment("")),
            ("#part", Url::Fragment("part")),
            (
                "../a/index.md",
                Url::Document {
                    path: "../a/index.md",
                    fragment: None,
                },
            ),
            (
                "A.md#part",
                Url::Document {
                    path: "A.md",
                    fragment: part,
                },
            ),
            (
                "/blog/?to=https://example.com#part",
                Url::Site {
                    path: "/blog/?to=https://example.com",
                    fragment: part,
                },
            ),
            ("./a.png#part", Url::File { path: "./a.png" }),
        ] {
            assert_eq!(Url::of(url), expected, "{url}");
        }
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

    /// What is wrong with the links of the note `B`.
    async fn errors(content: &TestContent) -> Vec<String> {
        let note = DocumentFile::at(Path::new(NOTE)).unwrap();
        let errors = content.problems(checked_links(note)).await.into_iter();
        let prefix = format!("error: {NOTE}: ");
        errors
            .filter_map(|error| Some(error.strip_prefix(&prefix)?.to_string()))
            .collect()
    }

    const NOTE: &str = "content/notes/Deep/B.md";

    #[tokio::test(flavor = "multi_thread")]
    async fn links_are_checked_against_pages_and_their_headings() {
        let content = TestContent::of(&[
            ("content/notes/Deep/A.md", "# One `two`\n\n## Three"),
            ("content/blog/post/index.md", "+++\ntitle = \"Post\"\n+++\n"),
            (
                NOTE,
                "# Here\n\n\
                 [a](A.md) [b](A.md#one-two) [c](../Deep/A.md#three) [d](#here) \
                 [e](/notes/deep/a/#three) [f](../../blog/post/index.md) \
                 [g](https://example.com/A.md#gone) [h](/styles.css#gone) [i](A.md#)\n\n\
                 [j](Gone.md) [k](A.md#gone) [l](#gone) [m](/notes/deep/a/#gone) \
                 [n](../A.md#three)",
            ),
        ]);
        assert_eq!(
            errors(&content).await,
            [
                "broken .md link '../A.md#three'",
                "broken .md link 'Gone.md'",
                "broken anchor '#gone' → '/notes/deep/b/#gone'",
                "broken anchor '/notes/deep/a/#gone' → '/notes/deep/a/#gone'",
                "broken anchor 'A.md#gone' → '/notes/deep/a/#gone'",
            ]
        );
        // Which headings it has is no longer known, so links to them are left alone.
        content.save("content/notes/Deep/A.md", "+++\nnonsense\n+++\n");
        assert_eq!(
            errors(&content).await,
            [
                "broken .md link '../A.md#three'",
                "broken .md link 'Gone.md'",
                "broken anchor '#gone' → '/notes/deep/b/#gone'",
            ]
        );
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_link_leads_to_a_page_that_the_site_has() {
        let post = "+++\ntitle = \"Post\"\ndraft = true\n+++\n";
        let content = TestContent::of(&[
            ("content/blog/post/index.md", post),
            (NOTE, "[soon](../../blog/post/index.md)"),
        ]);
        assert_eq!(errors(&content).await, [""; 0]);
        let error = "broken .md link '../../blog/post/index.md'";
        assert_eq!(errors(&content.without_drafts()).await, [error]);

        content.save("content/notes/A.md", "Text.");
        content.save(NOTE, "[old](../A.md)");
        assert_eq!(errors(&content).await, [""; 0]);
        content.save("content/notes/A.md", "#REDIRECT=Other.md");
        assert_eq!(errors(&content).await, ["broken .md link '../A.md'"]);
    }
}
