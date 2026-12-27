//! The syntax tree that Markdown is parsed into, and its plain text. That is published, so the
//! site and the CLI have to agree on it.

mod component;

use std::collections::HashSet;

use comrak::{
    Arena,
    nodes::{AstNode, ListType, NodeValue},
};

pub use component::{Component, PrMeta};
use paxhtml::util::slugify;

/// A Markdown syntax tree, holding only what the site renders.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Node {
    Root(Root),
    Heading(Heading),
    Text(Text),
    Paragraph(Paragraph),
    Strong(Strong),
    Emphasis(Emphasis),
    Delete(Delete),
    List(List),
    ListItem(ListItem),
    Code(Code),
    Blockquote(Blockquote),
    Break,
    InlineCode(InlineCode),
    Image(Image),
    Link(Link),
    /// HTML that isn't a component's.
    Html(Html),
    Component(Component),
    FootnoteReference(FootnoteReference),
    FootnoteDefinition(FootnoteDefinition),
    Table(Table),
    TableRow(TableRow),
    TableCell(TableCell),
    ThematicBreak,
}

macro_rules! nodes {
    ($($(#[$doc:meta])* $name:ident { $($(#[$field_doc:meta])* $field:ident: $ty:ty),* $(,)? })*) => {
        $(
            $(#[$doc])*
            #[derive(Debug, Clone, PartialEq, Eq, Hash)]
            pub struct $name { $($(#[$field_doc])* pub $field: $ty),* }
        )*
    };
}

nodes! {
    Root { children: Vec<Node> }
    Heading { children: Vec<Node>, /** 1 through 6. */ depth: u8 }
    Text { value: String }
    Paragraph { children: Vec<Node> }
    Strong { children: Vec<Node> }
    Emphasis { children: Vec<Node> }
    Delete { children: Vec<Node> }
    List { children: Vec<Node>, ordered: bool, /** The first number of an ordered list. */ start: Option<u32> }
    ListItem { children: Vec<Node> }
    Code { value: String, lang: Option<String> }
    Blockquote { children: Vec<Node> }
    InlineCode { value: String }
    Image { alt: String, url: String, title: Option<String> }
    Link { children: Vec<Node>, url: String, title: Option<String> }
    Html { value: String }
    FootnoteReference { identifier: String }
    FootnoteDefinition { children: Vec<Node>, identifier: String }
    Table { children: Vec<Node> }
    TableRow { children: Vec<Node> }
    TableCell { children: Vec<Node> }
}

impl Node {
    pub fn children(&self) -> &[Node] {
        match self {
            Node::Root(n) => &n.children,
            Node::Heading(n) => &n.children,
            Node::Paragraph(n) => &n.children,
            Node::Strong(n) => &n.children,
            Node::Emphasis(n) => &n.children,
            Node::Delete(n) => &n.children,
            Node::List(n) => &n.children,
            Node::ListItem(n) => &n.children,
            Node::Blockquote(n) => &n.children,
            Node::Link(n) => &n.children,
            Node::FootnoteDefinition(n) => &n.children,
            Node::Table(n) => &n.children,
            Node::TableRow(n) => &n.children,
            Node::TableCell(n) => &n.children,
            Node::Component(n) => n.children(),
            Node::Text(_)
            | Node::Code(_)
            | Node::Break
            | Node::InlineCode(_)
            | Node::Image(_)
            | Node::Html(_)
            | Node::FootnoteReference(_)
            | Node::ThematicBreak => &[],
        }
    }

    /// This node and everything inside it, in source order.
    pub fn descendants(&self) -> impl Iterator<Item = &Node> {
        let mut next = vec![self];
        std::iter::from_fn(move || {
            let node = next.pop()?;
            next.extend(node.children().iter().rev());
            Some(node)
        })
    }
}

impl Code {
    pub fn language(&self) -> Option<&str> {
        self.lang
            .as_deref()
            .map(str::trim)
            .filter(|l| !l.is_empty())
    }
}

/// Parses GitHub-flavoured Markdown with footnotes. Any text parses.
pub fn parse_markdown(md: &str) -> Node {
    let arena = Arena::new();
    let mut options = comrak::Options::default();
    options.extension.strikethrough = true;
    options.extension.table = true;
    options.extension.autolink = true;
    options.extension.tasklist = true;
    options.extension.footnotes = true;
    // Otherwise definitions move to the end and unreferenced ones are dropped, which would
    // change the plain text.
    options.parse.leave_footnote_definitions = true;
    Node::Root(Root {
        children: convert_children(comrak::parse_document(&arena, md, &options)),
    })
}

/// Renders Markdown to plain text, which is the `textContent` of a `site.standard.document`. Code
/// blocks, images and HTML are left out.
pub fn markdown_to_plaintext(md: &str) -> String {
    plain_text(&parse_markdown(md))
}

/// The plain text of a syntax tree: blocks are separated by newlines, and headings by a blank
/// line before them.
pub fn plain_text(node: &Node) -> String {
    inner_text(node, None).trim().to_string()
}

/// The first sentence of the opening top-level paragraph, or the whole paragraph
/// if it has no full stop. The result is plain text with normalized whitespace.
pub fn note_excerpt(description: &Node) -> Option<String> {
    let paragraph = opening_paragraph(description.children())?;
    let text = inner_text(paragraph, None);
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if text.is_empty() {
        return None;
    }
    let end = text
        .char_indices()
        .find_map(|(index, character)| {
            (character == '.'
                && text[index + 1..]
                    .chars()
                    .next()
                    .is_none_or(char::is_whitespace))
            .then_some(index + 1)
        })
        .unwrap_or(text.len());
    Some(text[..end].to_string())
}

/// The text inside a node. Nodes that `ignore_node` matches are left out with all that is in them,
/// such as footnote definitions.
pub fn inner_text(node: &Node, ignore_node: Option<fn(&Node) -> bool>) -> String {
    let mut text = String::new();
    write_inner_text(node, ignore_node, &mut text);
    text
}

/// The anchor of each heading in a document: its text as a slug, and a number if an earlier one
/// has the same.
#[derive(Default)]
pub struct Anchors<'d>(Vec<(&'d Node, String)>);

impl<'d> Anchors<'d> {
    pub fn of(root: &'d Node) -> Self {
        let headings = root.descendants();
        let headings = headings.filter(|node| matches!(node, Node::Heading(_)));
        let mut taken = HashSet::new();
        let anchors = headings.map(|heading| {
            let slug = slugify(&plain_text(heading));
            let mut anchor = slug.clone();
            let mut number = 2;
            while !taken.insert(anchor.clone()) {
                anchor = format!("{slug}-{number}");
                number += 1;
            }
            (heading, anchor)
        });
        Self(anchors.collect())
    }

    /// `heading` must be from the tree that these anchors were made of: nodes are compared by
    /// address.
    pub fn get(&self, heading: &Node) -> &str {
        let mut anchors = self.0.iter();
        let anchor = anchors.find(|(node, _)| std::ptr::eq(*node, heading));
        anchor.map_or("", |(_, anchor)| anchor)
    }

    pub fn into_all(self) -> impl Iterator<Item = String> {
        self.0.into_iter().map(|(_, anchor)| anchor)
    }
}

// --- Private implementation details ---

/// The first paragraph that isn't inside another block, though it can be a component's.
fn opening_paragraph(nodes: &[Node]) -> Option<&Node> {
    nodes.iter().find_map(|node| match node {
        Node::Paragraph(_) => Some(node),
        Node::Component(component) => opening_paragraph(component.children()),
        _ => None,
    })
}

fn write_inner_text(node: &Node, ignore_node: Option<fn(&Node) -> bool>, text: &mut String) {
    if ignore_node.is_some_and(|ignore_node| ignore_node(node)) {
        return;
    }
    match node {
        Node::Text(node) => text.push_str(&node.value),
        Node::InlineCode(code) => text.push_str(&code.value),
        Node::Break => text.push('\n'),
        _ => {
            if matches!(node, Node::Heading(_)) {
                text.push('\n');
            }
            for child in node.children() {
                write_inner_text(child, ignore_node, text);
            }
            if matches!(
                node,
                Node::Paragraph(_) | Node::Heading(_) | Node::Blockquote(_)
            ) {
                text.push('\n');
            }
        }
    }
}

/// A node's children, with their components, and with adjacent text joined: `paxhtml` leaves out a
/// text that is only the break between two lines.
fn convert_children<'a>(node: &'a AstNode<'a>) -> Vec<Node> {
    let mut children = Vec::new();
    for child in node.children() {
        match (convert(child), children.last_mut()) {
            (Some(Node::Text(text)), Some(Node::Text(previous))) => {
                previous.value.push_str(&text.value);
            }
            (Some(child), _) => children.push(child),
            (None, _) => {}
        }
    }
    component::with_components(children)
}

/// `None` for the syntax of extensions that aren't enabled.
fn convert<'a>(node: &'a AstNode<'a>) -> Option<Node> {
    let children = || convert_children(node);
    let title = |title: &str| (!title.is_empty()).then(|| title.to_string());
    let text = |value: &str| {
        Node::Text(Text {
            value: value.to_string(),
        })
    };
    Some(match &node.data.borrow().value {
        NodeValue::Document => Node::Root(Root {
            children: children(),
        }),
        NodeValue::Heading(heading) => Node::Heading(Heading {
            children: children(),
            depth: heading.level,
        }),
        NodeValue::Text(value) => text(value),
        NodeValue::SoftBreak => text("\n"),
        NodeValue::Paragraph => Node::Paragraph(Paragraph {
            children: children(),
        }),
        NodeValue::Strong(_) => Node::Strong(Strong {
            children: children(),
        }),
        NodeValue::Emph(_) => Node::Emphasis(Emphasis {
            children: children(),
        }),
        NodeValue::Strikethrough(_) => Node::Delete(Delete {
            children: children(),
        }),
        NodeValue::List(list) => {
            let ordered = list.list_type == ListType::Ordered;
            Node::List(List {
                children: children(),
                ordered,
                start: ordered.then_some(list.start as u32),
            })
        }
        NodeValue::Item(_) | NodeValue::TaskItem(_) => Node::ListItem(ListItem {
            children: children(),
        }),
        NodeValue::CodeBlock(code) => Node::Code(Code {
            value: code
                .literal
                .strip_suffix('\n')
                .unwrap_or(&code.literal)
                .to_string(),
            lang: code.info.split_whitespace().next().map(str::to_string),
        }),
        NodeValue::BlockQuote => Node::Blockquote(Blockquote {
            children: children(),
        }),
        NodeValue::LineBreak => Node::Break,
        NodeValue::Code(code) => Node::InlineCode(InlineCode {
            value: code.literal.clone(),
        }),
        NodeValue::Image(image) => Node::Image(Image {
            alt: children().iter().map(alt_text).collect(),
            url: image.url.clone(),
            title: title(&image.title),
        }),
        NodeValue::Link(link) => Node::Link(Link {
            children: children(),
            url: link.url.clone(),
            title: title(&link.title),
        }),
        NodeValue::HtmlBlock(html) => Node::Html(Html {
            value: html.literal.trim_end_matches('\n').to_string(),
        }),
        NodeValue::HtmlInline(html) => Node::Html(Html {
            value: html.clone(),
        }),
        NodeValue::FootnoteReference(reference) => Node::FootnoteReference(FootnoteReference {
            identifier: reference.name.to_lowercase(),
        }),
        NodeValue::FootnoteDefinition(definition) => Node::FootnoteDefinition(FootnoteDefinition {
            children: children(),
            identifier: definition.name.to_lowercase(),
        }),
        NodeValue::Table(_) => Node::Table(Table {
            children: children(),
        }),
        NodeValue::TableRow(_) => Node::TableRow(TableRow {
            children: children(),
        }),
        NodeValue::TableCell => Node::TableCell(TableCell {
            children: children(),
        }),
        NodeValue::ThematicBreak(_) => Node::ThematicBreak,
        _ => return None,
    })
}

/// An image's description, without the markup inside it.
fn alt_text(node: &Node) -> String {
    match node {
        Node::Text(text) => text.value.clone(),
        Node::InlineCode(code) => code.value.clone(),
        Node::Image(image) => image.alt.clone(),
        Node::Break => "\n".to_string(),
        _ => node.children().iter().map(alt_text).collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn note_excerpts_use_the_first_sentence_or_whole_first_paragraph() {
        for (markdown, expected) in [
            (
                "First sentence. Second sentence.\n\nAnother paragraph.",
                Some("First sentence."),
            ),
            (
                "A paragraph without a full stop\ncontinues here\n\nAnother paragraph.",
                Some("A paragraph without a full stop continues here"),
            ),
            (
                "[blackbird](https://github.com/philpax/blackbird) is a **music player**. More.",
                Some("blackbird is a music player."),
            ),
            (
                "genresin.space and llama.cpp are names. Another sentence.",
                Some("genresin.space and llama.cpp are names."),
            ),
            ("Café < & music. Second sentence.", Some("Café < & music.")),
            (
                "# Heading\n\nThe introduction. More.",
                Some("The introduction."),
            ),
            ("- A nested paragraph.", None),
            (
                "<CityPoster image=\"a.png\">\n\nA caption. More.\n\n</CityPoster>\n\nText.",
                Some("A caption."),
            ),
            ("# Heading only", None),
            ("", None),
        ] {
            assert_eq!(
                note_excerpt(&parse_markdown(markdown)).as_deref(),
                expected,
                "{markdown}"
            );
        }
    }

    #[test]
    fn headings_with_the_same_text_have_anchors_of_their_own() {
        let root = parse_markdown("# Same\n\n## Same 2\n\n# *Same*\n\n# Other\n\n# Same");
        let anchors: Vec<_> = Anchors::of(&root).into_all().collect();
        assert_eq!(anchors, ["same", "same-2", "same-3", "other", "same-4"]);
    }

    #[test]
    fn hard_line_breaks_separate_words() {
        for source in [
            "First line  \ncontinues here.",
            "First line\\\ncontinues here.",
        ] {
            assert_eq!(markdown_to_plaintext(source), "First line\ncontinues here.");
        }
    }

    #[test]
    fn footnote_definitions_keep_source_order() {
        let source = "One[^b].\n\n[^a]: Never referenced.\n\n[^b]: Referenced.\n\nTwo.";
        assert_eq!(
            markdown_to_plaintext(source),
            "One.\nNever referenced.\nReferenced.\nTwo."
        );
        let Node::Root(root) = parse_markdown(source) else {
            panic!("a document parses to a root");
        };
        let identifiers: Vec<_> = root
            .children
            .iter()
            .filter_map(|node| match node {
                Node::FootnoteDefinition(definition) => Some(definition.identifier.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(identifiers, ["a", "b"]);
    }

    #[test]
    fn bare_urls_are_links() {
        let root = parse_markdown("See https://example.com/a?b=c for more.");
        let Node::Link(link) = &root.children()[0].children()[1] else {
            panic!("{root:?}");
        };
        assert_eq!(link.url, "https://example.com/a?b=c");
        assert_eq!(
            inner_text(&root, None).trim(),
            "See https://example.com/a?b=c for more."
        );
    }

    /// comrak gives each line and the breaks between them as separate text.
    #[test]
    fn adjacent_text_is_joined() {
        assert_eq!(
            parse_markdown("One\ntwo\nthree.").children()[0].children(),
            [Node::Text(Text {
                value: "One\ntwo\nthree.".into()
            })]
        );
    }

    #[test]
    fn undefined_footnote_reference_stays_text() {
        let root = parse_markdown("Broken[^x] reference.");
        assert_eq!(
            root.children()[0].children(),
            [Node::Text(Text {
                value: "Broken[^x] reference.".into()
            })]
        );
    }
}
