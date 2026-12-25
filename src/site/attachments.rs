//! The files beside documents, which are served with them.

use std::path::{Path, PathBuf};

use paxsite_content::is_document_asset;
use paxsite_engine::{Cx, Query};

use super::{
    documents::DocumentFile,
    inputs::{Dir, EntryKind},
};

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
