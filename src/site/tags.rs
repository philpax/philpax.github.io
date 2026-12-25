//! The tags: what is said of them, which documents have each, and their pages.

use std::collections::BTreeMap;

use paxsite_content::{Tag, TagConfig, md::Node, parse_markdown, tags_path};
use paxsite_engine::{Cx, Level, Query};

use super::{
    catalogue::Catalogue,
    documents::{Declared, DocumentFile, metadata},
    files::Text,
    inputs::Settings,
    outputs::{Output, Page, Part, Rank},
};
use crate::{
    diagnostics::{Diagnostic, Severity},
    route::Route,
};

/// The page of each tag, and where its old names lead.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct TagPages;

impl Query for TagPages {
    type Output = Part;
    const LEVEL: Level = Level::above(&[TagIndex::LEVEL, TagsFile::LEVEL]);

    async fn run(self, cx: Cx<Self>) -> Self::Output {
        let (index, tags) = futures_util::join!(cx.get(TagIndex), cx.get(TagsFile));
        let file = tags_path();
        let mut pages = Part::default();
        for tag in index.keys() {
            let path = Route::Tag(tag.clone()).output();
            let page = Output::page(Page::Tag(tag.clone()));
            pages.add(path, Rank::Own, page, Some(&file));
        }
        for (alias, tag) in &tags.config.aliases {
            if index.contains_key(tag) {
                let path = Route::Tag(alias.clone()).output();
                let page = Output::page(Page::Moved(Route::Tag(tag.clone())));
                pages.add(path, Rank::Own, page, Some(&file));
            }
        }

        if let Some(error) = &tags.error {
            // The old names are in there too, and nothing is known of any description.
            pages.gap(Diagnostic::error(file, error));
            return pages;
        }
        let described = &tags.config.descriptions;
        let undescribed: Vec<_> = (index.keys())
            .filter(|tag| !described.contains_key(*tag))
            .collect();
        if !undescribed.is_empty() {
            let error = format!("no description for {}", quoted(&undescribed));
            pages.problem(Diagnostic::error(&file, error));
        }
        let unused: Vec<_> = (described.keys())
            .filter(|tag| !index.contains_key(*tag))
            .collect();
        // Without drafts, a tag that only drafts have looks unused.
        let drafts = cx.input(Settings).is_some_and(|settings| settings.drafts);
        if drafts && !unused.is_empty() {
            pages.problem(Diagnostic {
                severity: Severity::Warning,
                source: Some(file),
                message: format!("described but unused: {}", quoted(&unused)),
            });
        }
        pages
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

// --- Private implementation details ---

fn quoted(tags: &[&Tag]) -> String {
    let quoted: Vec<_> = tags.iter().map(|tag| format!("\"{tag}\"")).collect();
    quoted.join(", ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::site::testing::{TestSite, document, errors_after};

    #[tokio::test(flavor = "multi_thread")]
    async fn tags_without_a_description_and_the_reverse() {
        let tagged = "+++\n[taxonomies]\ntags = [\"unheard-of\"]\n+++\n<!-- more -->";
        let errors = errors_after(|site| site.save("content/notes/A.md", tagged)).await;
        assert_eq!(
            errors,
            ["error: content/tags.toml: no description for \"unheard-of\""]
        );
        let errors = errors_after(|site| {
            let tags = site.io().text("content/tags.toml");
            site.save("content/tags.toml", format!("spare = \"Spare\"\n{tags}"));
        })
        .await;
        assert_eq!(
            errors,
            ["warning: content/tags.toml: described but unused: \"spare\""]
        );
        // Then nothing is known of any description.
        let errors = errors_after(|site| site.save("content/tags.toml", "[")).await;
        assert_eq!(errors.len(), 1, "{errors:?}");
        assert!(errors[0].starts_with("error: content/tags.toml: "));
    }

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
