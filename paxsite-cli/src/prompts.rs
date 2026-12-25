//! What is asked of the user in more than one place.

use std::fmt::Display;

use anyhow::Context;
use chrono::{DateTime, NaiveDateTime, NaiveTime, Utc};
use inquire::{MultiSelect, Select, Text, validator::Validation};
use paxsite_content::{DocumentMetadata, FrontMatter, Tag, TagConfig, tags_path};

/// Asks for one of `options`, each a label and its value. Labels don't have to be unique.
pub(crate) fn select<T>(message: &str, options: Vec<(impl Display, T)>) -> anyhow::Result<T> {
    let (labels, mut values): (Vec<_>, Vec<_>) = options.into_iter().unzip();
    let selected = Select::new(message, labels).raw_prompt()?;
    Ok(values.swap_remove(selected.index))
}

pub(crate) struct PostAnswers {
    pub title: String,
    /// Empty if the post has none.
    pub short: String,
    /// `None` if the post has none, and then it isn't asked for.
    pub datetime: Option<DateTime<Utc>>,
    pub tags: Vec<Tag>,
}

impl PostAnswers {
    /// Asks about a post. If it isn't new, `current` is its metadata, which gives the defaults.
    pub fn ask(config: &TagConfig, current: Option<&DocumentMetadata>) -> anyhow::Result<Self> {
        let title = Text::new("Title:");
        let short = Text::new("Short description:");
        let (title, short, datetime) = match current {
            Some(current) => (
                title.with_default(&current.title),
                short.with_default(current.short.as_deref().unwrap_or("")),
                current.datetime,
            ),
            None => {
                let today = Utc::now().date_naive().and_time(NaiveTime::MIN);
                (title, short, Some(today.and_utc()))
            }
        };
        Ok(Self {
            title: title.prompt()?,
            short: short.prompt()?,
            datetime: datetime.map(ask_datetime).transpose()?,
            tags: ask_tags(config, current_tags(current))?,
        })
    }

    /// Writes the answers into the frontmatter of a post. If it isn't new, `current` is its
    /// metadata, and an answer that is the same as there leaves the file as it is written.
    pub fn write(
        &self,
        post: &mut FrontMatter,
        current: Option<&DocumentMetadata>,
    ) -> anyhow::Result<()> {
        post.set_title(&self.title);
        post.set_short(Some(self.short.as_str()).filter(|short| !short.is_empty()));
        let datetime = current.and_then(|current| current.datetime);
        if let Some(datetime) = self.datetime.filter(|_| self.datetime != datetime) {
            post.set_datetime(datetime);
        }
        // The file can have aliases, which stay unless the tags change.
        if current.is_none() || self.tags != current_tags(current) {
            post.set_tags(&self.tags)?;
        }
        Ok(())
    }
}

// --- Private implementation details ---

fn current_tags(current: Option<&DocumentMetadata>) -> &[Tag] {
    let taxonomies = current.and_then(|current| current.taxonomies.as_ref());
    taxonomies.map_or(&[], |taxonomies| &taxonomies.tags)
}

/// Asks for a date and time. The prompt shows `default` without fractions of a second, but if it is
/// accepted, this gives it with them.
fn ask_datetime(default: DateTime<Utc>) -> anyhow::Result<DateTime<Utc>> {
    let shown = default.format("%Y-%m-%dT%H:%M:%SZ").to_string();
    let text = Text::new("Date (YYYY-MM-DDTHH:MM:SSZ):")
        .with_default(&shown)
        .prompt()?;
    match text == shown {
        true => Ok(default),
        false => parse_datetime(&text),
    }
}

/// Asks for tags: those that `config` describes, and new ones. The post's `current` tags keep their
/// order.
fn ask_tags(config: &TagConfig, current: &[Tag]) -> anyhow::Result<Vec<Tag>> {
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

/// The tags in the order to write them: those that stay, the others that were selected, and then
/// the new ones. Aliases are replaced.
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
    use std::path::Path;

    use paxsite_content::{Location, Source};

    use super::*;

    /// Written in ways that the tool itself wouldn't use.
    const POST: &str = "+++\ntitle = 'A post' # Not final\nmood = \"good\"\n\
                        datetime = 2025-02-02T00:00:00.25Z\n\
                        [taxonomies]\ntags=[\"songs\", \"ai\"]\n+++\n\nText.\n";

    /// The file of [`POST`] after `change` is made to its answers.
    fn answered(change: impl FnOnce(&mut PostAnswers)) -> String {
        let location = Location::of(Path::new("content/blog/a-post/index.md")).unwrap();
        let Source::Document(post) = Source::parse(POST, &location).unwrap() else {
            panic!("it redirects");
        };
        let mut metadata = post.metadata;
        // The CLI replaces aliases when it reads a document.
        metadata.taxonomies.as_mut().unwrap().tags = vec!["music".into(), "ai".into()];
        let mut answers = PostAnswers {
            title: metadata.title.clone(),
            short: String::new(),
            datetime: metadata.datetime,
            tags: current_tags(Some(&metadata)).to_vec(),
        };
        change(&mut answers);
        let mut file = FrontMatter::parse(POST).unwrap();
        answers.write(&mut file, Some(&metadata)).unwrap();
        file.to_string()
    }

    #[test]
    fn answers_that_stay_the_same_change_nothing() {
        assert_eq!(answered(|_| {}), POST);
    }

    #[test]
    fn an_answer_changes_only_what_it_is_about() {
        let expected = |from: &str, to: &str| {
            assert!(POST.contains(from), "{from}");
            POST.replace(from, to)
        };
        assert_eq!(
            answered(|answers| answers.title = "Another".into()),
            expected("'A post'", "\"Another\"")
        );
        assert_eq!(
            answered(|answers| answers.datetime = DateTime::from_timestamp(0, 0)),
            expected("2025-02-02T00:00:00.25Z", "1970-01-01T00:00:00Z")
        );
        assert_eq!(
            answered(|answers| answers.tags = vec!["ai".into(), "new".into()]),
            expected("[\"songs\", \"ai\"]", "[\"ai\", \"new\"]")
        );
    }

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

    /// The site can't be built with a tag that breaks them.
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
