//! What the site is called, whose it is, and which sections it has.

use std::sync::LazyLock;

use crate::sections::{Section, SectionId, sections};

/// The site's identity, and that of its AT Protocol account, for publishing to standard.site. The
/// DID is written here so that the publication's AT-URI can be derived without any other file.
pub struct Config {
    pub author: &'static str,
    pub name: &'static str,
    pub description: String,
    /// Such as `en-AU`.
    pub language: &'static str,
    pub base_url: &'static str,
    /// DID of the account that owns the standard.site records.
    pub atproto_did: &'static str,
    /// In the order in which the site shows them. See [`Config::sections`].
    pub(crate) table: Vec<Section>,
}

pub static CONFIG: LazyLock<Config> = LazyLock::new(|| {
    let author = "Philpax";
    let tagline = "your friendly neighbourhood polyglot programmer/engineer, cursed with more projects than time.";
    let description = format!("The blog of {author}, {tagline}");
    Config {
        author,
        name: "Philpax",
        table: sections(author, tagline, &description),
        description,
        language: "en-AU",
        base_url: "https://philpax.me",
        atproto_did: "did:plc:wamidydbgu3u6fk3yckaglnz",
    }
});

impl Config {
    pub fn sections(&self) -> impl Iterator<Item = SectionId> + Clone {
        SectionId::all(self.table.len())
    }
}
