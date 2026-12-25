//! The faces that previews are set in, and how text is measured and broken into lines.

use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

use anyhow::{Context as _, Result};
use paxsite_engine::Source;
use resvg::usvg::fontdb;

use crate::fonts;

/// The original of each face that previews use, from the site root.
pub fn paths() -> Vec<PathBuf> {
    [DISPLAY, UI, WORDMARK]
        .map(|(file, _)| Path::new(fonts::SOURCE_DIR).join(file))
        .to_vec()
}

/// The site's faces, pre-instanced at the weights used (the renderer can't
/// vary axes).
pub struct Fonts {
    pub display: Font,
    pub ui: Font,
    pub wordmark: Font,
}

pub struct Font {
    /// Family name in the renderer.
    pub family: String,
    data: Arc<Vec<u8>>,
}

impl Fonts {
    /// `sources` are the files at [`paths`], in the same order.
    pub fn load(db: &mut fontdb::Database, root: &Path, sources: &[Source]) -> Result<Self> {
        let [display, ui, wordmark] = sources else {
            anyhow::bail!("previews need three fonts, not {}", sources.len());
        };
        let mut load = |source: &Source, (_, axes): Instance| -> Result<Font> {
            let data = fonts::static_instance(&source.read(root)?, axes)
                .with_context(|| format!("failed to instance {:?}", source.path))?;
            let before = db.len();
            db.load_font_data(data.clone());
            let family = db
                .faces()
                .nth(before)
                .and_then(|face| face.families.first())
                .map(|(family, _)| family.clone())
                .with_context(|| format!("{:?} has no family name", source.path))?;
            Ok(Font {
                family,
                data: Arc::new(data),
            })
        };
        Ok(Self {
            display: load(display, DISPLAY)?,
            ui: load(ui, UI)?,
            wordmark: load(wordmark, WORDMARK)?,
        })
    }
}

impl Font {
    /// Width of `text` at `size` with `tracking` (ems) after each character.
    pub fn measure(&self, text: &str, size: f32, tracking: f32) -> f32 {
        let face = self.face();
        let scale = size / face.units_per_em() as f32;
        text.chars()
            .filter_map(|c| face.glyph_index(c))
            .filter_map(|g| face.glyph_hor_advance(g))
            .map(|advance| advance as f32 * scale + tracking * size)
            .sum()
    }

    /// Baseline in a `line_height`-tall line box at `top`, centring ascent and
    /// descent as CSS does.
    pub fn baseline(&self, top: f32, line_height: f32, size: f32) -> f32 {
        let face = self.face();
        let scale = size / face.units_per_em() as f32;
        let ascent = face.ascender() as f32 * scale;
        let descent = -(face.descender() as f32) * scale;
        top + (line_height - ascent - descent) / 2.0 + ascent
    }
}

/// `text` wrapped at spaces to lines no wider than `max_width` at `size`.
pub fn wrap(font: &Font, text: &str, size: f32, max_width: f32) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    for word in text.split_whitespace() {
        match lines.last_mut() {
            Some(line) if font.measure(&format!("{line} {word}"), size, 0.0) <= max_width => {
                line.push(' ');
                line.push_str(word);
            }
            _ => lines.push(word.to_string()),
        }
    }
    lines
}

/// The first `max_lines` of `lines`, ending in an ellipsis if any were dropped.
pub fn truncate(
    font: &Font,
    mut lines: Vec<String>,
    size: f32,
    max_width: f32,
    max_lines: usize,
) -> Vec<String> {
    if lines.len() <= max_lines {
        return lines;
    }
    lines.truncate(max_lines);
    if let Some(last) = lines.last_mut() {
        while !last.is_empty() && font.measure(&format!("{last}…"), size, 0.0) > max_width {
            last.pop();
        }
        *last = format!("{}…", last.trim_end());
    }
    lines
}

// --- Private implementation details ---

/// A font's file and where on its axes it is used.
type Instance = (&'static str, &'static [(&'static [u8; 4], Option<f32>)]);

/// Document title: heading face, semibold, display optical size.
const DISPLAY: Instance = (
    "fraunces/Fraunces[SOFT,WONK,opsz,wght].ttf",
    &[
        (b"wght", Some(560.0)),
        (b"opsz", Some(72.0)),
        (b"SOFT", None),
        (b"WONK", None),
    ],
);
const UI: Instance = ("figtree/Figtree[wght].ttf", &[(b"wght", Some(400.0))]);
const WORDMARK: Instance = ("alegreya/Alegreya[wght].ttf", &[(b"wght", Some(600.0))]);

impl Font {
    fn face(&self) -> ttf_parser::Face<'_> {
        ttf_parser::Face::parse(&self.data, 0).expect("an instanced font parses")
    }
}
