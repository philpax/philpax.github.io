//! The files beside documents, which are served with them.

use std::path::{Path, PathBuf};

use paxsite_content::is_document_asset;
use paxsite_engine::{Cx, EntryKind, query};

use super::{
    catalogue::catalogue,
    documents::DocumentFile,
    files::listing,
    outputs::{File, Output},
};

/// The files beside documents, which are served with them.
#[query]
pub async fn attachments(cx: &Cx) -> Vec<File> {
    let mut attachments = Vec::new();
    // Not of the introduction and the credits, which have all of `content/` beside them.
    for document in &cx.get(catalogue()).await.in_sections {
        let directory = directory_of(document);
        for file in files_beside(cx, document).await {
            let path = directory.join(file.file_name().unwrap_or_default());
            attachments.push(File::new(path, Output::File(file.clone()), Some(&file)));
        }
    }
    attachments
}

/// The files beside a document that are served with it. Every note in a folder has all of the
/// folder's.
pub async fn files_beside(cx: &Cx, document: &DocumentFile) -> Vec<PathBuf> {
    let directory = document.directory();
    let entries = cx.get(listing(directory)).await;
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
