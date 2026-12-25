//! What pages show: plain data, gathered before any of it is rendered.

use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

use chrono::{DateTime, Utc};
use paxsite_content::{
    DocumentType, Location, ProjectStatus, SitePage, Stream, Tag, md::Node, tags_path,
};

use crate::{markdown::Needs, route::Route};

/// Everything that a view is given. What the Markdown in it refers to is looked up before the view
/// is called, and that is all that the view can show.
///
/// So that none is forgotten, `add_needs` takes a value apart without `..`: a new field doesn't
/// compile until it says there whether it has any Markdown. It adds all there is, whether or not
/// the view shows it.
pub trait Gathered {
    /// Adds what the Markdown in this refers to.
    fn add_needs(&self, needs: &mut Needs);
}

impl Gathered for () {
    fn add_needs(&self, _: &mut Needs) {}
}

impl<T: Gathered> Gathered for Arc<T> {
    fn add_needs(&self, needs: &mut Needs) {
        T::add_needs(self, needs);
    }
}

impl<T: Gathered> Gathered for Vec<T> {
    fn add_needs(&self, needs: &mut Needs) {
        self.iter().for_each(|item| item.add_needs(needs));
    }
}

/// What other pages show of a document. It has no word count, which only the document's own
/// page shows, so that most edits to a document's body leave it as it was.
#[derive(Debug, Clone, PartialEq)]
pub struct Summary {
    pub source_path: PathBuf,
    pub location: Location,
    /// Without its markup.
    pub title: String,
    pub title_markdown: Node,
    /// A post's or an update's short description.
    pub short: Option<Node>,
    /// The start of a note.
    pub excerpt: Option<String>,
    /// When it was published, or a note was first committed.
    pub datetime: DateTime<Utc>,
    /// Only of a note.
    pub last_modified: Option<DateTime<Utc>>,
    /// `None` if the document doesn't mention tags at all.
    pub tags: Option<Vec<Tag>>,
    pub status: Option<ProjectStatus>,
    pub authored_by: Option<String>,
    pub draft: bool,
    /// AT-URI of the document's `site.standard.document` record, once it has one.
    pub standard_site_uri: Option<String>,
}

impl Summary {
    pub fn document_type(&self) -> DocumentType {
        self.location.document_type
    }

    pub fn is_note(&self) -> bool {
        self.document_type() == DocumentType::Note
    }

    pub fn url_path(&self) -> String {
        self.location.url_path()
    }

    /// The date shown with the document, which it is sorted by: when a note was last
    /// changed, and when anything else was published.
    pub fn date(&self) -> DateTime<Utc> {
        match self.is_note() {
            true => self.last_modified.unwrap_or(self.datetime),
            false => self.datetime,
        }
    }
}

impl Gathered for Summary {
    fn add_needs(&self, needs: &mut Needs) {
        let Self {
            source_path,
            title_markdown,
            short,
            location: _,
            title: _,
            excerpt: _,
            datetime: _,
            last_modified: _,
            tags: _,
            status: _,
            authored_by: _,
            draft: _,
            standard_site_uri: _,
        } = self;
        for markdown in [title_markdown].into_iter().chain(short) {
            needs.add(markdown, source_path);
        }
    }
}

/// A document's Markdown.
#[derive(Debug, Clone, PartialEq)]
pub struct Body {
    /// All of it as one tree.
    pub root: Node,
    /// What comes before the separator, or everything if there is none.
    pub description: Node,
    pub has_separator: bool,
    pub word_count: usize,
}

impl Body {
    /// Adds what the document, which is the file at `source_path`, refers to.
    fn add_needs(&self, source_path: &Path, needs: &mut Needs) {
        let Self {
            root,
            // A part of it.
            description: _,
            has_separator: _,
            word_count: _,
        } = self;
        needs.add(root, source_path);
    }
}

/// A folder that a note is in.
#[derive(Debug, Clone, PartialEq)]
pub struct ParentFolder {
    pub name: String,
    /// The URL of its page, if it has one.
    pub url: Option<String>,
}

/// A document in a list.
#[derive(Debug, Clone, PartialEq)]
pub struct Listed {
    pub summary: Arc<Summary>,
    /// Outermost first. Empty unless it's a note.
    pub folders: Arc<Vec<ParentFolder>>,
}

impl Gathered for Listed {
    fn add_needs(&self, needs: &mut Needs) {
        let Self {
            summary,
            folders: _,
        } = self;
        summary.add_needs(needs);
    }
}

/// A document's own page.
pub struct DocumentPage {
    pub summary: Arc<Summary>,
    pub body: Arc<Body>,
    /// The description of the image that heads the page, if there is one.
    pub hero_alt: Option<String>,
    /// Outermost first. Empty unless it's a note.
    pub folders: Arc<Vec<ParentFolder>>,
    /// The notes listed at its end.
    pub children: Vec<Arc<Summary>>,
}

impl Gathered for DocumentPage {
    fn add_needs(&self, needs: &mut Needs) {
        let Self {
            summary,
            body,
            hero_alt: _,
            folders: _,
            children,
        } = self;
        summary.add_needs(needs);
        body.add_needs(&summary.source_path, needs);
        children.add_needs(needs);
    }
}

/// A note's own page.
pub struct NotePage {
    pub note: DocumentPage,
    /// The rail beside it.
    pub tree: Arc<Vec<Branch>>,
}

impl Gathered for NotePage {
    fn add_needs(&self, needs: &mut Needs) {
        // The rail has the titles without their markup.
        let Self { note, tree: _ } = self;
        note.add_needs(needs);
    }
}

/// A row of the notes rail: a note, or a folder that may have its own page.
#[derive(Debug, Clone, PartialEq)]
pub struct Branch {
    /// Ids of notes beneath a folder start with this; a note's is its id.
    pub path: paxsite_content::DocumentId,
    pub label: String,
    pub route: Option<String>,
    /// Last touch of this note, or of the freshest note under this folder.
    pub at: Option<DateTime<Utc>>,
    pub children: Vec<Branch>,
}

/// The list of a stream's posts.
pub struct StreamPage {
    pub stream: Stream,
    pub posts: Vec<Listed>,
}

impl Gathered for StreamPage {
    fn add_needs(&self, needs: &mut Needs) {
        let Self { stream: _, posts } = self;
        posts.add_needs(needs);
    }
}

/// The list of all tags, each with the number of documents that have it.
pub struct TagsPage(pub Vec<(Tag, usize)>);

impl Gathered for TagsPage {
    fn add_needs(&self, _: &mut Needs) {
        let Self(_) = self;
    }
}

/// A tag's page.
pub struct TagPage {
    pub tag: Tag,
    pub description: Option<Node>,
    pub documents: Vec<Listed>,
}

impl Gathered for TagPage {
    fn add_needs(&self, needs: &mut Needs) {
        let Self {
            tag: _,
            description,
            documents,
        } = self;
        if let Some(description) = description {
            needs.add(description, &tags_path());
        }
        documents.add_needs(needs);
    }
}

pub struct FrontPage {
    pub about: Arc<Body>,
    pub posts: Vec<Listed>,
    pub updates: Vec<Listed>,
    pub notes: Vec<Listed>,
    pub listening: Arc<Listening>,
}

impl Gathered for FrontPage {
    fn add_needs(&self, needs: &mut Needs) {
        let Self {
            about,
            posts,
            updates,
            notes,
            listening: _,
        } = self;
        about.add_needs(&SitePage::About.path(), needs);
        for documents in [posts, updates, notes] {
            documents.add_needs(needs);
        }
    }
}

/// A page that leads to another one.
impl Gathered for Route {
    fn add_needs(&self, _: &mut Needs) {}
}

/// The front page's listening block.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Listening {
    pub title: &'static str,
    /// The page of the whole library.
    pub href: Option<String>,
    pub albums: Vec<ListenedAlbum>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ListenedAlbum {
    pub artist: String,
    pub album: String,
    pub plays: u64,
    /// Cover art URL, if the export saved one.
    pub cover: Option<String>,
    /// The album's and artist's locations in the library.
    pub album_href: Option<String>,
    pub artist_href: Option<String>,
}
