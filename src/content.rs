use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::Arc,
};

use paxsite_content::md::Node;

use crate::{
    resolved::{Component, component},
    views::data::Body,
};

pub use paxsite_content::{DocumentId, HasDocumentId};

pub type DocumentCollection = paxsite_content::DocumentCollection<Document>;
pub type NotesCollection = paxsite_content::NotesCollection<Document>;

const MUSIC_LIBRARY_PATH: &str = "assets/baked/music.json";

// ── Document ────────────────────────────────────────────────────────────────

#[derive(Debug)]
pub struct Document {
    pub base: paxsite_content::Document,
    pub body: Arc<Body>,
}
impl std::ops::Deref for Document {
    type Target = paxsite_content::Document;
    fn deref(&self) -> &Self::Target {
        &self.base
    }
}
impl std::fmt::Display for Document {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.base.fmt(f)
    }
}
impl HasDocumentId for Document {
    fn document_id(&self) -> &DocumentId {
        &self.base.id
    }
}
impl Document {
    pub fn from_base(base: paxsite_content::Document) -> Self {
        let body = Body::parse(&base.description_raw, base.rest_of_content_raw.as_deref());
        Self {
            base,
            body: Arc::new(body),
        }
    }
}

// ── Content ─────────────────────────────────────────────────────────────────

pub struct Content {
    pub blog: DocumentCollection,
    pub updates: DocumentCollection,
    pub notes: NotesCollection,
    pub about: Document,
    pub credits: Document,
    pub bluesky_posts: HashMap<(String, PathBuf), paxsite_content::bluesky::BlueskyPostData>,
}
impl Content {
    pub fn read(include_drafts: bool) -> anyhow::Result<Self> {
        let raw = paxsite_content::Content::read(false, include_drafts)?;

        let blog = raw.blog.map_documents(Document::from_base);

        let updates = raw.updates.map_documents(Document::from_base);

        let notes = raw.notes.map_documents(|mut doc| {
            // HACK: Use the music library's modification datetime if it's in use
            // and it's newer than the actual file
            if (doc.description_raw.contains("<MusicLibrary")
                || doc
                    .rest_of_content_raw
                    .as_deref()
                    .is_some_and(|r| r.contains("<MusicLibrary")))
                && let Ok(library_dates) =
                    paxsite_content::get_file_dates(Path::new(MUSIC_LIBRARY_PATH), false)
                && doc
                    .metadata
                    .last_modified
                    .is_some_and(|lm| library_dates.last_commit > lm)
            {
                doc.metadata.last_modified = Some(library_dates.last_commit);
            }
            Document::from_base(doc)
        });

        let about = Document::from_base(raw.about);
        let credits = Document::from_base(raw.credits);

        let mut content = Content {
            blog,
            updates,
            notes,
            about,
            credits,
            bluesky_posts: HashMap::new(),
        };

        content.bluesky_posts = content.load_bluesky_posts()?;

        Ok(content)
    }

    /// Returns an iterator over all documents in the content.
    pub fn all_documents(&self) -> impl Iterator<Item = &Document> {
        self.blog
            .documents
            .iter()
            .chain(self.updates.documents.iter())
            .chain(std::iter::once(&self.about))
            .chain(std::iter::once(&self.credits))
            .chain(self.notes.documents.all_documents())
    }

    fn load_bluesky_posts(
        &self,
    ) -> anyhow::Result<HashMap<(String, PathBuf), paxsite_content::bluesky::BlueskyPostData>> {
        let mut posts = Vec::new();
        for doc in self.all_documents() {
            let content_dir = doc.source_path.parent().unwrap().to_path_buf();
            extract_bluesky_urls(&doc.body.root, &content_dir, &mut posts);
        }
        paxsite_content::bluesky::ensure_posts_cached(
            Path::new(paxsite_content::CONTENT_DIR),
            &posts,
        )
    }
}

fn extract_bluesky_urls(node: &Node, content_dir: &Path, out: &mut Vec<(String, PathBuf)>) {
    if let Node::Html(h) = node
        && let Some(Component::BlueskyPost { url }) = component(&h.value)
    {
        out.push((url, content_dir.to_path_buf()));
    }
    for child in node.children() {
        extract_bluesky_urls(child, content_dir, out);
    }
}
