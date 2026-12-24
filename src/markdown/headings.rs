//! Headings: their anchors, and a document's contents.

use std::iter::Peekable;

use paxhtml::{Element, bumpalo::Bump};
use paxsite_content::{
    md::{Node, plain_text},
    slugify,
};

use super::{Context, Mode, Origin, convert::Converter};

/// A heading in the contents of a document.
pub struct OutlineEntry<'a> {
    /// The heading's anchor.
    pub id: String,
    pub text: String,
    /// The heading, without anything that can't be in a link to it.
    pub element: Element<'a>,
    /// The headings of the sections inside its own.
    pub children: Vec<OutlineEntry<'a>>,
}

/// The headings of a document, nested by their levels.
pub fn outline<'a>(
    bump: &'a Bump,
    context: Context<'a>,
    root: &Node,
    origin: Origin,
) -> Vec<OutlineEntry<'a>> {
    let mut converter = Converter::new(bump, context, root, origin, Mode::Contents);
    let headings = root.descendants().filter_map(|node| {
        let Node::Heading(heading) = node else {
            return None;
        };
        let entry = OutlineEntry {
            id: heading_id(node),
            text: plain_text(node),
            element: converter.convert(node),
            children: vec![],
        };
        Some((heading.depth, entry))
    });
    nested(&mut headings.peekable(), 0)
}

/// The anchor of every heading of a document.
pub fn anchors(root: &Node) -> impl Iterator<Item = String> {
    let headings = root.descendants();
    headings
        .filter(|node| matches!(node, Node::Heading(_)))
        .map(heading_id)
}

/// The anchor of a heading: its text as a slug.
pub(super) fn heading_id(heading: &Node) -> String {
    slugify(&plain_text(heading))
}

// --- Private implementation details ---

/// The next of `headings`, as long as they are deeper than `depth`, each with those inside it.
fn nested<'a>(
    headings: &mut Peekable<impl Iterator<Item = (u8, OutlineEntry<'a>)>>,
    depth: u8,
) -> Vec<OutlineEntry<'a>> {
    let mut entries = vec![];
    while let Some((depth, mut entry)) = headings.next_if(|(deeper, _)| *deeper > depth) {
        entry.children = nested(headings, depth);
        entries.push(entry);
    }
    entries
}

#[cfg(test)]
mod tests {
    use paxsite_content::parse_markdown;

    use super::*;
    use crate::markdown::{
        Resolved,
        testing::{origin, with_context},
    };

    /// The HTML of the first entry in a document's contents, which has no errors.
    fn first_entry(markdown: &str) -> String {
        let root = parse_markdown(markdown);
        let (html, problems) = with_context(&Resolved::default(), |bump, context| {
            outline(bump, context, &root, origin()).remove(0).element
        });
        assert_eq!(problems, [""; 0]);
        html.trim().to_string()
    }

    #[test]
    fn headings_nest_by_level() {
        fn text(entries: &[OutlineEntry]) -> String {
            entries
                .iter()
                .map(|entry| format!("{}({})", entry.text, text(&entry.children)))
                .collect()
        }
        for (markdown, expected) in [
            ("# a\n## b\n### c\n## d\n# e", "a(b(c())d())e()"),
            ("### a\n# b\n### c\n## d", "a()b(c()d())"),
        ] {
            let root = parse_markdown(markdown);
            with_context(&Resolved::default(), |bump, context| {
                assert_eq!(text(&outline(bump, context, &root, origin())), expected);
                Element::Empty
            });
        }
    }

    #[test]
    fn an_entry_has_nothing_that_belongs_to_the_heading_alone() {
        for (heading, expected) in [
            ("One[^a]", "One"),
            ("[One](/blog/) *more*", "One <em>more</em>"),
            ("One ![of these](a.png)", "One of these"),
            ("One <PrTimeline />", "One "),
        ] {
            let html = first_entry(&format!("# {heading}\n\nText.\n\n[^a]: Note."));
            assert_eq!(html, expected.trim(), "{heading}");
        }
        let html = first_entry(
            "# [One](https://github.com/a/b/pull/1) <PrMeta date=\"2025-01-02\" add=3 />",
        );
        assert!(html.starts_with("One <span class=\"prmeta\">("), "{html}");
        assert!(html.contains("2025-01-02") && html.contains("+3"), "{html}");
        assert!(!html.contains("<a ") && !html.contains(" id="), "{html}");
    }
}
