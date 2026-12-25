//! What pages show of other documents.

use paxsite_content::{
    DocumentMetadata,
    md::{note_excerpt, plain_text},
    parse_markdown,
};
use paxsite_engine::{Cx, Level, Query};

use super::{
    documents::{Declared, Description, DocumentFile, metadata, published},
    files::Dates,
    music::ShownLibraryDate,
    tags::DocumentTags,
};
use crate::views::data::Summary;

/// What other pages show of a document. Small edits rarely change it.
///
/// A document that can't be read still has a page, which fails, and still belongs in lists.
/// There it goes by the name of its file or folder, and by when that was committed.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct DocumentSummary(pub DocumentFile);

impl Query for DocumentSummary {
    type Output = Summary;
    const LEVEL: Level = Level::above(&[
        Dates::LEVEL,
        Declared::LEVEL,
        ShownLibraryDate::LEVEL,
        DocumentTags::LEVEL,
        Description::LEVEL,
    ]);

    async fn run(self, cx: Cx<Self>) -> Self::Output {
        let Self(file) = self;
        let dates = cx.get(Dates(file.path().to_path_buf())).await;
        let declared = cx.get(Declared(file.clone())).await;
        let metadata = metadata(&declared).cloned();
        let metadata =
            metadata.unwrap_or_else(|| DocumentMetadata::titled(file.location().title()));
        // No other page shows the start of anything else, nor when it was changed. For a file that
        // isn't committed yet, that is new with every edit.
        let (excerpt, last_modified) = match file.is_note() {
            true => {
                let description = cx.get(Description(file.clone())).await;
                // The library is most of the note that shows it.
                let library = *cx.get(ShownLibraryDate(file.clone())).await;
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
            tags: Option::clone(&*cx.get(DocumentTags(file)).await),
            status: metadata.status,
            authored_by: metadata.authored_by,
            draft: metadata.draft,
            standard_site_uri: metadata.standard_site.map(|record| record.uri),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::site::testing::{TestSite, document};

    #[tokio::test(flavor = "multi_thread")]
    async fn a_note_with_the_library_is_as_new_as_the_library() {
        let site = TestSite::fixture();
        let music = DocumentSummary(document("content/notes/Media/Music.md"));
        let before = site.get(music.clone()).await;
        let path = paxsite_music::LIBRARY_PATH;
        let library = site.io().text(path);
        site.save(path, library.replace("2025-01-10T", "2025-03-10T"));
        let after = site.get(music).await;
        assert!(after.last_modified > before.last_modified);
        assert_eq!(after.datetime, before.datetime);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_document_that_cannot_be_read_goes_by_its_file() {
        let path = "content/blog/broken/index.md";
        let site = TestSite::of(&[(path, "+++\nnonsense\n+++\n")]);
        site.io().commit(1);
        site.rescan_head();
        let summary = site.get(DocumentSummary(document(path))).await;
        assert_eq!(summary.title, "broken");
        assert_eq!(summary.datetime.to_rfc3339(), "2025-01-02T00:00:00+00:00");
    }
}
