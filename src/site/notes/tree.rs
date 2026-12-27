//! What the notes' folders say: the rail, a folder's index and a note's breadcrumb.

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    path::Path,
    sync::Arc,
};

use paxsite_content::{DocumentId, DocumentType, INDEX_FILENAME, Location, slugify};

use crate::{
    site::documents::DocumentFile,
    views::data::{Branch, ParentFolder, Summary},
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Folder {
    pub name: String,
    /// The folder's own page.
    pub index: Option<Leaf>,
    /// By name, or by path if another child has the name already.
    pub children: BTreeMap<String, Child>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Child {
    Folder(Folder),
    Leaf(Leaf),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Leaf {
    Note(DocumentFile),
    Redirect(DocumentFile),
}

impl Leaf {
    pub fn file(&self) -> &DocumentFile {
        match self {
            Self::Note(file) | Self::Redirect(file) => file,
        }
    }
}

impl Folder {
    /// The folder at `directory`. `leaves` are those in it at any depth, by path.
    pub fn holding(directory: &Path, leaves: &[Leaf]) -> Self {
        let name_of =
            |location: &Location| location.display_path.last().cloned().unwrap_or_default();
        // The folder's name comes from this path, whether or not there is such a file.
        let index_file = DocumentFile::at(&directory.join(INDEX_FILENAME));
        let index_file = index_file.expect("a folder of notes can have an index");
        let mut folder = Self {
            name: name_of(index_file.location()),
            index: None,
            children: BTreeMap::new(),
        };
        // What is in one folder comes together, since the leaves are in order.
        let below = |leaf: &Leaf| {
            let path = leaf.file().path().strip_prefix(directory);
            let mut names = path.expect("the leaf is in the folder").iter();
            (
                names.next().map(|name| directory.join(name)),
                names.next().is_some(),
            )
        };
        for leaves in leaves.chunk_by(|a, b| below(a).0 == below(b).0) {
            let (Some(path), is_in_folder) = below(&leaves[0]) else {
                continue;
            };
            let (name, child) = match is_in_folder {
                true => {
                    let folder = Self::holding(&path, leaves);
                    (folder.name.clone(), Child::Folder(folder))
                }
                false if path == index_file.path() => {
                    folder.index = Some(leaves[0].clone());
                    continue;
                }
                false => {
                    let name = name_of(leaves[0].file().location());
                    (name, Child::Leaf(leaves[0].clone()))
                }
            };
            // A folder and a note can share a name, and then a URL. Both are kept, so that this
            // can be reported.
            let name = match folder.children.contains_key(&name) {
                true => path.to_string_lossy().into_owned(),
                false => name,
            };
            folder.children.insert(name, child);
        }
        folder
    }

    /// Every note at any depth, without redirects.
    pub fn notes(&self) -> Vec<&DocumentFile> {
        let mut notes: Vec<_> = self.page().into_iter().collect();
        for child in self.children.values() {
            match child {
                Child::Folder(folder) => notes.extend(folder.notes()),
                Child::Leaf(Leaf::Note(note)) => notes.push(note),
                Child::Leaf(Leaf::Redirect(_)) => {}
            }
        }
        notes
    }

    pub fn redirects(&self) -> Vec<&DocumentFile> {
        fn redirect(leaf: &Leaf) -> Option<&DocumentFile> {
            match leaf {
                Leaf::Redirect(file) => Some(file),
                Leaf::Note(_) => None,
            }
        }
        let mut files: Vec<_> = self.index.iter().filter_map(redirect).collect();
        for child in self.children.values() {
            match child {
                Child::Folder(folder) => files.extend(folder.redirects()),
                Child::Leaf(leaf) => files.extend(redirect(leaf)),
            }
        }
        files
    }
}

/// A folder's children as rows of the rail: folders first, then notes, each by name. A folder
/// holding only its own page is a note. `path` is the folder's own, as slugs, and `summaries`
/// has every note.
pub fn branches(
    folder: &Folder,
    path: &[String],
    summaries: &HashMap<&DocumentFile, Arc<Summary>>,
) -> Vec<Branch> {
    let leaf = |note: &DocumentFile| {
        let summary = &summaries[note];
        Branch {
            path: summary.location.id.clone(),
            label: summary.title.clone(),
            route: Some(summary.url_path()),
            at: Some(summary.date()),
            children: vec![],
        }
    };
    let mut branches: Vec<Branch> = folder
        .children
        .values()
        .filter_map(|child| match child {
            Child::Folder(folder) if folder.is_leaf() => folder.page().map(leaf),
            Child::Folder(folder) => {
                let notes = folder.notes();
                if notes.is_empty() {
                    return None;
                }
                let path = [path, &[slugify(&folder.name)]].concat();
                let dates = notes.iter().map(|note| summaries[*note].date());
                Some(Branch {
                    label: folder.name.clone(),
                    route: folder.page().map(|note| note.location().url_path()),
                    at: dates.max(),
                    children: branches(folder, &path, summaries),
                    path,
                })
            }
            Child::Leaf(Leaf::Note(note)) => Some(leaf(note)),
            Child::Leaf(Leaf::Redirect(_)) => None,
        })
        .filter(|b| !b.label.trim().is_empty())
        .collect();
    branches.sort_by_cached_key(|b| (b.children.is_empty(), b.label.to_lowercase()));
    branches
}

/// The notes to list on the page of the note `id`, if it's a folder's: those immediately
/// below it, subfolders first and then notes, each by title.
pub fn child_notes<'a>(tree: &'a Folder, id: &DocumentId) -> Vec<&'a DocumentFile> {
    let Some(folder) = folder_of(tree, id) else {
        return vec![];
    };
    let mut entries: Vec<(bool, &DocumentFile)> = folder
        .children
        .values()
        .filter_map(|child| match child {
            Child::Folder(folder) => Some((!folder.is_leaf(), folder.page()?)),
            Child::Leaf(Leaf::Note(note)) => Some((false, note)),
            Child::Leaf(Leaf::Redirect(_)) => None,
        })
        .collect();
    entries.sort_by_cached_key(|(folder, note)| {
        let title = note.location().title().to_lowercase();
        (!*folder, title, note.location().id.clone())
    });
    entries.into_iter().map(|(_, note)| note).collect()
}

/// The folders that a note is in, outermost first. `notes` has the id of every note, which tells
/// whether a folder has a page to link to.
pub fn parent_folders(location: &Location, notes: &HashSet<DocumentId>) -> Vec<ParentFolder> {
    (1..location.display_path.len())
        .map(|depth| {
            let folder = Location {
                document_type: DocumentType::Note,
                id: location.id[..depth].to_vec(),
                display_path: location.display_path[..depth].to_vec(),
            };
            ParentFolder {
                name: folder.title(),
                url: notes.contains(&folder.id).then(|| folder.url_path()),
            }
        })
        .collect()
}

// --- Private implementation details ---

impl Folder {
    fn page(&self) -> Option<&DocumentFile> {
        match &self.index {
            Some(Leaf::Note(note)) => Some(note),
            Some(Leaf::Redirect(_)) | None => None,
        }
    }

    /// Whether the folder has a page and nothing else, and so is a single note rather than a
    /// folder to open.
    fn is_leaf(&self) -> bool {
        self.index.is_some() && self.children.is_empty()
    }
}

/// The folder whose own page is the note `id`.
fn folder_of<'a>(folder: &'a Folder, id: &DocumentId) -> Option<&'a Folder> {
    if folder.page().is_some_and(|note| note.location().id == *id) {
        return Some(folder);
    }
    folder.children.values().find_map(|child| match child {
        Child::Folder(folder) => folder_of(folder, id),
        Child::Leaf(_) => None,
    })
}
