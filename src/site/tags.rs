//! The tags: what is said of them, and which documents have each.

use std::collections::BTreeMap;

use paxsite_content::{Tag, TagConfig, md::Node, parse_markdown, tags_path};
use paxsite_engine::{Cx, Level, Query};

use super::{
    catalogue::Catalogue,
    documents::{Declared, DocumentFile, metadata},
    files::Text,
};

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

/// The tags of a document by their own names, whichever it gives them. `None` if it doesn't
/// mention tags at all.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct DocumentTags(pub DocumentFile);

impl Query for DocumentTags {
    type Output = Option<Vec<Tag>>;
    const LEVEL: Level = Level::above(&[Declared::LEVEL, TagsFile::LEVEL]);

    async fn run(self, cx: Cx<Self>) -> Self::Output {
        let declared = cx.get(Declared(self.0)).await;
        let mut tags = metadata(&declared)?.taxonomies.as_ref()?.tags.clone();
        cx.get(TagsFile).await.config.canonicalize(&mut tags);
        Some(tags)
    }
}

/// Every tag that a document has, with those documents.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct TagIndex;

impl Query for TagIndex {
    type Output = BTreeMap<Tag, Vec<DocumentFile>>;
    const LEVEL: Level = Level::above(&[Catalogue::LEVEL, DocumentTags::LEVEL]);

    async fn run(self, cx: Cx<Self>) -> Self::Output {
        let documents = cx.get(Catalogue).await;
        let documents = &documents.in_sections;
        let tags = cx.all(documents.iter().cloned().map(DocumentTags)).await;
        let mut index = BTreeMap::<Tag, Vec<DocumentFile>>::new();
        for (document, tags) in documents.iter().zip(tags) {
            for tag in tags.iter().flatten() {
                let members = index.entry(tag.clone()).or_default();
                members.push(document.clone());
            }
        }
        // Not by date, which would change it more often. The tag's page sorts them itself.
        for members in index.values_mut() {
            members.sort();
        }
        index
    }
}

/// The documents with a tag.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct TagMembers(pub Tag);

impl Query for TagMembers {
    type Output = Vec<DocumentFile>;
    const LEVEL: Level = Level::above(&[TagIndex::LEVEL]);

    async fn run(self, cx: Cx<Self>) -> Self::Output {
        let index = cx.get(TagIndex).await;
        index.get(&self.0).cloned().unwrap_or_default()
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::site::testing::{TestSite, document};

    #[tokio::test(flavor = "multi_thread")]
    async fn tags_are_indexed_by_their_own_names() {
        let site = TestSite::fixture();
        let index = site.get(TagIndex).await;
        let tags: Vec<_> = index.keys().map(String::as_str).collect();
        assert_eq!(tags, ["building", "music", "news"]);
        // It has this tag by two names.
        let post = document("content/blog/first-post/index.md");
        let members = site.get(TagMembers("building".into())).await;
        assert_eq!(members.iter().filter(|member| **member == post).count(), 1);
    }
}
