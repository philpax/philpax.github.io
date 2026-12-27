//! What pages show of other documents.

use std::path::PathBuf;

use chrono::{DateTime, Utc};
use paxsite_engine::{Cx, query};

use crate::{
    DocumentFile, DocumentMetadata, Kind, Location,
    documents::{declared, description, metadata, published},
    kinds::{
        notes::ProjectStatus,
        tags::{Tag, document_tags},
    },
    music::shown_library_date,
    parse_markdown,
    repository::dates,
    tree::{Node, note_excerpt, plain_text},
};

/// What other pages show of a document, which few edits change.
///
/// A document that can't be read is still listed: by the name of its file or folder, and by when
/// that was first committed.
#[query]
pub async fn document_summary(cx: &Cx, document: DocumentFile) -> Summary {
    let file = document;
    let dates = cx.get(dates(file.path())).await;
    let declared = cx.get(declared(&file)).await;
    let metadata = metadata(&declared).cloned();
    let metadata = metadata.unwrap_or_else(|| DocumentMetadata::titled(file.location().title()));
    // Other pages only show these two of notes. For anything else they are left out, because
    // the date of a file that isn't committed yet changes with every edit.
    let (excerpt, last_modified) = match file.location().is_of(Kind::Notes) {
        true => {
            let description = cx.get(description(&file)).await;
            // A new export of the library counts as a change to the note that shows it.
            let library = *cx.get(shown_library_date(&file)).await;
            let last_modified = library.max(Some(dates.last_commit));
            (note_excerpt(&description), last_modified)
        }
        false => (None, None),
    };
    let title = parse_markdown(&metadata.title);
    Summary {
        source_path: file.path().to_path_buf(),
        location: file.location().clone(),
        title: plain_text(&title),
        title_markdown: title,
        short: metadata.short.as_deref().map(parse_markdown),
        excerpt,
        datetime: published(&declared, &dates),
        last_modified,
        tags: Option::clone(&*cx.get(document_tags(file)).await),
        status: metadata.status,
        authored_by: metadata.authored_by,
        draft: metadata.draft,
        standard_site_uri: metadata.standard_site.map(|record| record.uri),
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
    /// The short description, which only some documents have.
    pub short: Option<Node>,
    /// The start of a note, which stands for a short description.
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
    pub fn is_note(&self) -> bool {
        self.location.is_of(Kind::Notes)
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{TestContent, document};

    #[tokio::test(flavor = "multi_thread")]
    async fn a_note_with_the_library_is_as_new_as_the_library() {
        let path = paxsite_music::LIBRARY_PATH;
        let library = |day: &str| {
            let library = paxsite_testing::fixture_text(path);
            library.replace("2025-01-10T", &format!("2025-03-{day}T"))
        };
        let content = TestContent::of(&[
            ("content/notes/Music.md", "<MusicLibrary />"),
            ("content/notes/Other.md", "Text."),
            (path, &library("10")),
        ]);
        content.commit(0);
        let [music, other] = ["Music", "Other"]
            .map(|note| document_summary(document(&format!("content/notes/{note}.md"))));
        let (before, unchanged) = (
            content.get(music.clone()).await,
            content.get(other.clone()).await,
        );
        // What counts is the export, and not when its file was last written.
        content.save(path, library("10") + "\n");
        assert_eq!(content.get(music.clone()).await, before);
        content.save(path, library("20"));
        let after = content.get(music).await;
        assert!(after.last_modified > before.last_modified);
        assert_eq!(after.datetime, before.datetime);
        assert_eq!(content.get(other).await, unchanged);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_document_that_cannot_be_read_goes_by_its_file() {
        let path = "content/blog/broken/index.md";
        let content = TestContent::of(&[(path, "+++\nnonsense\n+++\n")]);
        content.commit(1);
        let summary = content.get(document_summary(document(path))).await;
        assert_eq!(summary.title, "broken");
        assert_eq!(summary.datetime.to_rfc3339(), "2025-01-02T00:00:00+00:00");
    }
}
