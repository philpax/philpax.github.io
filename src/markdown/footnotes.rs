//! Footnotes, which are drawn beside their markers rather than where they are defined.

use std::collections::HashMap;

use paxhtml::{Element, html};
use paxsite_content::md::Node;

use super::{
    Mode,
    components::{Footnote, FootnoteProps},
    convert::Converter,
};

/// The footnotes of a document, and how far rendering has got with them.
#[derive(Default)]
pub struct Footnotes<'d> {
    definitions: HashMap<&'d str, &'d [Node]>,
    /// In order of first reference, from 1.
    numbers: HashMap<&'d str, usize>,
    /// The notes being rendered, outermost first, to find one that contains itself.
    open: Vec<&'d str>,
}

impl<'d> Footnotes<'d> {
    pub fn of(root: &'d Node) -> Self {
        let definitions = root.descendants().filter_map(|node| match node {
            Node::FootnoteDefinition(note) => Some((&*note.identifier, &*note.children)),
            _ => None,
        });
        Self {
            definitions: definitions.collect(),
            ..Default::default()
        }
    }
}

impl<'a, 'd> Converter<'a, 'd> {
    /// Renders the note itself beside its marker. It opens via `:target` without script,
    /// and floats into the margin where there's room.
    pub fn convert_footnote_reference(&mut self, identifier: &'d str) -> Element<'a> {
        if self.mode == Mode::Contents {
            return Element::Empty;
        }
        let Some(&definition) = self.footnotes.definitions.get(identifier) else {
            return self.broken_footnote(identifier, "definition not found");
        };
        if self.footnotes.open.contains(&identifier) {
            return self.broken_footnote(identifier, "the note refers to itself");
        }
        let next = self.footnotes.numbers.len() + 1;
        let number = *self.footnotes.numbers.entry(identifier).or_insert(next);

        self.footnotes.open.push(identifier);
        let mode = std::mem::replace(&mut self.mode, Mode::Inline);
        let note = self.convert_many(definition);
        self.mode = mode;
        self.footnotes.open.pop();

        html! { in self.bump;
            <Footnote identifier={identifier} number={number}>{note}</Footnote>
        }
    }

    /// Reports the `[^ident]`s left in the text. The Markdown parser keeps a reference as plain
    /// text, rather than a `Node::FootnoteReference`, if it finds no definition. A document is
    /// parsed in two parts, so a definition in the other part isn't found either.
    pub fn report_broken_footnotes(&self) {
        for node in self.root.descendants() {
            let Node::Text(text) = node else { continue };
            for identifier in scan_footnote_refs(&text.value) {
                let identifier_in_tree = identifier.to_lowercase();
                let is_defined = (self.footnotes.definitions).contains_key(&*identifier_in_tree);
                self.broken_footnote(
                    identifier,
                    match is_defined {
                        true => "the definition is on the other side of <!-- more -->",
                        false => "definition not found",
                    },
                );
            }
        }
    }

    fn broken_footnote(&self, identifier: &str, why: &str) -> Element<'a> {
        self.error(format!(
            "broken footnote reference '[^{identifier}]': {why}"
        ))
    }
}

// --- Private implementation details ---

/// Scan a string for `[^ident]` footnote-reference patterns. Identifiers are
/// non-empty and may not contain whitespace; everything else (including `Code`
/// / `InlineCode` values) lives in non-`Text` nodes and is naturally skipped.
fn scan_footnote_refs(text: &str) -> Vec<&str> {
    let mut refs = Vec::new();
    let bytes = text.as_bytes();
    let mut i = 0;
    while i + 2 < bytes.len() {
        if bytes[i] == b'[' && bytes[i + 1] == b'^' {
            let start = i + 2;
            if let Some(rel) = bytes[start..].iter().position(|&b| b == b']') {
                let end = start + rel;
                let ident = &text[start..end];
                if !ident.is_empty() && !ident.chars().any(char::is_whitespace) {
                    refs.push(ident);
                }
                i = end + 1;
                continue;
            }
        }
        i += 1;
    }
    refs
}

#[cfg(test)]
mod tests {
    use paxsite_content::{
        md::{Node, Root},
        parse_markdown,
    };

    use crate::markdown::{
        Mode,
        testing::{convert, convert_with_problems, origin, render},
    };

    #[test]
    fn notes_that_contain_themselves_are_errors() {
        for markdown in [
            "One[^a].\n\n[^a]: See[^a].",
            "One[^a].\n\n[^a]: See[^b].\n\n[^b]: See[^a].",
        ] {
            let (html, problems) = convert_with_problems(markdown);
            assert_eq!(
                problems,
                ["error: broken footnote reference '[^a]': the note refers to itself"]
            );
            assert!(html.contains("See"), "{html}");
        }
        // The same note twice, side by side or one inside another, is fine.
        convert("One[^a][^b][^a].\n\n[^a]: Note.\n\n[^b]: See[^a] and[^a].");
    }

    #[test]
    fn a_note_split_by_the_separator_is_an_error() {
        let parts = ["Intro[^N].", "Body.\n\n[^n]: The note."].map(parse_markdown);
        let children = parts.iter().flat_map(Node::children).cloned().collect();
        let root = Node::Root(Root { children });
        let (_, problems) = render(&root, origin(), Mode::Blocks);
        assert_eq!(problems.len(), 1);
        assert!(problems[0].contains("other side of <!-- more -->"));
    }

    #[test]
    fn notes_are_beside_their_markers_and_numbered_by_first_reference() {
        let html = convert(
            r#"
Here is some text with a footnote[^note1] and another[^note2].

[^note1]: This is the first footnote.
[^note2]: This is the second footnote.
"#,
        );
        assert!(html.contains(
            r##"<span class="fn"><a class="fn-mark" href="#fn-note1" role="doc-noteref" aria-label="Note 1">1</a><span class="fn-note" id="fn-note1" role="doc-footnote"><span class="fn-num" aria-hidden="true">1</span>This is the first footnote.</span></span>"##
        ));
        assert!(
            html.contains(r##"href="#fn-note2" role="doc-noteref" aria-label="Note 2">2</a>"##)
        );
        // No notes at the foot.
        assert_eq!(html.matches("This is the first footnote.").count(), 1);
    }

    #[test]
    fn a_note_inside_another_has_a_number_of_its_own() {
        let html = convert(
            "One[^a], two[^c], one[^a].\n\n[^a]: See[^b].\n\n[^b]: Inner.\n\n[^c]: Second.",
        );
        for (note, number) in [("a", 1), ("b", 2), ("c", 3)] {
            let marker =
                format!(r##"href="#fn-{note}" role="doc-noteref" aria-label="Note {number}""##);
            assert!(html.contains(&marker), "no {marker} in {html}");
        }
    }
}
