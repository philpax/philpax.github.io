//! What the sources of the site say, for the builder of the site and for the tool that edits them.

pub mod bluesky;
mod config;
mod document;
mod frontmatter;
mod location;
pub mod md;
pub mod standard_site;
mod tags;
#[cfg(test)]
mod test_dir;

pub use config::{CONFIG, Config};
pub use document::{
    DocumentMetadata, DocumentTaxonomies, MORE_SEPARATOR, ParsedDocument, ProjectStatus,
    ProjectStatusKind, Source, StandardSite,
};
pub use frontmatter::FrontMatter;
pub use location::{
    CONTENT_DIR, DocumentId, DocumentType, HERO_IMAGE, HERO_TEXT, INDEX_FILENAME, Location,
    MD_EXTENSION, Stream, about_path, credits_path, display_name_to_filename, is_document_asset,
    normalize_path, note_folder, note_path, notes_dir, tags_path,
};
pub use md::{inner_text, markdown_to_plaintext, parse_markdown};
pub use paxhtml::util::slugify;
pub use tags::{Tag, TagConfig};
