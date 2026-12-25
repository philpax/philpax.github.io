//! The site's documents, found and read in the same way as the site does it.

use std::{
    cmp::Reverse,
    path::{Path, PathBuf},
};

use anyhow::Context;
use paxsite_content::{
    DocumentType, INDEX_FILENAME, Location, ParsedDocument, Source, Stream, TagConfig, notes_dir,
    tags_path,
};

pub(crate) struct Content {
    /// The posts of each stream, newest first, and then the notes by folder. With drafts, but
    /// without notes that only redirect.
    pub documents: Vec<Document>,
    pub tags: TagConfig,
}

pub(crate) struct Document {
    /// From the site root.
    pub path: PathBuf,
    pub location: Location,
    /// With no old names among the tags.
    pub parsed: ParsedDocument,
}

impl Content {
    /// Reads everything in the site at `root`.
    pub fn read(root: &Path) -> anyhow::Result<Self> {
        let tags = read_tags(root)?;
        let mut paths = vec![];
        for directory in Stream::ALL.map(Stream::content_dir) {
            find(root, &directory, &mut paths)?;
        }
        find(root, &notes_dir(), &mut paths)?;
        paths.sort();

        let documents = paths
            .into_iter()
            .map(|path| Document::read(root, path, &tags));
        let documents: anyhow::Result<Vec<_>> = documents.filter_map(Result::transpose).collect();
        let mut documents = documents?;
        documents.sort_by_cached_key(|document| {
            let location = &document.location;
            (
                location.document_type,
                Reverse(document.parsed.metadata.datetime),
                // The page of all notes comes first, whatever it is called.
                !location.id.is_empty(),
                location.display_path.clone(),
            )
        });
        Ok(Self { documents, tags })
    }

    pub fn posts(&self) -> impl Iterator<Item = &Document> {
        self.documents.iter().filter(|document| !document.is_note())
    }

    pub fn notes(&self) -> impl Iterator<Item = &Document> {
        self.documents.iter().filter(|document| document.is_note())
    }
}

impl Document {
    /// Reads the document at `path`, given from the site root. `None` if it only redirects.
    pub fn read(root: &Path, path: PathBuf, tags: &TagConfig) -> anyhow::Result<Option<Self>> {
        let text = std::fs::read_to_string(root.join(&path))
            .with_context(|| format!("failed to read {path:?}"))?;
        let location =
            Location::of(&path).with_context(|| format!("no document can be at {path:?}"))?;
        let source = Source::parse(&text, &location).with_context(|| format!("in {path:?}"))?;
        let Source::Document(mut parsed) = source else {
            return Ok(None);
        };
        if let Some(taxonomies) = &mut parsed.metadata.taxonomies {
            tags.canonicalize(&mut taxonomies.tags);
        }
        Ok(Some(Self {
            path,
            location,
            parsed: *parsed,
        }))
    }

    pub fn is_note(&self) -> bool {
        self.location.document_type == DocumentType::Note
    }

    /// The folder that a note is in, by the names that it is shown with. A folder's own page is
    /// in the folder.
    pub fn folder(&self) -> &[String] {
        let names = &self.location.display_path;
        match self.is_folder_page() {
            true if self.location.id.is_empty() => &[],
            true => names,
            false => &names[..names.len() - 1],
        }
    }

    /// Whether this is a note that is the page of its folder.
    pub fn is_folder_page(&self) -> bool {
        self.is_note() && self.path.ends_with(INDEX_FILENAME)
    }

    /// What it is, and the name that it has in lists.
    pub fn label(&self) -> String {
        let name = match self.is_note() {
            true => self.location.display_path.join(" · "),
            false => self.parsed.metadata.title.clone(),
        };
        format!("[{}] {name}", self.type_name())
    }

    pub fn type_name(&self) -> &'static str {
        self.location.document_type.dir_name().unwrap_or("pages")
    }
}

/// The tags' descriptions and old names.
pub(crate) fn read_tags(root: &Path) -> anyhow::Result<TagConfig> {
    let path = tags_path();
    let text = std::fs::read_to_string(root.join(&path));
    let text = text.with_context(|| format!("failed to read {}", path.display()))?;
    TagConfig::parse(&text).with_context(|| format!("invalid {}", path.display()))
}

// --- Private implementation details ---

/// Finds the files in a directory that are documents. All paths are from the site root.
fn find(root: &Path, directory: &Path, paths: &mut Vec<PathBuf>) -> anyhow::Result<()> {
    let entries = std::fs::read_dir(root.join(directory));
    for entry in entries.with_context(|| format!("failed to read {directory:?}"))? {
        let path = directory.join(entry?.file_name());
        if root.join(&path).is_dir() {
            find(root, &path, paths)?;
        } else if Location::of(&path).is_some() {
            paths.push(path);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_site::TestSite;

    fn post(title: &str, day: u32) -> String {
        format!("+++\ntitle = \"{title}\"\ndatetime = 2025-01-{day:02}T00:00:00Z\n+++\nText.")
    }

    #[test]
    fn posts_are_newest_first_and_notes_by_folder() {
        let site = TestSite::of(&[
            ("content/blog/c/index.md", &post("C", 1)),
            ("content/blog/b/index.md", &post("B", 2)),
            ("content/blog/a/index.md", &post("A", 1)),
            ("content/blog/images/one.png", ""),
            ("content/updates/d/index.md", &post("D", 3)),
            ("content/notes/index.md", "All notes."),
            ("content/notes/AI/index.md", "On AI."),
            ("content/notes/AI/Large_models.md", "On models."),
            // It has the name of a folder, and is not lost for that.
            ("content/notes/AI.md", "Also on AI."),
            ("content/notes/A_first_one.md", "The first."),
            ("content/notes/Old.md", "#REDIRECT=AI/index.md"),
        ]);
        let content = Content::read(site.root()).unwrap();
        let labels: Vec<_> = content.documents.iter().map(Document::label).collect();
        assert_eq!(
            labels,
            [
                "[blog] B",
                "[blog] A",
                "[blog] C",
                "[updates] D",
                "[notes] Home",
                "[notes] A first one",
                "[notes] AI",
                "[notes] AI",
                "[notes] AI · Large models",
            ]
        );
        assert_eq!(content.posts().count(), 4);
        assert_eq!(content.notes().count(), 5);
        let folders: Vec<_> = content
            .notes()
            .map(|note| note.folder().join("/"))
            .collect();
        assert_eq!(folders, ["", "", "AI", "", "AI"]);
    }

    #[test]
    fn bluesky_archive_folders_are_not_discovered_as_notes() {
        let site = TestSite::of(&[
            ("content/notes/example.md", "An ordinary note."),
            ("content/notes/_bluesky/index.md", "Not a note."),
            ("content/notes/_bluesky/3test/post.md", "Not a note either."),
        ]);
        let content = Content::read(site.root()).unwrap();
        let labels: Vec<_> = content.documents.iter().map(Document::label).collect();
        assert_eq!(labels, ["[notes] example"]);
    }

    #[test]
    fn tags_have_their_own_names() {
        let site = TestSite::of(&[
            (
                "content/tags.toml",
                "new = \"New\"\n[aliases]\nold = \"new\"\n",
            ),
            (
                "content/notes/A.md",
                "+++\n[taxonomies]\ntags = [\"old\", \"new\"]\n+++\n",
            ),
        ]);
        let content = Content::read(site.root()).unwrap();
        let metadata = &content.documents[0].parsed.metadata;
        assert_eq!(metadata.taxonomies.as_ref().unwrap().tags, ["new"]);
    }

    #[test]
    fn a_document_that_cannot_be_read_is_named() {
        let site = TestSite::of(&[("content/blog/a/index.md", "No frontmatter.")]);
        let error = Content::read(site.root()).err().unwrap();
        assert_eq!(
            format!("{error:#}"),
            "in \"content/blog/a/index.md\": invalid markdown file: missing front matter"
        );
    }
}
