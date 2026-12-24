//! Preview images: the header's contour field in the section's colour, the
//! wordmark and section box, and the page's title and subtitle, in the site's
//! faces and dark theme colours.

use std::{path::Path, sync::Arc};

use anyhow::{Context, Result};
use base64::{Engine, engine::general_purpose::STANDARD};
use image::ImageFormat;
use paxsite_engine::{Make, Source};
use resvg::usvg::{self, fontdb};
use serde::Serialize;

use crate::{artifacts, resize};

mod field;
mod hero;
mod layout;
#[cfg(test)]
mod tests;
mod text;
mod tokens;

pub use text::paths as font_paths;
pub use tokens::{Colours, Theme};

use layout::Layout;
use text::Fonts;

/// A preview image.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Og {
    pub card: Card,
    pub colours: Arc<Colours>,
    /// Selects the part of the field shown.
    seed: u64,
    style: Arc<Style>,
}

/// What a preview shows.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub enum Card {
    /// The site's name alone, large and in the middle.
    Wordmark,
    /// The page's title under the site's name.
    Title(Title),
}

#[derive(Debug, Clone, PartialEq, Default, Serialize)]
pub struct Title {
    pub text: String,
    /// Label on the section's box, as in the nav; omitted where the title names it.
    pub label: Option<&'static str>,
    /// Drawn before the title in muted ink (a tag's `#`).
    pub prefix: Option<&'static str>,
    /// Line under the title: a document's date or a page's lede.
    pub subtitle: Option<String>,
    /// A document's hero image, softened into the background in place of the
    /// field.
    pub hero: Option<Source>,
}

/// What every preview is drawn with.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Style {
    pub author: String,
    pub theme: Theme,
    pub icon: Source,
    /// The files at [`font_paths`].
    pub fonts: Vec<Source>,
}

impl Og {
    /// The image served at `url`, which always has the same part of the field.
    pub fn new(url: &str, card: Card, colours: Arc<Colours>, style: Arc<Style>) -> Self {
        Self {
            card,
            colours,
            seed: fnv1a(url),
            style,
        }
    }
}

impl Make for Og {
    const KIND: &'static str = "og";
    const EXTENSION: &'static str = "png";

    /// What is read from the tokens is in the value, so `tokens.rs` is not part of this.
    fn version() -> String {
        let sources = [
            include_str!("mod.rs"),
            include_str!("field.rs"),
            include_str!("hero.rs"),
            include_str!("layout.rs"),
            include_str!("text.rs"),
            include_str!("../fonts/axes.rs"),
            include_str!("../resize.rs"),
        ];
        let crates = [
            "resvg",
            "usvg",
            "tiny-skia",
            "rustybuzz",
            "fontdb",
            "ttf-parser",
            "image",
            "png",
            "zune-jpeg",
            "mkwebfont_hb-subset",
        ];
        artifacts::version(&sources, &crates)
    }

    fn sources(&self) -> Vec<&Source> {
        let hero = match &self.card {
            Card::Title(title) => title.hero.as_ref(),
            Card::Wordmark => None,
        };
        let style = &self.style;
        hero.into_iter()
            .chain([&style.icon])
            .chain(&style.fonts)
            .collect()
    }

    fn make(&self, root: &Path) -> Result<Vec<u8>> {
        self.draw(root).with_context(|| {
            let title = match &self.card {
                Card::Wordmark => &self.style.author,
                Card::Title(title) => &title.text,
            };
            format!("failed to draw the preview image of {title:?}")
        })
    }
}

// --- Private implementation details ---

const IMAGE_WIDTH: u32 = 1200;
const IMAGE_HEIGHT: u32 = 630;
/// The width of the icon in the wordmark, before it is scaled to the wordmark's height.
const ICON_SIZE: u32 = 128;

impl Og {
    fn draw(&self, root: &Path) -> Result<Vec<u8>> {
        let style = &self.style;
        let palette = &style.theme.palette;
        let hero = match &self.card {
            Card::Title(Title { hero, .. }) => hero.as_ref(),
            Card::Wordmark => None,
        };
        // A hero carries its own background; the field is drawn on the canvas alone.
        let background = match hero {
            Some(hero) => hero::background(&hero.read(root)?, palette)
                .with_context(|| format!("failed to soften the hero image {:?}", hero.path))?,
            None => field::render(
                IMAGE_WIDTH,
                IMAGE_HEIGHT,
                self.seed,
                palette.canvas,
                self.colours.accent,
            ),
        };
        let size = resvg::tiny_skia::IntSize::from_wh(IMAGE_WIDTH, IMAGE_HEIGHT)
            .context("the image has no size")?;
        let mut pixmap = resvg::tiny_skia::Pixmap::from_vec(background, size)
            .context("failed to make the image's canvas")?;

        let icon = &style.icon.read(root)?;
        let icon = resize::resized(icon, (ICON_SIZE, ICON_SIZE), ImageFormat::Png)
            .context("failed to read the icon")?;
        let mut fontdb = fontdb::Database::new();
        let fonts = Fonts::load(&mut fontdb, root, &style.fonts)?;
        let layout = Layout {
            author: &style.author,
            theme: &style.theme,
            fonts: &fonts,
            icon_data_url: &format!("data:image/png;base64,{}", STANDARD.encode(icon)),
        };
        let options = usvg::Options {
            fontdb: Arc::new(fontdb),
            ..Default::default()
        };
        let tree = usvg::Tree::from_str(&layout.svg(&self.card, &self.colours), &options)?;
        resvg::render(&tree, usvg::Transform::identity(), &mut pixmap.as_mut());
        Ok(pixmap.encode_png()?)
    }
}

/// FNV-1a: stable, so a document gets the same field every build.
fn fnv1a(s: &str) -> u64 {
    s.bytes().fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
        (hash ^ byte as u64).wrapping_mul(0x0000_0100_0000_01b3)
    })
}
