//! What pages show: plain data, gathered before any of it is rendered.

use std::{path::PathBuf, sync::Arc};

use chrono::{DateTime, Utc};
use paxsite_content::{DocumentType, Location, ProjectStatus, SitePage, Tag, md::Node};

use crate::markdown::Needs;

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

    /// Adds what the title and the short description refer to.
    pub fn add_needs(&self, needs: &mut Needs) {
        needs.add(&self.title_markdown, &self.source_path);
        if let Some(short) = &self.short {
            needs.add(short, &self.source_path);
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

/// A note's parent folders by name, outermost first, with the URL of each one's page if it
/// has one.
pub type Folders = Vec<(String, Option<String>)>;

/// A document in a list.
#[derive(Debug, Clone, PartialEq)]
pub struct Listed {
    pub summary: Arc<Summary>,
    /// Empty unless it's a note.
    pub folders: Arc<Folders>,
}

/// Lists what the titles and short descriptions of `documents` refer to.
pub fn needs_of_list<'a>(documents: impl IntoIterator<Item = &'a Listed>) -> Needs {
    let mut needs = Needs::default();
    for document in documents {
        document.summary.add_needs(&mut needs);
    }
    needs
}

/// A document's own page.
pub struct DocumentPage {
    pub summary: Arc<Summary>,
    pub body: Arc<Body>,
    /// The description of the image that heads the page, if there is one.
    pub hero_alt: Option<String>,
    pub folders: Arc<Folders>,
    /// The notes listed at its end.
    pub children: Vec<Arc<Summary>>,
}

impl DocumentPage {
    pub fn needs(&self) -> Needs {
        let mut needs = Needs::default();
        needs.add(&self.body.root, &self.summary.source_path);
        self.summary.add_needs(&mut needs);
        for child in &self.children {
            child.add_needs(&mut needs);
        }
        needs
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

/// A tag's page.
pub struct TagPage {
    pub tag: Tag,
    pub description: Option<Node>,
    pub documents: Vec<Listed>,
}

impl TagPage {
    pub fn needs(&self) -> Needs {
        let mut needs = needs_of_list(&self.documents);
        if let Some(description) = &self.description {
            needs.add(description, &paxsite_content::tags_path());
        }
        needs
    }
}

pub struct FrontPage {
    pub about: Arc<Body>,
    pub posts: Vec<Listed>,
    pub updates: Vec<Listed>,
    pub notes: Vec<Listed>,
    pub listening: Arc<Listening>,
}

impl FrontPage {
    pub fn needs(&self) -> Needs {
        let mut needs = needs_of_list(self.posts.iter());
        needs.add(&self.about.root, &SitePage::About.path());
        needs
    }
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
