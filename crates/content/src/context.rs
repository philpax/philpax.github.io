//! What the queries here are told of the run.

use std::sync::Arc;

use chrono::{DateTime, Utc};
use paxsite_engine::Cx;

use crate::Repository;

/// An engine with queries of this crate has to be given one (see
/// [`Engine::with_context`](paxsite_engine::Engine::with_context)).
#[derive(Clone)]
pub struct Settings {
    /// Whether the site has drafts.
    pub drafts: bool,
    /// The time to give as the site's if it isn't in a repository.
    pub started: DateTime<Utc>,
    pub repository: Arc<dyn Repository>,
}

pub fn settings(cx: &Cx) -> &Settings {
    cx.context()
}
