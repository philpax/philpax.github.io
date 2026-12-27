//! The section of tags. It has no documents: others name the tags, and a file describes them.

use std::{
    collections::{BTreeMap, HashSet},
    path::{Path, PathBuf},
};

use paxsite_engine::{Cx, Diagnostic, files, query};
use serde::Deserialize;

use crate::{
    CONFIG, CONTENT_DIR, DocumentFile, Kind, SectionId,
    catalogue::catalogue,
    context::settings,
    documents::{declared, metadata},
    parse_markdown,
    tree::Node,
};

pub type Tag = String;

/// Tag descriptions and aliases from `content/tags.toml`. Both are sorted, so that the first error
/// is always the same one.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct TagConfig {
    #[serde(default)]
    pub aliases: BTreeMap<Tag, Tag>,
    #[serde(flatten)]
    pub descriptions: BTreeMap<Tag, String>,
}

impl TagConfig {
    /// Resolves alias chains to described tags and rejects ambiguous routes.
    pub fn parse(source: &str) -> anyhow::Result<Self> {
        let mut config: Self = toml::from_str(source)?;
        for tag in config.descriptions.keys().chain(config.aliases.keys()) {
            Self::validate_name(tag)?;
        }
        let mut aliases = BTreeMap::new();
        for alias in config.aliases.keys() {
            anyhow::ensure!(
                !config.descriptions.contains_key(alias),
                "tag alias {alias:?} also has a description"
            );
            let mut target = alias;
            let mut visited = HashSet::new();
            while let Some(next) = config.aliases.get(target) {
                anyhow::ensure!(visited.insert(target), "tag alias cycle at {target:?}");
                target = next;
            }
            anyhow::ensure!(
                config.descriptions.contains_key(target),
                "tag alias {alias:?} targets undescribed tag {target:?}"
            );
            aliases.insert(alias.clone(), target.clone());
        }
        config.aliases = aliases;
        Ok(config)
    }

    /// Fails unless a tag can be called `tag`, which is also its address.
    pub fn validate_name(tag: &str) -> anyhow::Result<()> {
        anyhow::ensure!(
            !tag.is_empty()
                && tag
                    .bytes()
                    .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
                && tag != "index",
            "tag {tag:?} must use lowercase ASCII letters, digits or hyphens, and cannot be index"
        );
        Ok(())
    }

    /// Replaces aliases by the tags that they stand for, and removes duplicates.
    pub fn canonicalize(&self, tags: &mut Vec<Tag>) {
        for tag in tags.iter_mut() {
            if let Some(canonical) = self.aliases.get(tag) {
                tag.clone_from(canonical);
            }
        }
        let mut seen = HashSet::new();
        tags.retain(|tag| seen.insert(tag.clone()));
    }
}

/// The section that has a page for each tag.
///
/// # Panics
///
/// If the site has none.
pub fn tags_section() -> SectionId {
    let section = CONFIG.sections().find(|section| section.kind == Kind::Tags);
    section.expect("the site has a section of tags")
}

/// The file of the tags' descriptions and aliases, from the site root.
pub fn tags_path() -> PathBuf {
    let path = Path::new(CONTENT_DIR).join(tags_section().name);
    path.with_extension("toml")
}

/// The tags' descriptions and old names, or `None` if the file can't be read.
#[query]
pub async fn tags_file(cx: &Cx) -> Option<TagConfig> {
    let text = cx.get(files::text(tags_path())).await;
    let config = (text.as_ref().as_ref())
        .map_err(ToString::to_string)
        .and_then(|text| TagConfig::parse(text).map_err(|error| format!("{error:#}")));
    config
        .map_err(|error| cx.report(Diagnostic::error(tags_path(), error)))
        .ok()
}

/// The tags of a document, with old names replaced by current ones. `None` if it doesn't mention
/// tags at all.
#[query]
pub async fn document_tags(cx: &Cx, document: DocumentFile) -> Option<Vec<Tag>> {
    let declared = cx.get(declared(document)).await;
    let mut tags = metadata(&declared)?.tags.clone()?;
    if let Some(config) = &*cx.get(tags_file()).await {
        config.canonicalize(&mut tags);
    }
    Some(tags)
}

/// The documents that have each tag.
#[query]
pub async fn tag_index(cx: &Cx) -> BTreeMap<Tag, Vec<DocumentFile>> {
    let documents = cx.get(catalogue()).await;
    let documents = &documents.in_sections;
    let tags = cx.all(documents.iter().map(document_tags)).await;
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
    let index = cx.get(tag_index()).await;
    index.get(&tag).cloned().unwrap_or_default()
}

/// What a tag stands for.
#[query]
pub async fn tag_description(cx: &Cx, tag: Tag) -> Option<Node> {
    let tags = cx.get(tags_file()).await;
    let description = tags.as_ref().as_ref()?.descriptions.get(&tag)?;
    Some(parse_markdown(description))
}

/// Reports the tags without a description, and the descriptions of no tag.
#[query]
pub async fn checked_tags(cx: &Cx) -> () {
    let (index, tags) = futures_util::join!(cx.get(tag_index()), cx.get(tags_file()));
    // Without the file, every tag would seem to lack a description.
    let Some(tags) = &*tags else {
        return;
    };
    let described = &tags.descriptions;
    let undescribed: Vec<_> = (index.keys())
        .filter(|tag| !described.contains_key(*tag))
        .collect();
    if !undescribed.is_empty() {
        let error = format!("no description for {}", quoted(&undescribed));
        cx.report(Diagnostic::error(tags_path(), error));
    }
    let unused: Vec<_> = (described.keys())
        .filter(|tag| !index.contains_key(*tag))
        .collect();
    // Without drafts, a tag that only drafts have looks unused.
    if settings(cx).drafts && !unused.is_empty() {
        let warning = format!("described but unused: {}", quoted(&unused));
        cx.report(Diagnostic::warning(tags_path(), warning));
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
    use crate::testing::TestContent;

    #[test]
    fn flat_descriptions_remain_supported() {
        let config = TagConfig::parse("ai = \"Models\"\nxr = \"Headsets\"\n").unwrap();
        assert_eq!(config.descriptions["ai"], "Models");
        assert_eq!(config.descriptions["xr"], "Headsets");
        assert!(config.aliases.is_empty());
    }

    #[test]
    fn alias_chains_resolve_directly_to_canonical_tags() {
        let config = TagConfig::parse(
            "jc3vr = \"VR mod\"\n[aliases]\njc3vrs = \"jc3vr\"\nolder = \"jc3vrs\"\n",
        )
        .unwrap();
        assert_eq!(config.aliases["jc3vrs"], "jc3vr");
        assert_eq!(config.aliases["older"], "jc3vr");
        assert!(!config.descriptions.contains_key("jc3vrs"));
    }

    #[test]
    fn invalid_aliases_and_routes_are_rejected() {
        for source in [
            "new = \"Description\"\nold = \"Conflict\"\n[aliases]\nold = \"new\"\n",
            "[aliases]\nold = \"missing\"\n",
            "[aliases]\na = \"b\"\nb = \"a\"\n",
            "[aliases]\na = \"a\"\n",
            "new = \"Description\"\n[aliases]\n\"../old\" = \"new\"\n",
            "new = \"Description\"\n[aliases]\nOLD = \"new\"\n",
            "new = \"Description\"\n[aliases]\nindex = \"new\"\n",
            "\"\" = \"Description\"\n",
            "\"bad/name\" = \"Description\"\n",
        ] {
            assert!(TagConfig::parse(source).is_err(), "{source}");
        }
    }

    #[test]
    fn aliases_merge_and_duplicates_go() {
        let config = TagConfig::parse(
            "jc3vr = \"VR mod\"\nother = \"Other\"\n[aliases]\njc3vrs = \"jc3vr\"\n",
        )
        .unwrap();
        let mut tags = ["jc3vrs", "other", "jc3vr", "jc3vrs"]
            .map(Tag::from)
            .to_vec();
        config.canonicalize(&mut tags);
        assert_eq!(tags, ["jc3vr", "other"]);
        config.canonicalize(&mut tags);
        assert_eq!(tags, ["jc3vr", "other"]);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn tags_without_a_description_and_the_reverse() {
        let tagged = "+++\n[taxonomies]\ntags = [\"a\", \"old\"]\n+++\n";
        let problems = async |tags: &str| {
            let files = [("content/notes/A.md", tagged), ("content/tags.toml", tags)];
            TestContent::of(&files).problems(checked_tags()).await
        };
        assert_eq!(problems("a = \"\"\nold = \"\"\n").await, [""; 0]);
        assert_eq!(
            problems("a = \"\"\nspare = \"\"\nnew = \"\"\n[aliases]\nold = \"new\"").await,
            ["warning: content/tags.toml: described but unused: \"spare\""]
        );
        assert_eq!(
            problems("a = \"\"").await,
            ["error: content/tags.toml: no description for \"old\""]
        );
        // Then nothing is known of any description.
        let errors = problems("[").await;
        assert_eq!(errors.len(), 1, "{errors:?}");
        assert!(errors[0].starts_with("error: content/tags.toml: "));
    }
}
