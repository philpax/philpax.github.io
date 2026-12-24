//! The components that Markdown can have: tags in PascalCase, such as `<PrTimeline />`. They are
//! read once, when the Markdown is parsed, and are nodes of its tree from then on.

use chrono::NaiveDate;

use super::{Html, Node};

/// A component, with what its tag says.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Component {
    /// `<MusicLibrary />`
    MusicLibrary,
    /// `<PrTimeline />`: every [`PullRequest`](Self::PullRequest) in the document.
    PrTimeline,
    /// `<PrMeta date="2025-11-06" add=128 sub=1 />`, where it doesn't follow a pull request.
    PrMeta(PrMeta),
    /// A link to a pull request on GitHub and the `<PrMeta />` that follows it.
    PullRequest {
        /// Its owner, repository and number: `philpax-blackbird-12`.
        id: String,
        /// The link, and any space and footnotes between it and the tag.
        children: Vec<Node>,
        meta: PrMeta,
    },
    /// `<MonthDayDate date="2025-11-06" noyear />`
    MonthDayDate { date: NaiveDate, no_year: bool },
    /// `<MonthDayDateRange start="2025-11-06" end="2025-12-14" noyear />`
    MonthDayDateRange {
        start: NaiveDate,
        end: NaiveDate,
        no_year: bool,
    },
    /// `<BlueskyPost post="https://bsky.app/profile/handle/post/rkey" />`
    BlueskyPost { url: String },
    /// `<CityPoster image="city.png">…</CityPoster>`
    CityPoster { image: String, children: Vec<Node> },
    /// A tag with the name of no component.
    Unknown { name: String, children: Vec<Node> },
    /// The tag of a component that is wrong, and why.
    Invalid { reason: String, children: Vec<Node> },
}

/// What a `<PrMeta />` says about a pull request.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct PrMeta {
    pub start: NaiveDate,
    /// Not before `start`, and the same for one that took a day.
    pub end: NaiveDate,
    pub add: u32,
    pub sub: u32,
    pub closed: bool,
}

impl Component {
    /// The nodes inside this one. Its plain text is theirs.
    pub fn children(&self) -> &[Node] {
        match self {
            Self::PullRequest { children, .. }
            | Self::CityPoster { children, .. }
            | Self::Unknown { children, .. }
            | Self::Invalid { children, .. } => children,
            Self::MusicLibrary
            | Self::PrTimeline
            | Self::PrMeta(_)
            | Self::MonthDayDate { .. }
            | Self::MonthDayDateRange { .. }
            | Self::BlueskyPost { .. } => &[],
        }
    }
}

/// `nodes`, with their components in place of the tags. Closing tags that close nothing are
/// left out, and so are comments.
pub(super) fn with_components(nodes: Vec<Node>) -> Vec<Node> {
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
            Err(reason) => Component::invalid(reason),
            Ok(tag) if tag.closes_itself => Component::of(&tag, None),
            Ok(tag) => {
                let rest = nodes.as_slice();
                let closing = rest.iter().position(
                    |node| matches!(node, Node::Html(html) if closed_name(&html.value) == Some(tag.name)),
                );
                match closing {
                    Some(end) => {
                        let children = nodes.by_ref().take(end).collect();
                        nodes.next();
                        Component::of(&tag, Some(with_components(children)))
                    }
                    None => Component::invalid(format!("unclosed <{}> tag", tag.name)),
                }
            }
        };
        let component = match component {
            Component::PrMeta(meta) => with_pull_request(&mut found, meta),
            component => component,
        };
        found.push(Node::Component(component));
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

/// The component for a `<PrMeta />` that comes after `before`. If that ends in a link to a pull
/// request, the link becomes part of it.
fn with_pull_request(before: &mut Vec<Node>, meta: PrMeta) -> Component {
    let is_between = |node: &Node| match node {
        Node::Text(text) => text.value.chars().all(char::is_whitespace),
        Node::FootnoteReference(_) => true,
        _ => false,
    };
    let start = before.iter().rposition(|node| !is_between(node));
    let link = start.and_then(|start| match &before[start] {
        Node::Link(link) => Some((start, pull_request_id(&link.url)?)),
        _ => None,
    });
    match link {
        Some((start, id)) => Component::PullRequest {
            id,
            children: before.split_off(start),
            meta,
        },
        None => Component::PrMeta(meta),
    }
}

/// `https://github.com/owner/repo/pull/123` → `owner-repo-123`
fn pull_request_id(url: &str) -> Option<String> {
    let mut parts = url.strip_prefix("https://github.com/")?.split('/');
    let (owner, repo) = (parts.next()?, parts.next()?);
    if parts.next()? != "pull" {
        return None;
    }
    let number = parts.next()?;
    let end = number
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(number.len());
    (end > 0).then(|| format!("{owner}-{repo}-{}", &number[..end]))
}

/// The opening tag of a component, as it is written.
///
/// `paxhtml` can read these too, but it does so as Rust, which takes as long for the tags of a
/// post with a hundred of them as all of its Markdown does.
struct Tag<'a> {
    name: &'a str,
    attributes: Vec<(&'a str, Option<&'a str>)>,
    /// Whether it ends in `/>`.
    closes_itself: bool,
}

impl<'a> Tag<'a> {
    /// Reads HTML that starts with `<` and a letter.
    fn read(html: &'a str) -> Result<Self, String> {
        let (name, mut rest) = split_where(&html[1..], |c| !c.is_ascii_alphanumeric());
        let unfinished = || format!("the <{name}> tag has no end");
        let mut attributes = Vec::new();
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
                attributes.push((key, None));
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
            attributes.push((key, Some(value)));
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

    fn has(&self, key: &str) -> bool {
        self.attributes.iter().any(|(name, _)| *name == key)
    }

    fn get(&self, key: &str) -> Option<&'a str> {
        let (_, value) = self.attributes.iter().find(|(name, _)| *name == key)?;
        *value
    }

    fn text(&self, key: &str) -> Result<&'a str, String> {
        self.get(key).ok_or_else(|| {
            let article = match key.starts_with(['a', 'e', 'i', 'o', 'u']) {
                true => "an",
                false => "a",
            };
            format!("<{}> requires {article} '{key}' attribute", self.name)
        })
    }

    fn date(&self, key: &str) -> Result<NaiveDate, String> {
        parse_date(self.text(key)?)
    }

    /// A number, which is 0 if it isn't given.
    fn count(&self, key: &str) -> Result<u32, String> {
        let Some(value) = self.get(key) else {
            return Ok(0);
        };
        value
            .parse()
            .map_err(|_| format!("<{}> has '{value}' for the number '{key}'", self.name))
    }
}

/// `text` up to the first character that `ends` it, and the rest from there.
fn split_where(text: &str, ends: impl Fn(char) -> bool) -> (&str, &str) {
    text.split_at(text.find(ends).unwrap_or(text.len()))
}

fn parse_date(date: &str) -> Result<NaiveDate, String> {
    NaiveDate::parse_from_str(date, "%Y-%m-%d").map_err(|e| format!("invalid date '{date}': {e}"))
}

impl Component {
    fn invalid(reason: String) -> Self {
        Self::Invalid {
            reason,
            children: vec![],
        }
    }

    /// The component of a tag, and of what is between it and its closing tag if it has one.
    fn of(tag: &Tag, children: Option<Vec<Node>>) -> Self {
        let no_year = tag.has("noyear");
        let component = match tag.name {
            "CityPoster" => {
                return match (tag.text("image"), children) {
                    (Ok(image), Some(children)) => Self::CityPoster {
                        image: image.to_string(),
                        children,
                    },
                    (Ok(_), None) => {
                        Self::invalid("<CityPoster> requires a closing tag".to_string())
                    }
                    (Err(reason), children) => Self::Invalid {
                        reason,
                        children: children.unwrap_or_default(),
                    },
                };
            }
            "MusicLibrary" => Ok(Self::MusicLibrary),
            "PrTimeline" => Ok(Self::PrTimeline),
            "PrMeta" => PrMeta::of(tag).map(Self::PrMeta),
            "MonthDayDate" => tag
                .date("date")
                .map(|date| Self::MonthDayDate { date, no_year }),
            "MonthDayDateRange" => tag.date("start").and_then(|start| {
                let end = tag.date("end")?;
                Ok(Self::MonthDayDateRange {
                    start,
                    end,
                    no_year,
                })
            }),
            "BlueskyPost" => tag.text("post").map(|url| Self::BlueskyPost {
                url: url.to_string(),
            }),
            name => {
                return Self::Unknown {
                    name: name.to_string(),
                    children: children.unwrap_or_default(),
                };
            }
        };
        match (component, children) {
            (Ok(component), None) => component,
            (Err(reason), children) => Self::Invalid {
                reason,
                children: children.unwrap_or_default(),
            },
            (Ok(_), Some(children)) => Self::Invalid {
                reason: format!("<{0}> can't hold anything: write <{0} />", tag.name),
                children,
            },
        }
    }
}

impl PrMeta {
    fn of(tag: &Tag) -> Result<Self, String> {
        let (start, end) = match (tag.has("date"), tag.has("start"), tag.has("end")) {
            (true, false, false) => ("date", "date"),
            (false, true, true) => ("start", "end"),
            _ => {
                return Err(
                    "<PrMeta> requires either 'date' or 'start' and 'end' attributes".to_string(),
                );
            }
        };
        let (start, end) = (tag.date(start)?, tag.date(end)?);
        if end < start {
            return Err(format!(
                "<PrMeta> ends on {end}, before it starts on {start}"
            ));
        }
        Ok(Self {
            start,
            end,
            add: tag.count("add")?,
            sub: tag.count("sub")?,
            closed: tag.has("closed"),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::md::{inner_text, markdown_to_plaintext, parse_markdown};

    /// The components in some Markdown, outermost first.
    fn components(markdown: &str) -> Vec<Component> {
        let root = parse_markdown(markdown);
        root.descendants()
            .filter_map(|node| match node {
                Node::Component(component) => Some(component.clone()),
                _ => None,
            })
            .collect()
    }

    fn date(date: &str) -> NaiveDate {
        parse_date(date).unwrap()
    }

    /// Why the only component in some Markdown is wrong.
    fn reason(markdown: &str) -> String {
        match &components(markdown)[..] {
            [Component::Invalid { reason, .. }] => reason.clone(),
            other => panic!("{markdown}: {other:?}"),
        }
    }

    #[test]
    fn each_component_is_read_from_its_tag() {
        let meta = |start, end, add, sub, closed| PrMeta {
            start: date(start),
            end: date(end),
            add,
            sub,
            closed,
        };
        for (markdown, expected) in [
            ("<MusicLibrary />", Component::MusicLibrary),
            ("<PrTimeline/>", Component::PrTimeline),
            (
                "It took <PrMeta date=\"2025-11-06\" add=128 sub=1 />.",
                Component::PrMeta(meta("2025-11-06", "2025-11-06", 128, 1, false)),
            ),
            (
                "<PrMeta start=\"2025-11-08\" end='2025-11-12' add=\"3130\" closed sub=876/>",
                Component::PrMeta(meta("2025-11-08", "2025-11-12", 3130, 876, true)),
            ),
            (
                "On <MonthDayDate\n  date = \"2025-11-06\"\n/>.",
                Component::MonthDayDate {
                    date: date("2025-11-06"),
                    no_year: false,
                },
            ),
            (
                "<MonthDayDateRange start=\"2025-11-06\" end=\"2025-12-14\" noyear />",
                Component::MonthDayDateRange {
                    start: date("2025-11-06"),
                    end: date("2025-12-14"),
                    no_year: true,
                },
            ),
            (
                "<BlueskyPost post=\"https://bsky.app/profile/a.test/post/1\" />",
                Component::BlueskyPost {
                    url: "https://bsky.app/profile/a.test/post/1".into(),
                },
            ),
        ] {
            assert_eq!(components(markdown), [expected], "{markdown}");
        }
    }

    #[test]
    fn a_pair_holds_what_is_between_its_tags() {
        let markdown = "<CityPoster image=\"a.png\">\n\n# A\n\n<MusicLibrary />\n\n</CityPoster>\n\n\
             <CityPoster image=\"b.png\">\n\nB.\n\n</CityPoster>\n\nAfter.";
        let root = parse_markdown(markdown);
        let [
            Node::Component(Component::CityPoster { image, children }),
            Node::Component(Component::CityPoster { image: second, .. }),
            Node::Paragraph(_),
        ] = root.children()
        else {
            panic!("{root:?}");
        };
        assert_eq!((image.as_str(), second.as_str()), ("a.png", "b.png"));
        assert!(matches!(
            children[..],
            [Node::Heading(_), Node::Component(Component::MusicLibrary)]
        ));
    }

    #[test]
    fn a_link_to_a_pull_request_belongs_to_the_tag_after_it() {
        const META: &str = "<PrMeta date=\"2025-11-06\" />";
        let mentions = |markdown: &str| -> Vec<(String, String)> {
            let components = components(&format!("{markdown}\n\n[^n]: Note."));
            let mentions = components.into_iter().filter_map(|component| {
                let Component::PullRequest { id, children, .. } = component else {
                    return None;
                };
                Some((id, children.iter().map(|n| inner_text(n, None)).collect()))
            });
            mentions.collect()
        };
        let pr = "[One *more*](https://github.com/a/b/pull/12/files)";
        for between in ["", " ", "[^n] "] {
            let text = format!("One more{}", if between.is_empty() { "" } else { " " });
            assert_eq!(
                mentions(&format!("See {pr}{between}{META}, too.")),
                [("a-b-12".to_string(), text)]
            );
        }
        for markdown in [
            format!("{pr} and {META}"),
            format!("[Issue](https://github.com/a/b/issues/12) {META}"),
            format!("[Nothing](https://github.com/a/b/pull/) {META}"),
            format!("{META} {pr}"),
            format!("{pr} <PrMeta />"),
        ] {
            assert_eq!(mentions(&markdown), [], "{markdown}");
        }
    }

    #[test]
    fn a_tag_that_is_wrong_says_why() {
        for (markdown, expected) in [
            (
                "<MonthDayDate noyear />",
                "<MonthDayDate> requires a 'date' attribute",
            ),
            (
                "<BlueskyPost post />",
                "<BlueskyPost> requires a 'post' attribute",
            ),
            (
                "<PrMeta date=\"2025-01-01\" end=\"2025-01-02\" />",
                "<PrMeta> requires either 'date' or 'start' and 'end' attributes",
            ),
            (
                "<PrMeta date=\"2025-01-01\" add=lots />",
                "<PrMeta> has 'lots' for the number 'add'",
            ),
            (
                "<CityPoster image=\"a.png\" />",
                "<CityPoster> requires a closing tag",
            ),
            ("<CityPoster image=\"a.png\">", "unclosed <CityPoster> tag"),
            ("An Option<T> here.", "unclosed <T> tag"),
            (
                "Here: <PrTimeline>text</PrTimeline>",
                "<PrTimeline> can't hold anything: write <PrTimeline />",
            ),
            (
                "<MusicLibrary />\n<MusicLibrary />",
                "<MusicLibrary> needs a line of its own, with an empty line after it",
            ),
            // The parser takes these for HTML blocks by their names, whatever follows.
            ("<Link a", "the <Link> tag has no end"),
            ("<Link a=\"b", "the <Link> tag has no end"),
            ("<Link =>", "unexpected '=' in the <Link> tag"),
        ] {
            assert_eq!(reason(markdown), expected, "{markdown}");
        }
    }

    #[test]
    fn unknown_tags_are_kept_apart_from_html() {
        let unknown = |markdown: &str| match &components(markdown)[..] {
            [Component::Unknown { name, children }] => (name.clone(), children.len()),
            other => panic!("{markdown}: {other:?}"),
        };
        assert_eq!(unknown("<PrTimelin />"), ("PrTimelin".to_string(), 0));
        assert_eq!(
            unknown("<Poster>\n\nText.\n\n</Poster>"),
            ("Poster".to_string(), 1)
        );
        assert_eq!(components("<br /> <kbd>A</kbd>"), []);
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

    /// It is published, and compared with what was published before. So a component adds nothing
    /// to it, and what it holds is there as it would be without the tags.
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
