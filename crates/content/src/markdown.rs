//! Reads Markdown into a [`Node`] tree.

use comrak::{
    Arena,
    nodes::{AstNode, ListType, NodeValue},
};

use crate::{
    component::with_components,
    tree::{
        Blockquote, Code, Delete, Emphasis, FootnoteDefinition, FootnoteReference, Heading, Html,
        Image, InlineCode, Link, List, ListItem, Node, Paragraph, Root, Strong, Table, TableCell,
        TableRow, Text, plain_text,
    },
};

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

// --- Private implementation details ---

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
    with_components(children)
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
    use crate::tree::{Anchors, note_excerpt};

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
            crate::tree::inner_text(&root, None).trim(),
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
