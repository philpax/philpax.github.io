//! The notes: which there are, and how their folders hold them.

mod tree;

use std::{
    collections::{BTreeMap, HashSet},
    path::{Path, PathBuf},
};

use paxsite_content::{
    ARCHIVE_DIRECTORY, DocumentId, INDEX_FILENAME, Location, MD_EXTENSION, notes_dir,
};
use paxsite_engine::{Cx, Level, Query};

use super::{
    documents::{Declaration, Declared, DocumentFile},
    inputs::{Dir, EntryKind},
};
use crate::views::data::ParentFolder;
use tree::{Child, Leaf, child_notes, parent_folders};

pub use tree::{Folder, branches};

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct NoteTree;

impl Query for NoteTree {
    type Output = Folder;
    const LEVEL: Level = Level::above(&[Declared::LEVEL]);

    async fn run(self, cx: Cx<Self>) -> Self::Output {
        let mut files = Vec::new();
        note_files(&cx, &notes_dir(), &mut files);
        let declared = cx.all(files.iter().cloned().map(Declared)).await;
        let redirects: HashSet<&Path> = files
            .iter()
            .zip(declared)
            .filter(|(_, declared)| matches!(**declared, Ok(Declaration::Redirect(_))))
            .map(|(file, _)| file.path())
            .collect();
        note_folder(&cx, &notes_dir(), &redirects)
    }
}

/// The folders that a note is in. Empty for any other document.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct NoteFolders(pub DocumentFile);

impl Query for NoteFolders {
    type Output = Vec<ParentFolder>;
    const LEVEL: Level = Level::above(&[NoteIds::LEVEL]);

    async fn run(self, cx: Cx<Self>) -> Self::Output {
        match self.0.is_note() {
            true => parent_folders(self.0.location(), &*cx.get(NoteIds).await),
            false => vec![],
        }
    }
}

/// The notes to list on a folder's own page. Empty for any other document.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct NoteChildren(pub DocumentFile);

impl Query for NoteChildren {
    type Output = Vec<DocumentFile>;
    const LEVEL: Level = Level::above(&[NoteTree::LEVEL]);

    async fn run(self, cx: Cx<Self>) -> Self::Output {
        if !self.0.is_note() {
            return vec![];
        }
        let tree = cx.get(NoteTree).await;
        let children = child_notes(&tree, &self.0.location().id);
        children.into_iter().cloned().collect()
    }
}

// --- Private implementation details ---

/// The id of every note that has a page.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct NoteIds;

impl Query for NoteIds {
    type Output = HashSet<DocumentId>;
    const LEVEL: Level = Level::above(&[NoteTree::LEVEL]);

    async fn run(self, cx: Cx<Self>) -> Self::Output {
        let tree = cx.get(NoteTree).await;
        let notes = tree.notes().into_iter();
        notes.map(|note| note.location().id.clone()).collect()
    }
}

/// The notes and the folders in a folder, without the archives of Bluesky posts.
fn folder_entries<Q: Query>(cx: &Cx<Q>, folder: &Path) -> Vec<(PathBuf, EntryKind)> {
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
fn note_files<Q: Query>(cx: &Cx<Q>, folder: &Path, files: &mut Vec<DocumentFile>) {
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

fn note_folder<Q: Query>(cx: &Cx<Q>, folder: &Path, redirects: &HashSet<&Path>) -> Folder {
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
    use crate::{
        site::testing::{TestSite, document, post},
        views::testing::folder,
    };

    #[tokio::test(flavor = "multi_thread")]
    async fn notes_are_found_in_their_folders() {
        let site = TestSite::fixture();
        let tree = site.get(NoteTree).await;
        let notes: Vec<_> = (tree.notes().iter())
            .map(|note| note.location().id.join("/"))
            .collect();
        assert_eq!(
            notes,
            [
                "",
                "loose/untitled-thing",
                "media/music",
                "postcards",
                "projects",
                "projects/engine",
                "projects/tools",
                "projects/tools/deep",
                "projects/tools/hammer",
            ]
        );
        let children = NoteChildren(document("content/notes/Projects/index.md"));
        assert_eq!(
            site.get(children).await,
            [
                document("content/notes/Projects/Tools/index.md"),
                document("content/notes/Projects/Engine.md"),
            ]
        );
        let folders = NoteFolders(document("content/notes/Loose/Untitled_thing.md"));
        assert_eq!(site.get(folders).await, [folder("Loose", None)]);
    }

    /// This post has the same id as the folder.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_post_does_not_list_the_notes_of_a_folder() {
        let site = TestSite::fixture();
        let of = async |path: &str| site.get(NoteChildren(document(path))).await.len();
        site.save("content/blog/projects/index.md", post("Projects", 1, ""));
        assert_eq!(of("content/blog/projects/index.md").await, 0);
        assert_eq!(of("content/notes/Projects/index.md").await, 2);
    }

    /// `X.md` and `X/index.md` have the same name and the same URL.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_note_and_a_folder_of_one_name_are_both_kept() {
        let site = TestSite::of(&[
            ("content/notes/X.md", "One."),
            ("content/notes/X/index.md", "Two."),
            ("content/notes/X/Y.md", "Three."),
        ]);
        let tree = site.get(NoteTree).await;
        assert_eq!(tree.notes().len(), 3);
    }
}
