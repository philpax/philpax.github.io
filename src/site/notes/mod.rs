//! The notes: which there are, and how their folders hold them.

mod tree;

use std::collections::HashSet;

use paxsite_content::{ARCHIVE_DIRECTORY, DocumentId, MD_EXTENSION, notes_dir};
use paxsite_engine::{Cx, query};

use super::{
    documents::{Declaration, DocumentFile, declared},
    files::{files_below, required_entries},
};
use crate::views::data::ParentFolder;
use tree::{Leaf, child_notes, parent_folders};

pub use tree::{Folder, branches};

/// The notes, by the folders that hold them.
#[query]
pub async fn note_tree(cx: &Cx) -> Folder {
    required_entries(cx, notes_dir()).await;
    let files = cx.get(files_below(notes_dir())).await;
    let is_note = |path: &&std::path::PathBuf| {
        path.extension()
            .is_some_and(|extension| extension == MD_EXTENSION)
            && !path.iter().any(|name| name == ARCHIVE_DIRECTORY)
    };
    let notes = files.iter().filter(is_note);
    let notes = notes.map(|path| DocumentFile::at(path).expect("a Markdown file is a note"));
    let notes: Vec<_> = notes.collect();
    let declared = cx.all(notes.iter().map(declared)).await;
    let leaves = notes
        .into_iter()
        .zip(declared)
        .map(|(note, declared)| match *declared {
            Some(Declaration::Redirect(_)) => Leaf::Redirect(note),
            _ => Leaf::Note(note),
        });
    Folder::holding(&notes_dir(), &leaves.collect::<Vec<_>>())
}

/// The folders that a note is in. Empty for any other document.
#[query]
pub async fn note_folders(cx: &Cx, document: DocumentFile) -> Vec<ParentFolder> {
    match document.is_note() {
        true => parent_folders(document.location(), &*cx.get(note_ids()).await),
        false => vec![],
    }
}

/// The notes to list on a folder's own page. Empty for any other document.
#[query]
pub async fn note_children(cx: &Cx, document: DocumentFile) -> Vec<DocumentFile> {
    if !document.is_note() {
        return vec![];
    }
    let tree = cx.get(note_tree()).await;
    let children = child_notes(&tree, &document.location().id);
    children.into_iter().cloned().collect()
}

// --- Private implementation details ---

/// The id of every note that has a page.
#[query]
async fn note_ids(cx: &Cx) -> HashSet<DocumentId> {
    let tree = cx.get(note_tree()).await;
    let notes = tree.notes().into_iter();
    notes.map(|note| note.location().id.clone()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::site::{
        listings::rail_tree,
        tests::{TestSite, document, post},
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
        let children = note_children(document("content/notes/index.md"));
        let children = site.get(children).await;
        assert_eq!(children, [document("content/notes/New.md")]);

        let rail = site.get(rail_tree()).await;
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
        assert_eq!(site.get(note_children(document(post_file))).await, []);
    }
}
