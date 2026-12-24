//! What is asked of a post, whether it is new or edited.

use anyhow::Context;
use chrono::{DateTime, NaiveDateTime, Utc};
use inquire::{MultiSelect, Text, validator::Validation};
use paxsite_content::{Tag, TagConfig, tags_path};

/// Asks for a date and time. Gives `default` as it is if that is accepted.
pub(crate) fn datetime(default: DateTime<Utc>) -> anyhow::Result<DateTime<Utc>> {
    let shown = default.format("%Y-%m-%dT%H:%M:%SZ").to_string();
    let text = Text::new("Date (YYYY-MM-DDTHH:MM:SSZ):")
        .with_default(&shown)
        .prompt()?;
    match text == shown {
        true => Ok(default),
        false => parse_datetime(&text),
    }
}

/// Asks for tags, of those that `config` describes and new ones. Those that the post has now
/// are in `current`, and keep their order.
pub(crate) fn tags(config: &TagConfig, current: &[Tag]) -> anyhow::Result<Vec<Tag>> {
    let is_described = |tag: &Tag| config.descriptions.contains_key(tag);
    let others = current.iter().filter(|tag| !is_described(tag));
    let options: Vec<Tag> = config.descriptions.keys().chain(others).cloned().collect();
    let selected = match options.is_empty() {
        true => vec![],
        false => {
            let has = |tag: &Tag| current.contains(tag);
            let default: Vec<_> = (0..options.len()).filter(|&i| has(&options[i])).collect();
            MultiSelect::new("Select tags:", options)
                .with_default(&default)
                .prompt()?
        }
    };
    let new = Text::new("Additional new tags (comma-separated):")
        .with_default("")
        .with_validator(|text: &str| {
            Ok(match parse_tags(text) {
                Ok(_) => Validation::Valid,
                Err(error) => Validation::Invalid(error.into()),
            })
        })
        .prompt()?;

    let tags = combine(config, current, selected, parse_tags(&new)?);
    for tag in tags.iter().filter(|tag| !is_described(tag)) {
        let path = tags_path();
        println!("The tag {tag:?} needs a description in {}.", path.display());
    }
    Ok(tags)
}

// --- Private implementation details ---

fn parse_datetime(text: &str) -> anyhow::Result<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(text)
        .map(|datetime| datetime.to_utc())
        .or_else(|_| {
            NaiveDateTime::parse_from_str(text, "%Y-%m-%dT%H:%M:%S").map(|time| time.and_utc())
        })
        .context("Invalid datetime format")
}

fn parse_tags(text: &str) -> anyhow::Result<Vec<Tag>> {
    let tags = text.split(',').map(str::trim).filter(|tag| !tag.is_empty());
    tags.map(|tag| {
        TagConfig::validate_name(tag)?;
        Ok(tag.to_string())
    })
    .collect()
}

/// The tags in the order that they are written in: those that stay, the others that were
/// selected, and then the new ones. An old name gives the tag that it stands for.
fn combine(config: &TagConfig, current: &[Tag], selected: Vec<Tag>, new: Vec<Tag>) -> Vec<Tag> {
    let mut tags = current.to_vec();
    tags.retain(|tag| selected.contains(tag));
    tags.extend(selected);
    tags.extend(new);
    config.canonicalize(&mut tags);
    tags
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn datetimes_can_leave_out_the_zone() {
        let expected = DateTime::from_timestamp(1_738_454_400, 0).unwrap();
        for text in [
            "2025-02-02T00:00:00Z",
            "2025-02-02T01:00:00+01:00",
            "2025-02-02T00:00:00",
        ] {
            assert_eq!(parse_datetime(text).unwrap(), expected, "{text}");
        }
        assert!(parse_datetime("2025-02-02").is_err());
    }

    /// The site can't be built with any of these.
    #[test]
    fn new_tags_follow_the_rules_of_the_others() {
        assert_eq!(
            parse_tags(" ai, c-plus-plus ,,").unwrap(),
            ["ai", "c-plus-plus"]
        );
        assert_eq!(parse_tags("").unwrap(), [""; 0]);
        for text in ["AI", "ai, two words", "c++", "index"] {
            assert!(parse_tags(text).is_err(), "{text}");
        }
    }

    #[test]
    fn tags_keep_their_order_and_go_by_their_own_names() {
        let config = TagConfig::parse(
            "ai = \"\"\nmeta = \"\"\nmusic = \"\"\n[aliases]\nsongs = \"music\"\n",
        );
        let config = config.unwrap();
        let tags = |tags: &[&str]| -> Vec<Tag> { tags.iter().map(ToString::to_string).collect() };
        let combine =
            |current, selected, new| combine(&config, &tags(current), tags(selected), tags(new));
        // The selection is always in the order of the options.
        let same = combine(&["meta", "ai"], &["ai", "meta"], &[]);
        assert_eq!(same, ["meta", "ai"]);
        let changed = combine(&["meta", "ai"], &["ai", "music"], &["new", "songs", "ai"]);
        assert_eq!(changed, ["ai", "music", "new"]);
    }
}
