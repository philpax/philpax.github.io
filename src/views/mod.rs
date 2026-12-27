//! What each page looks like. A view is an ordinary function of what the page shows, which is a type
//! in the same file: it reads nothing, and waits for nothing. Beside it is what loads that.

use chrono::{DateTime, Utc};
use paxhtml::bumpalo::Bump;

pub mod components;
pub mod document;
pub mod feed;
pub mod frame;
pub mod frontpage;
pub mod listings;
pub mod loads;
pub mod not_found;
pub mod notes;
pub mod page;
pub mod posts;
pub mod tags;
#[cfg(test)]
pub mod testing;
pub mod tree;

#[derive(Copy, Clone)]
pub struct ViewContext<'a> {
    pub bump: &'a Bump,
    /// When the site's sources were last committed.
    pub generation_date: DateTime<Utc>,
}
