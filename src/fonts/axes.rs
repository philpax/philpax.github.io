//! Sets where an instance of a variable font is on its axes, with HarfBuzz.

use hb_subset::{Blob, FontFace, SubsetInput, Tag, sys};
use serde::{Deserialize, Serialize};

/// How an instance is set on one axis, named by its tag.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum Axis {
    /// Fixed at a value.
    Pin([u8; 4], f32),
    /// Fixed at the font's default.
    Default([u8; 4]),
    /// Narrowed to a range.
    Range([u8; 4], f32, f32),
}

/// Has `input` set `axes` of `font`. Any other keeps its full range.
pub fn set(input: &SubsetInput, font: &FontFace<'_>, axes: &[Axis]) -> anyhow::Result<()> {
    for axis in axes {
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
    Ok(())
}

/// A font pinned on every axis, all glyphs kept, as TTF; for renderers that can't vary axes
/// (the preview images). `axes` must name every axis the font has: a value, or `None` for the
/// default.
pub fn static_instance(source: &[u8], axes: &[(&[u8; 4], Option<f32>)]) -> anyhow::Result<Vec<u8>> {
    let font = FontFace::new(Blob::from_bytes(source)?)?;
    let input = SubsetInput::new()?;
    // SAFETY: the input is live for the call.
    unsafe { sys::hb_subset_input_keep_everything(input.as_raw()) };
    let axes = axes.iter().map(|&(tag, value)| match value {
        Some(value) => Axis::Pin(*tag, value),
        None => Axis::Default(*tag),
    });
    set(&input, &font, &axes.collect::<Vec<_>>())?;
    let instance = input.subset_font(&font)?;
    Ok(instance.underlying_blob().to_vec())
}
