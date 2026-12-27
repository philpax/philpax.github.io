//! The notes: which there are, and how their folders hold them.

mod tree;

use std::{
    collections::{BTreeMap, HashSet},
    path::{Path, PathBuf},
};

use paxsite_content::{
    ARCHIVE_DIRECTORY, DocumentId, INDEX_FILENAME, Location, MD_EXTENSION, notes_dir,
};
use paxsite_engine::{Cx, query};

use super::{
    documents::{Declaration, Declared, DocumentFile},
    inputs::{Dir, EntryKind},
};
use crate::views::data::ParentFolder;
use tree::{Child, Leaf, child_notes, parent_folders};

pub use tree::{Folder, branches};

/// The notes, by the folders that hold them.
#[query]
pub async fn note_tree(cx: &Cx) -> Folder {
    let mut files = Vec::new();
    note_files(cx, &notes_dir(), &mut files);
    let declared = cx.all(files.iter().cloned().map(Declared)).await;
    let redirects: HashSet<&Path> = files
        .iter()
        .zip(declared)
        .filter(|(_, declared)| matches!(**declared, Ok(Declaration::Redirect(_))))
        .map(|(file, _)| file.path())
        .collect();
    note_folder(cx, &notes_dir(), &redirects)
}

/// The folders that a note is in. Empty for any other document.
#[query]
pub async fn note_folders(cx: &Cx, document: DocumentFile) -> Vec<ParentFolder> {
    match document.is_note() {
        true => parent_folders(document.location(), &*cx.get(NoteIds).await),
        false => vec![],
    }
}

/// The notes to list on a folder's own page. Empty for any other document.
#[query]
pub async fn note_children(cx: &Cx, document: DocumentFile) -> Vec<DocumentFile> {
    if !document.is_note() {
        return vec![];
    }
    let tree = cx.get(NoteTree).await;
    let children = child_notes(&tree, &document.location().id);
    children.into_iter().cloned().collect()
}

// --- Private implementation details ---

/// The id of every note that has a page.
#[query]
async fn note_ids(cx: &Cx) -> HashSet<DocumentId> {
    let tree = cx.get(NoteTree).await;
    let notes = tree.notes().into_iter();
    notes.map(|note| note.location().id.clone()).collect()
}

/// The notes and the folders in a folder, without the archives of Bluesky posts.
fn folder_entries(cx: &Cx, folder: &Path) -> Vec<(PathBuf, EntryKind)> {
    let entries = cx.input(Dir(folder.to_path_buf())).unwrap_or_default();
    entries
        .iter()
        .filter(|(name, _)| *name != ARCHIVE_DIRECTORY)
        .map(|(name, kind)| (folder.join(name), *kind))
        .filter(|(path, kind)| {
            *kind == EntryKind::Directory || path.extension().is_some_and(|e| e == MD_EXTENSION)
        })
        .collect()
}

/// Every note under `folder`, redirects included.
fn note_files(cx: &Cx, folder: &Path, files: &mut Vec<DocumentFile>) {
    for (path, kind) in folder_entries(cx, folder) {
        match kind {
            EntryKind::Directory => note_files(cx, &path, files),
            EntryKind::File => files.push(note(&path)),
        }
    }
}

fn note(path: &Path) -> DocumentFile {
    DocumentFile::at(path).expect("a Markdown file is a note")
}

fn note_folder(cx: &Cx, folder: &Path, redirects: &HashSet<&Path>) -> Folder {
    let name_of = |location: &Location| location.display_path.last().cloned().unwrap_or_default();
    let leaf = |file: DocumentFile| match redirects.contains(file.path()) {
        true => Leaf::Redirect(file),
        false => Leaf::Note(file),
    };

    // The folder's name comes from this path, whether or not there is such a file.
    let index_file = note(&folder.join(INDEX_FILENAME));
    let mut index = None;
    let mut children = BTreeMap::new();
    for (path, kind) in folder_entries(cx, folder) {
        let (name, node) = match kind {
            EntryKind::File if path == index_file.path() => {
                index = Some(leaf(index_file.clone()));
                continue;
            }
            EntryKind::File => {
                let file = note(&path);
                (name_of(file.location()), Child::Leaf(leaf(file)))
            }
            EntryKind::Directory => {
                let folder = note_folder(cx, &path, redirects);
                (folder.name.clone(), Child::Folder(folder))
            }
        };
        // A folder and a note can share a name, and then a URL. Both are kept, so that this
        // can be reported.
        let name = match children.contains_key(&name) {
            true => path.to_string_lossy().into_owned(),
            false => name,
        };
        children.insert(name, node);
    }
    Folder {
        name: name_of(index_file.location()),
        index,
        children,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::site::{
        listings::RailTree,
        testing::{TestSite, document, post},
    };

    /// Neither as the page of a folder nor as all that a folder holds.
    #[tokio::test(flavor = "multi_thread")]
    async fn redirects_are_not_listed() {
        let redirect = "#REDIRECT=../New.md";
        let site = TestSite::of(&[
            ("content/notes/index.md", ""),
            ("content/notes/New.md", ""),
            ("content/notes/Moved/index.md", redirect),
            ("content/notes/Moved/Kept.md", ""),
            ("content/notes/Gone/Old.md", redirect),
        ]);
        let children = NoteChildren(document("content/notes/index.md"));
        let children = site.get(children).await;
        assert_eq!(children, [document("content/notes/New.md")]);

        let rail = site.get(RailTree).await;
        let rows = rail
            .iter()
            .map(|row| (&*row.label, row.route.as_deref(), row.children.len()));
        let expected = [("Moved", None, 1), ("New", Some("/notes/new/"), 0)];
        assert_eq!(rows.collect::<Vec<_>>(), expected);
    }

    /// This post has the same id as the folder.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_post_does_not_list_the_notes_of_a_folder() {
        let site = TestSite::fixture();
        let post_file = "content/blog/projects/index.md";
        site.save(post_file, post("Projects", 1, ""));
        assert_eq!(site.get(NoteChildren(document(post_file))).await, []);
    }
}
