//! The headings of a text, for the contents of its page.

use std::iter::Peekable;

use paxhtml::{Element, bumpalo::Bump};

use super::{Heading, Piece, Rendering, Text};

pub struct OutlineEntry<'a> {
    pub id: String,
    pub text: String,
    /// The heading, without anything that can't be in a link to it.
    pub element: Element<'a>,
    pub children: Vec<OutlineEntry<'a>>,
}

impl Text {
    /// The headings, nested by their levels.
    pub fn outline<'a>(&self, bump: &'a Bump) -> Vec<OutlineEntry<'a>> {
        let mut headings = Vec::new();
        add_headings(&self.0, &mut headings);
        let rendering = Rendering {
            bump,
            is_entry: true,
        };
        let entries = headings.into_iter().map(|heading| {
            let entry = OutlineEntry {
                id: heading.anchor.clone(),
                text: heading.text.clone(),
                element: rendering.pieces(&heading.children),
                children: vec![],
            };
            (heading.depth, entry)
        });
        nested(&mut entries.peekable(), 0)
    }
}

// --- Private implementation details ---

/// Adds the headings in `pieces` at any depth, in order.
fn add_headings<'p>(pieces: &'p [Piece], headings: &mut Vec<&'p Heading>) {
    for piece in pieces {
        match piece {
            Piece::Heading(heading) => headings.push(heading),
            Piece::Blockquote(children) | Piece::Component { children, .. } => {
                add_headings(children, headings);
            }
            Piece::List { items, .. } => {
                items.iter().for_each(|item| add_headings(item, headings));
            }
            // These only hold parts of a line.
            Piece::Text(_)
            | Piece::Break
            | Piece::Rule
            | Piece::Strong(_)
            | Piece::Emphasis(_)
            | Piece::Delete(_)
            | Piece::Quote(_)
            | Piece::Paragraph(_)
            | Piece::Table { .. }
            | Piece::InlineCode(_)
            | Piece::CodeBlock { .. }
            | Piece::Link { .. }
            | Piece::Image { .. }
            | Piece::Video { .. }
            | Piece::Footnote { .. }
            | Piece::Html(_) => {}
        }
    }
}

/// Takes headings while they are deeper than `depth`, and nests under each the deeper ones that
/// follow it.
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
