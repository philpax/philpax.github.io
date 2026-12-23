use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    path::{Path, PathBuf},
    process::Command,
};

use anyhow::Context;
use serde::{Deserialize, Serialize};

pub use paxhtml::util::slugify;

pub mod bluesky;
pub mod md;
pub mod standard_site;
pub mod tags;

pub use md::{inner_text, markdown_to_plaintext, parse_markdown};

// ── Site configuration ────────────────────────────────────────────────────────

/// Static site-wide configuration, the single source of truth for site identity
/// (used to derive the view context) and AT Protocol identity (used for
/// standard.site publishing). The DID is hardcoded so publishing is stateless:
/// the publication's AT-URI is fully derivable, needing no on-disk config.
#[derive(Debug, Clone, Copy)]
pub struct Config {
    pub author: &'static str,
    pub name: &'static str,
    pub description: &'static str,
    pub base_url: &'static str,
    /// DID of the account that owns the standard.site records. `None` disables
    /// standard.site entirely (no records, no `<link>`s, no well-known, and the
    /// pre-push check passes); set it to `Some("did:plc:...")` to enable.
    pub atproto_did: Option<&'static str>,
}

impl Config {
    /// Deterministic AT-URI of the publication record (a singleton at the fixed
    /// TID rkey in [`standard_site::PUBLICATION_RKEY`]), or `None` when
    /// standard.site is disabled.
    pub fn publication_uri(&self) -> Option<String> {
        self.atproto_did.map(standard_site::publication_uri)
    }
}

pub const CONFIG: Config = Config {
    author: "Philpax",
    name: "Philpax",
    description: concat!(
        "The blog of Philpax, ",
        "your friendly neighbourhood polyglot programmer/engineer, ",
        "cursed with more projects than time."
    ),
    base_url: "https://philpax.me",
    atproto_did: Some("did:plc:wamidydbgu3u6fk3yckaglnz"),
};

// ── Constants ───────────────────────────────────────────────────────────────

pub type DocumentId = Vec<String>;
pub type Tag = String;

pub const CONTENT_DIR: &str = "content";
pub const INDEX_FILENAME: &str = "index.md";
pub const FRONTMATTER_DELIMITER: &str = "+++";
pub const MD_EXTENSION: &str = "md";
pub const MORE_SEPARATOR: &str = "<!-- more -->";
/// An image beside a document that heads its page, and the file with its description.
pub const HERO_IMAGE: &str = "hero.jpg";
pub const HERO_TEXT: &str = "hero.txt";

const HOME_NAME: &str = "Home";
/// The notes section's own page (`notes/index.md`) is titled after the section.
const NOTES_ROOT_TITLE: &str = "Notes";
/// The root note's preview, which has no id to name it after.
const NOTES_ROOT_OG_IMAGE: &str = "index";
const REDIRECT_PREFIX: &str = "#REDIRECT=";
pub const ABOUT_FILENAME: &str = "about.md";
pub const CREDITS_FILENAME: &str = "credits.md";

// ── Core types ──────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum DocumentType {
    Blog,
    Update,
    Note,
    /// A page of its own, outside the blog, updates and notes sections: `about`,
    /// `credits`. Served at `/<id>/` rather than under a section directory.
    Page,
}
impl DocumentType {
    /// Returns the directory name for this document type: its section in the
    /// content directory, and under `/og-images/` for generated previews (a page
    /// has no section, so its previews sit under `pages/`).
    pub fn dir_name(self) -> &'static str {
        match self {
            DocumentType::Blog => "blog",
            DocumentType::Update => "updates",
            DocumentType::Note => "notes",
            DocumentType::Page => "pages",
        }
    }

    /// The section directory this type is served under, or `None` for a page,
    /// which sits at the root.
    pub fn route_segment(self) -> Option<&'static str> {
        match self {
            DocumentType::Page => None,
            DocumentType::Blog | DocumentType::Update | DocumentType::Note => Some(self.dir_name()),
        }
    }

    /// Returns the path to the content directory for this document type,
    /// relative to the project root.
    pub fn content_dir(self) -> PathBuf {
        Path::new(CONTENT_DIR).join(self.dir_name())
    }
}
impl std::fmt::Display for DocumentType {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{self:?}")
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DocumentMetadata {
    pub title: String,
    pub short: Option<String>,
    /// Optional plain-text author credit, separate from the document body.
    pub authored_by: Option<String>,
    #[serde(with = "toml_datetime_compat", default)]
    pub datetime: Option<chrono::DateTime<chrono::Utc>>,
    #[serde(skip)]
    pub last_modified: Option<chrono::DateTime<chrono::Utc>>,
    #[serde(default)]
    pub draft: bool,
    /// Optional project lifecycle state. Notes only; absent means unstated.
    pub status: Option<ProjectStatus>,
    pub taxonomies: Option<DocumentTaxonomies>,
    /// Present once this document has been published as a `site.standard.document`
    /// record on the PDS. Drives the `<link rel="site.standard.document">` tag and
    /// the staleness check in the pre-push hook.
    #[serde(default)]
    pub standard_site: Option<StandardSite>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StandardSite {
    /// AT-URI of the document record, e.g. `at://did:plc:.../site.standard.document/<rkey>`.
    pub uri: String,
    /// Fingerprint of the document content at the time the record was last written
    /// (see [`Document::standard_site_fingerprint`]). A mismatch means the record is stale.
    pub hash: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DocumentTaxonomies {
    pub tags: Vec<Tag>,
}

/// A project's lifecycle state, from a note's frontmatter.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ProjectStatus {
    pub kind: ProjectStatusKind,
    /// Year the project reached this state, when it is known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub year: Option<i32>,
}

/// Where a project has got to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum ProjectStatusKind {
    Active,
    Done,
    Paused,
    Abandoned,
}

impl ProjectStatus {
    /// An active project has nothing to date, so a year beside one is a mistake.
    pub fn validate(&self) -> anyhow::Result<()> {
        anyhow::ensure!(
            !(self.kind == ProjectStatusKind::Active && self.year.is_some()),
            "an active status does not take a year"
        );
        Ok(())
    }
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

impl std::fmt::Display for ProjectStatus {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if let Some(year) = self.year {
            write!(f, "{year} | ")?;
        }
        f.write_str(self.kind.label())
    }
}

// ── Traits ──────────────────────────────────────────────────────────────────

pub trait HasDocumentId {
    fn document_id(&self) -> &DocumentId;
}

// ── Location ────────────────────────────────────────────────────────────────

/// Where a document is on the site, which follows from the path of its file alone.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Location {
    pub document_type: DocumentType,
    pub id: DocumentId,
    /// The names of the folders it is in, then its own.
    pub display_path: Vec<String>,
}
impl Location {
    /// The location of the document at `source_path`, given from the site root. `None` if
    /// there can't be a document there.
    pub fn of(source_path: &Path) -> Option<Self> {
        let relative = source_path.strip_prefix(CONTENT_DIR).ok()?;
        for (file, name) in [(ABOUT_FILENAME, "About"), (CREDITS_FILENAME, "Credits")] {
            if relative == Path::new(file) {
                return Some(Self {
                    document_type: DocumentType::Page,
                    id: vec![name.to_lowercase()],
                    display_path: vec![name.to_string()],
                });
            }
        }
        for document_type in [DocumentType::Blog, DocumentType::Update] {
            if let Ok(post) = relative.strip_prefix(document_type.dir_name()) {
                let (folder, file) = (post.parent()?, post.file_name()?);
                if file != INDEX_FILENAME || folder.components().count() != 1 {
                    return None;
                }
                let slug = folder.to_string_lossy().into_owned();
                return Some(Self {
                    document_type,
                    id: vec![slug.clone()],
                    display_path: vec![slug],
                });
            }
        }
        let note = relative.strip_prefix(DocumentType::Note.dir_name()).ok()?;
        if note.extension()? != MD_EXTENSION
            || note.iter().any(|part| part == bluesky::ARCHIVE_DIRECTORY)
        {
            return None;
        }
        // A folder's index is the folder's own page.
        let named = match note.file_name()? == INDEX_FILENAME {
            true => source_path.parent()?,
            false => source_path,
        };
        let display_path = path_to_display_name(&DocumentType::Note.content_dir(), named);
        Some(Self {
            document_type: DocumentType::Note,
            id: notes_display_path_to_id(&display_path),
            display_path,
        })
    }

    pub fn route_path(&self) -> paxhtml::RoutePath {
        paxhtml::RoutePath::new(route_segments(self.document_type, &self.id), None)
    }

    /// Site-relative URL path for this document, e.g. `/blog/hello-again/`.
    pub fn url_path(&self) -> String {
        self.route_path().url_path()
    }

    /// The id that the title gives, if it isn't the document's own. The page there redirects
    /// to this one.
    pub fn alternate_id(&self, title: &str) -> Option<DocumentId> {
        let (_, folders) = self.id.split_last()?;
        let alternate: DocumentId = folders.iter().cloned().chain([slugify(title)]).collect();
        (alternate != self.id).then_some(alternate)
    }

    /// The URL of the document's preview image.
    pub fn og_image_path(&self) -> String {
        let name = match self.id.is_empty() {
            true => NOTES_ROOT_OG_IMAGE.to_string(),
            false => self.id.join("-"),
        };
        format!("/og-images/{}/{name}.png", self.document_type.dir_name())
    }

    /// The title of a note, whose file doesn't give one. For any other document, the best
    /// that can be done without reading it.
    pub fn title(&self) -> String {
        match self.id.is_empty() {
            true => NOTES_ROOT_TITLE.to_string(),
            false => self.display_path.last().cloned().unwrap_or_default(),
        }
    }
}

/// Whether a file beside a document, by its name, is served along with the document.
pub fn is_document_asset(name: &str) -> bool {
    let path = Path::new(name);
    path.extension().is_none_or(|e| e != MD_EXTENSION) && !bluesky::is_legacy_cache_file(path)
}

// ── Parsing ─────────────────────────────────────────────────────────────────

/// What a document's file says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedDocument {
    /// Without `last_modified`, nor a note's `datetime`: the file doesn't give those.
    pub metadata: DocumentMetadata,
    /// Raw markdown text before the more separator (or the entire content if none).
    pub description_raw: String,
    /// Raw markdown text after the more separator, if present.
    pub rest_of_content_raw: Option<String>,
}

/// Parses the text of the document at `location`.
pub fn parse_document(text: &str, location: &Location) -> anyhow::Result<ParsedDocument> {
    let (metadata, content_raw) = if location.document_type != DocumentType::Note {
        let parts: Vec<_> = text.splitn(3, FRONTMATTER_DELIMITER).collect();
        let [_, frontmatter, content] = parts[..] else {
            anyhow::bail!("invalid markdown file: missing front matter");
        };
        (toml::from_str(frontmatter)?, content)
    } else {
        let (frontmatter, content) =
            parse_note_frontmatter(text).context("invalid note frontmatter")?;
        let metadata = DocumentMetadata {
            title: location.title(),
            short: None,
            authored_by: frontmatter.authored_by,
            datetime: None,
            last_modified: None,
            draft: false,
            status: frontmatter.status,
            taxonomies: frontmatter.taxonomies,
            standard_site: None,
        };
        (metadata, content)
    };
    let (description_raw, rest_of_content_raw) = match content_raw.split_once(MORE_SEPARATOR) {
        Some((desc, rest)) => (desc.trim().to_string(), Some(rest.trim().to_string())),
        None => (content_raw.to_string(), None),
    };
    Ok(ParsedDocument {
        metadata,
        description_raw,
        rest_of_content_raw,
    })
}

/// The target of a note that only redirects, as a path from the note's directory.
pub fn redirect_target(text: &str) -> Option<String> {
    text.trim()
        .strip_prefix(REDIRECT_PREFIX)
        .map(|target| target.trim().to_string())
}

// ── Document ────────────────────────────────────────────────────────────────

#[derive(Debug)]
pub struct Document {
    pub id: DocumentId,
    pub alternate_id: Option<DocumentId>,
    pub display_path: Vec<String>,
    pub document_type: DocumentType,
    pub source_path: PathBuf,
    pub metadata: DocumentMetadata,
    /// Raw markdown text before the more separator (or the entire content if none).
    pub description_raw: String,
    /// Raw markdown text after the more separator, if present.
    pub rest_of_content_raw: Option<String>,
    pub files: Vec<PathBuf>,
    pub hero_filename_and_alt: Option<(String, String)>,
}
impl HasDocumentId for Document {
    fn document_id(&self) -> &DocumentId {
        &self.id
    }
}
impl std::fmt::Display for Document {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}:", self.document_type.to_string().to_lowercase())?;
        for (idx, id) in self.id.iter().enumerate() {
            if idx > 0 {
                write!(f, "/")?;
            }
            write!(f, "{id}")?;
        }
        Ok(())
    }
}
impl Document {
    pub fn empty() -> Self {
        Self {
            id: vec![],
            alternate_id: None,
            display_path: vec![],
            document_type: DocumentType::Blog,
            source_path: PathBuf::new(),
            metadata: DocumentMetadata {
                title: "".to_string(),
                short: None,
                authored_by: None,
                datetime: None,
                last_modified: None,
                draft: false,
                status: None,
                taxonomies: None,
                standard_site: None,
            },
            description_raw: String::new(),
            rest_of_content_raw: None,
            files: vec![],
            hero_filename_and_alt: None,
        }
    }

    /// Stable fingerprint of the content that maps into a `site.standard.document`
    /// record. Used to detect when a published record has gone stale relative to the
    /// source. Covers everything that would change the record: title, publish date,
    /// the document's path (id), tags, the raw markdown body, and the publication the
    /// record belongs to. Deliberately excludes `last_modified` (derived from Git) so
    /// the hash is reproducible.
    pub fn standard_site_fingerprint(&self) -> String {
        use sha2::{Digest, Sha256};

        let mut hasher = Sha256::new();
        hasher.update(self.metadata.title.as_bytes());
        hasher.update([0]);
        if let Some(dt) = self.metadata.datetime {
            hasher.update(dt.to_rfc3339().as_bytes());
        }
        hasher.update([0]);
        hasher.update(self.id.join("/").as_bytes());
        hasher.update([0]);
        if let Some(taxonomies) = &self.metadata.taxonomies {
            for tag in &taxonomies.tags {
                hasher.update(tag.as_bytes());
                hasher.update([0]);
            }
        }
        hasher.update([0]);
        hasher.update(self.description_raw.as_bytes());
        if let Some(rest) = &self.rest_of_content_raw {
            hasher.update([0]);
            hasher.update(rest.as_bytes());
        }
        // The record's `site` field, so moving the publication to a new AT-URI
        // repoints every document rather than leaving stale references behind.
        hasher.update([0]);
        if let Some(publication_uri) = CONFIG.publication_uri() {
            hasher.update(publication_uri.as_bytes());
        }

        hasher
            .finalize()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect()
    }

    /// Canonical route for this document: `<type-dir>/<id segments>`, or just
    /// `<id segments>` for a page, which has no section. This is the single
    /// source of truth for the document's location, shared by the site generator
    /// (for output paths and links) and the CLI (for the `site.standard.document`
    /// `path`), so the two can never drift apart.
    pub fn route_path(&self) -> paxhtml::RoutePath {
        paxhtml::RoutePath::new(route_segments(self.document_type, &self.id), None)
    }

    /// Site-relative URL path for this document, e.g. `/blog/hello-again/`.
    pub fn url_path(&self) -> String {
        self.route_path().url_path()
    }

    pub fn read(
        path: &Path,
        id: DocumentId,
        display_path: Vec<String>,
        document_type: DocumentType,
        fast: bool,
    ) -> anyhow::Result<Self> {
        let text =
            std::fs::read_to_string(path).with_context(|| format!("failed to read {path:?}"))?;
        let location = Location {
            document_type,
            id,
            display_path,
        };
        let ParsedDocument {
            mut metadata,
            description_raw,
            rest_of_content_raw,
        } = parse_document(&text, &location).with_context(|| format!("in {path:?}"))?;
        let file_dates = get_file_dates(path, fast)?;
        metadata.last_modified = Some(file_dates.last_commit);
        if document_type == DocumentType::Note {
            metadata.datetime = Some(file_dates.first_commit);
        }

        let mut files = vec![];
        for path in sorted_entries(path.parent().unwrap())? {
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            if !path.is_dir() && is_document_asset(&name) {
                files.push(path);
            }
        }
        let beside = |name: &str| files.iter().find(|file| file.ends_with(name));
        let hero_filename_and_alt = match (beside(HERO_IMAGE), beside(HERO_TEXT)) {
            (Some(_), Some(text)) => Some((HERO_IMAGE.to_string(), std::fs::read_to_string(text)?)),
            (Some(_), None) => anyhow::bail!("hero.txt is missing for {:?}", location.id),
            (None, _) => None,
        };

        let alternate_id = location.alternate_id(&metadata.title);
        Ok(Document {
            id: location.id,
            alternate_id,
            display_path: location.display_path,
            document_type,
            source_path: path.to_path_buf(),
            metadata,
            description_raw,
            rest_of_content_raw,
            files,
            hero_filename_and_alt,
        })
    }

    pub fn location(&self) -> Location {
        Location {
            document_type: self.document_type,
            id: self.id.clone(),
            display_path: self.display_path.clone(),
        }
    }

    pub fn og_image_path(&self) -> String {
        self.location().og_image_path()
    }

    pub fn tags(&self) -> Option<&Vec<String>> {
        self.metadata.taxonomies.as_ref().map(|t| &t.tags)
    }
}

// ── Routing ─────────────────────────────────────────────────────────────────

/// Returns the URL path for a document given its type and ID.
///
/// Produces paths like `/blog/my-post/`, `/updates/my-update/`, `/notes/programming/rust/`
/// and, for a page, `/credits/`.
pub fn document_url_path(doc_type: DocumentType, id: &DocumentId) -> String {
    let segments: Vec<&str> = route_segments(doc_type, id).collect();
    format!("/{}/", segments.join("/"))
}

/// A document's URL segments: its type's section directory (none for a page)
/// followed by its id's own segments.
fn route_segments(doc_type: DocumentType, id: &DocumentId) -> impl Iterator<Item = &str> {
    doc_type
        .route_segment()
        .into_iter()
        .chain(id.iter().map(String::as_str))
}

// ── Tree types ──────────────────────────────────────────────────────────────

#[derive(Debug)]
pub struct RedirectNode {
    pub id: DocumentId,
    pub target_url: String,
    pub target_og_image_path: Option<String>,
    pub source_path: PathBuf,
}

#[derive(Debug)]
pub enum DocumentLeafNode<D> {
    Document(Box<D>),
    Redirect(RedirectNode),
}
impl<D> DocumentLeafNode<D> {
    pub fn map_document<E>(self, f: &mut impl FnMut(D) -> E) -> DocumentLeafNode<E> {
        match self {
            DocumentLeafNode::Document(doc) => DocumentLeafNode::Document(Box::new(f(*doc))),
            DocumentLeafNode::Redirect(r) => DocumentLeafNode::Redirect(r),
        }
    }
}

#[derive(Debug)]
pub struct DocumentFolderNode<D> {
    pub index: Option<DocumentLeafNode<D>>,
    pub folder_name: String,
    pub children: BTreeMap<String, DocumentNode<D>>,
}
impl<D> DocumentFolderNode<D> {
    /// A leaf folder has an index but no children,
    /// so it should be treated as a single note rather than an expandable folder.
    pub fn is_leaf(&self) -> bool {
        self.index.is_some() && self.children.is_empty()
    }

    pub fn has_visible_content(&self) -> bool {
        matches!(self.index, Some(DocumentLeafNode::Document(_)))
            || self.children.values().any(|node| match node {
                DocumentNode::Folder(f) => f.has_visible_content(),
                DocumentNode::Leaf(DocumentLeafNode::Document(_)) => true,
                DocumentNode::Leaf(DocumentLeafNode::Redirect(_)) => false,
            })
    }

    pub fn all_documents(&self) -> Vec<&D> {
        let mut docs = Vec::new();
        if let Some(DocumentLeafNode::Document(doc)) = &self.index {
            docs.push(doc.as_ref());
        }
        for child in self.children.values() {
            match child {
                DocumentNode::Folder(f) => docs.extend(f.all_documents()),
                DocumentNode::Leaf(DocumentLeafNode::Document(doc)) => docs.push(doc.as_ref()),
                _ => {}
            }
        }
        docs
    }

    pub fn map_documents<E>(self, f: &mut impl FnMut(D) -> E) -> DocumentFolderNode<E> {
        DocumentFolderNode {
            index: self.index.map(|leaf| leaf.map_document(f)),
            folder_name: self.folder_name,
            children: self
                .children
                .into_iter()
                .map(|(k, node)| (k, node.map_documents(f)))
                .collect(),
        }
    }
}
impl<D: HasDocumentId> DocumentFolderNode<D> {
    pub fn document_by_id(&self, id: &DocumentId) -> Option<&D> {
        if let Some(DocumentLeafNode::Document(doc)) = &self.index
            && doc.document_id() == id
        {
            return Some(doc);
        }
        self.children.values().find_map(|child| match child {
            DocumentNode::Folder(folder) => folder.document_by_id(id),
            DocumentNode::Leaf(DocumentLeafNode::Document(doc)) if doc.document_id() == id => {
                Some(doc.as_ref())
            }
            _ => None,
        })
    }

    pub fn find_folder_for_document(&self, id: &DocumentId) -> Option<&DocumentFolderNode<D>> {
        if let Some(DocumentLeafNode::Document(doc)) = &self.index
            && doc.document_id() == id
        {
            return Some(self);
        }
        for child in self.children.values() {
            if let DocumentNode::Folder(f) = child
                && let Some(result) = f.find_folder_for_document(id)
            {
                return Some(result);
            }
        }
        None
    }
}

#[derive(Debug)]
pub enum DocumentNode<D> {
    Folder(DocumentFolderNode<D>),
    Leaf(DocumentLeafNode<D>),
}
impl<D> DocumentNode<D> {
    pub fn map_documents<E>(self, f: &mut impl FnMut(D) -> E) -> DocumentNode<E> {
        match self {
            DocumentNode::Folder(folder) => DocumentNode::Folder(folder.map_documents(f)),
            DocumentNode::Leaf(leaf) => DocumentNode::Leaf(leaf.map_document(f)),
        }
    }
}

// ── Collections ─────────────────────────────────────────────────────────────

#[derive(Debug)]
pub struct DocumentCollection<D> {
    pub documents: Vec<D>,
    pub document_key_to_id: HashMap<DocumentId, usize>,
}
impl<D> DocumentCollection<D> {
    pub fn empty() -> Self {
        Self {
            documents: vec![],
            document_key_to_id: HashMap::new(),
        }
    }

    pub fn document_by_id(&self, id: &DocumentId) -> Option<&D> {
        self.document_key_to_id
            .get(id)
            .and_then(|&i| self.documents.get(i))
    }

    pub fn map_documents<E: HasDocumentId>(
        self,
        mut f: impl FnMut(D) -> E,
    ) -> DocumentCollection<E> {
        let documents: Vec<E> = self.documents.into_iter().map(&mut f).collect();
        let document_key_to_id = build_document_index(&documents);
        DocumentCollection {
            documents,
            document_key_to_id,
        }
    }
}
impl DocumentCollection<Document> {
    pub fn read(
        collection_path: &Path,
        document_type: DocumentType,
        fast: bool,
        include_drafts: bool,
    ) -> anyhow::Result<Self> {
        let mut documents = vec![];
        for path in sorted_entries(collection_path)? {
            if !path.is_dir() {
                continue;
            }

            let id = path
                .file_name()
                .context("no document id for directory")?
                .to_string_lossy()
                .to_string();

            let index = path.join(INDEX_FILENAME);
            if !index.exists() {
                anyhow::bail!("{index:?} does not exist");
            }

            let document = Document::read(&index, vec![id.clone()], vec![id], document_type, fast)?;
            if !include_drafts && document.metadata.draft {
                continue;
            }
            documents.push(document);
        }
        sort_newest_first(&mut documents);

        let document_key_to_id = build_document_index(&documents);
        Ok(DocumentCollection {
            documents,
            document_key_to_id,
        })
    }
}

#[derive(Debug)]
pub struct NotesCollection<D> {
    pub documents: DocumentFolderNode<D>,
}
impl<D> NotesCollection<D> {
    pub fn empty() -> Self {
        Self {
            documents: DocumentFolderNode {
                index: None,
                folder_name: "".to_string(),
                children: Default::default(),
            },
        }
    }

    pub fn map_documents<E>(self, mut f: impl FnMut(D) -> E) -> NotesCollection<E> {
        NotesCollection {
            documents: self.documents.map_documents(&mut f),
        }
    }

    pub fn resolve_redirects(
        &mut self,
        source_path_to_route: &HashMap<PathBuf, String>,
        source_path_to_og_image: &HashMap<PathBuf, String>,
    ) -> anyhow::Result<()> {
        resolve_redirects_in_folder(
            &mut self.documents,
            source_path_to_route,
            source_path_to_og_image,
        )
    }
}
impl NotesCollection<Document> {
    pub fn read(collection_path: &Path, fast: bool) -> anyhow::Result<Self> {
        let documents = read_notes_folder(collection_path, collection_path, fast)?;
        Ok(NotesCollection { documents })
    }
}

// ── Content ─────────────────────────────────────────────────────────────────

/// A content item found by iterating the content collections.
pub struct ContentItem {
    pub document_type: DocumentType,
    pub display_path: Vec<String>,
    pub source_path: PathBuf,
}

/// All site content read from disk using raw (unparsed) documents.
pub struct Content {
    pub blog: DocumentCollection<Document>,
    pub updates: DocumentCollection<Document>,
    pub notes: NotesCollection<Document>,
    pub about: Document,
    pub credits: Document,
    pub tags: HashMap<Tag, Vec<(DocumentType, DocumentId)>>,
    pub tag_config: tags::TagConfig,
    pub source_path_to_route: HashMap<PathBuf, String>,
    pub source_path_to_og_image: HashMap<PathBuf, String>,
}
impl Content {
    pub fn empty() -> Self {
        Self {
            blog: DocumentCollection::empty(),
            updates: DocumentCollection::empty(),
            notes: NotesCollection::empty(),
            about: Document::empty(),
            credits: Document::empty(),
            tags: HashMap::new(),
            tag_config: tags::TagConfig::default(),
            source_path_to_route: HashMap::new(),
            source_path_to_og_image: HashMap::new(),
        }
    }

    pub fn read(fast: bool, include_drafts: bool) -> anyhow::Result<Self> {
        let tag_config = tags::TagConfig::read(&Path::new(CONTENT_DIR).join("tags.toml"))?;
        let canonicalize = |mut document: Document| {
            tag_config.canonicalize_document(&mut document);
            document
        };
        let blog = DocumentCollection::read(
            &DocumentType::Blog.content_dir(),
            DocumentType::Blog,
            fast,
            include_drafts,
        )?
        .map_documents(canonicalize);
        let updates = DocumentCollection::read(
            &DocumentType::Update.content_dir(),
            DocumentType::Update,
            fast,
            include_drafts,
        )?
        .map_documents(canonicalize);
        let mut notes = NotesCollection::read(&DocumentType::Note.content_dir(), fast)?
            .map_documents(canonicalize);

        let about = canonicalize(Document::read(
            &Path::new(CONTENT_DIR).join(ABOUT_FILENAME),
            vec!["about".to_string()],
            vec!["About".to_string()],
            DocumentType::Page,
            fast,
        )?);

        let credits = canonicalize(Document::read(
            &Path::new(CONTENT_DIR).join(CREDITS_FILENAME),
            vec!["credits".to_string()],
            vec!["Credits".to_string()],
            DocumentType::Page,
            fast,
        )?);

        let tags = build_tag_index(
            blog.documents
                .iter()
                .chain(updates.documents.iter())
                .chain(notes.documents.all_documents()),
        );

        // Build source path → route/og-image mappings
        let (source_path_to_route, source_path_to_og_image) = {
            let mut routes = HashMap::new();
            let mut og_images = HashMap::new();
            let insert = |routes: &mut HashMap<PathBuf, String>,
                          og_images: &mut HashMap<PathBuf, String>,
                          doc: &Document| {
                routes.insert(
                    doc.source_path.clone(),
                    document_url_path(doc.document_type, &doc.id),
                );
                og_images.insert(doc.source_path.clone(), doc.og_image_path());
            };
            for doc in &blog.documents {
                insert(&mut routes, &mut og_images, doc);
            }
            for doc in &updates.documents {
                insert(&mut routes, &mut og_images, doc);
            }
            fn insert_notes(
                routes: &mut HashMap<PathBuf, String>,
                og_images: &mut HashMap<PathBuf, String>,
                folder: &DocumentFolderNode<Document>,
            ) {
                if let Some(DocumentLeafNode::Document(doc)) = &folder.index {
                    routes.insert(
                        doc.source_path.clone(),
                        document_url_path(doc.document_type, &doc.id),
                    );
                    og_images.insert(doc.source_path.clone(), doc.og_image_path());
                }
                for node in folder.children.values() {
                    match node {
                        DocumentNode::Folder(f) => insert_notes(routes, og_images, f),
                        DocumentNode::Leaf(DocumentLeafNode::Document(doc)) => {
                            routes.insert(
                                doc.source_path.clone(),
                                document_url_path(doc.document_type, &doc.id),
                            );
                            og_images.insert(doc.source_path.clone(), doc.og_image_path());
                        }
                        DocumentNode::Leaf(DocumentLeafNode::Redirect(_)) => {}
                    }
                }
            }
            insert_notes(&mut routes, &mut og_images, &notes.documents);
            insert(&mut routes, &mut og_images, &about);
            insert(&mut routes, &mut og_images, &credits);
            (routes, og_images)
        };

        // Resolve note redirects
        notes.resolve_redirects(&source_path_to_route, &source_path_to_og_image)?;

        Ok(Content {
            blog,
            updates,
            notes,
            about,
            credits,
            tags,
            tag_config,
            source_path_to_route,
            source_path_to_og_image,
        })
    }

    /// Returns all unique tags sorted alphabetically. Drafts are excluded.
    pub fn all_tags(&self) -> Vec<Tag> {
        let mut tags = BTreeSet::new();
        for document in self
            .blog
            .documents
            .iter()
            .chain(self.updates.documents.iter())
            .chain(self.notes.documents.all_documents())
            .filter(|d| !d.metadata.draft)
        {
            if let Some(taxonomies) = &document.metadata.taxonomies {
                for tag in &taxonomies.tags {
                    tags.insert(tag.clone());
                }
            }
        }
        tags.into_iter().collect()
    }

    /// Returns all note folder paths relative to the notes content directory.
    pub fn note_folders(&self) -> Vec<String> {
        let mut folders = Vec::new();
        collect_note_folders(&self.notes.documents, &mut vec![], &mut folders);
        folders.sort();
        folders
    }

    /// Returns all content items (for listing/selection).
    pub fn all_content_items(&self) -> Vec<ContentItem> {
        let mut items = Vec::new();

        for doc in &self.blog.documents {
            items.push(ContentItem {
                document_type: DocumentType::Blog,
                display_path: vec![doc.metadata.title.clone()],
                source_path: doc.source_path.clone(),
            });
        }

        for doc in &self.updates.documents {
            items.push(ContentItem {
                document_type: DocumentType::Update,
                display_path: vec![doc.metadata.title.clone()],
                source_path: doc.source_path.clone(),
            });
        }

        collect_note_content_items(&self.notes.documents, &mut items);

        items
    }

    /// Resolves a relative `.md` link from a document's source path to the corresponding route URL.
    /// Fragments are preserved. Returns `None` if the resolved path doesn't correspond to any known document.
    pub fn resolve_markdown_link(
        &self,
        from_source_path: &Path,
        relative_link: &str,
    ) -> Option<String> {
        let (path_part, fragment) = match relative_link.split_once('#') {
            Some((p, f)) => (p, Some(f)),
            None => (relative_link, None),
        };

        let base_dir = from_source_path.parent()?;
        let resolved = base_dir.join(path_part);
        let normalized = normalize_path(&resolved);

        let route_url = self.source_path_to_route.get(&normalized)?;

        Some(match fragment {
            Some(f) => format!("{route_url}#{f}"),
            None => route_url.clone(),
        })
    }

    /// Iterates over all associated files across all documents.
    pub fn all_associated_files(&self) -> impl Iterator<Item = &PathBuf> {
        fn collect_note_files(
            folder: &DocumentFolderNode<Document>,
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

    /// Looks up a document by its type and ID.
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
                .find(|page| page.id == *id),
        }
    }
}

// ── Path and filename utilities ─────────────────────────────────────────────

/// Converts a display name to a filename by replacing spaces with underscores.
pub fn display_name_to_filename(name: &str) -> String {
    name.replace(' ', "_")
}

/// Converts a filename to a display name by replacing underscores with spaces
/// and stripping the `.md` extension.
pub fn filename_to_display_name(filename: &str) -> String {
    filename
        .strip_suffix(".md")
        .unwrap_or(filename)
        .replace('_', " ")
}

/// Converts a title to a URL slug (alias for `slugify`).
pub fn title_to_slug(title: &str) -> String {
    slugify(title)
}

/// Converts a display path to a document ID by slugifying each component.
pub fn display_path_to_id(display_path: &[String]) -> DocumentId {
    display_path.iter().map(|s| slugify(s)).collect()
}

/// Returns the path for a blog or update post's index file.
pub fn blog_or_update_path(base: &Path, doc_type: DocumentType, slug: &str) -> PathBuf {
    base.join(doc_type.content_dir())
        .join(slug)
        .join(INDEX_FILENAME)
}

/// Returns the path for a note file.
pub fn note_path(base: &Path, folder: &str, title: &str) -> PathBuf {
    base.join(DocumentType::Note.content_dir())
        .join(folder)
        .join(format!(
            "{}.{MD_EXTENSION}",
            display_name_to_filename(title)
        ))
}

/// Normalizes a path by resolving `..` and `.` components.
pub fn normalize_path(path: &Path) -> PathBuf {
    let mut components = Vec::new();
    for component in path.components() {
        match component {
            std::path::Component::ParentDir => {
                components.pop();
            }
            std::path::Component::CurDir => {}
            c => components.push(c),
        }
    }
    components.iter().collect()
}

// ── Frontmatter utilities ───────────────────────────────────────────────────

/// Generates TOML frontmatter between delimiters.
pub fn generate_frontmatter(metadata: &DocumentMetadata) -> String {
    let mut output = format!("{FRONTMATTER_DELIMITER}\n");
    output.push_str(&format!(
        "title = {}\n",
        toml::Value::from(metadata.title.as_str())
    ));

    if let Some(short) = &metadata.short {
        output.push_str(&format!("short = {}\n", toml::Value::from(short.as_str())));
    }

    if let Some(author) = &metadata.authored_by {
        output.push_str(&format!(
            "authored_by = {}\n",
            toml::Value::from(author.as_str())
        ));
    }

    if let Some(dt) = metadata.datetime {
        output.push_str(&format!("datetime = {}\n", dt.format("%Y-%m-%dT%H:%M:%SZ")));
    }

    if metadata.draft {
        output.push_str("draft = true\n");
    }

    if let Some(status) = &metadata.status {
        match status.year {
            Some(year) => output.push_str(&format!(
                "status = {{ kind = \"{}\", year = {year} }}\n",
                status.kind.label()
            )),
            None => output.push_str(&format!(
                "status = {{ kind = \"{}\" }}\n",
                status.kind.label()
            )),
        }
    }

    if let Some(taxonomies) = &metadata.taxonomies {
        output.push_str("\n[taxonomies]\n");
        let tags: Vec<String> = taxonomies
            .tags
            .iter()
            .map(|t| format!("{}", toml::Value::from(t.as_str())))
            .collect();
        output.push_str(&format!("tags=[{}]\n", tags.join(", ")));
    }

    if let Some(standard_site) = &metadata.standard_site {
        output.push_str("\n[standard_site]\n");
        output.push_str(&format!(
            "uri = {}\n",
            toml::Value::from(standard_site.uri.as_str())
        ));
        output.push_str(&format!(
            "hash = {}\n",
            toml::Value::from(standard_site.hash.as_str())
        ));
    }

    output.push_str(&format!("{FRONTMATTER_DELIMITER}\n"));
    output
}

/// Reads frontmatter from a blog/update file, returning the metadata and the body content.
pub fn read_frontmatter(path: &Path) -> anyhow::Result<(DocumentMetadata, String)> {
    let content = std::fs::read_to_string(path)?;
    let parts: Vec<_> = content.splitn(3, FRONTMATTER_DELIMITER).collect();
    if parts.len() != 3 {
        anyhow::bail!("invalid markdown file: missing frontmatter");
    }
    let metadata: DocumentMetadata = toml::from_str(parts[1])?;
    // Strip the newline that terminates the closing `+++` line; `generate_frontmatter`
    // re-emits it, so keeping it here would duplicate it on round-trip.
    let body = parts[2].strip_prefix('\n').unwrap_or(parts[2]).to_string();
    Ok((metadata, body))
}

/// Writes updated frontmatter + body back to a file.
pub fn write_frontmatter(
    path: &Path,
    metadata: &DocumentMetadata,
    body: &str,
) -> anyhow::Result<()> {
    let frontmatter = generate_frontmatter(metadata);
    let content = format!("{frontmatter}{body}");
    std::fs::write(path, content)?;
    Ok(())
}

// ── File dates ──────────────────────────────────────────────────────────────

pub struct FileDates {
    pub first_commit: chrono::DateTime<chrono::Utc>,
    pub last_commit: chrono::DateTime<chrono::Utc>,
}

pub fn get_file_dates(path: &Path, fast: bool) -> anyhow::Result<FileDates> {
    let get_mtime = || -> anyhow::Result<chrono::DateTime<chrono::Utc>> {
        let metadata = std::fs::metadata(path)?;
        let modified = metadata.modified()?;
        let datetime = chrono::DateTime::<chrono::Utc>::from(modified);
        Ok(datetime.with_timezone(&chrono::Utc))
    };

    if fast {
        let mtime = get_mtime()?;
        return Ok(FileDates {
            first_commit: mtime,
            last_commit: mtime,
        });
    }

    let git_output = Command::new("git")
        .args([
            "log",
            "--format=%cI",
            "--follow",
            "--",
            path.to_str().unwrap(),
        ])
        .output();

    if let Some(output) = git_output.ok().filter(|o| o.status.success()) {
        let stdout = String::from_utf8_lossy(&output.stdout);
        let dates: Vec<chrono::DateTime<chrono::Utc>> = stdout
            .lines()
            .filter_map(|line| {
                chrono::DateTime::parse_from_rfc3339(line.trim())
                    .ok()
                    .map(|dt| dt.with_timezone(&chrono::Utc))
            })
            .collect();

        if !dates.is_empty() {
            return Ok(FileDates {
                last_commit: dates[0],
                first_commit: dates[dates.len() - 1],
            });
        }
    }

    let mtime = get_mtime()?;
    Ok(FileDates {
        first_commit: mtime,
        last_commit: mtime,
    })
}

// ── Private helpers ─────────────────────────────────────────────────────────

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct NoteFrontmatter {
    authored_by: Option<String>,
    status: Option<ProjectStatus>,
    taxonomies: Option<DocumentTaxonomies>,
}

fn parse_note_frontmatter(file: &str) -> anyhow::Result<(NoteFrontmatter, &str)> {
    let mut lines = file.split_inclusive('\n');
    let Some(first_line) = lines
        .next()
        .filter(|line| line.trim_end_matches(['\r', '\n']) == FRONTMATTER_DELIMITER)
    else {
        return Ok((NoteFrontmatter::default(), file));
    };

    let start = first_line.len();
    let mut end = start;
    for line in lines {
        if line.trim_end_matches(['\r', '\n']) == FRONTMATTER_DELIMITER {
            let frontmatter: NoteFrontmatter = toml::from_str(&file[start..end])?;
            if let Some(status) = &frontmatter.status {
                status.validate()?;
            }
            return Ok((frontmatter, &file[end + line.len()..]));
        }
        end += line.len();
    }
    anyhow::bail!("missing closing +++ delimiter");
}

/// A directory's entries in name order. `read_dir` gives them in whatever order the
/// file system keeps them.
fn sorted_entries(directory: &Path) -> anyhow::Result<Vec<PathBuf>> {
    let mut paths = std::fs::read_dir(directory)
        .with_context(|| format!("failed to read {directory:?}"))?
        .map(|entry| Ok(entry?.path()))
        .collect::<anyhow::Result<Vec<_>>>()?;
    paths.sort();
    Ok(paths)
}

/// Newest first, and by id where dates are equal.
fn sort_newest_first(documents: &mut [Document]) {
    documents.sort_by(|a, b| {
        b.metadata
            .datetime
            .cmp(&a.metadata.datetime)
            .then_with(|| a.id.cmp(&b.id))
    });
}

fn build_tag_index<'a>(
    documents: impl Iterator<Item = &'a Document>,
) -> HashMap<Tag, Vec<(DocumentType, DocumentId)>> {
    let mut tags: HashMap<Tag, Vec<(DocumentType, DocumentId)>> = HashMap::new();
    for document in documents {
        if let Some(document_tags) = document.tags() {
            for tag in document_tags.iter().collect::<BTreeSet<_>>() {
                tags.entry(tag.clone())
                    .or_default()
                    .push((document.document_type, document.id.clone()));
            }
        }
    }
    tags
}

fn path_to_display_name(collection_path: &Path, path: &Path) -> Vec<String> {
    let mut output: Vec<String> = path
        .with_extension("")
        .strip_prefix(collection_path)
        .unwrap()
        .iter()
        .map(|s| filename_to_display_name(&s.to_string_lossy()))
        .collect();
    if output.is_empty() {
        output.push(HOME_NAME.to_string());
    }
    output
}

fn notes_display_path_to_id(display_path: &[String]) -> DocumentId {
    if display_path.len() == 1 && display_path[0] == HOME_NAME {
        return vec![];
    }
    display_path_to_id(display_path)
}

fn read_notes_leaf(
    path: &Path,
    id: DocumentId,
    display_path: Vec<String>,
    fast: bool,
) -> anyhow::Result<DocumentLeafNode<Document>> {
    let raw = std::fs::read_to_string(path).with_context(|| format!("failed to read {path:?}"))?;
    if let Some(raw_target) = redirect_target(&raw) {
        return Ok(DocumentLeafNode::Redirect(RedirectNode {
            id,
            target_url: raw_target,
            target_og_image_path: None,
            source_path: path.to_path_buf(),
        }));
    }
    Ok(DocumentLeafNode::Document(Box::new(Document::read(
        path,
        id,
        display_path,
        DocumentType::Note,
        fast,
    )?)))
}

fn read_notes_folder(
    collection_path: &Path,
    path: &Path,
    fast: bool,
) -> anyhow::Result<DocumentFolderNode<Document>> {
    let display_name = path_to_display_name(collection_path, path);
    let folder_name = display_name.last().cloned().unwrap();
    let index = if path.join(INDEX_FILENAME).exists() {
        let index_path = path.join(INDEX_FILENAME);
        Some(read_notes_leaf(
            &index_path,
            notes_display_path_to_id(&display_name),
            display_name,
            fast,
        )?)
    } else {
        None
    };

    let mut children = BTreeMap::new();
    for path in sorted_entries(path)? {
        if path
            .file_name()
            .is_some_and(|f| f == INDEX_FILENAME || f == bluesky::ARCHIVE_DIRECTORY)
        {
            continue;
        }

        let display_path = path_to_display_name(collection_path, &path);
        let document_name = display_path.last().unwrap().clone();
        let document_id = notes_display_path_to_id(&display_path);

        if path.is_dir() {
            children.insert(
                document_name,
                DocumentNode::Folder(read_notes_folder(collection_path, &path, fast)?),
            );
            continue;
        }

        if path.extension().is_some_and(|e| e == MD_EXTENSION) {
            children.insert(
                document_name,
                DocumentNode::Leaf(read_notes_leaf(&path, document_id, display_path, fast)?),
            );
        }
    }

    Ok(DocumentFolderNode {
        index,
        folder_name,
        children,
    })
}

fn build_document_index<D: HasDocumentId>(documents: &[D]) -> HashMap<DocumentId, usize> {
    let mut index = HashMap::new();
    for (i, doc) in documents.iter().enumerate() {
        index.insert(doc.document_id().clone(), i);
    }
    index
}

fn resolve_redirects_in_folder<D>(
    folder: &mut DocumentFolderNode<D>,
    source_path_to_route: &HashMap<PathBuf, String>,
    source_path_to_og_image: &HashMap<PathBuf, String>,
) -> anyhow::Result<()> {
    if let Some(DocumentLeafNode::Redirect(r)) = &mut folder.index {
        let (url, og) = resolve_single_redirect(r, source_path_to_route, source_path_to_og_image)?;
        r.target_url = url;
        r.target_og_image_path = og;
    }
    for node in folder.children.values_mut() {
        match node {
            DocumentNode::Folder(f) => {
                resolve_redirects_in_folder(f, source_path_to_route, source_path_to_og_image)?;
            }
            DocumentNode::Leaf(DocumentLeafNode::Redirect(r)) => {
                let (url, og) =
                    resolve_single_redirect(r, source_path_to_route, source_path_to_og_image)?;
                r.target_url = url;
                r.target_og_image_path = og;
            }
            DocumentNode::Leaf(DocumentLeafNode::Document(_)) => {}
        }
    }
    Ok(())
}

fn resolve_single_redirect(
    r: &RedirectNode,
    source_path_to_route: &HashMap<PathBuf, String>,
    source_path_to_og_image: &HashMap<PathBuf, String>,
) -> anyhow::Result<(String, Option<String>)> {
    let base_dir = r
        .source_path
        .parent()
        .ok_or_else(|| anyhow::anyhow!("redirect has no parent dir: {:?}", r.source_path))?;
    let resolved = normalize_path(&base_dir.join(&r.target_url));
    let url = source_path_to_route
        .get(&resolved)
        .cloned()
        .ok_or_else(|| {
            anyhow::anyhow!(
                "redirect target {:?} in {:?} does not resolve to a known document",
                r.target_url,
                r.source_path
            )
        })?;
    let og_image = source_path_to_og_image.get(&resolved).cloned();
    Ok((url, og_image))
}

fn collect_note_folders(
    folder: &DocumentFolderNode<Document>,
    path_parts: &mut Vec<String>,
    folders: &mut Vec<String>,
) {
    for (name, node) in &folder.children {
        if let DocumentNode::Folder(f) = node {
            path_parts.push(display_name_to_filename(name));
            folders.push(path_parts.join("/"));
            collect_note_folders(f, path_parts, folders);
            path_parts.pop();
        }
    }
}

fn collect_note_content_items(folder: &DocumentFolderNode<Document>, items: &mut Vec<ContentItem>) {
    if let Some(DocumentLeafNode::Document(doc)) = &folder.index {
        items.push(ContentItem {
            document_type: DocumentType::Note,
            display_path: doc.display_path.clone(),
            source_path: doc.source_path.clone(),
        });
    }
    for node in folder.children.values() {
        match node {
            DocumentNode::Folder(f) => collect_note_content_items(f, items),
            DocumentNode::Leaf(DocumentLeafNode::Document(doc)) => {
                items.push(ContentItem {
                    document_type: DocumentType::Note,
                    display_path: doc.display_path.clone(),
                    source_path: doc.source_path.clone(),
                });
            }
            DocumentNode::Leaf(DocumentLeafNode::Redirect(_)) => {}
        }
    }
}

// ── Tests ───────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn locations_follow_from_paths() {
        let of = |path: &str| {
            Location::of(Path::new(path)).map(|location| {
                (
                    location.url_path(),
                    location.display_path.join("/"),
                    location.title(),
                )
            })
        };
        let some = |url: &str, path: &str, title: &str| {
            Some((url.to_string(), path.to_string(), title.to_string()))
        };
        assert_eq!(of("content/about.md"), some("/about/", "About", "About"));
        assert_eq!(
            of("content/blog/a-b/index.md"),
            some("/blog/a-b/", "a-b", "a-b")
        );
        assert_eq!(
            of("content/updates/x/index.md"),
            some("/updates/x/", "x", "x")
        );
        assert_eq!(
            of("content/notes/index.md"),
            some("/notes/", "Home", "Notes")
        );
        assert_eq!(
            of("content/notes/AI/index.md"),
            some("/notes/ai/", "AI", "AI")
        );
        assert_eq!(
            of("content/notes/AI/Large_models.md"),
            some("/notes/ai/large-models/", "AI/Large models", "Large models")
        );
        for path in [
            "content/other.md",
            "content/blog/index.md",
            "content/blog/a/notes.md",
            "content/blog/a/b/index.md",
            "content/notes/image.png",
            "content/notes/_bluesky/1/post.md",
            "static/notes/a.md",
            "content",
        ] {
            assert_eq!(of(path), None, "{path}");
        }
    }

    /// Reading the site's notes from disk gives the same as their paths alone.
    #[test]
    fn locations_match_the_documents_on_disk() {
        let notes = Path::new(env!("CARGO_MANIFEST_DIR")).join("../content/notes");
        let read = NotesCollection::read(&notes, true).unwrap();
        let documents = read.documents.all_documents();
        assert!(!documents.is_empty());
        for document in documents {
            let relative = document.source_path.strip_prefix(&notes).unwrap();
            let from_root = DocumentType::Note.content_dir().join(relative);
            assert_eq!(Location::of(&from_root), Some(document.location()));
        }
    }

    #[test]
    fn documents_with_equal_dates_are_ordered_by_id() {
        let document = |id: &str, day: u32| {
            let mut document = Document::empty();
            document.id = vec![id.into()];
            document.metadata.datetime =
                chrono::DateTime::parse_from_rfc3339(&format!("2025-01-{day:02}T00:00:00Z"))
                    .ok()
                    .map(|date| date.to_utc());
            document
        };
        let mut documents = [
            document("c", 1),
            document("b", 2),
            document("a", 1),
            document("d", 3),
        ];
        sort_newest_first(&mut documents);
        let ids: Vec<_> = documents.iter().map(|d| d.id[0].as_str()).collect();
        assert_eq!(ids, ["d", "b", "a", "c"]);
    }

    #[test]
    fn project_status_reads_a_table_with_and_without_a_year() {
        let yearless = ["+++", r#"status = { kind = "active" }"#, "+++", ""].join("\n");
        let (frontmatter, _) = parse_note_frontmatter(&yearless).unwrap();
        assert_eq!(
            frontmatter.status,
            Some(ProjectStatus {
                kind: ProjectStatusKind::Active,
                year: None
            })
        );

        let dated = [
            "+++",
            r#"status = { kind = "paused", year = 2019 }"#,
            "+++",
            "",
        ]
        .join("\n");
        let (frontmatter, _) = parse_note_frontmatter(&dated).unwrap();
        assert_eq!(
            frontmatter.status,
            Some(ProjectStatus {
                kind: ProjectStatusKind::Paused,
                year: Some(2019)
            })
        );
    }

    #[test]
    fn project_status_rejects_a_bare_kind() {
        let bare = ["+++", r#"status = "active""#, "+++", ""].join("\n");
        assert!(parse_note_frontmatter(&bare).is_err());
    }

    #[test]
    fn project_status_rejects_a_year_on_active_and_renders_its_label() {
        let active_with_year = [
            "+++",
            r#"status = { kind = "active", year = 2019 }"#,
            "+++",
            "",
        ]
        .join("\n");
        assert!(parse_note_frontmatter(&active_with_year).is_err());

        assert_eq!(
            ProjectStatus {
                kind: ProjectStatusKind::Active,
                year: None
            }
            .to_string(),
            "active"
        );
        assert_eq!(
            ProjectStatus {
                kind: ProjectStatusKind::Abandoned,
                year: Some(2016)
            }
            .to_string(),
            "2016 | abandoned"
        );
    }

    #[test]
    fn generated_frontmatter_writes_a_project_status() {
        let mut metadata = Document::empty().metadata;
        metadata.status = Some(ProjectStatus {
            kind: ProjectStatusKind::Done,
            year: Some(2023),
        });
        assert!(
            generate_frontmatter(&metadata).contains(r#"status = { kind = "done", year = 2023 }"#)
        );

        metadata.status = Some(ProjectStatus {
            kind: ProjectStatusKind::Active,
            year: None,
        });
        assert!(generate_frontmatter(&metadata).contains(r#"status = { kind = "active" }"#));
    }

    #[test]
    fn note_frontmatter_is_optional_and_preserves_plain_markdown() {
        for body in [
            "",
            "Plain note.\n",
            "Intro\n\n+++\n\nBody\n",
            "++++\nBody",
            "    +++\n    [taxonomies]\n    tags = [\"blackbird\"]\n    +++\n",
            "    +++\n    unterminated code example\n",
        ] {
            let (frontmatter, parsed_body) = parse_note_frontmatter(body).unwrap();
            assert!(frontmatter.taxonomies.is_none());
            assert!(frontmatter.authored_by.is_none());
            assert_eq!(parsed_body, body);
        }
    }

    #[test]
    fn note_frontmatter_supports_tags_and_windows_newlines() {
        for newline in ["\n", "\r\n"] {
            let file = [
                "+++",
                "[taxonomies]",
                "tags = [\"blackbird\", \"music\"]",
                "+++",
                "",
                "Note.",
            ]
            .join(newline);
            let (frontmatter, body) = parse_note_frontmatter(&file).unwrap();
            assert_eq!(frontmatter.taxonomies.unwrap().tags, ["blackbird", "music"]);
            assert!(frontmatter.authored_by.is_none());
            assert_eq!(body, format!("{newline}Note."));
        }
        let (frontmatter, body) = parse_note_frontmatter("+++\n+++").unwrap();
        assert!(frontmatter.taxonomies.is_none());
        assert!(frontmatter.authored_by.is_none());
        assert!(body.is_empty());
    }

    #[test]
    fn note_frontmatter_supports_author_credits_with_or_without_tags() {
        for newline in ["\n", "\r\n"] {
            for tags in [false, true] {
                let mut lines = vec!["+++", "authored_by = \"Claude Opus 5.5\""];
                if tags {
                    lines.extend(["[taxonomies]", "tags = [\"ai\"]"]);
                }
                lines.extend(["+++", "", "## Abstract", "", "The idea."]);
                let (frontmatter, body) = {
                    let source = lines.join(newline);
                    let (frontmatter, body) = parse_note_frontmatter(&source).unwrap();
                    (frontmatter, body.to_string())
                };
                assert_eq!(frontmatter.authored_by.as_deref(), Some("Claude Opus 5.5"));
                assert_eq!(frontmatter.taxonomies.is_some(), tags);
                assert!(body.starts_with(&format!("{newline}## Abstract")));
                assert_eq!(
                    md::note_excerpt(&md::parse_markdown(&body)).as_deref(),
                    Some("The idea.")
                );
            }
        }
    }

    #[test]
    fn author_credits_round_trip_through_generated_frontmatter() {
        let mut document = Document::empty();
        document.metadata.title = "An example".into();
        document.metadata.authored_by = Some("A \"quoted\" author < &".into());
        let source = generate_frontmatter(&document.metadata);
        let parsed: DocumentMetadata =
            toml::from_str(source.split(FRONTMATTER_DELIMITER).nth(1).unwrap()).unwrap();
        assert_eq!(parsed.authored_by, document.metadata.authored_by);
        let legacy: DocumentMetadata = toml::from_str("title = \"Legacy\"").unwrap();
        assert!(legacy.authored_by.is_none());
    }

    #[test]
    fn note_frontmatter_rejects_invalid_metadata() {
        for file in [
            "+++\n[taxonomies]\ntags = [\"blackbird\"]",
            "+++\n[taxonomies]\ntags = 1\n+++\n",
            "+++\nnot valid toml\n+++\n",
            "+++\ntitle = \"Override\"\n+++\n",
            "+++\ndatetime = 2000-01-01T00:00:00Z\n+++\n",
            "+++\ndraft = true\n+++\n",
            "+++\nauthored_by = 123\n+++\n",
        ] {
            assert!(parse_note_frontmatter(file).is_err(), "{file}");
        }
    }

    #[test]
    fn tagged_note_keeps_derived_metadata_and_more_separator() {
        let directory = std::env::temp_dir().join(format!(
            "paxsite-note-tags-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
        ));
        std::fs::create_dir(&directory).unwrap();
        let path = directory.join("blackbird.md");
        std::fs::write(
            &path,
            "+++\nauthored_by = \"GLM-5.3-Flash\"\n[taxonomies]\ntags = [\"blackbird\"]\n+++\n\nIntroduction.\n\n<!-- more -->\n\nDetails.\n",
        ).unwrap();
        let dates = get_file_dates(&path, true).unwrap();
        let result = Document::read(
            &path,
            vec!["projects".into(), "blackbird".into()],
            vec!["Projects".into(), "blackbird".into()],
            DocumentType::Note,
            true,
        );
        std::fs::remove_dir_all(&directory).unwrap();
        let document = result.unwrap();
        assert_eq!(document.metadata.title, "blackbird");
        assert_eq!(document.metadata.datetime, Some(dates.first_commit));
        assert_eq!(document.metadata.last_modified, Some(dates.last_commit));
        assert!(!document.metadata.draft);
        assert_eq!(document.tags().unwrap(), &["blackbird"]);
        assert_eq!(
            document.metadata.authored_by.as_deref(),
            Some("GLM-5.3-Flash")
        );
        assert_eq!(document.description_raw, "Introduction.");
        assert_eq!(document.rest_of_content_raw.as_deref(), Some("Details."));
    }

    #[test]
    fn bluesky_archive_folders_are_not_discovered_as_notes() {
        let directory = std::env::temp_dir().join(format!(
            "paxsite-note-archives-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
        ));
        std::fs::create_dir_all(directory.join("_bluesky/3test")).unwrap();
        std::fs::write(directory.join("example.md"), "An ordinary note.").unwrap();
        std::fs::write(directory.join("_bluesky/index.md"), "Not a note.").unwrap();
        std::fs::write(
            directory.join("_bluesky/3test/post.md"),
            "Not a note either.",
        )
        .unwrap();
        let notes = NotesCollection::read(&directory, true).unwrap();
        assert_eq!(notes.documents.children.len(), 1);
        assert!(notes.documents.children.contains_key("example"));
        assert_eq!(notes.documents.all_documents().len(), 1);
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn tag_index_distinguishes_document_types_and_includes_note_only_tags() {
        let mut documents = Vec::new();
        for kind in [DocumentType::Blog, DocumentType::Update, DocumentType::Note] {
            let mut document = Document::empty();
            document.document_type = kind;
            document.id = vec!["shared".into()];
            document.metadata.taxonomies = Some(DocumentTaxonomies {
                tags: vec!["shared".into(), "shared".into()],
            });
            documents.push(document);
        }
        documents[2]
            .metadata
            .taxonomies
            .as_mut()
            .unwrap()
            .tags
            .push("note-only".into());
        let tags = build_tag_index(documents.iter());
        assert_eq!(tags["shared"].len(), 3);
        assert_eq!(
            tags["shared"][0],
            (DocumentType::Blog, vec!["shared".into()])
        );
        assert_eq!(
            tags["shared"][1],
            (DocumentType::Update, vec!["shared".into()])
        );
        assert_eq!(
            tags["shared"][2],
            (DocumentType::Note, vec!["shared".into()])
        );
        assert_eq!(
            tags["note-only"],
            [(DocumentType::Note, vec!["shared".into()])]
        );

        let mut content = Content::empty();
        content.notes.documents.index = Some(DocumentLeafNode::Document(Box::new(
            documents.pop().unwrap(),
        )));
        assert_eq!(content.all_tags(), ["note-only", "shared"]);
    }

    #[test]
    fn alias_tags_merge_in_indexes_and_cli_suggestions() {
        let config =
            tags::TagConfig::parse("jc3vr = \"VR mod\"\n[aliases]\njc3vrs = \"jc3vr\"\n").unwrap();
        let mut documents = Vec::new();
        for kind in [DocumentType::Blog, DocumentType::Update, DocumentType::Note] {
            let mut document = Document::empty();
            document.document_type = kind;
            document.id = vec!["shared".into()];
            document.metadata.taxonomies = Some(DocumentTaxonomies {
                tags: vec!["jc3vrs".into(), "jc3vr".into()],
            });
            config.canonicalize_document(&mut document);
            documents.push(document);
        }
        let index = build_tag_index(documents.iter());
        assert_eq!(index.len(), 1);
        assert_eq!(index["jc3vr"].len(), 3);
        let mut content = Content::empty();
        content.blog.documents.push(documents.remove(0));
        content.updates.documents.push(documents.remove(0));
        content.notes.documents.index =
            Some(DocumentLeafNode::Document(Box::new(documents.remove(0))));
        assert_eq!(content.all_tags(), ["jc3vr"]);
    }

    #[test]
    fn note_lookup_finds_folder_indexes_and_leaves_but_not_redirects() {
        let make_note = |id: &[&str]| {
            let mut note = Document::empty();
            note.document_type = DocumentType::Note;
            note.id = id.iter().map(|part| (*part).to_string()).collect();
            DocumentLeafNode::Document(Box::new(note))
        };
        let nested = DocumentFolderNode {
            index: Some(make_note(&["projects"])),
            folder_name: "Projects".into(),
            children: BTreeMap::from([
                (
                    "blackbird".into(),
                    DocumentNode::Leaf(make_note(&["projects", "blackbird"])),
                ),
                (
                    "alias".into(),
                    DocumentNode::Leaf(DocumentLeafNode::Redirect(RedirectNode {
                        id: vec!["projects".into(), "alias".into()],
                        target_url: "/notes/projects/blackbird/".into(),
                        target_og_image_path: None,
                        source_path: PathBuf::new(),
                    })),
                ),
            ]),
        };
        let mut content = Content::empty();
        content.notes.documents.index = Some(make_note(&[]));
        content
            .notes
            .documents
            .children
            .insert("Projects".into(), DocumentNode::Folder(nested));
        for id in [
            vec![],
            vec!["projects".into()],
            vec!["projects".into(), "blackbird".into()],
        ] {
            assert_eq!(
                content.document_by_id(DocumentType::Note, &id).unwrap().id,
                id
            );
        }
        assert!(
            content
                .document_by_id(DocumentType::Note, &vec!["projects".into(), "alias".into()])
                .is_none()
        );
        assert!(
            content
                .document_by_id(DocumentType::Note, &vec!["missing".into()])
                .is_none()
        );
    }

    #[test]
    fn test_normalize_path() {
        assert_eq!(
            normalize_path(Path::new("a/b/../c/d.md")),
            PathBuf::from("a/c/d.md")
        );
        assert_eq!(
            normalize_path(Path::new("a/./b/c.md")),
            PathBuf::from("a/b/c.md")
        );
        assert_eq!(
            normalize_path(Path::new("a/b/c/../../d.md")),
            PathBuf::from("a/d.md")
        );
    }

    #[test]
    fn test_document_url_path() {
        assert_eq!(
            document_url_path(DocumentType::Blog, &vec!["hello-world".to_string()]),
            "/blog/hello-world/"
        );
        assert_eq!(
            document_url_path(DocumentType::Update, &vec!["my-update".to_string()]),
            "/updates/my-update/"
        );
        assert_eq!(
            document_url_path(
                DocumentType::Note,
                &vec!["programming".to_string(), "rust".to_string()]
            ),
            "/notes/programming/rust/"
        );
        assert_eq!(document_url_path(DocumentType::Note, &vec![]), "/notes/");
        // A page has no section, so its id is the whole path.
        assert_eq!(
            document_url_path(DocumentType::Page, &vec!["credits".to_string()]),
            "/credits/"
        );
    }

    #[test]
    fn test_resolve_markdown_link() {
        let mut content = Content::empty();
        content.source_path_to_route.insert(
            PathBuf::from("content/notes/Programming/Reasons_I_do_not_like_Python.md"),
            "/notes/programming/reasons-i-do-not-like-python/".to_string(),
        );
        content.source_path_to_route.insert(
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
