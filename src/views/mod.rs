//! What each page looks like. A view is an ordinary function of what the page shows: it reads
//! nothing, and waits for nothing.

use std::path::Path;

use chrono::{DateTime, Utc};
use paxhtml::{Element, bumpalo::Bump};
use paxsite_content::md::Node;

use crate::markdown::{self, Mode, Origin};

pub mod components;
pub mod credits;
pub mod data;
pub mod document;
pub mod feed;
pub mod frontpage;
pub mod listings;
pub mod not_found;
pub mod notes;
pub mod page;
pub mod stream;
pub mod tags;
#[cfg(test)]
pub mod testing;

/// What every view has to hand during one render.
#[derive(Copy, Clone)]
pub struct ViewContext<'a> {
    pub bump: &'a Bump,
    /// For the page's Markdown. A view reports what it finds itself there, too.
    pub markdown: markdown::Context<'a>,
    /// When the site's sources were last committed.
    pub generation_date: DateTime<Utc>,
}

impl<'a> ViewContext<'a> {
    /// All of the Markdown in the file at `source_path`, on its own page. It goes in a `.prose`
    /// element.
    pub fn document(self, root: &Node, source_path: &Path) -> Element<'a> {
        let origin = Origin::own_page(source_path);
        markdown::render(self.bump, self.markdown, root, origin, Mode::Blocks)
    }

    /// A line of Markdown from the file at `source_path`, on any page and without a paragraph: a
    /// title, a short description, or that of a tag.
    pub fn line(self, markdown: &Node, source_path: &Path) -> Element<'a> {
        let origin = Origin::any_page(source_path);
        markdown::render(self.bump, self.markdown, markdown, origin, Mode::Inline)
    }
}
