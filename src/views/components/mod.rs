//! Components of the views alone.

mod document_meta;
mod notes_index;
mod tag;

pub use document_meta::*;
pub use notes_index::*;
pub use tag::*;

/// A `.stack`'s gap, from the spacing scale.
pub fn gap(step: &str) -> String {
    format!("--stack: var(--s-{step})")
}
