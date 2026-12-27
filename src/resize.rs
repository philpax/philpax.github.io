//! Makes images smaller: the site's icon, and the previews of large images.

use std::io::Cursor;

use image::{ImageFormat, imageops::FilterType};
use serde::Serialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Size {
    pub width: u32,
    pub height: u32,
}

/// The image in `source` at the largest size that fits in `within`, in its own proportions.
pub fn resized(source: &[u8], within: Size, format: ImageFormat) -> anyhow::Result<Vec<u8>> {
    let mut resized = Cursor::new(Vec::new());
    image::load_from_memory(source)?
        .resize(within.width, within.height, FilterType::Lanczos3)
        .write_to(&mut resized, format)?;
    Ok(resized.into_inner())
}
