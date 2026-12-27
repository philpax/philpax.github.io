//! The text of a page. [`prepare`] looks up whatever a content tree refers to, and gives a [`Text`]
//! that can be shown without asking for anything. A view can't show any other text.

mod origin;
mod outline;
mod prepare;
mod render;

use std::sync::Arc;

use paxsite_syntax::Highlighted;

use crate::views::components::Ready;

pub use origin::{Origin, is_local_image};
pub use outline::OutlineEntry;
pub use prepare::{Loading, Picture, prepare, prepare_line};
pub use render::Rendering;

/// Text that is ready to be shown in one place: each of its links leads where it should from there.
#[derive(Default)]
pub struct Text(Vec<Piece>);

impl Text {
    /// Text without markup, for a line.
    pub fn plain(text: String) -> Self {
        Self(vec![Piece::Text(text)])
    }
}

/// A part of a text. In a line, such as a title, there are no blocks.
enum Piece {
    Text(String),
    Break,
    Rule,
    Strong(Vec<Piece>),
    Emphasis(Vec<Piece>),
    Delete(Vec<Piece>),
    /// A quote in a line.
    Quote(Vec<Piece>),
    Blockquote(Vec<Piece>),
    Paragraph(Vec<Piece>),
    Heading(Heading),
    List {
        is_ordered: bool,
        /// The first number, if it isn't 1.
        start: Option<u32>,
        items: Vec<Vec<Piece>>,
    },
    Table {
        head: Vec<Vec<Piece>>,
        /// Each has as many cells as the head.
        rows: Vec<Vec<Vec<Piece>>>,
    },
    InlineCode(Code),
    CodeBlock {
        language: String,
        code: Code,
    },
    Link {
        url: String,
        title: Option<String>,
        children: Vec<Piece>,
    },
    Image {
        picture: Picture,
        alt: String,
        title: Option<String>,
    },
    Video {
        url: String,
        alt: String,
    },
    Footnote {
        identifier: String,
        /// By the order in which the notes are first referred to.
        number: usize,
        note: Vec<Piece>,
    },
    /// HTML that can be parsed.
    Html(String),
    Component {
        component: Box<dyn Ready>,
        children: Vec<Piece>,
    },
}

struct Heading {
    /// 1 through 6.
    depth: u8,
    anchor: String,
    /// Without its markup.
    text: String,
    children: Vec<Piece>,
    contains_link: bool,
}

enum Code {
    Plain(String),
    Highlighted(Arc<Highlighted>),
}

#[cfg(test)]
mod tests;
