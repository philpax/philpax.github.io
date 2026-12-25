//! Components that only the views use.

mod document_meta;
mod notes_index;
mod tag;

pub use document_meta::*;
pub use notes_index::*;
pub use tag::*;

/// The style that sets a `.stack`'s gap to a step of the spacing scale, such as `2-5`.
pub fn gap(step: &str) -> String {
    format!("--stack: var(--s-{step})")
}
