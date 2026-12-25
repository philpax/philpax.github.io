//! The files beside documents, which are served with them.

use std::path::{Path, PathBuf};

use paxsite_content::is_document_asset;
use paxsite_engine::{Cx, Level, Query};

use super::{
    catalogue::Catalogue,
    documents::DocumentFile,
    inputs::{Dir, EntryKind},
    outputs::{Output, Part, Rank},
};

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Attachments;

impl Query for Attachments {
    type Output = Part;
    const LEVEL: Level = Level::above(&[Catalogue::LEVEL]);

    async fn run(self, cx: Cx<Self>) -> Self::Output {
        let mut attachments = Part::default();
        // Not of the introduction and the credits, which have all of `content/` beside them.
        for document in &cx.get(Catalogue).await.in_sections {
            let directory = directory_of(document);
            for file in files_beside(&cx, document) {
                let path = directory.join(file.file_name().unwrap_or_default());
                attachments.add(
                    path,
                    Rank::Document,
                    Output::File(file.clone()),
                    Some(&file),
                );
            }
        }
        attachments
    }
}

/// The files beside a document that are served with it. Every note in a folder has all of the
/// folder's.
pub fn files_beside<Q: Query>(cx: &Cx<Q>, document: &DocumentFile) -> Vec<PathBuf> {
    let directory = document.directory();
    let entries = cx.input(Dir(directory.to_path_buf())).unwrap_or_default();
    entries
        .iter()
        .filter(|(name, kind)| **kind == EntryKind::File && is_document_asset(name))
        .map(|(name, _)| directory.join(name))
        .collect()
}

/// The directory in the output that a document's page is in, and the files beside it.
pub fn directory_of(document: &DocumentFile) -> PathBuf {
    let page = document.route().output();
    page.parent().unwrap_or(Path::new("")).to_path_buf()
}
