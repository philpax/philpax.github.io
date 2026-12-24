//! Renders Markdown as HTML.
//!
//! A page first adds the Markdown that it shows to a [`Needs`] and looks up what that refers to,
//! which gives a [`Resolved`]. [`render`] then reads nothing itself.
//!
//! To add a component, add it to [`Component`](paxsite_content::md::Component). The compiler then
//! asks what it needs in `resolved.rs`, and for its HTML in `components/`.

mod components;
mod convert;
mod footnotes;
mod headings;
mod resolved;
#[cfg(test)]
mod testing;
mod urls;

use paxhtml::{Element, bumpalo::Bump};
use paxsite_content::md::Node;

use crate::diagnostics::Diagnostics;
use convert::Converter;

pub use headings::{OutlineEntry, anchors, outline};
pub use resolved::{Code, Embed, Highlighted, Needs, Reference, Resolved};
pub use urls::{Origin, Url};

/// What Markdown is rendered with.
#[derive(Clone, Copy)]
pub struct Context<'a> {
    /// Takes what is found to be wrong with it.
    pub diagnostics: &'a Diagnostics,
    /// Everything outside the Markdown that it refers to.
    pub resolved: &'a Resolved,
}

/// What Markdown is rendered as.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// The body of a document. Each heading and what follows it, up to the next heading at its
    /// level or above, is a `<section>`, so the markup nests as the outline does. The caller puts
    /// it in a `.prose` element. Components that are blocks sit in it where they're written, and
    /// are kept from prose styles by their `.embed` class.
    Blocks,
    /// Part of a line: a title, a description or a footnote. Headings, paragraphs and tables are
    /// only what they hold, since any of them would end the `<p>` around it. A component that is
    /// a block is an error.
    Inline,
    /// An entry in a document's contents, which is a link. It is like `Inline`, but has no
    /// links, footnotes or anchors, and leaves out components that are blocks.
    Contents,
}

/// Renders `root`, which is all there is of a document or a line.
pub fn render<'a>(
    bump: &'a Bump,
    context: Context<'a>,
    root: &Node,
    origin: Origin,
    mode: Mode,
) -> Element<'a> {
    Converter::new(bump, context, root, origin, mode).convert_root()
}
