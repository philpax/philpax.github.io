//! Which documents there are, and in what order pages list them. Most of these give paths
//! rather than summaries, so that a page only depends on the summaries it shows.

use std::{
    collections::{BTreeMap, HashSet},
    path::{Path, PathBuf},
};

use paxsite_content::{
    DocumentFolderNode, DocumentId, DocumentLeafNode, DocumentNode, DocumentType, INDEX_FILENAME,
    Location, MD_EXTENSION, RedirectNode, Stream, Tag, about_path, bluesky::ARCHIVE_DIRECTORY,
    credits_path, notes_dir,
};
use paxsite_engine::{Cx, Level, Query};

use super::{
    Dir, EntryKind, Settings, Stamp,
    documents::{Embeds, Raw, Source},
    summaries::DocumentSummary,
};
use crate::{
    notes_tree::{HasLocation, branches, child_notes, parent_folders},
    resolved::Reference,
    views::data::{Branch, Folders, Listed},
};

/// The posts of a stream, newest first. Without drafts, unless the site has them.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Collection(pub Stream);

impl Query for Collection {
    type Output = Vec<PathBuf>;
    const LEVEL: Level = Level::above(&[DocumentSummary::LEVEL]);

    async fn run(self, cx: Cx<Self>) -> Self::Output {
        let drafts = cx.input(Settings).is_some_and(|settings| settings.drafts);
        let paths = post_folders(&cx, self.0)
            .into_iter()
            .map(|folder| folder.join(INDEX_FILENAME))
            .filter(|index| cx.input(Stamp(index.clone())).is_some())
            .map(DocumentSummary);
        let mut posts = cx.all(paths).await;
        posts.retain(|post| drafts || !post.draft);
        posts.sort_by(|a, b| {
            (b.datetime.cmp(&a.datetime)).then_with(|| a.location.id.cmp(&b.location.id))
        });
        posts.iter().map(|post| post.source_path.clone()).collect()
    }
}

/// The folders that should each hold a post of the stream.
pub fn post_folders<Q: Query>(cx: &Cx<Q>, stream: Stream) -> Vec<PathBuf> {
    let collection = stream.content_dir();
    let entries = cx.input(Dir(collection.clone())).unwrap_or_default();
    entries
        .iter()
        .filter(|(_, kind)| **kind == EntryKind::Directory)
        .map(|(name, _)| collection.join(name))
        .collect()
}

/// The notes as their folders hold them.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct NotePaths;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NoteFile {
    pub path: PathBuf,
    pub location: Location,
}

impl HasLocation for NoteFile {
    fn location(&self) -> &Location {
        &self.location
    }
}

impl Query for NotePaths {
    type Output = DocumentFolderNode<NoteFile>;
    const LEVEL: Level = Level::above(&[IsRedirect::LEVEL]);

    async fn run(self, cx: Cx<Self>) -> Self::Output {
        let mut files = Vec::new();
        note_files(&cx, &notes_dir(), &mut files);
        let redirects = cx.all(files.iter().cloned().map(IsRedirect)).await;
        let redirects: HashSet<&PathBuf> = files
            .iter()
            .zip(redirects)
            .filter_map(|(file, is_redirect)| is_redirect.then_some(file))
            .collect();
        note_folder(&cx, &notes_dir(), &redirects)
    }
}

/// Whether a note only redirects. Asked on its own because an edit rarely changes it.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct IsRedirect(PathBuf);

impl Query for IsRedirect {
    type Output = bool;
    const LEVEL: Level = Level::above(&[Raw::LEVEL]);

    async fn run(self, cx: Cx<Self>) -> Self::Output {
        matches!(&*cx.get(Raw(self.0)).await, Ok(Source::Redirect(_)))
    }
}

/// The id of every note that has a page.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct NoteIds;

impl Query for NoteIds {
    type Output = HashSet<DocumentId>;
    const LEVEL: Level = Level::above(&[NotePaths::LEVEL]);

    async fn run(self, cx: Cx<Self>) -> Self::Output {
        let paths = cx.get(NotePaths).await;
        let notes = paths.all_documents().into_iter();
        notes.map(|note| note.location.id.clone()).collect()
    }
}

/// The folders a document is in, if it's a note.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct NoteFolders(pub PathBuf);

impl Query for NoteFolders {
    type Output = Folders;
    const LEVEL: Level = Level::above(&[NoteIds::LEVEL]);

    async fn run(self, cx: Cx<Self>) -> Self::Output {
        match Location::of(&self.0) {
            Some(location) if location.document_type == DocumentType::Note => {
                parent_folders(&location, &*cx.get(NoteIds).await)
            }
            _ => Folders::new(),
        }
    }
}

/// The notes to list on a note's page, if it's a folder's.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct NoteChildren(pub PathBuf);

impl Query for NoteChildren {
    type Output = Vec<PathBuf>;
    const LEVEL: Level = Level::above(&[NotePaths::LEVEL]);

    async fn run(self, cx: Cx<Self>) -> Self::Output {
        let location = match Location::of(&self.0) {
            Some(location) if location.document_type == DocumentType::Note => location,
            _ => return vec![],
        };
        let paths = cx.get(NotePaths).await;
        let children = child_notes(&paths, &location.id);
        children.iter().map(|note| note.path.clone()).collect()
    }
}

/// The rail beside every note. It has no excerpts, so that editing one doesn't render every
/// note again.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct RailTree;

impl Query for RailTree {
    type Output = Vec<Branch>;
    const LEVEL: Level = Level::above(&[NotePaths::LEVEL, DocumentSummary::LEVEL]);

    async fn run(self, cx: Cx<Self>) -> Self::Output {
        let paths = cx.get(NotePaths).await;
        let notes = paths.all_documents().into_iter();
        let summaries = notes.map(|note| DocumentSummary(note.path.clone()));
        // In the order that `all_documents` gives.
        let mut summaries = cx.all(summaries).await.into_iter();
        let tree = DocumentFolderNode::clone(&paths)
            .map_documents(&mut |_| summaries.next().expect("one summary for each note"));
        branches(&tree, &[])
    }
}

/// The notes that the front page lists: those changed last.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct RecentNotes;

const RECENT_NOTES: usize = 5;

impl Query for RecentNotes {
    type Output = Vec<PathBuf>;
    const LEVEL: Level = Level::above(&[NotePaths::LEVEL, DocumentSummary::LEVEL]);

    async fn run(self, cx: Cx<Self>) -> Self::Output {
        let paths = cx.get(NotePaths).await;
        let notes = paths.all_documents().into_iter();
        let summaries = notes
            // The section's own page is the index, not a note.
            .filter(|note| !note.location.id.is_empty())
            .map(|note| DocumentSummary(note.path.clone()));
        let mut summaries = cx.all(summaries).await;
        summaries.sort_by_key(|note| std::cmp::Reverse(note.date()));
        summaries
            .iter()
            .take(RECENT_NOTES)
            .map(|note| note.source_path.clone())
            .collect()
    }
}

/// Every document with a page of its own or a part in one.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct DocumentPaths;

impl Query for DocumentPaths {
    type Output = Vec<PathBuf>;
    const LEVEL: Level = Level::above(&[Collection::LEVEL, NotePaths::LEVEL]);

    async fn run(self, cx: Cx<Self>) -> Self::Output {
        let mut paths = Vec::new();
        for collection in cx.all(Stream::ALL.map(Collection)).await {
            paths.extend(collection.iter().cloned());
        }
        let pages = [about_path(), credits_path()].into_iter();
        paths.extend(pages.filter(|page| cx.input(Stamp(page.clone())).is_some()));
        let notes = cx.get(NotePaths).await;
        let notes = notes.all_documents().into_iter();
        paths.extend(notes.map(|note| note.path.clone()));
        paths
    }
}

/// Every embedded Bluesky post, with a document that embeds it.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct AllEmbeds;

impl Query for AllEmbeds {
    type Output = BTreeMap<Reference, PathBuf>;
    const LEVEL: Level = Level::above(&[DocumentPaths::LEVEL, Embeds::LEVEL]);

    async fn run(self, cx: Cx<Self>) -> Self::Output {
        let paths = cx.get(DocumentPaths).await;
        let embeds = cx.all(paths.iter().cloned().map(Embeds)).await;
        let mut all = BTreeMap::new();
        for (path, urls) in paths.iter().zip(embeds) {
            for url in urls.iter() {
                let post = Reference {
                    directory: path.parent().unwrap_or(Path::new("")).to_path_buf(),
                    url: url.clone(),
                };
                all.entry(post).or_insert_with(|| path.clone());
            }
        }
        all
    }
}

/// Every tag that a document has, by its own name, with those documents.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct TagIndex;

impl Query for TagIndex {
    type Output = BTreeMap<Tag, Vec<PathBuf>>;
    const LEVEL: Level = Level::above(&[DocumentPaths::LEVEL, DocumentSummary::LEVEL]);

    async fn run(self, cx: Cx<Self>) -> Self::Output {
        let paths = cx.get(DocumentPaths).await;
        let documents = (paths.iter()).filter(|path| {
            Location::of(path).is_some_and(|at| at.document_type != DocumentType::Page)
        });
        let summaries = documents.cloned().map(DocumentSummary);
        let mut index = BTreeMap::<Tag, Vec<PathBuf>>::new();
        for summary in cx.all(summaries).await {
            for tag in summary.tags.iter().flatten() {
                let members = index.entry(tag.clone()).or_default();
                members.push(summary.source_path.clone());
            }
        }
        // Not by date, which would change it more often. The tag's page sorts them itself.
        for members in index.values_mut() {
            members.sort();
        }
        index
    }
}

/// The documents with a tag.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct TagMembers(pub Tag);

impl Query for TagMembers {
    type Output = Vec<PathBuf>;
    const LEVEL: Level = Level::above(&[TagIndex::LEVEL]);

    async fn run(self, cx: Cx<Self>) -> Self::Output {
        let index = cx.get(TagIndex).await;
        index.get(&self.0).cloned().unwrap_or_default()
    }
}

/// The notes that only redirect.
pub fn redirects(folder: &DocumentFolderNode<NoteFile>) -> Vec<PathBuf> {
    let leaf = |leaf: &DocumentLeafNode<NoteFile>| match leaf {
        DocumentLeafNode::Redirect(redirect) => vec![redirect.source_path.clone()],
        DocumentLeafNode::Document(_) => vec![],
    };
    let mut paths: Vec<_> = folder.index.iter().flat_map(leaf).collect();
    for child in folder.children.values() {
        paths.extend(match child {
            DocumentNode::Folder(folder) => redirects(folder),
            DocumentNode::Leaf(note) => leaf(note),
        });
    }
    paths
}

/// What [`listed`] reads, for the queries that call it.
pub const LISTED_LEVEL: Level = Level::above(&[DocumentSummary::LEVEL, NoteFolders::LEVEL]);

/// Everything that lists show of the documents at `paths`.
pub async fn listed<Q: Query>(cx: &Cx<Q>, paths: &[PathBuf]) -> Vec<Listed> {
    let summaries = cx.all(paths.iter().cloned().map(DocumentSummary));
    let summaries = summaries.await;
    let folders = cx.all(paths.iter().cloned().map(NoteFolders));
    let folders = folders.await;
    summaries
        .into_iter()
        .zip(folders)
        .map(|(summary, folders)| Listed { summary, folders })
        .collect()
}

// --- Private implementation details ---

/// What a folder of notes has in it, apart from the archives of Bluesky posts.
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
fn note_files<Q: Query>(cx: &Cx<Q>, folder: &Path, files: &mut Vec<PathBuf>) {
    for (path, kind) in folder_entries(cx, folder) {
        match kind {
            EntryKind::Directory => note_files(cx, &path, files),
            EntryKind::File => files.push(path),
        }
    }
}

fn note_folder<Q: Query>(
    cx: &Cx<Q>,
    folder: &Path,
    redirects: &HashSet<&PathBuf>,
) -> DocumentFolderNode<NoteFile> {
    let locate = |path: &Path| Location::of(path).expect("a Markdown file is a note");
    let name_of = |location: &Location| location.display_path.last().cloned().unwrap_or_default();
    let leaf = |path: &Path| {
        let location = locate(path);
        match redirects.contains(&path.to_path_buf()) {
            true => DocumentLeafNode::Redirect(RedirectNode {
                id: location.id,
                source_path: path.to_path_buf(),
            }),
            false => DocumentLeafNode::Document(Box::new(NoteFile {
                path: path.to_path_buf(),
                location,
            })),
        }
    };

    let index_path = folder.join(INDEX_FILENAME);
    let mut index = None;
    let mut children = BTreeMap::new();
    for (path, kind) in folder_entries(cx, folder) {
        let (name, node) = match kind {
            EntryKind::File if path == index_path => {
                index = Some(leaf(&path));
                continue;
            }
            EntryKind::File => (name_of(&locate(&path)), DocumentNode::Leaf(leaf(&path))),
            EntryKind::Directory => {
                let folder = note_folder(cx, &path, redirects);
                (folder.folder_name.clone(), DocumentNode::Folder(folder))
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
    DocumentFolderNode {
        index,
        // The index's place is its folder's, even if there is none.
        folder_name: name_of(&locate(&index_path)),
        children,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::site::testing::{TestSite, settings};

    fn post(title: &str, day: u32, more: &str) -> String {
        format!(
            "+++\ntitle = \"{title}\"\ndatetime = 2025-01-{day:02}T00:00:00Z\n{more}\n+++\nText."
        )
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn posts_are_newest_first_and_leave_out_drafts() {
        let site = TestSite::of(&[
            ("content/blog/b/index.md", &post("B", 1, "")),
            ("content/blog/a/index.md", &post("A", 1, "")),
            (
                "content/blog/draft/index.md",
                &post("Draft", 3, "draft = true"),
            ),
            ("content/blog/new/index.md", &post("New", 2, "")),
            ("content/blog/empty/image.png", ""),
            // Dated by its file, which is newer.
            ("content/blog/broken/index.md", "+++\nnonsense\n+++\n"),
        ]);
        let slugs = async |site: &TestSite| -> Vec<String> {
            let posts = site.get(Collection(Stream::Blog)).await;
            let folders = posts.iter().map(|post| post.parent().unwrap());
            folders
                .map(|folder| folder.file_name().unwrap().to_str().unwrap().into())
                .collect()
        };
        assert_eq!(slugs(&site).await, ["broken", "draft", "new", "a", "b"]);
        site.engine()
            .edit(|edit| edit.set(Settings, settings(false)));
        assert_eq!(slugs(&site).await, ["broken", "new", "a", "b"]);
        let broken = DocumentSummary("content/blog/broken/index.md".into());
        assert_eq!(site.get(broken).await.title, "broken");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn notes_are_found_in_their_folders() {
        let site = TestSite::fixture();
        let paths = site.get(NotePaths).await;
        let notes: Vec<_> = (paths.all_documents().iter())
            .map(|note| note.location.id.join("/"))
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
        let children = NoteChildren("content/notes/Projects/index.md".into());
        assert_eq!(
            site.get(children).await,
            [
                PathBuf::from("content/notes/Projects/Tools/index.md"),
                PathBuf::from("content/notes/Projects/Engine.md"),
            ]
        );
        let folders = NoteFolders("content/notes/Loose/Untitled_thing.md".into());
        assert_eq!(site.get(folders).await, [("Loose".to_string(), None)]);
    }

    /// This post has the same id as the folder.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_post_does_not_list_the_notes_of_a_folder() {
        let site = TestSite::fixture();
        let of = async |path: &str| site.get(NoteChildren(path.into())).await;
        site.save("content/blog/projects/index.md", post("Projects", 1, ""));
        assert_eq!(
            of("content/blog/projects/index.md").await,
            [""; 0].map(PathBuf::from)
        );
        assert_eq!(of("content/notes/Projects/index.md").await.len(), 2);
    }

    /// `X.md` and `X/index.md` have the same name and the same URL.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_note_and_a_folder_of_one_name_are_both_kept() {
        let site = TestSite::of(&[
            ("content/notes/X.md", "One."),
            ("content/notes/X/index.md", "Two."),
            ("content/notes/X/Y.md", "Three."),
        ]);
        let paths = site.get(NotePaths).await;
        assert_eq!(paths.all_documents().len(), 3);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn tags_are_indexed_by_their_own_names() {
        let site = TestSite::fixture();
        let index = site.get(TagIndex).await;
        let tags: Vec<_> = index.keys().map(String::as_str).collect();
        assert_eq!(tags, ["building", "music", "news"]);
        // It has this tag by two names.
        let post = PathBuf::from("content/blog/first-post/index.md");
        let members = site.get(TagMembers("building".into())).await;
        assert_eq!(members.iter().filter(|member| **member == post).count(), 1);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_note_with_the_library_is_as_new_as_the_library() {
        let site = TestSite::fixture();
        let music = DocumentSummary("content/notes/Media/Music.md".into());
        let before = site.get(music.clone()).await;
        site.save("content/notes/Projects/New.md", "New.");
        assert_eq!(site.get(music.clone()).await, before);
        // What counts is the export, and not when its file was last written.
        let library = site.io().text("assets/baked/music.txt");
        site.save("assets/baked/music.txt", library.clone() + "\n");
        assert_eq!(site.get(music.clone()).await, before);
        let newer = library.replace("2025-01-10T", "2025-03-10T");
        site.save("assets/baked/music.txt", newer);
        let after = site.get(music).await;
        assert!(after.last_modified > before.last_modified);
        assert_eq!(after.datetime, before.datetime);
        assert_eq!(site.get(RecentNotes).await.len(), RECENT_NOTES);
    }
}
