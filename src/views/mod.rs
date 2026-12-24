//! What each page looks like. A view is an ordinary function of what the page shows: it reads
//! nothing, and waits for nothing.

use chrono::{DateTime, Utc};
use paxhtml::bumpalo::Bump;

use crate::markdown;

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

impl ViewContext<'_> {
    /// Reports a document with no date to show or sort it by.
    pub fn missing_datetime(&self, document: &data::Summary) {
        let diagnostics = self.markdown.diagnostics;
        diagnostics.error(&document.source_path, "no datetime in the frontmatter");
    }
}
