use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::Arc,
};

use paxsite_content::md::Node;

use crate::{
    Route, RoutePath,
    diagnostics::Diagnostic,
    image_store::ImageStore,
    notes_tree::{NotesTree, child_notes, parent_folders},
    resolved::{Component, Embed, Needs, Resolved, component},
    syntax::highlighter,
    views::data::{Body, DocumentPage, FrontPage, Listed, Listening, Summary, TagPage},
};

pub use paxsite_content::{
    DocumentId, DocumentLeafNode, DocumentNode, DocumentType, HasDocumentId, RedirectNode, Tag,
};

pub type DocumentFolderNode = paxsite_content::DocumentFolderNode<Document>;
pub type DocumentCollection = paxsite_content::DocumentCollection<Document>;
pub type NotesCollection = paxsite_content::NotesCollection<Document>;

const MUSIC_LIBRARY_PATH: &str = "assets/baked/music.json";
const TAG_DESCRIPTIONS_PATH: &str = "content/tags.toml";

// ── Document ────────────────────────────────────────────────────────────────

#[derive(Debug)]
pub struct Document {
    pub base: paxsite_content::Document,
    pub summary: Arc<Summary>,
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
        let summary = Summary::new(
            base.source_path.clone(),
            base.location(),
            &base.metadata,
            &body.description,
        );
        Self {
            base,
            summary: Arc::new(summary),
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
    base: paxsite_content::Content,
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
    pub music_library: Arc<paxsite_music::MusicLibrary>,
    pub bluesky_posts: HashMap<(String, PathBuf), paxsite_content::bluesky::BlueskyPostData>,
    /// Map from a document's route URL (e.g. `/blog/foo/`) to the set of
    /// heading-slug anchors valid on that page. Used to validate `[a](#x)` and
    /// `[c](../c.md#d)` links during the content-phase pre-pass.
    pub anchors: HashMap<String, HashSet<String>>,
    notes_tree: NotesTree,
    note_ids: HashSet<DocumentId>,
    /// Broken markdown links/anchors found by the content-phase pre-pass (see
    /// [`crate::markdown::validate_document_links`]). Empty when content is sound.
    pub link_errors: Vec<Diagnostic>,
}
impl Content {
    #[cfg(test)]
    pub fn empty() -> Self {
        let notes_tree = NotesTree {
            index: None,
            folder_name: String::new(),
            children: Default::default(),
        };
        let note_ids = HashSet::new();
        Self {
            base: paxsite_content::Content::empty(),
            blog: DocumentCollection::empty(),
            updates: DocumentCollection::empty(),
            notes: NotesCollection::empty(),
            tags: HashMap::new(),
            tag_descriptions: HashMap::new(),
            tag_aliases: HashMap::new(),
            about: Document::empty(),
            credits: Document::empty(),
            music_library: Arc::default(),
            bluesky_posts: HashMap::new(),
            anchors: HashMap::new(),
            notes_tree,
            note_ids,
            link_errors: Vec::new(),
        }
    }

    /// A document as a list shows it.
    pub fn listed(&self, document: &Document) -> Listed {
        Listed {
            summary: Arc::clone(&document.summary),
            folders: Arc::new(parent_folders(&document.summary.location, &self.note_ids)),
        }
    }

    /// Everything on a document's own page.
    pub fn document_page(&self, document: &Document) -> DocumentPage {
        let summary = &document.summary;
        DocumentPage {
            summary: Arc::clone(summary),
            body: Arc::clone(&document.body),
            hero_alt: document
                .hero_filename_and_alt
                .as_ref()
                .map(|(_, alt)| alt.clone()),
            folders: self.listed(document).folders,
            children: match summary.is_note() {
                true => child_notes(&self.notes_tree, &summary.location.id)
                    .into_iter()
                    .cloned()
                    .collect(),
                false => vec![],
            },
        }
    }

    pub fn rail(&self) -> Vec<crate::views::data::Branch> {
        crate::notes_tree::branches(&self.notes_tree, &[])
    }

    pub fn tag_page(&self, tag: &str) -> TagPage {
        TagPage {
            tag: tag.to_string(),
            description: self
                .tag_descriptions
                .get(tag)
                .map(|description| paxsite_content::parse_markdown(description)),
            documents: self
                .tags
                .get(tag)
                .into_iter()
                .flatten()
                .filter_map(|(kind, id)| self.document_by_id(*kind, id))
                .map(|document| self.listed(document))
                .collect(),
        }
    }

    pub fn front_page(&self) -> FrontPage {
        let list = |documents: &[Document], count| -> Vec<Listed> {
            documents
                .iter()
                .take(count)
                .map(|document| self.listed(document))
                .collect()
        };
        let all_notes = self.notes.documents.all_documents();
        // The section's own page is the index, not a note.
        let mut notes: Vec<_> = all_notes.iter().filter(|d| !d.id.is_empty()).collect();
        notes.sort_by_key(|note| std::cmp::Reverse(note.summary.date()));
        let library = all_notes
            .iter()
            .find(|note| {
                let mut needs = Needs::default();
                needs.add(&note.body.root, &note.source_path);
                needs.music_library
            })
            .map(|note| note.summary.url_path());
        FrontPage {
            about: Arc::clone(&self.about.body),
            posts: list(&self.blog.documents, 3),
            updates: list(&self.updates.documents, 5),
            notes: notes.iter().take(5).map(|note| self.listed(note)).collect(),
            listening: Arc::new(Listening::new(&self.music_library, library)),
        }
    }

    /// Looks up what some Markdown refers to.
    pub fn resolve(&self, images: &ImageStore, needs: Needs) -> Resolved {
        let mut resolved = Resolved::default();
        for link in needs.links {
            // Only the directory counts.
            let from = link.directory.join("file");
            let target = self.resolve_markdown_link(&from, &link.url);
            resolved.links.insert(link, target);
        }
        for image in needs.images {
            let source = paxsite_content::normalize_path(&image.directory.join(&image.url));
            resolved
                .previews
                .insert(image, images.needs_preview(&source));
        }
        for embed in needs.embeds {
            let key = (embed.url.clone(), embed.directory.clone());
            let post = match self.bluesky_posts.get(&key) {
                Some(post) => Embed::Archived(Box::new(post.clone())),
                None => Embed::Missing,
            };
            resolved.embeds.insert(embed, Arc::new(post));
        }
        for code in needs.code {
            let html = highlighter().highlight(&code.grammar, &code.source);
            resolved.insert_code(code, Arc::new(html));
        }
        if needs.music_library {
            resolved.music_library = Some(Arc::clone(&self.music_library));
        }
        resolved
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

        let now = std::time::Instant::now();
        let music_library = serde_json::from_str::<paxsite_music::MusicLibrary>(
            &std::fs::read_to_string(MUSIC_LIBRARY_PATH)?,
        )?;
        report("Read music library", now.elapsed());

        // Keep the base Content's indices (source path mappings) for link resolution.
        // Documents have been consumed by map_documents, so we replace them with empties.
        let tags = raw.tags;

        let now = std::time::Instant::now();
        let tag_descriptions = raw.tag_config.descriptions;
        let tag_aliases = raw.tag_config.aliases;
        validate_tag_descriptions(&tags, &tag_descriptions, include_drafts)?;
        report("Read tag descriptions", now.elapsed());
        let base = paxsite_content::Content {
            blog: paxsite_content::DocumentCollection::empty(),
            updates: paxsite_content::DocumentCollection::empty(),
            notes: paxsite_content::NotesCollection::empty(),
            about: paxsite_content::Document::empty(),
            credits: paxsite_content::Document::empty(),
            tags: HashMap::new(),
            tag_config: paxsite_content::tags::TagConfig::default(),
            source_path_to_route: raw.source_path_to_route,
            source_path_to_og_image: raw.source_path_to_og_image,
        };

        let notes_tree = summaries(&notes.documents);
        let note_ids = notes_tree
            .all_documents()
            .into_iter()
            .map(|note| note.location.id.clone())
            .collect();
        let mut content = Content {
            base,
            blog,
            updates,
            notes,
            tags,
            tag_descriptions,
            tag_aliases,
            about,
            credits,
            music_library: Arc::new(music_library),
            bluesky_posts: HashMap::new(),
            anchors: HashMap::new(),
            notes_tree,
            note_ids,
            link_errors: Vec::new(),
        };

        let now = std::time::Instant::now();
        content.bluesky_posts = content.load_bluesky_posts()?;
        report("Fetched Bluesky posts", now.elapsed());

        let now = std::time::Instant::now();
        content.anchors = content.build_anchor_registry();
        report("Built anchor registry", now.elapsed());

        // Pre-pass: validate every markdown link/anchor now that the registry is
        // built. The converter leaves the links it can't resolve to these errors.
        let now = std::time::Instant::now();
        let link_errors: Vec<Diagnostic> = content
            .all_documents()
            .flat_map(|doc| super::markdown::validate_document_links(&content, doc))
            .collect();
        content.link_errors = link_errors;
        report("Validated links", now.elapsed());

        Ok(content)
    }

    /// The canonical output route URL for a source path, matching the keys used
    /// by the anchor registry and `resolve_markdown_link`.
    pub fn route_url_for(&self, source_path: &Path) -> Option<&str> {
        self.base
            .source_path_to_route
            .get(source_path)
            .map(String::as_str)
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

    /// Resolves a relative `.md` link from a document's source path to the corresponding route URL.
    pub fn resolve_markdown_link(
        &self,
        from_source_path: &Path,
        relative_link: &str,
    ) -> Option<String> {
        self.base
            .resolve_markdown_link(from_source_path, relative_link)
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

    pub fn document_by_id(
        &self,
        document_type: DocumentType,
        id: &DocumentId,
    ) -> Option<&Document> {
        match document_type {
            DocumentType::Blog => self.blog.document_by_id(id),
            DocumentType::Update => self.updates.document_by_id(id),
            DocumentType::Note => self.notes.documents.document_by_id(id),
            DocumentType::Page => [&self.about, &self.credits]
                .into_iter()
                .find(|page| &page.id == id),
        }
    }

    /// Build a map from each document's route URL to its set of heading-slug
    /// anchors. Keyed on the same route URLs that `resolve_markdown_link`
    /// produces so cross-page lookups can be validated against the registry.
    fn build_anchor_registry(&self) -> HashMap<String, HashSet<String>> {
        let mut anchors = HashMap::new();
        for doc in self.all_documents() {
            let Some(route) = self.base.source_path_to_route.get(&doc.source_path) else {
                continue;
            };
            let doc_anchors = super::markdown::collect_heading_anchors(&doc.body.root);
            anchors.insert(route.clone(), doc_anchors);
        }
        anchors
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

/// A used tag without a description is an error; an unused description is a warning.
fn validate_tag_descriptions(
    tags: &HashMap<Tag, Vec<(DocumentType, DocumentId)>>,
    descriptions: &HashMap<Tag, String>,
    include_drafts: bool,
) -> anyhow::Result<()> {
    let mut undescribed: Vec<&Tag> = tags
        .keys()
        .filter(|tag| !descriptions.contains_key(*tag))
        .collect();
    if !undescribed.is_empty() {
        undescribed.sort();
        anyhow::bail!(
            "{TAG_DESCRIPTIONS_PATH}: no description for {}",
            undescribed
                .iter()
                .map(|tag| format!("\"{tag}\""))
                .collect::<Vec<_>>()
                .join(", ")
        );
    }

    // Only draft builds see every used tag; otherwise draft-only tags look unused.
    let mut unused: Vec<&Tag> = descriptions
        .keys()
        .filter(|tag| !tags.contains_key(*tag))
        .collect();
    if include_drafts && !unused.is_empty() {
        unused.sort();
        eprintln!(
            "warning: {TAG_DESCRIPTIONS_PATH}: described but unused: {}",
            unused
                .iter()
                .map(|tag| tag.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        );
    }

    Ok(())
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

fn summaries(folder: &DocumentFolderNode) -> NotesTree {
    let leaf = |leaf: &DocumentLeafNode<Document>| match leaf {
        DocumentLeafNode::Document(note) => {
            DocumentLeafNode::Document(Box::new(Arc::clone(&note.summary)))
        }
        DocumentLeafNode::Redirect(redirect) => DocumentLeafNode::Redirect(redirect.clone()),
    };
    NotesTree {
        index: folder.index.as_ref().map(leaf),
        folder_name: folder.folder_name.clone(),
        children: folder
            .children
            .iter()
            .map(|(name, node)| {
                let node = match node {
                    DocumentNode::Folder(folder) => DocumentNode::Folder(summaries(folder)),
                    DocumentNode::Leaf(note) => DocumentNode::Leaf(leaf(note)),
                };
                (name.clone(), node)
            })
            .collect(),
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

    #[test]
    fn test_resolve_markdown_link() {
        let mut content = Content::empty();
        content.base.source_path_to_route.insert(
            PathBuf::from("content/notes/Programming/Reasons_I_do_not_like_Python.md"),
            "/notes/programming/reasons-i-do-not-like-python/".to_string(),
        );
        content.base.source_path_to_route.insert(
            PathBuf::from("content/blog/ocufabulous/index.md"),
            "/blog/ocufabulous/".to_string(),
        );

        // Same directory
        assert_eq!(
            content.resolve_markdown_link(
                Path::new("content/notes/Programming/Using_uv.md"),
                "Reasons_I_do_not_like_Python.md"
            ),
            Some("/notes/programming/reasons-i-do-not-like-python/".to_string())
        );

        // Parent traversal
        assert_eq!(
            content.resolve_markdown_link(
                Path::new("content/notes/Hardware/VR_Headsets.md"),
                "../../blog/ocufabulous/index.md"
            ),
            Some("/blog/ocufabulous/".to_string())
        );

        // With fragment
        assert_eq!(
            content.resolve_markdown_link(
                Path::new("content/notes/Programming/Using_uv.md"),
                "Reasons_I_do_not_like_Python.md#section"
            ),
            Some("/notes/programming/reasons-i-do-not-like-python/#section".to_string())
        );

        // Non-existent target
        assert_eq!(
            content.resolve_markdown_link(
                Path::new("content/notes/Programming/Using_uv.md"),
                "nonexistent.md"
            ),
            None
        );
    }
}
