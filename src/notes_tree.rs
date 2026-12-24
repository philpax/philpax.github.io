//! What the notes' folders say: the rail, a folder's index and a note's breadcrumb.

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    path::{Path, PathBuf},
    sync::Arc,
};

use paxsite_content::{DocumentId, DocumentType, Location, slugify};

use crate::views::data::{Branch, Folders, Summary};

/// A folder of notes.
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
    Note(Note),
    /// The path of a note that only redirects.
    Redirect(PathBuf),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Note {
    pub path: PathBuf,
    pub location: Location,
}

impl Folder {
    /// Every note in the folder and those in it, without redirects.
    pub fn notes(&self) -> Vec<&Note> {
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

    /// The paths of the notes that only redirect.
    pub fn redirects(&self) -> Vec<PathBuf> {
        let redirect = |leaf: &Leaf| match leaf {
            Leaf::Redirect(path) => Some(path.clone()),
            Leaf::Note(_) => None,
        };
        let mut paths: Vec<_> = self.index.iter().filter_map(redirect).collect();
        for child in self.children.values() {
            match child {
                Child::Folder(folder) => paths.extend(folder.redirects()),
                Child::Leaf(leaf) => paths.extend(redirect(leaf)),
            }
        }
        paths
    }
}

/// A folder's children as rows of the rail: folders first, then notes, each by name. A folder
/// holding only its own page is a note. `path` is the folder's own, as slugs, and `summaries`
/// has every note by its path.
pub fn branches(
    folder: &Folder,
    path: &[String],
    summaries: &HashMap<&Path, Arc<Summary>>,
) -> Vec<Branch> {
    let leaf = |note: &Note| {
        let summary = &summaries[note.path.as_path()];
        Branch {
            path: summary.location.id.clone(),
            label: summary.title.clone(),
            route: Some(summary.url_path()),
            at: summary.date(),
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
                let dates = notes
                    .iter()
                    .filter_map(|note| summaries[note.path.as_path()].date());
                Some(Branch {
                    label: folder.name.clone(),
                    route: folder.page().map(|note| note.location.url_path()),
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
pub fn child_notes<'a>(tree: &'a Folder, id: &DocumentId) -> Vec<&'a Note> {
    let Some(folder) = folder_of(tree, id) else {
        return vec![];
    };
    let mut entries: Vec<(bool, &Note)> = folder
        .children
        .values()
        .filter_map(|child| match child {
            Child::Folder(folder) => Some((!folder.is_leaf(), folder.page()?)),
            Child::Leaf(Leaf::Note(note)) => Some((false, note)),
            Child::Leaf(Leaf::Redirect(_)) => None,
        })
        .collect();
    entries.sort_by_cached_key(|(folder, note)| {
        let title = note.location.title().to_lowercase();
        (!*folder, title, note.location.id.clone())
    });
    entries.into_iter().map(|(_, note)| note).collect()
}

/// A note's parent folders. `notes` holds the id of every note, which a folder needs one of
/// for its page. Any other document has none.
pub fn parent_folders(location: &Location, notes: &HashSet<DocumentId>) -> Folders {
    if location.document_type != DocumentType::Note {
        return vec![];
    }
    (1..location.display_path.len())
        .map(|depth| {
            let folder = Location {
                document_type: DocumentType::Note,
                id: location.id[..depth].to_vec(),
                display_path: location.display_path[..depth].to_vec(),
            };
            let route = notes.contains(&folder.id).then(|| folder.url_path());
            (folder.title(), route)
        })
        .collect()
}

// --- Private implementation details ---

impl Folder {
    /// The note that is the folder's own page.
    fn page(&self) -> Option<&Note> {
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
    if folder.page().is_some_and(|note| note.location.id == *id) {
        return Some(folder);
    }
    folder.children.values().find_map(|child| match child {
        Child::Folder(folder) => folder_of(folder, id),
        Child::Leaf(_) => None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::views::testing;

    /// A note at `path`, given as its folders and its name.
    fn note(path: &[&str]) -> Leaf {
        let note = testing::note(path);
        Leaf::Note(Note {
            path: note.source_path,
            location: note.location,
        })
    }

    fn redirect() -> Leaf {
        Leaf::Redirect("redirect.md".into())
    }

    fn folder<const N: usize>(
        name: &str,
        index: Option<Leaf>,
        children: [(&str, Child); N],
    ) -> Folder {
        Folder {
            name: name.into(),
            index,
            children: children.map(|(name, child)| (name.into(), child)).into(),
        }
    }

    fn tree() -> Folder {
        use Child::{Folder, Leaf};
        let zeta = folder(
            "Zeta",
            Some(note(&["Projects", "Zeta", "index"])),
            [("Hidden", Leaf(note(&["Projects", "Zeta", "Hidden"])))],
        );
        let alpha = folder("Alpha", Some(note(&["Projects", "Alpha", "index"])), []);
        let unpaged = folder(
            "No page",
            None,
            [("Deep", Leaf(note(&["Projects", "No page", "Deep"])))],
        );
        let projects = folder(
            "Projects",
            Some(note(&["Projects", "index"])),
            [
                ("Alpha", Folder(alpha)),
                ("No page", Folder(unpaged)),
                ("Old", Leaf(redirect())),
                (
                    "Old folder",
                    Folder(folder("Old folder", Some(redirect()), [])),
                ),
                ("Zeta", Folder(zeta)),
                ("beta", Leaf(note(&["Projects", "beta"]))),
            ],
        );
        folder(
            "Home",
            Some(note(&["index"])),
            [("Projects", Folder(projects))],
        )
    }

    fn id(path: &str) -> DocumentId {
        path.split('/')
            .filter(|part| !part.is_empty())
            .map(String::from)
            .collect()
    }

    #[test]
    fn child_notes_are_immediate_with_folders_first() {
        let children = |path: &str| -> Vec<String> {
            child_notes(&tree(), &id(path))
                .iter()
                .map(|note| note.location.title())
                .collect()
        };
        assert_eq!(children("projects"), ["Zeta", "Alpha", "beta"]);
        assert_eq!(children(""), ["Projects"]);
        // A note, a folder with only its own page, one with no page, and none at all.
        for path in [
            "projects/beta",
            "projects/alpha",
            "projects/no-page",
            "gone",
        ] {
            assert_eq!(children(path), [""; 0], "{path}");
        }
    }

    #[test]
    fn redirects_and_unpaged_folders_are_not_child_notes() {
        let unpaged = folder(
            "Unpaged",
            None,
            [("A", Child::Leaf(note(&["Unpaged", "A"])))],
        );
        let tree = folder(
            "Home",
            Some(note(&["index"])),
            [
                ("Old", Child::Leaf(redirect())),
                ("Unpaged", Child::Folder(unpaged)),
            ],
        );
        assert!(child_notes(&tree, &vec![]).is_empty());
    }

    #[test]
    fn branches_put_folders_first_and_leave_out_redirects() {
        fn outline(branches: &[Branch]) -> String {
            branches
                .iter()
                .map(|b| {
                    let page = if b.route.is_some() { "" } else { "*" };
                    format!("{}{page}({})", b.label, outline(&b.children))
                })
                .collect()
        }
        let tree = tree();
        let summaries = (tree.notes().into_iter())
            .map(|note| {
                let summary = testing::summary(note.path.clone());
                (note.path.as_path(), Arc::new(summary))
            })
            .collect();
        let branches = branches(&tree, &[], &summaries);
        assert_eq!(
            outline(&branches),
            "Projects(No page*(Deep())Zeta(Hidden())Alpha()beta())"
        );
        assert_eq!(branches[0].children[0].path, id("projects/no-page"));
        assert_eq!(branches[0].at, testing::note(&["a"]).last_modified);
    }

    #[test]
    fn parent_folders_link_to_the_pages_there_are() {
        let notes = HashSet::from([id("ai"), id("ai/missing/note")]);
        let location = testing::note(&["AI", "Missing", "Note"]).location;
        assert_eq!(
            parent_folders(&location, &notes),
            [
                ("AI".to_string(), Some("/notes/ai/".to_string())),
                ("Missing".to_string(), None),
            ]
        );
        assert_eq!(parent_folders(&testing::post("a").location, &notes), []);
    }
}
