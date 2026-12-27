//! The site's documents, as the site itself reads them.

use std::{
    cmp::Reverse,
    path::{Path, PathBuf},
    sync::Arc,
};

use anyhow::Context as _;
use chrono::Utc;
use paxsite_content::{
    CONFIG, DocumentFile, Git, INDEX_FILENAME, Kind, Location, ParsedDocument, Settings, Source,
    documents_of, raw,
    tags::{TagConfig, document_tags, tags_file},
};
use paxsite_engine::{Diagnostic, Engine, Limits, LocalDisk, Query};

pub(crate) struct Content {
    /// The posts of each section, newest first, and then the notes by folder. With drafts, but
    /// without notes that only redirect.
    pub documents: Vec<Document>,
    pub tags: TagConfig,
}

pub(crate) struct Document {
    /// From the site root.
    pub path: PathBuf,
    pub location: Location,
    /// Aliases among its tags are replaced already.
    pub parsed: ParsedDocument,
}

impl Content {
    /// Fails if any document can't be read.
    pub async fn read(root: &Path) -> anyhow::Result<Self> {
        let engine = open(root);
        let mut documents = Vec::new();
        for section in CONFIG.sections() {
            if !matches!(section.kind, Kind::Posts | Kind::Notes) {
                continue;
            }
            for file in engine.get(documents_of(section)).await?.iter() {
                documents.push(Document::read(&engine, file).await?);
            }
        }
        documents.sort_by_cached_key(|document| {
            let location = &document.location;
            (
                location.section,
                Reverse(document.parsed.metadata.datetime),
                // The page of all notes comes first, whatever it is called.
                !location.is_section_page(),
                location.display_path.clone(),
            )
        });
        let tags = tags(&engine).await?;
        Ok(Self { documents, tags })
    }

    pub fn posts(&self) -> impl Iterator<Item = &Document> {
        self.documents.iter().filter(|document| !document.is_note())
    }

    pub fn notes(&self) -> impl Iterator<Item = &Document> {
        self.documents.iter().filter(|document| document.is_note())
    }

    /// The document at `path`, given from the site root.
    pub fn into_document(self, path: &Path) -> anyhow::Result<Document> {
        let mut documents = self.documents.into_iter();
        let document = documents.find(|document| document.path == path);
        document.with_context(|| format!("there is no document at {path:?}"))
    }
}

pub(crate) async fn read_tags(root: &Path) -> anyhow::Result<TagConfig> {
    tags(&open(root)).await
}

impl Document {
    pub fn is_note(&self) -> bool {
        self.location.is_of(Kind::Notes)
    }

    /// The folder that a note is in, by the names that it is shown with. A folder's own page is
    /// in the folder.
    pub fn folder(&self) -> &[String] {
        let names = &self.location.display_path;
        match self.is_folder_page() {
            true if self.location.is_section_page() => &[],
            true => names,
            false => &names[..names.len() - 1],
        }
    }

    pub fn is_folder_page(&self) -> bool {
        self.is_note() && self.path.ends_with(INDEX_FILENAME)
    }

    /// How it is shown in lists, such as `[notes] AI · Large models`.
    pub fn label(&self) -> String {
        let name = match self.is_note() {
            true => self.location.display_path.join(" · "),
            false => self.parsed.metadata.title.clone(),
        };
        format!("[{}] {name}", self.section_name())
    }

    pub fn section_name(&self) -> &'static str {
        self.location
            .section
            .map_or("pages", |section| section.name)
    }
}

// --- Private implementation details ---

fn open(root: &Path) -> Engine {
    let settings = Settings {
        drafts: true,
        started: Utc::now(),
        repository: Arc::new(Git(root.into())),
    };
    let disk = Arc::new(LocalDisk { root: root.into() });
    Engine::new(disk, root.join(".cache"), Limits::all_cores()).with_context(settings)
}

async fn tags(engine: &Engine) -> anyhow::Result<TagConfig> {
    let tags = engine.get(tags_file()).await?;
    match &*tags {
        Some(tags) => Ok(tags.clone()),
        None => anyhow::bail!("{}", problems(engine, tags_file()).await?),
    }
}

impl Document {
    async fn read(engine: &Engine, file: &DocumentFile) -> anyhow::Result<Self> {
        let source = engine.get(raw(file)).await?;
        let Some(Source::Document(parsed)) = &*source else {
            anyhow::bail!("{}", problems(engine, raw(file)).await?);
        };
        let mut parsed = ParsedDocument::clone(parsed);
        parsed.metadata.tags = Option::clone(&*engine.get(document_tags(file)).await?);
        Ok(Self {
            path: file.path().into(),
            location: file.location().clone(),
            parsed,
        })
    }
}

/// What the site would say is wrong with what a query gives.
async fn problems(engine: &Engine, query: impl Query) -> anyhow::Result<String> {
    let problems = engine.reports::<Diagnostic>(query).await?;
    let problems: Vec<_> = problems.iter().map(ToString::to_string).collect();
    Ok(problems.join("\n"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_site::TestSite;

    fn post(title: &str, day: u32) -> String {
        format!("+++\ntitle = \"{title}\"\ndatetime = 2025-01-{day:02}T00:00:00Z\n+++\nText.")
    }

    #[tokio::test]
    async fn posts_are_newest_first_and_notes_by_folder() {
        let site = TestSite::of(&[
            ("content/blog/c/index.md", &post("C", 1)),
            ("content/blog/b/index.md", &post("B", 2)),
            ("content/blog/a/index.md", &post("A", 1)),
            ("content/blog/images/one.png", ""),
            ("content/updates/d/index.md", &post("D", 3)),
            ("content/notes/index.md", "All notes."),
            ("content/notes/AI/index.md", "On AI."),
            ("content/notes/AI/Large_models.md", "On models."),
            // A folder can have the same name as a note beside it.
            ("content/notes/AI.md", "Also on AI."),
            ("content/notes/A_first_one.md", "The first."),
            ("content/notes/Old.md", "#REDIRECT=AI/index.md"),
        ]);
        let content = Content::read(site.root()).await.unwrap();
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

    #[tokio::test]
    async fn tags_have_their_own_names() {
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
        let content = Content::read(site.root()).await.unwrap();
        let metadata = &content.documents[0].parsed.metadata;
        assert_eq!(metadata.tags.as_ref().unwrap(), &["new"]);
    }

    /// Emacs marks a file with unsaved changes by a link beside it that leads nowhere.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_note_that_is_being_edited_is_no_obstacle() {
        let site = TestSite::of(&[("content/notes/A.md", "A note.")]);
        let mark = site.root().join("content/notes/.#A.md");
        std::os::unix::fs::symlink("someone@somewhere.1234", mark).unwrap();
        assert_eq!(Content::read(site.root()).await.unwrap().notes().count(), 1);
    }

    #[tokio::test]
    async fn a_document_that_cannot_be_read_is_named() {
        let site = TestSite::of(&[("content/blog/a/index.md", "No frontmatter.")]);
        let error = Content::read(site.root()).await.err().unwrap();
        assert_eq!(
            format!("{error:#}"),
            "error: content/blog/a/index.md: invalid frontmatter: there is no title"
        );
    }
}
