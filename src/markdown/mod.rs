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

pub use headings::{Anchors, OutlineEntry, outline};
pub use resolved::{Code, Embed, Highlighted, Needs, Reference, Resolved};
pub use urls::{Origin, Url};

#[derive(Clone, Copy)]
pub struct Context<'a> {
    pub diagnostics: &'a Diagnostics,
    pub resolved: &'a Resolved,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// The body of a document. Each heading and what follows it, up to the next heading at its
    /// level or above, is a `<section>`, so the markup nests as the outline does. The caller puts
    /// it in a `.prose` element. Components that are blocks sit in it where they're written, and
    /// are kept from prose styles by their `.embed` class.
    Blocks,
    /// Part of a line: a title, a description or a footnote. Headings, paragraphs and tables are
    /// reduced to their contents, since any of them would end the `<p>` around it. A component that
    /// is a block is an error.
    Inline,
    /// An entry in a document's contents, which is a link. It is like `Inline`, but has no
    /// links, footnotes or anchors, and leaves out components that are blocks.
    Contents,
}

/// `root` must be the whole document or line, since footnotes, anchors and the timeline of pull
/// requests depend on all of it.
pub fn render<'a>(
    bump: &'a Bump,
    context: Context<'a>,
    root: &Node,
    origin: Origin,
    mode: Mode,
) -> Element<'a> {
    Converter::new(bump, context, root, origin, mode).convert_root()
}
