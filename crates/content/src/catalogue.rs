//! Which documents there are.

use paxsite_engine::{Cx, Diagnostic, files, query};

use crate::{
    CONFIG, DocumentFile, Kind, introduction_path,
    kinds::{documents_of, notes::note_tree},
};

#[derive(Debug, Clone, PartialEq)]
pub struct Documents {
    /// Those in sections with many. Each has a page of its own with the files beside it, can have
    /// tags, and is listed by other pages.
    pub in_sections: Vec<DocumentFile>,
    /// Those that are all of a section, and the introduction on the front page.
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

/// Every document of the site.
#[query]
pub async fn catalogue(cx: &Cx) -> Documents {
    let (mut in_sections, mut of_pages, mut redirects) = (vec![], vec![], vec![]);
    let introduction = introduction_path();
    match *cx.get(files::exists(&introduction)).await {
        true => of_pages.extend(DocumentFile::at(&introduction)),
        false => cx.report(Diagnostic::error(introduction, "there is no such file")),
    }
    let documents = cx.all(CONFIG.sections().map(documents_of)).await;
    for (section, documents) in CONFIG.sections().zip(documents) {
        match section.kind {
            Kind::Page => of_pages.extend(documents.iter().cloned()),
            Kind::Posts | Kind::Notes | Kind::Tags => in_sections.extend(documents.iter().cloned()),
        }
        if section.kind == Kind::Notes {
            let tree = cx.get(note_tree(section)).await;
            redirects.extend(tree.redirects().into_iter().cloned());
        }
    }
    Documents {
        in_sections,
        of_pages,
        redirects,
    }
}
