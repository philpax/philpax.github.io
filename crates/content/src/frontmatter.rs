//! The TOML that a document can begin with, between two lines of `+++`.

use std::fmt::{self, Display, Formatter};

use anyhow::Context;
use chrono::{DateTime, Utc};
use toml_edit::{Array, DocumentMut, Item, RawString, TableLike, Value};

/// The text of a document that has frontmatter.
#[derive(Debug, PartialEq, Eq)]
pub struct Split<'a> {
    pub toml: &'a str,
    pub body: &'a str,
}

/// Splits the text of a document into its frontmatter and its body. `None` if it has none.
pub fn split(text: &str) -> anyhow::Result<Option<Split<'_>>> {
    let is_delimiter = |line: &str| line.trim_end_matches(['\r', '\n']) == DELIMITER;
    let mut lines = text.split_inclusive('\n');
    let Some(first) = lines.next().filter(|line| is_delimiter(line)) else {
        return Ok(None);
    };
    let start = first.len();
    let mut end = start;
    for line in lines {
        if is_delimiter(line) {
            return Ok(Some(Split {
                toml: &text[start..end],
                body: &text[end + line.len()..],
            }));
        }
        end += line.len();
    }
    anyhow::bail!("missing closing {DELIMITER} delimiter")
}

/// The file of a document, to change its frontmatter. Everything else stays as it was written:
/// the body, and also the comments, the order and the unknown keys of the frontmatter. If that
/// mixes line endings, all of its lines get that of the first.
#[derive(Debug, Clone)]
pub struct FrontMatter {
    /// With `\n` between its lines.
    toml: DocumentMut,
    /// From the second delimiter on.
    rest: String,
    newline: &'static str,
}

impl FrontMatter {
    pub fn new(body: &str) -> Self {
        Self {
            toml: DocumentMut::new(),
            rest: format!("{DELIMITER}\n{body}"),
            newline: "\n",
        }
    }

    /// Fails if `text` has no frontmatter.
    pub fn parse(text: &str) -> anyhow::Result<Self> {
        let Split { toml, .. } = split(text)?.context("missing frontmatter")?;
        let opening = text.find('\n').map_or(text.len(), |end| end + 1);
        let newline = match text[..opening].ends_with("\r\n") {
            true => "\r\n",
            false => "\n",
        };
        Ok(Self {
            toml: toml.replace("\r\n", "\n").parse()?,
            rest: text[opening + toml.len()..].to_string(),
            newline,
        })
    }

    pub fn set_title(&mut self, title: &str) {
        set(self.toml.as_table_mut(), "title", title);
    }

    pub fn set_short(&mut self, short: Option<&str>) {
        match short {
            Some(short) => set(self.toml.as_table_mut(), "short", short),
            None => self.remove("short"),
        }
    }

    /// Sets the date and time, to the second.
    pub fn set_datetime(&mut self, datetime: DateTime<Utc>) {
        let datetime = datetime.format("%Y-%m-%dT%H:%M:%SZ").to_string();
        let datetime: toml_edit::Datetime = datetime.parse().expect("TOML has the same format");
        set(self.toml.as_table_mut(), "datetime", datetime);
    }

    pub fn set_draft(&mut self, draft: bool) {
        match draft {
            true => set(self.toml.as_table_mut(), "draft", true),
            false => self.remove("draft"),
        }
    }

    /// Sets which tags there are. Those that are there already keep their order, and new ones
    /// come after them. A comment inside the list can end up beside another tag.
    pub fn set_tags(&mut self, tags: &[String]) -> anyhow::Result<()> {
        let table = self.table("taxonomies")?;
        let item = table.entry("tags").or_insert(Array::new().into());
        let array = item.as_array_mut().context("tags is not an array")?;
        // Only the first has no space before it.
        let before_first = array.get(0).and_then(|tag| tag.decor().prefix().cloned());
        array.retain(|value| tags.iter().any(|tag| value.as_str() == Some(tag)));
        if let (Some(first), Some(prefix)) = (array.get_mut(0), before_first) {
            first.decor_mut().set_prefix(prefix);
        }
        // If they are on lines of their own, so is a new one.
        let last = array.iter().last().and_then(|tag| tag.decor().prefix());
        let last = last.and_then(RawString::as_str).unwrap_or_default();
        let indent = last.rfind('\n').map(|line| last[line..].to_string());
        for tag in tags {
            if !array.iter().any(|value| value.as_str() == Some(tag)) {
                let mut value = Value::from(tag);
                match &indent {
                    Some(indent) => {
                        value.decor_mut().set_prefix(indent);
                        array.push_formatted(value);
                    }
                    None => array.push(value),
                }
            }
        }
        Ok(())
    }

    /// Takes the AT-URI of the document's record, and the hash of the record.
    pub fn set_standard_site(&mut self, uri: &str, hash: &str) -> anyhow::Result<()> {
        let table = self.table("standard_site")?;
        set(table, "uri", uri);
        set(table, "hash", hash);
        Ok(())
    }
}

/// The whole file.
impl Display for FrontMatter {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        let toml = self.toml.to_string().replace('\n', self.newline);
        write!(f, "{DELIMITER}{}{toml}{}", self.newline, self.rest)
    }
}

// --- Private implementation details ---

const DELIMITER: &str = "+++";

impl FrontMatter {
    fn table(&mut self, name: &str) -> anyhow::Result<&mut dyn TableLike> {
        let table = self.toml.entry(name).or_insert_with(toml_edit::table);
        (table.as_table_like_mut()).with_context(|| format!("{name} is not a table"))
    }

    /// Removes a key. The comments above it stay, above what comes next.
    fn remove(&mut self, key: &str) {
        let root = self.toml.as_table_mut();
        let keys = root.iter().map(|(key, _)| key.to_string());
        let next = keys.skip_while(|other| other != key).nth(1);
        let Some((removed, _)) = root.remove_entry(key) else {
            return;
        };
        let text = |raw: Option<&RawString>| -> String {
            raw.and_then(RawString::as_str).unwrap_or_default().into()
        };
        let comments = text(removed.leaf_decor().prefix());
        if !comments.contains('#') {
            return;
        }
        let Some(next) = next else {
            let trailing = text(Some(self.toml.trailing()));
            self.toml.set_trailing(comments + &trailing);
            return;
        };
        if let Some(table) = root[&next].as_table_mut() {
            let prefix = comments + &text(table.decor().prefix());
            table.decor_mut().set_prefix(prefix);
        } else if let Some(mut next) = root.key_mut(&next) {
            let prefix = comments + &text(next.leaf_decor().prefix());
            next.leaf_decor_mut().set_prefix(prefix);
        }
    }
}

/// Sets a value, but leaves one that is the same as it is written.
fn set(table: &mut dyn TableLike, key: &str, value: impl Into<Value>) {
    let mut value = value.into();
    match table.get_mut(key).and_then(Item::as_value_mut) {
        Some(old) => {
            let is_same = match (&*old, &value) {
                (Value::String(old), Value::String(new)) => old.value() == new.value(),
                (Value::Datetime(old), Value::Datetime(new)) => old.value() == new.value(),
                (Value::Boolean(old), Value::Boolean(new)) => old.value() == new.value(),
                _ => false,
            };
            if !is_same {
                *value.decor_mut() = old.decor().clone();
                *old = value;
            }
        }
        None => {
            table.insert(key, Item::Value(value));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Has everything that a rewrite could lose.
    const POST: &str = r#"+++
# Written on a train.
title = 'A "title"'   # Quoted
short = """
Two
lines."""
mood = "good"

# Not before the pictures are in.
draft = true
datetime = 2025-02-02T00:00:00+01:00

[taxonomies]
tags=["personal", "meta"]

[extra]
kept = { a = 1,b = 2 }
# The end.
+++

Text with +++ in it.
"#;

    fn edited(text: &str, edit: impl FnOnce(&mut FrontMatter)) -> String {
        let mut frontmatter = FrontMatter::parse(text).unwrap();
        edit(&mut frontmatter);
        frontmatter.to_string()
    }

    #[test]
    fn frontmatter_ends_at_a_line_and_not_within_one() {
        for (text, toml, body) in [
            (
                "+++\ntitle = \"a +++ b\"\n+++\n\n+++\n",
                "title = \"a +++ b\"\n",
                "\n+++\n",
            ),
            ("+++\r\na = 1\r\n+++", "a = 1\r\n", ""),
            ("+++\n+++", "", ""),
        ] {
            assert_eq!(split(text).unwrap(), Some(Split { toml, body }), "{text}");
        }
        for text in ["", "Text.\n", "\n+++\n+++\n", " +++\n+++\n", "++++\nText"] {
            assert_eq!(split(text).unwrap(), None, "{text}");
        }
        assert!(split("+++\na = 1\n").is_err());
    }

    #[test]
    fn a_file_without_changes_is_the_same() {
        let texts = [
            POST,
            "+++\n+++",
            "+++\n+++\n",
            "+++\ntitle=\"a\"\n+++",
            "+++\n\n  title =\t\"a\"  \n\n\n+++\n\n\nText",
            "+++\n[taxonomies]\ntags = [\n  \"a\", # One\n  \"b\",\n]\n+++\nText\r\n",
        ];
        for text in texts {
            assert_eq!(edited(text, |_| {}), text);
            let text = text.replace("\r\n", "\n").replace('\n', "\r\n");
            assert_eq!(edited(&text, |_| {}), text);
        }
    }

    #[test]
    fn setting_what_is_there_changes_nothing() {
        let same = edited(POST, |post| {
            post.set_title("A \"title\"");
            post.set_short(Some("Two\nlines."));
            post.set_draft(true);
            post.set_tags(&["meta".into(), "personal".into()]).unwrap();
        });
        assert_eq!(same, POST);
    }

    #[test]
    fn publishing_changes_only_what_it_has_to() {
        let datetime = DateTime::from_timestamp(1_767_225_600, 5).unwrap();
        let published = edited(POST, |post| {
            post.set_draft(false);
            post.set_datetime(datetime);
            post.set_standard_site("at://a/b", "c").unwrap();
        });
        let expected = POST
            .replace("draft = true\n", "")
            .replace("2025-02-02T00:00:00+01:00", "2026-01-01T00:00:00Z")
            .replace(
                "# The end.\n",
                "\n[standard_site]\nuri = \"at://a/b\"\nhash = \"c\"\n# The end.\n",
            );
        assert_eq!(published, expected);

        let again = edited(&published, |post| {
            post.set_standard_site("at://a/b", "d").unwrap();
        });
        assert_eq!(again, expected.replace("\"c\"", "\"d\""));
    }

    #[test]
    fn a_changed_value_keeps_its_comments() {
        let changed = edited(POST, |post| post.set_title("Another"));
        let expected = POST.replace("'A \"title\"'   # Quoted", "\"Another\"   # Quoted");
        assert_eq!(changed, expected);
    }

    #[test]
    fn comments_above_a_removed_key_go_to_the_next() {
        for (before, after) in [
            ("# A\ndraft = true\nb = 1\n", "# A\nb = 1\n"),
            ("# A\ndraft = true\n\n[b]\n", "# A\n\n[b]\n"),
            ("a = 1\n# A\ndraft = true\n# B\n", "a = 1\n# A\n# B\n"),
            ("a = 1\n\ndraft = true\nb = 1\n", "a = 1\nb = 1\n"),
        ] {
            let file = |toml: &str| format!("+++\n{toml}+++\nText");
            let removed = edited(&file(before), |post| post.set_draft(false));
            assert_eq!(removed, file(after));
        }
    }

    #[test]
    fn tags_keep_their_order_and_their_lines() {
        let set = |text: &str, tags: &[&str]| {
            let tags: Vec<_> = tags.iter().map(ToString::to_string).collect();
            edited(text, |post| post.set_tags(&tags).unwrap())
        };
        let tags = |tags: &str| format!("+++\n[taxonomies]\ntags = {tags}\n+++\n");
        let one_line = tags(r#"["a", "b", "c"]"#);
        assert_eq!(set(&one_line, &["d", "c", "b"]), tags(r#"["b", "c", "d"]"#));
        assert_eq!(set(&one_line, &[]), tags("[]"));
        let lines = tags("[\n  \"a\",\n  \"b\",\n]");
        let expected = tags("[\n  \"b\",\n  \"c\",\n]");
        assert_eq!(set(&lines, &["b", "c"]), expected);
        assert_eq!(set("+++\n+++\n", &["a"]), tags(r#"["a"]"#));
    }

    #[test]
    fn a_new_file_has_what_was_set() {
        let mut post = FrontMatter::new("\nText.\n");
        post.set_title("A \"title\"");
        post.set_short(None);
        post.set_draft(true);
        post.set_tags(&["a".into(), "b".into()]).unwrap();
        assert_eq!(
            post.to_string(),
            "+++\ntitle = 'A \"title\"'\ndraft = true\n\n[taxonomies]\ntags = [\"a\", \"b\"]\n+++\n\nText.\n"
        );
    }
}
