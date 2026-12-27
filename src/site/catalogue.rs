//! Which documents there are.

use paxsite_content::{SitePage, Stream};
use paxsite_engine::{Cx, files, query};

use super::{documents::DocumentFile, notes::note_tree, posts::posts};
use crate::diagnostics::Diagnostic;

#[derive(Debug, Clone, PartialEq)]
pub struct Documents {
    /// The posts, the updates and the notes. Each has a page of its own with the files beside it,
    /// can have tags, and is listed by other pages.
    pub in_sections: Vec<DocumentFile>,
    /// The introduction on the front page, and the credits.
    pub of_pages: Vec<DocumentFile>,
    /// The notes that only redirect to another one.
    pub redirects: Vec<DocumentFile>,
}

impl Documents {
    /// Every document but the redirects, which have no text.
    pub fn all(&self) -> impl Iterator<Item = &DocumentFile> {
        self.in_sections.iter().chain(&self.of_pages)
    }
}

/// Every document of the site, by what kind of page shows it.
#[query]
pub async fn catalogue(cx: &Cx) -> Documents {
    let mut in_sections = Vec::new();
    for posts in cx.all(Stream::ALL.map(posts)).await {
        in_sections.extend(posts.iter().cloned());
    }
    let notes = cx.get(note_tree()).await;
    in_sections.extend(notes.notes().into_iter().cloned());

    let mut of_pages = Vec::new();
    for page in SitePage::ALL.map(DocumentFile::of_page) {
        match *cx.get(files::exists(page.path())).await {
            true => of_pages.push(page),
            false => cx.report(Diagnostic::error(page.path(), "there is no such file")),
        }
    }
    Documents {
        in_sections,
        of_pages,
        redirects: notes.redirects().into_iter().cloned().collect(),
    }
}
