//! The text of a document as a tree, whatever it was written in, and the plain text of that. The
//! plain text is published, so the site and paxsite-cli have to agree on it.

use std::collections::HashSet;

use crate::{Component, slugify};

/// A part of a text, holding only what the site renders.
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
    /// The tag of a component that can't be read, and why.
    Mistake(Mistake),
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
    Mistake { reason: String }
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
            Node::Component(n) => n.children.as_deref().unwrap_or_default(),
            Node::Text(_)
            | Node::Code(_)
            | Node::Break
            | Node::InlineCode(_)
            | Node::Image(_)
            | Node::Html(_)
            | Node::Mistake(_)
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
pub struct Anchors<'d>(Vec<Anchor<'d>>);

struct Anchor<'d> {
    heading: &'d Node,
    name: String,
}

impl<'d> Anchors<'d> {
    pub fn of(root: &'d Node) -> Self {
        let headings = root.descendants();
        let headings = headings.filter(|node| matches!(node, Node::Heading(_)));
        let mut taken = HashSet::new();
        let anchors = headings.map(|heading| {
            let slug = slugify(&plain_text(heading));
            let mut name = slug.clone();
            let mut number = 2;
            while !taken.insert(name.clone()) {
                name = format!("{slug}-{number}");
                number += 1;
            }
            Anchor { heading, name }
        });
        Self(anchors.collect())
    }

    /// `heading` must be from the tree that these anchors were made of: nodes are compared by
    /// address.
    pub fn get(&self, heading: &Node) -> &str {
        let mut anchors = self.0.iter();
        let anchor = anchors.find(|anchor| std::ptr::eq(anchor.heading, heading));
        anchor.map_or("", |anchor| &anchor.name)
    }

    pub fn into_all(self) -> impl Iterator<Item = String> {
        self.0.into_iter().map(|anchor| anchor.name)
    }
}

// --- Private implementation details ---

/// The first paragraph that isn't inside another block, though it can be a component's.
fn opening_paragraph(nodes: &[Node]) -> Option<&Node> {
    nodes.iter().find_map(|node| match node {
        Node::Paragraph(_) => Some(node),
        Node::Component(_) => opening_paragraph(node.children()),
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
