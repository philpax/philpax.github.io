//! A section of notes in folders. The names of the files give the titles.

use std::{
    cmp::Reverse,
    collections::{BTreeMap, HashSet},
    ffi::OsStr,
    path::{Path, PathBuf},
};

use anyhow::Context as _;
use paxsite_engine::{Cx, query};
use serde::Deserialize;

use crate::{
    ARCHIVE_DIRECTORY, CONTENT_DIR, DocumentFile, DocumentId, DocumentMetadata, INDEX_FILENAME,
    Kind, Location, MD_EXTENSION, SectionId,
    context::settings,
    directories::{files_below, required_entries},
    documents::{Declaration, declared},
    slugify,
    summaries::document_summary,
};

/// The notes of a section, by the folders that hold them. Without drafts, unless the site has them.
#[query]
pub async fn note_tree(cx: &Cx, section: SectionId) -> Folder {
    let directory = directory(section);
    required_entries(cx, directory.clone()).await;
    let files = cx.get(files_below(directory.clone())).await;
    let notes: Vec<_> = files
        .iter()
        .filter_map(|path| DocumentFile::at(path))
        .collect();
    let declared = cx.all(notes.iter().map(declared)).await;
    let mut leaves = Vec::new();
    for (note, declared) in notes.into_iter().zip(declared) {
        match &*declared {
            Some(Declaration::Redirect(_)) => leaves.push(Leaf::Redirect(note)),
            Some(Declaration::Document(note)) if note.draft && !settings(cx).drafts => {}
            _ => leaves.push(Leaf::Note(note)),
        }
    }
    Folder::holding(&directory, &leaves)
}

/// The folders that a note is in, outermost first. Empty for any other document.
#[query]
pub async fn note_folders(cx: &Cx, document: DocumentFile) -> Vec<ParentFolder> {
    let Some(section) = section_of(&document) else {
        return vec![];
    };
    let notes = cx.get(note_ids(section)).await;
    let location = document.location();
    let folders = (1..location.display_path.len()).map(|depth| {
        let folder = Location {
            section: location.section,
            id: location.id[..depth].to_vec(),
            display_path: location.display_path[..depth].to_vec(),
        };
        ParentFolder {
            name: folder.title(),
            url: notes.contains(&folder.id).then(|| folder.url()),
        }
    });
    folders.collect()
}

#[derive(Debug, Clone, PartialEq)]
pub struct ParentFolder {
    pub name: String,
    /// The URL of its page, if it has one.
    pub url: Option<String>,
}

/// The notes to list on a folder's own page. Empty for any other document.
#[query]
pub async fn note_children(cx: &Cx, document: DocumentFile) -> Vec<DocumentFile> {
    let Some(section) = section_of(&document) else {
        return vec![];
    };
    let tree = cx.get(note_tree(section)).await;
    let children = child_notes(&tree, &document.location().id);
    children.into_iter().cloned().collect()
}

/// The notes that were changed last.
pub(super) async fn newest(cx: &Cx, section: SectionId, count: usize) -> Vec<DocumentFile> {
    let tree = cx.get(note_tree(section)).await;
    let mut notes = tree.notes();
    // The section's own page is an index, and not a note.
    notes.retain(|note| !note.location().is_section_page());
    let summaries = cx
        .all(notes.iter().map(|note| document_summary(*note)))
        .await;
    let mut notes: Vec<_> = notes.into_iter().zip(summaries).collect();
    notes.sort_by_key(|(_, summary)| Reverse(summary.date()));
    let newest = notes.into_iter().take(count);
    newest.map(|(note, _)| note.clone()).collect()
}

/// The state of the project that a note is about, as `status = { kind = "paused", year = 2026 }`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProjectStatus {
    pub kind: ProjectStatusKind,
    /// Year the project reached this state, when it is known.
    pub year: Option<i32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ProjectStatusKind {
    Active,
    Done,
    Paused,
    Abandoned,
}

impl ProjectStatusKind {
    /// The name shown in metadata, matching the frontmatter spelling.
    pub fn label(self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::Done => "done",
            Self::Paused => "paused",
            Self::Abandoned => "abandoned",
        }
    }
}

pub(super) fn read_fields(
    fields: &mut toml::Table,
    metadata: &mut DocumentMetadata,
) -> anyhow::Result<()> {
    let Some(status) = fields.remove("status") else {
        return Ok(());
    };
    let status: ProjectStatus = status.try_into().context("invalid status")?;
    // An active project has nothing to date, so a year beside one is a mistake.
    anyhow::ensure!(
        !(status.kind == ProjectStatusKind::Active && status.year.is_some()),
        "an active status does not take a year"
    );
    metadata.status = Some(status);
    Ok(())
}

/// The path that a note leads to if it only redirects, from the note's directory.
pub(crate) fn redirect(text: &str) -> Option<&str> {
    text.trim().strip_prefix("#REDIRECT=").map(str::trim)
}

pub(super) fn locate(section: SectionId, path: &Path) -> Option<Location> {
    let note = path.strip_prefix(directory(section)).ok()?;
    if note.extension()? != MD_EXTENSION || note.iter().any(|part| part == ARCHIVE_DIRECTORY) {
        return None;
    }
    // A folder's index is the folder's own page.
    let named = match note.file_name()? == INDEX_FILENAME {
        true => note.parent()?.to_path_buf(),
        false => note.with_extension(""),
    };
    let name = |name: &OsStr| filename_to_display_name(&name.to_string_lossy());
    let names: Vec<String> = named.iter().map(name).collect();
    Some(Location {
        section: Some(section),
        id: names.iter().map(|name| slugify(name)).collect(),
        display_path: match names.is_empty() {
            true => vec![HOME_NAME.to_string()],
            false => names,
        },
    })
}

/// The file of the note that is shown as `display_path`, from the site root: the inverse of
/// [`Location::of`]. Fails if no note can be called that.
pub fn note_path(section: SectionId, display_path: &[String]) -> anyhow::Result<PathBuf> {
    let mut path = path_in(section, display_path).into_os_string();
    path.push(".");
    path.push(MD_EXTENSION);
    let path = PathBuf::from(path);
    ensure_shown_as(&path, display_path)?;
    Ok(path)
}

/// Like [`note_path`], for a folder of notes, whose own page is the index in it. An empty
/// `display_path` is the folder of all notes.
pub fn note_folder(section: SectionId, display_path: &[String]) -> anyhow::Result<PathBuf> {
    let path = path_in(section, display_path);
    if !display_path.is_empty() {
        ensure_shown_as(&path.join(INDEX_FILENAME), display_path)?;
    }
    Ok(path)
}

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

impl Folder {
    /// The note that is its own page.
    pub fn page(&self) -> Option<&DocumentFile> {
        match &self.index {
            Some(Leaf::Note(note)) => Some(note),
            Some(Leaf::Redirect(_)) | None => None,
        }
    }

    /// Whether the folder has a page and nothing else, and so is a single note rather than a
    /// folder to open.
    pub fn is_leaf(&self) -> bool {
        self.index.is_some() && self.children.is_empty()
    }
}

// --- Private implementation details ---

/// The id of every note that has a page.
#[query]
async fn note_ids(cx: &Cx, section: SectionId) -> HashSet<DocumentId> {
    let tree = cx.get(note_tree(section)).await;
    let notes = tree.notes().into_iter();
    notes.map(|note| note.location().id.clone()).collect()
}

/// How the section's own page is shown among the notes.
const HOME_NAME: &str = "Home";

/// Where the notes are, from the site root.
fn directory(section: SectionId) -> PathBuf {
    Path::new(CONTENT_DIR).join(section.name)
}

/// The section of a note, or `None` for any other document.
fn section_of(document: &DocumentFile) -> Option<SectionId> {
    let section = document.location().section;
    section.filter(|section| section.kind == Kind::Notes)
}

fn display_name_to_filename(name: &str) -> String {
    name.replace(' ', "_")
}

/// The inverse of [`display_name_to_filename`], without the extension.
fn filename_to_display_name(filename: &str) -> String {
    filename.replace('_', " ")
}

fn path_in(section: SectionId, display_path: &[String]) -> PathBuf {
    let mut path = directory(section);
    path.extend(
        display_path
            .iter()
            .map(|name| display_name_to_filename(name)),
    );
    path
}

/// Fails if the note at `path` would be shown as something else, or would have no address.
fn ensure_shown_as(path: &Path, display_path: &[String]) -> anyhow::Result<()> {
    let is_shown = Location::of(path).is_some_and(|location| {
        // An underscore is a space in the name of a file, so it is one here too.
        let names = display_path
            .iter()
            .map(|name| filename_to_display_name(name));
        location.display_path.into_iter().eq(names) && !location.id.iter().any(String::is_empty)
    });
    anyhow::ensure!(
        is_shown,
        "a note can't be called {:?}",
        display_path.join("/")
    );
    Ok(())
}

/// The notes to list on the page of the note `id`, if it's a folder's: those immediately
/// below it, subfolders first and then notes, each by title.
fn child_notes<'a>(tree: &'a Folder, id: &DocumentId) -> Vec<&'a DocumentFile> {
    let Some(folder) = folder_of(tree, id) else {
        return vec![];
    };
    let (mut folders, mut notes) = (vec![], vec![]);
    for child in folder.children.values() {
        match child {
            Child::Folder(folder) if folder.is_leaf() => notes.extend(folder.page()),
            Child::Folder(folder) => folders.extend(folder.page()),
            Child::Leaf(Leaf::Note(note)) => notes.push(note),
            Child::Leaf(Leaf::Redirect(_)) => {}
        }
    }
    for notes in [&mut folders, &mut notes] {
        notes.sort_by_cached_key(|note| {
            let title = note.location().title().to_lowercase();
            (title, note.location().id.clone())
        });
    }
    [folders, notes].concat()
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{TestContent, document, post};

    fn notes() -> SectionId {
        SectionId::named("notes")
    }

    /// Neither as the page of a folder nor as all that a folder holds.
    #[tokio::test(flavor = "multi_thread")]
    async fn redirects_are_not_listed() {
        let redirect = "#REDIRECT=../New.md";
        let content = TestContent::of(&[
            ("content/notes/index.md", ""),
            ("content/notes/New.md", ""),
            ("content/notes/Moved/index.md", redirect),
            ("content/notes/Moved/Kept.md", ""),
            ("content/notes/Gone/Old.md", redirect),
        ]);
        let children = note_children(document("content/notes/index.md"));
        let children = content.get(children).await;
        assert_eq!(children, [document("content/notes/New.md")]);
        let tree = content.get(note_tree(notes())).await;
        assert_eq!(tree.notes().len(), 3);
        assert_eq!(tree.redirects().len(), 2);
    }

    /// This post has the same id as the folder.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_post_does_not_list_the_notes_of_a_folder() {
        let post_file = "content/blog/projects/index.md";
        let content = TestContent::of(&[
            (post_file, &post("Projects", 1, "")),
            ("content/notes/Projects/index.md", ""),
            ("content/notes/Projects/One.md", ""),
        ]);
        assert_eq!(content.get(note_children(document(post_file))).await, []);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_note_can_be_a_draft_and_have_a_title() {
        let text = "+++\ntitle = \"Another\"\ndraft = true\n+++\n";
        let files = [("content/notes/A.md", text), ("content/notes/B.md", "")];
        let content = TestContent::of(&files);
        let titles = async |content: &TestContent| -> Vec<String> {
            let notes = content.get(note_tree(notes())).await;
            let mut titles = Vec::new();
            for note in notes.notes() {
                titles.push(content.get(document_summary(note)).await.title);
            }
            titles
        };
        assert_eq!(titles(&content).await, ["Another", "B"]);
        assert_eq!(titles(&content.without_drafts()).await, ["B"]);
    }

    #[test]
    fn note_paths_lead_back_to_their_names() {
        let names = |path: &str| -> Vec<String> { path.split('/').map(String::from).collect() };
        for (shown, file) in [
            ("AI", "content/notes/AI.md"),
            ("AI/Large models", "content/notes/AI/Large_models.md"),
            ("v1.2/C++ 2.0", "content/notes/v1.2/C++_2.0.md"),
            ("Home", "content/notes/Home.md"),
        ] {
            let path = note_path(notes(), &names(shown)).unwrap();
            assert_eq!(path, Path::new(file));
            assert_eq!(Location::of(&path).unwrap().display_path, names(shown));

            let folder = note_folder(notes(), &names(shown)).unwrap();
            assert_eq!(folder, Path::new(file).with_extension(""));
            let index = folder.join(INDEX_FILENAME);
            assert_eq!(Location::of(&index).unwrap().display_path, names(shown));
        }
        assert_eq!(note_folder(notes(), &[]).unwrap(), directory(notes()));
        assert_eq!(
            note_path(notes(), &["Large_models".into()]).unwrap(),
            Path::new("content/notes/Large_models.md")
        );
    }

    #[test]
    fn notes_cannot_have_names_that_lead_elsewhere() {
        for name in ["", "a/b", "/tmp/a", "..", ".", "???", "_bluesky"] {
            let path = ["AI".to_string(), name.to_string()];
            assert!(
                note_path(notes(), &path).is_err() || name == "_bluesky",
                "{name}"
            );
            assert!(note_folder(notes(), &path).is_err(), "{name}");
        }
        // This would be the page of the folder.
        assert!(note_path(notes(), &["AI".into(), "index".into()]).is_err());
        assert!(note_path(notes(), &[]).is_err());
    }
}
