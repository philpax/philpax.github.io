//! Subsets and instances a face with HarfBuzz, and packs it as WOFF2.

use hb_subset::{Blob, FontFace, SubsetInput, Tag, sys};

use super::{Axis, Face};

/// Cuts `face` to `characters`, from its original in `source`, as WOFF2.
pub fn cut(face: &Face, source: &[u8], characters: &str) -> anyhow::Result<Vec<u8>> {
    let ttf = instance_and_subset(face, source, characters)?;
    Ok(ttf2woff2::encode(
        &ttf,
        ttf2woff2::BrotliQuality::from(WOFF2_QUALITY),
    )?)
}

/// Like [`cut`], as TTF.
pub fn instance_and_subset(
    face: &Face,
    source: &[u8],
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

    for axis in face.axes {
        // SAFETY: both pointers are live for the call; HarfBuzz copies what it needs.
        let ok = unsafe {
            match *axis {
                Axis::Pin(tag, value) => sys::hb_subset_input_pin_axis_location(
                    input.as_raw(),
                    font.as_raw(),
                    Tag::new(tag).into(),
                    value,
                ),
                Axis::Default(tag) => sys::hb_subset_input_pin_axis_to_default(
                    input.as_raw(),
                    font.as_raw(),
                    Tag::new(tag).into(),
                ),
                Axis::Range(tag, min, max) => sys::hb_subset_input_set_axis_range(
                    input.as_raw(),
                    font.as_raw(),
                    Tag::new(tag).into(),
                    min,
                    max,
                    f32::NAN,
                ),
            }
        };
        anyhow::ensure!(ok != 0, "the font has no axis to set as {axis:?}");
    }

    let subset = input.subset_font(&font)?;
    Ok(subset.underlying_blob().to_vec())
}

/// A font pinned on every axis, all glyphs kept, as TTF; for renderers that can't vary axes
/// (the preview images). `axes` must name every axis the font has: a value, or `None` for the
/// default.
pub fn static_instance(source: &[u8], axes: &[(&[u8; 4], Option<f32>)]) -> anyhow::Result<Vec<u8>> {
    let font = FontFace::new(Blob::from_bytes(source)?)?;
    let input = SubsetInput::new()?;
    // SAFETY: the input is live for the call.
    unsafe { sys::hb_subset_input_keep_everything(input.as_raw()) };
    for &(tag, value) in axes {
        // SAFETY: both pointers are live for the call; HarfBuzz copies what it needs.
        let ok = unsafe {
            match value {
                Some(value) => sys::hb_subset_input_pin_axis_location(
                    input.as_raw(),
                    font.as_raw(),
                    Tag::new(tag).into(),
                    value,
                ),
                None => sys::hb_subset_input_pin_axis_to_default(
                    input.as_raw(),
                    font.as_raw(),
                    Tag::new(tag).into(),
                ),
            }
        };
        anyhow::ensure!(ok != 0, "the font has no {:?} axis", Tag::new(tag));
    }
    let instance = input.subset_font(&font)?;
    Ok(instance.underlying_blob().to_vec())
}

// --- Private implementation details ---

/// Brotli's best; the cache makes the time a one-off.
const WOFF2_QUALITY: u8 = 11;

/// Layout features kept beyond HarfBuzz's defaults: the sheet's `tabular-nums`.
const EXTRA_FEATURES: &[&[u8; 4]] = &[b"tnum"];
