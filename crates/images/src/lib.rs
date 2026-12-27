//! The images that are made for the site: those that other sites show for a link to a page, smaller
//! versions of large ones, and its icon.

pub mod icon;
pub mod previews;
mod resize;
pub mod share;

pub use resize::{Size, image_size};
