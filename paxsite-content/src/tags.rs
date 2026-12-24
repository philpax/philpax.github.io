//! The tags that documents can have.

use std::collections::{BTreeMap, HashSet};

use serde::Deserialize;

pub type Tag = String;

/// Tag descriptions and old names from `content/tags.toml`. Both are in order, so that the first
/// error is always the same one.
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

    /// Whether a tag can be called `tag`, which is also its address.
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

    /// Puts the tags that old names stand for in their place, and leaves out duplicates.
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

#[cfg(test)]
mod tests {
    use super::*;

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
        // Nothing is left to do.
        config.canonicalize(&mut tags);
        assert_eq!(tags, ["jc3vr", "other"]);
    }
}
