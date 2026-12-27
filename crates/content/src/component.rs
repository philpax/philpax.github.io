//! Components in a text: tags in PascalCase, such as `<PrTimeline />`. Any name is accepted here.
//! Whoever renders the text knows which components there are.

use std::fmt::Display;

use serde::de::{
    DeserializeOwned, Deserializer, IntoDeserializer, MapAccess, Visitor, value::StrDeserializer,
};

use crate::tree::{Html, Mistake, Node};

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Component {
    pub name: String,
    pub attributes: Vec<Attribute>,
    /// What is between the tag and its closing tag. `None` for a tag that closes itself.
    pub children: Option<Vec<Node>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Attribute {
    pub name: String,
    /// `None` if there is only the name.
    pub value: Option<String>,
}

impl Component {
    /// The attributes as the fields of a struct. One without a value is `true`.
    pub fn read<T: DeserializeOwned>(&self) -> Result<T, String> {
        let attributes = Attributes {
            left: &self.attributes,
            current: None,
        };
        let read = T::deserialize(attributes);
        read.map_err(|Mismatch(error)| format!("<{}> {error}", self.name))
    }
}

/// `nodes`, with their components in place of the tags. Closing tags that close nothing are
/// left out, and so are comments.
pub(crate) fn with_components(nodes: Vec<Node>) -> Vec<Node> {
    if !nodes.iter().any(|node| matches!(node, Node::Html(_))) {
        return nodes;
    }
    let mut found = Vec::with_capacity(nodes.len());
    let mut nodes = nodes.into_iter();
    while let Some(node) = nodes.next() {
        let Node::Html(html) = node else {
            found.push(node);
            continue;
        };
        let value = without_comments(&html.value);
        if value.is_empty() || closed_name(value).is_some() {
            continue;
        }
        if !value
            .strip_prefix('<')
            .is_some_and(|tag| tag.starts_with(|c: char| c.is_ascii_uppercase()))
        {
            let value = value.to_string();
            found.push(Node::Html(Html { value }));
            continue;
        }

        let component = match Tag::read(value) {
            Err(reason) => Err(reason),
            Ok(tag) if tag.closes_itself => Ok(tag.component(None)),
            Ok(tag) => {
                let rest = nodes.as_slice();
                let closing = rest.iter().position(
                    |node| matches!(node, Node::Html(html) if closed_name(&html.value) == Some(tag.name)),
                );
                match closing {
                    Some(end) => {
                        let children = nodes.by_ref().take(end).collect();
                        nodes.next();
                        Ok(tag.component(Some(with_components(children))))
                    }
                    None => Err(format!("unclosed <{}> tag", tag.name)),
                }
            }
        };
        found.push(match component {
            Ok(component) => Node::Component(component),
            Err(reason) => Node::Mistake(Mistake { reason }),
        });
    }
    found
}

// --- Private implementation details ---

/// `html` without the space around it and the comments before anything else in it.
fn without_comments(html: &str) -> &str {
    let mut html = html.trim();
    while let Some((_, rest)) = html
        .strip_prefix("<!--")
        .and_then(|comment| comment.split_once("-->"))
    {
        html = rest.trim_start();
    }
    html
}

/// The name in the closing tag of a component.
fn closed_name(html: &str) -> Option<&str> {
    let name = html.trim().strip_prefix("</")?.strip_suffix('>')?;
    name.starts_with(|c: char| c.is_ascii_uppercase())
        .then(|| name.trim_end())
}

/// The opening tag of a component, as it is written.
///
/// `paxhtml` can read these too, but it does so as Rust, which takes as long for the tags of a
/// post with a hundred of them as all of its Markdown does.
struct Tag<'a> {
    name: &'a str,
    attributes: Vec<Attribute>,
    /// Whether it ends in `/>`.
    closes_itself: bool,
}

impl<'a> Tag<'a> {
    /// Reads HTML that starts with `<` and a letter.
    fn read(html: &'a str) -> Result<Self, String> {
        let (name, mut rest) = split_where(&html[1..], |c| !c.is_ascii_alphanumeric());
        let unfinished = || format!("the <{name}> tag has no end");
        let mut attributes = Vec::new();
        let attribute = |name: &str, value: Option<&str>| Attribute {
            name: name.to_string(),
            value: value.map(str::to_string),
        };
        let closes_itself = loop {
            rest = rest.trim_start();
            if let Some(after) = rest.strip_prefix("/>") {
                rest = after;
                break true;
            }
            if let Some(after) = rest.strip_prefix('>') {
                rest = after;
                break false;
            }
            let (key, after) = split_where(rest, |c| c.is_whitespace() || "=/>".contains(c));
            if key.is_empty() {
                return Err(match rest.chars().next() {
                    Some(unexpected) => format!("unexpected '{unexpected}' in the <{name}> tag"),
                    None => unfinished(),
                });
            }
            rest = after.trim_start();
            let Some(value) = rest.strip_prefix('=').map(str::trim_start) else {
                attributes.push(attribute(key, None));
                continue;
            };
            let quote = value.chars().next().filter(|c| "\"'".contains(*c));
            let (value, after) = match quote {
                Some(quote) => value[1..].split_once(quote).ok_or_else(unfinished)?,
                None => {
                    let end = value
                        .find(|c: char| c.is_whitespace() || c == '>')
                        .ok_or_else(unfinished)?;
                    // The slash of `add=1/>` is the tag's.
                    let is_last = value[..end].ends_with('/') && value[end..].starts_with('>');
                    value.split_at(end - usize::from(is_last))
                }
            };
            attributes.push(attribute(key, Some(value)));
            rest = after;
        };
        if !rest.trim().is_empty() {
            return Err(format!(
                "<{name}> needs a line of its own, with an empty line after it"
            ));
        }
        Ok(Self {
            name,
            attributes,
            closes_itself,
        })
    }

    fn component(&self, children: Option<Vec<Node>>) -> Component {
        Component {
            name: self.name.to_string(),
            attributes: self.attributes.clone(),
            children,
        }
    }
}

/// `text` up to the first character that `ends` it, and the rest from there.
fn split_where(text: &str, ends: impl Fn(char) -> bool) -> (&str, &str) {
    text.split_at(text.find(ends).unwrap_or(text.len()))
}

/// Gives the attributes to serde.
struct Attributes<'a> {
    left: &'a [Attribute],
    /// The one whose value comes next.
    current: Option<&'a Attribute>,
}

/// Why the attributes don't fit, to come after the name of the component.
#[derive(Debug)]
struct Mismatch(String);

impl Display for Mismatch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Mismatch {}

impl serde::de::Error for Mismatch {
    fn custom<T: Display>(message: T) -> Self {
        Self(message.to_string())
    }

    fn missing_field(field: &'static str) -> Self {
        Self(format!("requires the attribute '{field}'"))
    }

    fn unknown_field(field: &str, _: &'static [&'static str]) -> Self {
        Self(format!("has no attribute '{field}'"))
    }
}

impl<'de> Deserializer<'de> for Attributes<'_> {
    type Error = Mismatch;

    fn deserialize_any<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Mismatch> {
        visitor.visit_map(self)
    }

    serde::forward_to_deserialize_any! {
        bool i8 i16 i32 i64 i128 u8 u16 u32 u64 u128 f32 f64 char str string bytes byte_buf option
        unit unit_struct newtype_struct seq tuple tuple_struct map struct enum identifier
        ignored_any
    }
}

impl<'de> MapAccess<'de> for Attributes<'_> {
    type Error = Mismatch;

    fn next_key_seed<K: serde::de::DeserializeSeed<'de>>(
        &mut self,
        seed: K,
    ) -> Result<Option<K::Value>, Mismatch> {
        let Some((next, rest)) = self.left.split_first() else {
            return Ok(None);
        };
        *self = Self {
            left: rest,
            current: Some(next),
        };
        let name: StrDeserializer<Mismatch> = next.name.as_str().into_deserializer();
        seed.deserialize(name).map(Some)
    }

    fn next_value_seed<V: serde::de::DeserializeSeed<'de>>(
        &mut self,
        seed: V,
    ) -> Result<V::Value, Mismatch> {
        seed.deserialize(Value(self.current.expect("a value comes after its key")))
    }
}

struct Value<'a>(&'a Attribute);

impl Value<'_> {
    fn text(&self) -> Result<&str, Mismatch> {
        let Attribute { name, value } = self.0;
        let missing = || Mismatch(format!("requires a value for '{name}'"));
        value.as_deref().ok_or_else(missing)
    }

    fn wrong(&self, why: impl Display) -> Mismatch {
        let Attribute { name, value } = self.0;
        let value = value.as_deref().unwrap_or_default();
        Mismatch(format!("can't have '{value}' for '{name}': {why}"))
    }
}

macro_rules! numbers {
    ($($deserialize:ident $visit:ident)*) => {
        $(fn $deserialize<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Mismatch> {
            let number = self.text()?.parse().map_err(|error| self.wrong(error))?;
            visitor.$visit(number)
        })*
    };
}

impl<'de> Deserializer<'de> for Value<'_> {
    type Error = Mismatch;

    fn deserialize_any<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Mismatch> {
        let value = visitor.visit_str(self.text()?);
        value.map_err(|error: Mismatch| self.wrong(error))
    }

    fn deserialize_bool<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Mismatch> {
        match self.0.value {
            None => visitor.visit_bool(true),
            Some(_) => Err(self.wrong("it is either there or not")),
        }
    }

    fn deserialize_option<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Mismatch> {
        visitor.visit_some(self)
    }

    fn deserialize_newtype_struct<V: Visitor<'de>>(
        self,
        _: &'static str,
        visitor: V,
    ) -> Result<V::Value, Mismatch> {
        visitor.visit_newtype_struct(self)
    }

    numbers! {
        deserialize_u8 visit_u8
        deserialize_u16 visit_u16
        deserialize_u32 visit_u32
        deserialize_u64 visit_u64
        deserialize_i32 visit_i32
        deserialize_i64 visit_i64
        deserialize_f32 visit_f32
        deserialize_f64 visit_f64
    }

    serde::forward_to_deserialize_any! {
        i8 i16 i128 u128 char str string bytes byte_buf unit unit_struct seq tuple tuple_struct map
        struct enum identifier ignored_any
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{markdown_to_plaintext, parse_markdown};

    fn first(markdown: &str) -> Node {
        let root = parse_markdown(markdown);
        let is_found = |node: &&Node| matches!(node, Node::Component(_) | Node::Mistake(_));
        let first = root.descendants().find(is_found).cloned();
        first.unwrap_or_else(|| panic!("no component in {markdown}"))
    }

    fn component(markdown: &str) -> Component {
        match first(markdown) {
            Node::Component(component) => component,
            other => panic!("{markdown}: {other:?}"),
        }
    }

    #[test]
    fn a_tag_is_read_as_it_is_written() {
        for (markdown, expected) in [
            ("<Thing />", vec![]),
            ("<Thing/>", vec![]),
            (
                "It took <Thing date=\"2025-11-06\" add=128 sub=1 />.",
                vec![
                    ("date", Some("2025-11-06")),
                    ("add", Some("128")),
                    ("sub", Some("1")),
                ],
            ),
            (
                "<Thing a='b c' closed sub=876/>",
                vec![("a", Some("b c")), ("closed", None), ("sub", Some("876"))],
            ),
            (
                "On <Thing\n  date = \"2025-11-06\"\n/>.",
                vec![("date", Some("2025-11-06"))],
            ),
        ] {
            let component = component(markdown);
            assert_eq!((&*component.name, &component.children), ("Thing", &None));
            let attributes = component.attributes.iter();
            let attributes = attributes.map(|a| (&*a.name, a.value.as_deref()));
            assert_eq!(attributes.collect::<Vec<_>>(), expected, "{markdown}");
        }
    }

    #[test]
    fn a_pair_holds_what_is_between_its_tags() {
        let root = parse_markdown(
            "<Poster image=\"a.png\">\n\n# A\n\n<Thing />\n\n</Poster>\n\n\
             <Poster image=\"b.png\">\n\nB.\n\n</Poster>\n\nAfter.",
        );
        let [
            Node::Component(first),
            Node::Component(second),
            Node::Paragraph(_),
        ] = root.children()
        else {
            panic!("{root:?}");
        };
        let images = [first, second].map(|poster| poster.attributes[0].value.as_deref());
        assert_eq!(images, [Some("a.png"), Some("b.png")]);
        assert!(matches!(
            first.children.as_deref(),
            Some([Node::Heading(_), Node::Component(_)])
        ));
    }

    #[derive(Debug, PartialEq, serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Fields {
        date: chrono::NaiveDate,
        title: Option<String>,
        #[serde(default)]
        add: u32,
        #[serde(default)]
        closed: bool,
    }

    #[test]
    fn attributes_are_the_fields_of_a_struct() {
        let read = |tag: &str| component(tag).read::<Fields>();
        let date = chrono::NaiveDate::from_ymd_opt(2025, 11, 6).unwrap();
        assert_eq!(
            read("<A date=\"2025-11-06\" title=\"12\" add=3 closed />").unwrap(),
            Fields {
                date,
                title: Some("12".into()),
                add: 3,
                closed: true,
            }
        );
        for (tag, expected) in [
            ("<A />", "<A> requires the attribute 'date'"),
            ("<A date />", "<A> requires a value for 'date'"),
            (
                "<A date=\"2025-11-06\" mood=\"good\" />",
                "<A> has no attribute 'mood'",
            ),
            (
                "<A date=\"2025-11-06\" add=lots />",
                "<A> can't have 'lots' for 'add': invalid digit found in string",
            ),
            (
                "<A date=\"2025-11-06\" closed=maybe />",
                "<A> can't have 'maybe' for 'closed': it is either there or not",
            ),
        ] {
            assert_eq!(read(tag).unwrap_err(), expected, "{tag}");
        }
        let error = read("<A date=\"yesterday\" />").unwrap_err();
        assert!(
            error.starts_with("<A> can't have 'yesterday' for 'date': "),
            "{error}"
        );
    }

    #[test]
    fn a_tag_that_is_wrong_says_why() {
        for (markdown, expected) in [
            ("<Poster image=\"a.png\">", "unclosed <Poster> tag"),
            ("An Option<T> here.", "unclosed <T> tag"),
            (
                "<Thing />\n<Thing />",
                "<Thing> needs a line of its own, with an empty line after it",
            ),
            // The parser takes these for HTML blocks by their names, whatever follows.
            ("<Link a", "the <Link> tag has no end"),
            ("<Link a=\"b", "the <Link> tag has no end"),
            ("<Link =>", "unexpected '=' in the <Link> tag"),
        ] {
            let Node::Mistake(mistake) = first(markdown) else {
                panic!("{markdown} is right");
            };
            assert_eq!(mistake.reason, expected, "{markdown}");
        }
    }

    #[test]
    fn comments_and_stray_closing_tags_are_no_nodes() {
        for markdown in [
            "<!-- a -->",
            "  <!-- a\n\nb -->",
            "<!-- a --> <!-- b -->",
            "</CityPoster>",
        ] {
            assert_eq!(parse_markdown(markdown).children(), [], "{markdown}");
        }
        let root = parse_markdown("<!-- a --> étude <!-- b -->");
        let html = Html {
            value: "étude <!-- b -->".into(),
        };
        assert_eq!(root.children(), [Node::Html(html)]);
    }

    /// The plain text is published, and compared with what was published before, so tags must not
    /// change it.
    #[test]
    fn the_plain_text_is_the_same_without_the_tags() {
        for (with, without) in [
            (
                "One.\n\n<CityPoster image=\"a.png\">\n\n# City\n\nCaption.\n\n</CityPoster>\n\nTwo.",
                "One.\n\n# City\n\nCaption.\n\nTwo.",
            ),
            (
                "See [a PR](https://github.com/a/b/pull/1) <PrMeta date=\"2025-01-01\" add=1 />, merged.",
                "See [a PR](https://github.com/a/b/pull/1) , merged.",
            ),
            (
                "On <MonthDayDate date=\"2025-01-01\" />.\n\n<PrTimeline />\n\n<!-- Hidden. -->\n\nEnd.",
                "On .\n\nEnd.",
            ),
            (
                "<Unknown>\n\nKept.\n\n</Unknown>\n\n<CityPoster>\n\nKept too.\n\n</CityPoster>",
                "Kept.\n\nKept too.",
            ),
            ("One <Unclosed> two </Stray> three.", "One  two  three."),
        ] {
            assert_eq!(
                markdown_to_plaintext(with),
                markdown_to_plaintext(without),
                "{with}"
            );
        }
    }
}
