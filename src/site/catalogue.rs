//! Which documents there are, and what keeps any from being found or dated.

use paxsite_content::{DocumentType, INDEX_FILENAME, SitePage, Stream, notes_dir};
use paxsite_engine::{Cx, Level, Query};

use super::{
    documents::{Declared, DocumentFile, metadata},
    files::GitDates,
    inputs::{Dir, Stamp},
    notes::NoteTree,
    outputs::Part,
    posts::{Posts, post_folders},
};
use crate::diagnostics::Diagnostic;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Catalogue;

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

/// What is wrong with the documents. This part has no files.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct CatalogueErrors;

impl Query for CatalogueErrors {
    type Output = Part;
    const LEVEL: Level = Level::above(&[Catalogue::LEVEL, Declared::LEVEL, GitDates::LEVEL]);

    async fn run(self, cx: Cx<Self>) -> Self::Output {
        let mut found = Part::default();
        // An empty part of the site is not an error, but losing one by accident is: the next
        // build would delete all of its pages.
        let directories = Stream::ALL.map(Stream::content_dir).into_iter();
        for directory in directories.chain([notes_dir()]) {
            if cx.input(Dir(directory.clone())).is_none() {
                found.problem(Diagnostic::error(directory, "there is no such directory"));
            }
        }
        for folder in Stream::ALL
            .into_iter()
            .flat_map(|stream| post_folders(&cx, stream))
        {
            if cx.input(Stamp(folder.join(INDEX_FILENAME))).is_none() {
                let error = format!("there is no {INDEX_FILENAME} in it");
                found.problem(Diagnostic::error(folder, error));
            }
        }
        for page in SitePage::ALL.map(SitePage::path) {
            if cx.input(Stamp(page.clone())).is_none() {
                found.problem(Diagnostic::error(page, "there is no such file"));
            }
        }

        let documents = cx.get(Catalogue).await;
        let declared = cx.all(documents.all().cloned().map(Declared)).await;
        for (document, declared) in documents.all().zip(declared) {
            if let Err(error) = &*declared {
                // Its page has the same error. Here it also says that outputs can be missing,
                // because the tags and the title of the document aren't known.
                found.problem(Diagnostic::error(document.path(), error));
            }
            let is_post = matches!(document.location().document_type, DocumentType::Post(_));
            let is_dated = |declared| metadata(declared).is_none_or(|it| it.datetime.is_some());
            if is_post && !is_dated(&declared) {
                // Meanwhile it is shown with the date of its file.
                let error = "no datetime in the frontmatter";
                found.problem(Diagnostic::error(document.path(), error));
            }
        }
        let paths = documents.all().map(|file| file.path().to_path_buf());
        let dates = cx.all(paths.map(GitDates)).await;
        for (document, dates) in documents.all().zip(dates) {
            if let Err(error) = &*dates {
                // Its page and its preview show the time of the file instead, which after a fresh
                // checkout is that of the checkout.
                let error = format!("its dates can't be found out: {error}");
                found.problem(Diagnostic::error(document.path(), error));
            }
        }
        found
    }
}
