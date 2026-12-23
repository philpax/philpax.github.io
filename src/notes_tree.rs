//! What the notes' folders say: the rail, a folder's index and a note's breadcrumb.

use std::{collections::HashSet, sync::Arc};

use paxsite_content::{
    DocumentFolderNode, DocumentId, DocumentLeafNode, DocumentNode, DocumentType, Location,
    document_url_path, slugify,
};

use crate::views::data::{Branch, Folders, Summary};

/// The notes as their folders hold them.
pub type NotesTree = DocumentFolderNode<Arc<Summary>>;

/// A note in a tree, whatever else is known about it.
pub trait HasLocation {
    fn location(&self) -> &Location;
}

impl HasLocation for Arc<Summary> {
    fn location(&self) -> &Location {
        &self.location
    }
}

/// A folder's children as rows of the rail: folders first, then notes, each by name. A folder
/// holding only its own page is a note. `path` is the folder's own, as slugs.
pub fn branches(folder: &NotesTree, path: &[String]) -> Vec<Branch> {
    let mut branches: Vec<Branch> = folder
        .children
        .values()
        .filter_map(|node| match node {
            DocumentNode::Folder(f) if f.is_leaf() => match f.index.as_ref()? {
                DocumentLeafNode::Document(note) => Some(leaf(note)),
                DocumentLeafNode::Redirect(_) => None,
            },
            DocumentNode::Folder(f) => {
                if !f.has_visible_content() {
                    return None;
                }
                let path = [path, &[slugify(&f.folder_name)]].concat();
                let route = match &f.index {
                    Some(DocumentLeafNode::Document(note)) => Some(note.url_path()),
                    _ => None,
                };
                Some(Branch {
                    label: f.folder_name.clone(),
                    route,
                    at: f
                        .all_documents()
                        .iter()
                        .filter_map(|note| note.date())
                        .max(),
                    children: branches(f, &path),
                    path,
                })
            }
            DocumentNode::Leaf(DocumentLeafNode::Document(note)) => Some(leaf(note)),
            DocumentNode::Leaf(DocumentLeafNode::Redirect(_)) => None,
        })
        .filter(|b| !b.label.trim().is_empty())
        .collect();
    branches.sort_by_cached_key(|b| (b.children.is_empty(), b.label.to_lowercase()));
    branches
}

/// The notes to list on the page of the note `id`, if it's a folder's: those immediately
/// below it, subfolders first and then notes, each by title.
pub fn child_notes<'a, D: HasLocation>(
    tree: &'a DocumentFolderNode<D>,
    id: &DocumentId,
) -> Vec<&'a D> {
    let Some(folder) = folder_of(tree, id) else {
        return vec![];
    };
    let mut entries: Vec<(bool, &D)> = folder
        .children
        .values()
        .filter_map(|node| match node {
            DocumentNode::Folder(folder) => match &folder.index {
                Some(DocumentLeafNode::Document(note)) => Some((!folder.is_leaf(), note.as_ref())),
                _ => None,
            },
            DocumentNode::Leaf(DocumentLeafNode::Document(note)) => Some((false, note.as_ref())),
            DocumentNode::Leaf(DocumentLeafNode::Redirect(_)) => None,
        })
        .collect();
    entries.sort_by_cached_key(|(folder, note)| {
        let location = note.location();
        (
            !*folder,
            location.title().to_lowercase(),
            location.id.clone(),
        )
    });
    entries.into_iter().map(|(_, note)| note).collect()
}

/// A note's parent folders. `notes` holds the id of every note, which a folder needs one of
/// for its page. Any other document has none.
pub fn parent_folders(location: &Location, notes: &HashSet<DocumentId>) -> Folders {
    if location.document_type != DocumentType::Note {
        return vec![];
    }
    let depth = location.display_path.len().saturating_sub(1);
    (0..depth)
        .map(|i| {
            let id = location.id[..=i].to_vec();
            let route = notes
                .contains(&id)
                .then(|| document_url_path(DocumentType::Note, &id));
            (location.display_path[i].clone(), route)
        })
        .collect()
}

// --- Private implementation details ---

fn leaf(note: &Summary) -> Branch {
    Branch {
        path: note.location.id.clone(),
        label: note.title.clone(),
        route: Some(note.url_path()),
        at: note.date(),
        children: vec![],
    }
}

/// The folder whose own page is the note `id`.
fn folder_of<'a, D: HasLocation>(
    folder: &'a DocumentFolderNode<D>,
    id: &DocumentId,
) -> Option<&'a DocumentFolderNode<D>> {
    if let Some(DocumentLeafNode::Document(note)) = &folder.index
        && note.location().id == *id
    {
        return Some(folder);
    }
    folder.children.values().find_map(|child| match child {
        DocumentNode::Folder(folder) => folder_of(folder, id),
        DocumentNode::Leaf(_) => None,
    })
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use paxsite_content::RedirectNode;

    use super::*;
    use crate::views::testing;

    /// A note at `path`, given as its folders and its name.
    fn note(path: &[&str]) -> DocumentLeafNode<Arc<Summary>> {
        DocumentLeafNode::Document(Box::new(Arc::new(testing::note(path))))
    }

    fn redirect() -> DocumentLeafNode<Arc<Summary>> {
        DocumentLeafNode::Redirect(RedirectNode {
            id: vec!["old".into()],
            target_url: "/notes/elsewhere/".into(),
            target_og_image_path: None,
            source_path: "redirect.md".into(),
        })
    }

    fn folder<const N: usize>(
        name: &str,
        index: Option<DocumentLeafNode<Arc<Summary>>>,
        children: [(&str, DocumentNode<Arc<Summary>>); N],
    ) -> NotesTree {
        NotesTree {
            index,
            folder_name: name.into(),
            children: children.map(|(name, node)| (name.into(), node)).into(),
        }
    }

    fn tree() -> NotesTree {
        use DocumentNode::{Folder, Leaf};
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
                .map(|note| note.title.clone())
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
            [("A", DocumentNode::Leaf(note(&["Unpaged", "A"])))],
        );
        let tree = NotesTree {
            index: Some(note(&["index"])),
            folder_name: "Home".into(),
            children: BTreeMap::from([
                ("Old".into(), DocumentNode::Leaf(redirect())),
                ("Unpaged".into(), DocumentNode::Folder(unpaged)),
            ]),
        };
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
        let branches = branches(&tree(), &[]);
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
