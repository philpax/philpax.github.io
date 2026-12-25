//! One document: its file, what that says, and its Markdown.

use std::{
    fmt,
    hash::{Hash, Hasher},
    path::{Path, PathBuf},
    sync::Arc,
};

use chrono::{DateTime, Utc};
use paxsite_content::{
    DocumentMetadata, DocumentType, Location, SitePage, Source, inner_text,
    md::{Component, Node, Root},
    parse_markdown,
};
use paxsite_engine::{Cx, Level, Query};

use super::files::Text;
use crate::{git::FileDates, route::Route, views::data::Body};

/// The file of a document, with the place on the site that follows from its path. There is one
/// for every path where a document can be, whether or not there is a file.
#[derive(Clone)]
pub struct DocumentFile(Arc<(PathBuf, Location)>);

impl DocumentFile {
    /// `None` if there can't be a document at `path`, which is given from the site root.
    pub fn at(path: &Path) -> Option<Self> {
        let location = Location::of(path)?;
        Some(Self(Arc::new((path.to_path_buf(), location))))
    }

    pub fn of_page(page: SitePage) -> Self {
        Self::at(&page.path()).expect("the page is a document")
    }

    /// From the site root.
    pub fn path(&self) -> &Path {
        &self.0.0
    }

    /// The directory it is in, where its relative URLs start.
    pub fn directory(&self) -> &Path {
        self.path().parent().unwrap_or(Path::new(""))
    }

    pub fn location(&self) -> &Location {
        &self.0.1
    }

    pub fn is_note(&self) -> bool {
        self.location().document_type == DocumentType::Note
    }

    /// The page that shows it.
    pub fn route(&self) -> Route {
        Route::of(self.location())
    }
}

/// Its location says nothing that its path doesn't.
impl PartialEq for DocumentFile {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0) || self.path() == other.path()
    }
}

impl Eq for DocumentFile {}

impl Hash for DocumentFile {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.path().hash(state);
    }
}

impl PartialOrd for DocumentFile {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for DocumentFile {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.path().cmp(other.path())
    }
}

impl fmt::Debug for DocumentFile {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.path().fmt(f)
    }
}

/// What a document's file says, or why it can't be read.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Raw(pub DocumentFile);

impl Query for Raw {
    type Output = Result<Source, String>;
    const LEVEL: Level = Level::above(&[Text::LEVEL]);

    async fn run(self, cx: Cx<Self>) -> Self::Output {
        let text = cx.get(Text(self.0.path().to_path_buf())).await;
        let text = text.as_ref().as_ref()?;
        Source::parse(text, self.0.location()).map_err(|e| format!("{e:#}"))
    }
}

/// What a document's file says before its text, or why it can't be read. Few edits change this, so
/// whatever doesn't show the text asks for it.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Declared(pub DocumentFile);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Declaration {
    Document(Box<DocumentMetadata>),
    /// A note that only redirects, to a path from its directory.
    Redirect(String),
}

impl Query for Declared {
    type Output = Result<Declaration, String>;
    const LEVEL: Level = Level::above(&[Raw::LEVEL]);

    async fn run(self, cx: Cx<Self>) -> Self::Output {
        match cx.get(Raw(self.0)).await.as_ref().as_ref()? {
            Source::Document(document) => {
                Ok(Declaration::Document(Box::new(document.metadata.clone())))
            }
            Source::Redirect(target) => Ok(Declaration::Redirect(target.clone())),
        }
    }
}

/// The metadata that a document declares, if it has a file that can be read.
pub fn metadata(declared: &Result<Declaration, String>) -> Option<&DocumentMetadata> {
    match declared {
        Ok(Declaration::Document(metadata)) => Some(metadata),
        Ok(Declaration::Redirect(_)) | Err(_) => None,
    }
}

/// When a document was published. A note doesn't say, and neither does a file that can't be read,
/// so for them it is when the file was first committed. A post has to say, but one that doesn't
/// keeps a place among the others in the same way: it is an error of the site, and not of every
/// page that lists it.
pub fn published(declared: &Result<Declaration, String>, dates: &FileDates) -> DateTime<Utc> {
    let datetime = metadata(declared).and_then(|metadata| metadata.datetime);
    datetime.unwrap_or(dates.first_commit)
}

/// A document's Markdown. Empty if it can't be read, or only redirects.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct DocumentBody(pub DocumentFile);

impl Query for DocumentBody {
    type Output = Body;
    const LEVEL: Level = Level::above(&[Raw::LEVEL]);

    async fn run(self, cx: Cx<Self>) -> Self::Output {
        match &*cx.get(Raw(self.0)).await {
            Ok(Source::Document(document)) => body(
                &document.description_raw,
                document.rest_of_content_raw.as_deref(),
            ),
            _ => body("", None),
        }
    }
}

/// Parses the Markdown before the separator and, if there is one, the `rest` after it.
pub fn body(description: &str, rest: Option<&str>) -> Body {
    let description = parse_markdown(description);
    let has_separator = rest.is_some();
    let Node::Root(rest) = parse_markdown(rest.unwrap_or_default()) else {
        unreachable!("Markdown is parsed into a root");
    };

    let ignored = |node: &Node| {
        matches!(
            node,
            Node::Code(_) | Node::FootnoteReference(_) | Node::FootnoteDefinition(_)
        )
    };
    let words = |nodes: &[Node]| {
        let text: String = nodes
            .iter()
            .map(|node| inner_text(node, Some(ignored)))
            .collect();
        text.split_whitespace().count()
    };
    let word_count = words(description.children()) + words(&rest.children);
    // The rest is moved, since a long document takes a while to copy.
    let mut children = description.children().to_vec();
    children.extend(rest.children);
    Body {
        word_count,
        root: Node::Root(Root { children }),
        description,
        has_separator,
    }
}

/// A document's Markdown before the separator, which is all that a feed shows of it.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Description(pub DocumentFile);

impl Query for Description {
    type Output = Node;
    const LEVEL: Level = Level::above(&[DocumentBody::LEVEL]);

    async fn run(self, cx: Cx<Self>) -> Self::Output {
        cx.get(DocumentBody(self.0)).await.description.clone()
    }
}

/// Every component in some Markdown.
pub fn components(root: &Node) -> impl Iterator<Item = &Component> {
    root.descendants().filter_map(|node| match node {
        Node::Component(component) => Some(component),
        _ => None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::site::testing::{TestSite, document};

    #[tokio::test(flavor = "multi_thread")]
    async fn a_broken_document_is_empty_and_says_why() {
        let (post, note, old) = (
            "content/blog/a/index.md",
            "content/notes/A.md",
            "content/notes/Old.md",
        );
        let site = TestSite::of(&[
            (post, "No frontmatter."),
            (old, "#REDIRECT=A.md\n"),
            (note, "+++\nunknown = 1\n+++\n\n# Heading"),
        ]);
        let error = "invalid markdown file: missing front matter".to_string();
        assert_eq!(site.get(Declared(document(post))).await, Err(error));
        let redirect = Declaration::Redirect("A.md".into());
        assert_eq!(site.get(Declared(document(old))).await, Ok(redirect));

        let error = site.get(Raw(document(note))).await.unwrap_err();
        assert!(error.starts_with("invalid note frontmatter: "), "{error}");
        assert_eq!(site.get(DocumentBody(document(note))).await.word_count, 0);
    }

    #[test]
    fn there_are_no_documents_where_none_can_be() {
        assert_eq!(DocumentFile::at(Path::new("content/tags.toml")), None);
        for page in SitePage::ALL {
            assert_eq!(DocumentFile::of_page(page).path(), page.path());
        }
    }
}
