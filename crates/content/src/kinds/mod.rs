//! The kinds of section. Each has a file here, which says where its documents are, in which order
//! they come, and which fields only their frontmatter can have. To add one, add its file and a
//! variant of [`Kind`]. The compiler then asks for the rest.

pub mod notes;
mod page;
pub mod posts;
pub mod tags;

use std::path::Path;

use paxsite_engine::{Cx, query};

use crate::{DocumentFile, DocumentMetadata, Location, SectionId};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// One folder for each post, by date.
    Posts,
    /// A tree of notes, which are named by their files.
    Notes,
    /// The tags that other documents have.
    Tags,
    /// One document, which is all of the section.
    Page,
}

/// The documents of a section, in its order. Without drafts, unless the site has them.
#[query]
pub async fn documents_of(cx: &Cx, section: SectionId) -> Vec<DocumentFile> {
    match section.kind {
        Kind::Posts => cx.get(posts::posts(section)).await.to_vec(),
        Kind::Notes => {
            let tree = cx.get(notes::note_tree(section)).await;
            tree.notes().into_iter().cloned().collect()
        }
        Kind::Tags => vec![],
        Kind::Page => page::document(cx, section).await.into_iter().collect(),
    }
}

/// The newest documents of a section.
#[query]
pub async fn newest(cx: &Cx, section: SectionId, count: usize) -> Vec<DocumentFile> {
    match section.kind {
        Kind::Posts => {
            let posts = cx.get(posts::posts(section)).await;
            posts.iter().take(count).cloned().collect()
        }
        Kind::Notes => notes::newest(cx, section, count).await,
        Kind::Tags | Kind::Page => vec![],
    }
}

impl Kind {
    /// The place of the document at `path` in a section of this kind, if one can be there.
    pub(crate) fn locate(self, section: SectionId, path: &Path) -> Option<Location> {
        match self {
            Self::Posts => posts::locate(section, path),
            Self::Notes => notes::locate(section, path),
            Self::Tags => None,
            Self::Page => page::locate(section, path),
        }
    }

    /// Whether a document without a title in its frontmatter gets one from its path.
    pub(crate) fn names_by_path(self) -> bool {
        match self {
            Self::Notes => true,
            Self::Posts | Self::Tags | Self::Page => false,
        }
    }

    /// Takes the fields that only this kind has out of `fields`, which are those of the frontmatter
    /// that not every document can have.
    pub(crate) fn read_fields(
        self,
        fields: &mut toml::Table,
        metadata: &mut DocumentMetadata,
    ) -> anyhow::Result<()> {
        match self {
            Self::Notes => notes::read_fields(fields, metadata),
            Self::Posts | Self::Tags | Self::Page => Ok(()),
        }
    }
}
