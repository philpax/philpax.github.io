//! What the sources of the site say: its sections, its documents and their text, its tags, and the
//! links between them.

mod catalogue;
mod component;
mod config;
mod context;
mod directories;
mod document;
mod documents;
mod frontmatter;
mod kinds;
mod links;
mod location;
mod markdown;
mod music;
mod redirects;
mod repository;
mod sections;
mod summaries;
#[cfg(any(test, feature = "testing"))]
pub mod testing;
pub mod tree;

pub use catalogue::{Documents, catalogue};
pub use component::{Attribute, Component};
pub use config::{CONFIG, Config};
pub use context::{Settings, settings};
pub use directories::{files_below, listing, required_entries};
pub use document::{DocumentMetadata, MORE_SEPARATOR, ParsedDocument, Source, StandardSite};
pub use documents::{
    Body, Declaration, DocumentBody, DocumentFile, Raw, components, declared, description,
    document_body, raw,
};
pub use frontmatter::FrontMatter;
pub use kinds::{Kind, documents_of, newest, notes, posts, tags};
pub use links::{
    CheckedLinks, Reference, Url, checked_links, link_target, linked_file, redirect_target,
};
pub use location::{
    ARCHIVE_DIRECTORY, CONTENT_DIR, DocumentId, HERO_IMAGE, HERO_TEXT, INDEX_FILENAME, Location,
    MD_EXTENSION, introduction_path, is_document_asset, is_temporary,
};
pub use markdown::{markdown_to_plaintext, parse_markdown};
pub use music::uses_music_library;
pub use paxhtml::util::slugify;
pub use redirects::{redirects, redirects_path};
pub use repository::{
    FileDates, Git, HEAD, HeadCommit, Repository, dates, generation_date, head_log,
};
pub use sections::{FrontPage, ListStyle, Section, SectionId};
pub use summaries::{Summary, document_summary};
