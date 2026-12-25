//! Which documents there are.

use paxsite_content::{SitePage, Stream};
use paxsite_engine::{Cx, Level, Query};

use super::{documents::DocumentFile, inputs::Stamp, notes::NoteTree, posts::Posts};

/// Every document of the site.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Catalogue;

#[derive(Debug, Clone, PartialEq)]
pub struct Documents {
    /// The posts, the updates and the notes. Each has a page of its own with the files beside it,
    /// can have tags, and is listed by other pages.
    pub in_sections: Vec<DocumentFile>,
    /// Those of the pages about the site.
    pub of_pages: Vec<DocumentFile>,
    /// The notes that only lead to another one, and are none themselves.
    pub redirects: Vec<DocumentFile>,
}

impl Documents {
    /// Every document that has a text.
    pub fn all(&self) -> impl Iterator<Item = &DocumentFile> {
        self.in_sections.iter().chain(&self.of_pages)
    }
}

impl Query for Catalogue {
    type Output = Documents;
    const LEVEL: Level = Level::above(&[Posts::LEVEL, NoteTree::LEVEL]);

    async fn run(self, cx: Cx<Self>) -> Self::Output {
        let mut in_sections = Vec::new();
        for posts in cx.all(Stream::ALL.map(Posts)).await {
            in_sections.extend(posts.iter().cloned());
        }
        let notes = cx.get(NoteTree).await;
        in_sections.extend(notes.notes().into_iter().cloned());

        let mut of_pages = SitePage::ALL.map(DocumentFile::of_page).to_vec();
        of_pages.retain(|page| cx.input(Stamp(page.path().to_path_buf())).is_some());
        Documents {
            in_sections,
            of_pages,
            redirects: notes.redirects().into_iter().cloned().collect(),
        }
    }
}
