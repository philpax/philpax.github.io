//! What pages show: plain data, gathered before any of it is rendered.

use std::{path::Path, sync::Arc};

use paxsite_content::{
    Body, SectionId, Summary, introduction_path,
    md::Node,
    notes::ParentFolder,
    tags::{Tag, tags_path},
};

use super::notes::Branch;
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

fn add_body_needs(body: &Body, source_path: &Path, needs: &mut Needs) {
    let Body {
        root,
        // A part of `root`.
        description: _,
        has_separator: _,
        word_count: _,
    } = body;
    needs.add(root, source_path);
}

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
        add_body_needs(body, &summary.source_path, needs);
        children.add_needs(needs);
    }
}

pub struct NotePage {
    pub section: SectionId,
    pub note: DocumentPage,
    /// The rail beside it.
    pub tree: Arc<Vec<Branch>>,
}

impl Gathered for NotePage {
    fn add_needs(&self, needs: &mut Needs) {
        // The rail has the titles without their markup.
        let Self {
            section: _,
            note,
            tree: _,
        } = self;
        note.add_needs(needs);
    }
}

pub struct PostsPage {
    pub section: SectionId,
    pub posts: Vec<Listed>,
}

impl Gathered for PostsPage {
    fn add_needs(&self, needs: &mut Needs) {
        let Self { section: _, posts } = self;
        posts.add_needs(needs);
    }
}

pub struct TagsPage {
    pub section: SectionId,
    /// Every tag, with the number of documents that have it.
    pub tags: Vec<(Tag, usize)>,
}

impl Gathered for TagsPage {
    fn add_needs(&self, _: &mut Needs) {
        let Self {
            section: _,
            tags: _,
        } = self;
    }
}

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
    pub introduction: Arc<Body>,
    pub blocks: Vec<Block>,
    pub listening: Arc<Listening>,
}

/// The newest documents of a section.
pub struct Block {
    pub section: SectionId,
    pub documents: Vec<Listed>,
}

impl Gathered for FrontPage {
    fn add_needs(&self, needs: &mut Needs) {
        let Self {
            introduction,
            blocks,
            listening: _,
        } = self;
        add_body_needs(introduction, &introduction_path(), needs);
        for Block {
            section: _,
            documents,
        } in blocks
        {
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
