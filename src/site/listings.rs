//! What lists of documents show. Which documents are in them is asked for apart from this, so that
//! a page only depends on the summaries it shows.

use paxsite_engine::{Cx, Level, Query};

use super::{
    documents::DocumentFile,
    notes::{NoteFolders, NoteTree, branches},
    summaries::DocumentSummary,
};
use crate::views::data::{Branch, Listed};

/// The rail beside every note. It has no excerpts, so that editing one doesn't render every
/// note again.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct RailTree;

impl Query for RailTree {
    type Output = Vec<Branch>;
    const LEVEL: Level = Level::above(&[NoteTree::LEVEL, DocumentSummary::LEVEL]);

    async fn run(self, cx: Cx<Self>) -> Self::Output {
        let tree = cx.get(NoteTree).await;
        let notes = tree.notes();
        let summaries = notes.iter().map(|note| DocumentSummary((*note).clone()));
        let summaries = cx.all(summaries).await;
        branches(&tree, &[], &notes.into_iter().zip(summaries).collect())
    }
}

/// The notes that the front page lists: those changed last.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct RecentNotes;

const RECENT_NOTES: usize = 5;

impl Query for RecentNotes {
    type Output = Vec<DocumentFile>;
    const LEVEL: Level = Level::above(&[NoteTree::LEVEL, DocumentSummary::LEVEL]);

    async fn run(self, cx: Cx<Self>) -> Self::Output {
        let tree = cx.get(NoteTree).await;
        let mut notes = tree.notes();
        // The section's own page is the index, not a note.
        notes.retain(|note| !note.location().is_notes_root());
        let summaries = notes.iter().map(|note| DocumentSummary((*note).clone()));
        let summaries = cx.all(summaries).await;
        let mut notes: Vec<_> = notes.into_iter().zip(summaries).collect();
        notes.sort_by_key(|(_, summary)| std::cmp::Reverse(summary.date()));
        let newest = notes.into_iter().take(RECENT_NOTES);
        newest.map(|(note, _)| note.clone()).collect()
    }
}

/// What [`listed`] reads, for the queries that call it.
pub const LISTED_LEVEL: Level = Level::above(&[DocumentSummary::LEVEL, NoteFolders::LEVEL]);

/// Everything that lists show of `documents`.
pub async fn listed<Q: Query>(cx: &Cx<Q>, documents: &[DocumentFile]) -> Vec<Listed> {
    let summaries = cx.all(documents.iter().cloned().map(DocumentSummary));
    let summaries = summaries.await;
    let folders = cx.all(documents.iter().cloned().map(NoteFolders));
    let folders = folders.await;
    summaries
        .into_iter()
        .zip(folders)
        .map(|(summary, folders)| Listed { summary, folders })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::site::testing::{TestSite, document};

    #[tokio::test(flavor = "multi_thread")]
    async fn the_notes_changed_last_come_first() {
        let site = TestSite::fixture();
        let new = "content/notes/New.md";
        site.save(new, "New.");
        let recent = site.get(RecentNotes).await;
        assert_eq!(recent.len(), RECENT_NOTES);
        assert_eq!(recent[0], document(new));
        assert!(!recent.contains(&document("content/notes/index.md")));
    }
}
