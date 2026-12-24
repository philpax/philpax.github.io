//! Cuts a font to some characters with HarfBuzz, and packs it as WOFF2.

use hb_subset::{Blob, FontFace, SubsetInput, Tag};

use super::axes::{self, Axis};

/// Cuts the font in `source` to `characters` and sets its `axes`, as WOFF2.
pub fn cut(source: &[u8], axes: &[Axis], characters: &str) -> anyhow::Result<Vec<u8>> {
    let ttf = instance_and_subset(source, axes, characters)?;
    Ok(ttf2woff2::encode(
        &ttf,
        ttf2woff2::BrotliQuality::from(WOFF2_QUALITY),
    )?)
}

/// Like [`cut`], as TTF.
pub fn instance_and_subset(
    source: &[u8],
    axes: &[Axis],
    characters: &str,
) -> anyhow::Result<Vec<u8>> {
    let font = FontFace::new(Blob::from_bytes(source)?)?;
    let mut input = SubsetInput::new()?;
    {
        let mut unicodes = input.unicode_set();
        for c in characters.chars() {
            unicodes.insert(c);
        }
    }
    {
        let mut features = input.layout_feature_tag_set();
        for tag in EXTRA_FEATURES {
            features.insert(Tag::new(*tag));
        }
    }
    axes::set(&input, &font, axes)?;
    let subset = input.subset_font(&font)?;
    Ok(subset.underlying_blob().to_vec())
}

// --- Private implementation details ---

/// Brotli's best; the cache makes the time a one-off.
const WOFF2_QUALITY: u8 = 11;

/// Layout features kept beyond HarfBuzz's defaults: the sheet's `tabular-nums`.
const EXTRA_FEATURES: &[&[u8; 4]] = &[b"tnum"];
