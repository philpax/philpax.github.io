//! What pages show of other documents and of tags.

use std::path::PathBuf;

use paxsite_content::{
    DocumentMetadata, DocumentType, Location, Tag, md::Node, parse_markdown, tags::TagConfig,
    tags_path,
};
use paxsite_engine::{Cx, Query};

use super::{
    documents::{DocumentBody, Raw, Source, UsesMusicLibrary},
    files::{Dates, Text},
    level,
    music::music_path,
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
    const LEVEL: u32 = level::SUMMARY;

    async fn run(self, cx: Cx<Self>) -> Self::Output {
        let Self(path) = self;
        let location = Location::of(&path).expect("only documents have summaries");
        let dates = cx.get(Dates(path.clone())).await;
        let raw = cx.get(Raw(path.clone())).await;
        let mut metadata = match &*raw {
            Ok(Source::Document(document)) => document.metadata.clone(),
            _ => DocumentMetadata::titled(location.title()),
        };
        metadata.last_modified = Some(dates.last_commit);
        if raw.is_err() || location.document_type == DocumentType::Note {
            metadata.datetime = Some(dates.first_commit);
        }
        // The library is most of the note that shows it.
        if location.document_type == DocumentType::Note
            && *cx.get(UsesMusicLibrary(path.clone())).await
        {
            let library = cx.get(Dates(music_path())).await;
            metadata.last_modified = metadata.last_modified.max(Some(library.last_commit));
        }
        if metadata.taxonomies.is_some() {
            let tags = cx.get(Tags).await;
            tags.config.canonicalize_metadata(&mut metadata);
        }
        let body = cx.get(DocumentBody(path.clone())).await;
        Summary::new(path, location, &metadata, &body.description)
    }
}

/// The tags' descriptions and old names. Without either if the file can't be read.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Tags;

#[derive(Debug, Clone, PartialEq, Default)]
pub struct TagsFile {
    pub config: TagConfig,
    pub error: Option<String>,
}

impl Query for Tags {
    type Output = TagsFile;
    const LEVEL: u32 = level::RAW;

    async fn run(self, cx: Cx<Self>) -> Self::Output {
        let text = cx.get(Text(tags_path())).await;
        let config = (text.as_ref().as_ref())
            .map_err(Clone::clone)
            .and_then(|text| TagConfig::parse(text).map_err(|e| format!("{e:#}")));
        match config {
            Ok(config) => TagsFile {
                config,
                error: None,
            },
            Err(error) => TagsFile {
                config: TagConfig::default(),
                error: Some(error),
            },
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct TagDescription(pub Tag);

impl Query for TagDescription {
    type Output = Option<Node>;
    const LEVEL: u32 = level::RAW + 1;

    async fn run(self, cx: Cx<Self>) -> Self::Output {
        let tags = cx.get(Tags).await;
        let description = tags.config.descriptions.get(&self.0)?;
        Some(parse_markdown(description))
    }
}
