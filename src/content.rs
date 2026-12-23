use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::Arc,
};

use paxsite_content::md::Node;

use crate::{
    Route, RoutePath,
    resolved::{Component, component},
    views::data::Body,
};

pub use paxsite_content::{
    DocumentId, DocumentLeafNode, DocumentNode, DocumentType, HasDocumentId, RedirectNode, Tag,
};

pub type DocumentFolderNode = paxsite_content::DocumentFolderNode<Document>;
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
    #[cfg(test)]
    pub fn empty() -> Self {
        Self::from_base(paxsite_content::Document::empty())
    }

    pub fn from_base(base: paxsite_content::Document) -> Self {
        let body = Body::parse(&base.description_raw, base.rest_of_content_raw.as_deref());
        Self {
            base,
            body: Arc::new(body),
        }
    }

    pub fn route_path(&self) -> RoutePath {
        // Canonical route derivation lives in paxsite-content so the SSG and the
        // CLI's standard.site `path` can never drift apart.
        self.base.route_path()
    }

    pub fn alternate_route_path(&self) -> Option<RoutePath> {
        let alternate_id = self.alternate_id.as_ref()?;
        Some(match self.document_type {
            DocumentType::Blog => Route::BlogPost {
                post_id: alternate_id.clone(),
            }
            .route_path(),
            DocumentType::Update => Route::UpdatePost {
                post_id: alternate_id.clone(),
            }
            .route_path(),
            DocumentType::Note => Route::Note {
                note_id: alternate_id.clone(),
            }
            .route_path(),
            // A page has a single route, so it has no alternate one.
            DocumentType::Page => return None,
        })
    }
}

// ── Content ─────────────────────────────────────────────────────────────────

pub struct Content {
    pub blog: DocumentCollection,
    pub updates: DocumentCollection,
    pub notes: NotesCollection,
    pub tags: HashMap<Tag, Vec<(DocumentType, DocumentId)>>,
    /// Tag descriptions (inline Markdown) from `content/tags.toml`.
    pub tag_descriptions: HashMap<Tag, String>,
    /// Old tag names mapped directly to their canonical tag names.
    pub tag_aliases: HashMap<Tag, Tag>,
    pub about: Document,
    pub credits: Document,
    pub bluesky_posts: HashMap<(String, PathBuf), paxsite_content::bluesky::BlueskyPostData>,
}
impl Content {
    #[cfg(test)]
    pub fn empty() -> Self {
        Self {
            blog: DocumentCollection::empty(),
            updates: DocumentCollection::empty(),
            notes: NotesCollection::empty(),
            tags: HashMap::new(),
            tag_descriptions: HashMap::new(),
            tag_aliases: HashMap::new(),
            about: Document::empty(),
            credits: Document::empty(),
            bluesky_posts: HashMap::new(),
        }
    }

    pub fn document_asset_paths(&self, document: &Document) -> Vec<PathBuf> {
        let mut paths = document.files.clone();
        let directory = document.source_path.parent().unwrap();
        let mut posts = Vec::new();
        extract_bluesky_urls(&document.body.root, directory, &mut posts);
        for key in posts {
            if let Some(post) = self.bluesky_posts.get(&key) {
                paths.extend(
                    post.local_asset_filenames()
                        .map(|name| directory.join(name)),
                );
            }
        }
        paths.sort();
        paths.dedup();
        paths
    }

    pub fn read(
        include_drafts: bool,
        report: &mut impl FnMut(&'static str, std::time::Duration),
    ) -> anyhow::Result<Self> {
        let now = std::time::Instant::now();
        let raw = paxsite_content::Content::read(false, include_drafts)?;
        report("Read raw content", now.elapsed());

        let now = std::time::Instant::now();
        let blog = raw.blog.map_documents(Document::from_base);
        report("Parse blog markdown", now.elapsed());

        let now = std::time::Instant::now();
        let updates = raw.updates.map_documents(Document::from_base);
        report("Parse updates markdown", now.elapsed());

        let now = std::time::Instant::now();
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
        report("Parse notes markdown", now.elapsed());

        let now = std::time::Instant::now();
        let about = Document::from_base(raw.about);
        let credits = Document::from_base(raw.credits);
        report("Parse about/credits markdown", now.elapsed());

        let mut content = Content {
            blog,
            updates,
            notes,
            tags: raw.tags,
            tag_descriptions: raw.tag_config.descriptions,
            tag_aliases: raw.tag_config.aliases,
            about,
            credits,
            bluesky_posts: HashMap::new(),
        };

        let now = std::time::Instant::now();
        content.bluesky_posts = content.load_bluesky_posts()?;
        report("Fetched Bluesky posts", now.elapsed());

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

    /// Iterates over all associated files across all documents.
    pub fn all_associated_files(&self) -> impl Iterator<Item = &PathBuf> {
        fn collect_note_files(
            folder: &DocumentFolderNode,
        ) -> Box<dyn Iterator<Item = &PathBuf> + '_> {
            let index_files = folder
                .index
                .iter()
                .filter_map(|n| {
                    if let DocumentLeafNode::Document(d) = n {
                        Some(d)
                    } else {
                        None
                    }
                })
                .flat_map(|d| d.files.iter());
            let child_files = folder.children.values().flat_map(|node| match node {
                DocumentNode::Folder(f) => collect_note_files(f),
                DocumentNode::Leaf(DocumentLeafNode::Document(document)) => {
                    Box::new(document.files.iter())
                }
                DocumentNode::Leaf(DocumentLeafNode::Redirect(_)) => Box::new(std::iter::empty()),
            });
            Box::new(index_files.chain(child_files))
        }

        self.blog
            .documents
            .iter()
            .flat_map(|d| d.files.iter())
            .chain(self.updates.documents.iter().flat_map(|d| d.files.iter()))
            .chain(collect_note_files(&self.notes.documents))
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

#[cfg(test)]
mod tests {
    use super::*;

    /// A note in `directory` with `embeds` copies of an embedded post.
    fn note(directory: &str, embed: &str, embeds: usize) -> Document {
        let mut base = paxsite_content::Document::empty();
        base.source_path = Path::new(directory).join("example.md");
        base.document_type = DocumentType::Note;
        base.rest_of_content_raw = Some(vec![embed; embeds].join("\n\n"));
        Document::from_base(base)
    }

    #[test]
    fn document_assets_include_fetched_media_before_a_second_file_scan() {
        let mut content = Content::empty();
        let url = "https://bsky.app/profile/example.test/post/123";
        let embed = format!("<BlueskyPost post=\"{url}\" />");
        let doc = note("content/notes/Projects", &embed, 2);
        content.bluesky_posts.insert(
            (url.into(), "content/notes/Projects".into()),
            serde_json::from_value(serde_json::json!({
                "url": url,
                "author_display_name": "Example",
                "author_handle": "example.test",
                "author_avatar_filename": "/_bluesky/avatars/example.test-0123456789abcdef.webp",
                "text": "Archived text",
                "facets": [],
                "created_at": "2026-01-01T00:00:00Z",
                "like_count": 0, "reply_count": 0, "repost_count": 0, "quote_count": 0,
                "fetched_at": "2026-01-02T00:00:00Z",
                "images": [{"filename": "_bluesky/123/image-0.webp", "alt": "", "width": null, "height": null}],
                "video": {
                    "playlist": "https://video.bsky.app/playlist.m3u8", "alt": "",
                    "width": null, "height": null,
                    "thumbnail": {"filename": "_bluesky/123/poster.jpg", "alt": "", "width": null, "height": null}
                }
            }))
            .unwrap(),
        );
        // Shared avatars are copied once, not into each document's output directory.
        assert_eq!(
            content.document_asset_paths(&doc),
            vec![
                PathBuf::from("content/notes/Projects/_bluesky/123/image-0.webp"),
                PathBuf::from("content/notes/Projects/_bluesky/123/poster.jpg"),
            ]
        );
        let other = note("content/notes/Other", &embed, 1);
        let mut other_post = content.bluesky_posts.values().next().unwrap().clone();
        other_post.author_avatar_filename =
            Some("/_bluesky/avatars/other.test-fedcba9876543210.webp".into());
        other_post.images[0].filename = "different-image.png".into();
        other_post.video = None;
        content
            .bluesky_posts
            .insert((url.into(), "content/notes/Other".into()), other_post);
        assert_eq!(
            content.document_asset_paths(&other),
            vec![PathBuf::from("content/notes/Other/different-image.png")]
        );
        let without = note("content/notes/Projects", &embed, 0);
        assert_eq!(content.document_asset_paths(&without), without.files);
    }
}
