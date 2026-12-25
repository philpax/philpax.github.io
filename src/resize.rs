//! Makes images smaller: the site's icon, and the previews of large images.

use std::io::Cursor;

use image::{ImageFormat, imageops::FilterType};

use crate::artifacts;

/// A version for whatever is made with [`resized`].
pub fn version() -> String {
    let crates = ["image", "png", "zune-jpeg"];
    artifacts::version(&[include_str!("resize.rs")], &crates)
}

/// The image in `source` at the largest size that fits `width` and `height`, in its own
/// proportions.
pub fn resized(
    source: &[u8],
    (width, height): (u32, u32),
    format: ImageFormat,
) -> anyhow::Result<Vec<u8>> {
    let mut resized = Cursor::new(Vec::new());
    image::load_from_memory(source)?
        .resize(width, height, FilterType::Lanczos3)
        .write_to(&mut resized, format)?;
    Ok(resized.into_inner())
}
