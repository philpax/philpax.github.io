//! The tags: their descriptions, their documents and their pages.

use std::collections::BTreeMap;

use paxsite_content::{Tag, TagConfig, md::Node, parse_markdown, tags_path};
use paxsite_engine::{Cx, query};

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
#[query]
pub async fn tag_pages(cx: &Cx) -> Part {
    let (index, tags) = futures_util::join!(cx.get(TagIndex), cx.get(TagsFile));
    let file = tags_path();
    let mut pages = Part::default();
    for tag in index.keys() {
        pages.add_page(Page::Tag(tag.clone()), Some(&file));
    }
    for (alias, tag) in &tags.config.aliases {
        if index.contains_key(tag) {
            let path = Route::Tag(alias.clone()).output();
            let page = Output::page(Page::Moved(Route::Tag(tag.clone())));
            pages.add(path, Rank::Own, page, Some(&file));
        }
    }

    if let Some(error) = &tags.error {
        // Without the file, every tag would seem to lack a description.
        pages.problem(Diagnostic::error(file, error));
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

#[derive(Debug, Clone, PartialEq, Default)]
pub struct KnownTags {
    pub config: TagConfig,
    pub error: Option<String>,
}

/// The tags' descriptions and old names. There are none if the file can't be read.
#[query]
pub async fn tags_file(cx: &Cx) -> KnownTags {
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

/// The tags of a document, with old names replaced by current ones. `None` if it doesn't mention
/// tags at all.
#[query]
pub async fn document_tags(cx: &Cx, document: DocumentFile) -> Option<Vec<Tag>> {
    let declared = cx.get(Declared(document)).await;
    let mut tags = metadata(&declared)?.taxonomies.as_ref()?.tags.clone();
    cx.get(TagsFile).await.config.canonicalize(&mut tags);
    Some(tags)
}

/// The documents that have each tag.
#[query]
pub async fn tag_index(cx: &Cx) -> BTreeMap<Tag, Vec<DocumentFile>> {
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
    // By path and not by date, so that fewer edits change the index. The tag's page sorts them
    // by date.
    for members in index.values_mut() {
        members.sort();
    }
    index
}

/// The documents that have a tag.
#[query]
pub async fn tag_members(cx: &Cx, tag: Tag) -> Vec<DocumentFile> {
    let index = cx.get(TagIndex).await;
    index.get(&tag).cloned().unwrap_or_default()
}

/// What a tag stands for.
#[query]
pub async fn tag_description(cx: &Cx, tag: Tag) -> Option<Node> {
    let tags = cx.get(TagsFile).await;
    let description = tags.config.descriptions.get(&tag)?;
    Some(parse_markdown(description))
}

// --- Private implementation details ---

fn quoted(tags: &[&Tag]) -> String {
    let quoted: Vec<_> = tags.iter().map(|tag| format!("\"{tag}\"")).collect();
    quoted.join(", ")
}

#[cfg(test)]
mod tests {
    use crate::site::testing::errors_after;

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
}
