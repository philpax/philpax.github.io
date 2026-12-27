//! What lists of documents show. Which documents are in them is asked for apart from this, so that
//! a page only depends on the summaries it shows.

use paxsite_content::{
    DocumentFile, SectionId, document_summary,
    notes::{note_folders, note_tree},
};
use paxsite_engine::{Cx, query};

use crate::views::{
    data::Listed,
    notes::{Branch, branches},
};

/// The rail beside every note. It has no excerpts, so that editing one doesn't render every
/// note again.
#[query]
pub async fn rail_tree(cx: &Cx, section: SectionId) -> Vec<Branch> {
    let tree = cx.get(note_tree(section)).await;
    let notes = tree.notes();
    let summaries = notes.iter().map(|note| document_summary(*note));
    let summaries = cx.all(summaries).await;
    branches(&tree, &[], &notes.into_iter().zip(summaries).collect())
}

pub async fn listed(cx: &Cx, documents: &[DocumentFile]) -> Vec<Listed> {
    let summaries = cx.all(documents.iter().map(document_summary));
    let summaries = summaries.await;
    let folders = cx.all(documents.iter().map(note_folders));
    let folders = folders.await;
    summaries
        .into_iter()
        .zip(folders)
        .map(|(summary, folders)| Listed { summary, folders })
        .collect()
}
