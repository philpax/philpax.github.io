//! What pages show of other documents and of tags.

use std::path::PathBuf;

use paxsite_content::{
    DocumentMetadata, DocumentType, Location, Source, Tag, TagConfig, md::Node, parse_markdown,
    tags_path,
};
use paxsite_engine::{Cx, Level, Query};

use super::{
    documents::{DocumentBody, Raw, UsesMusicLibrary},
    files::{Dates, Text},
    music::MusicDate,
};
use crate::views::data::Summary;

/// What other pages show of a document. Small edits rarely change it.
///
/// A document that can't be read still has a page, which fails, and still belongs in lists.
/// There it goes by the name of its file or folder, and by when that was committed.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct DocumentSummary(pub PathBuf);

impl Query for DocumentSummary {
    type Output = Summary;
    const LEVEL: Level = Level::above(&[
        Dates::LEVEL,
        Raw::LEVEL,
        UsesMusicLibrary::LEVEL,
        MusicDate::LEVEL,
        TagsFile::LEVEL,
        DocumentBody::LEVEL,
    ]);

    async fn run(self, cx: Cx<Self>) -> Self::Output {
        let Self(path) = self;
        let location = Location::of(&path).expect("only documents have summaries");
        let dates = cx.get(Dates(path.clone())).await;
        let raw = cx.get(Raw(path.clone())).await;
        let mut metadata = match &*raw {
            Ok(Source::Document(document)) => document.metadata.clone(),
            _ => DocumentMetadata::titled(location.title()),
        };
        let is_note = location.document_type == DocumentType::Note;
        // No other page shows when anything else was changed. For a file that isn't committed
        // yet, that is new with every edit.
        metadata.last_modified = is_note.then_some(dates.last_commit);
        if raw.is_err() || is_note {
            metadata.datetime = Some(dates.first_commit);
        }
        // The library is most of the note that shows it.
        if is_note && *cx.get(UsesMusicLibrary(path.clone())).await {
            let library = *cx.get(MusicDate).await;
            metadata.last_modified = metadata.last_modified.max(library);
        }
        if let Some(taxonomies) = &mut metadata.taxonomies {
            let tags = cx.get(TagsFile).await;
            tags.config.canonicalize(&mut taxonomies.tags);
        }
        let body = cx.get(DocumentBody(path.clone())).await;
        Summary::new(path, location, &metadata, &body.description)
    }
}

/// The tags' descriptions and old names. Without either if the file can't be read.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct TagsFile;

#[derive(Debug, Clone, PartialEq, Default)]
pub struct KnownTags {
    pub config: TagConfig,
    pub error: Option<String>,
}

impl Query for TagsFile {
    type Output = KnownTags;
    const LEVEL: Level = Level::above(&[Text::LEVEL]);

    async fn run(self, cx: Cx<Self>) -> Self::Output {
        let text = cx.get(Text(tags_path())).await;
        let config = (text.as_ref().as_ref())
            .map_err(Clone::clone)
            .and_then(|text| TagConfig::parse(text).map_err(|e| format!("{e:#}")));
        match config {
            Ok(config) => KnownTags {
                config,
                error: None,
            },
            Err(error) => KnownTags {
                config: TagConfig::default(),
                error: Some(error),
            },
        }
    }
}

/// The tag that a name stands for: itself, or the tag it is an old name of.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct CanonicalTag(pub Tag);

impl Query for CanonicalTag {
    type Output = Tag;
    const LEVEL: Level = Level::above(&[TagsFile::LEVEL]);

    async fn run(self, cx: Cx<Self>) -> Self::Output {
        let tags = cx.get(TagsFile).await;
        tags.config.aliases.get(&self.0).cloned().unwrap_or(self.0)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct TagDescription(pub Tag);

impl Query for TagDescription {
    type Output = Option<Node>;
    const LEVEL: Level = Level::above(&[TagsFile::LEVEL]);

    async fn run(self, cx: Cx<Self>) -> Self::Output {
        let tags = cx.get(TagsFile).await;
        let description = tags.config.descriptions.get(&self.0)?;
        Some(parse_markdown(description))
    }
}
