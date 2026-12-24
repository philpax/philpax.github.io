//! Preview images: the header's contour field in the section's colour, the
//! wordmark and section box, and the page's title and subtitle, in the site's
//! faces and dark theme colours.

use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

use anyhow::{Context, Result};
use base64::{Engine, engine::general_purpose::STANDARD};
use chrono::{DateTime, Utc};
use image::ImageFormat;
use paxsite_content::{DocumentType, Stream};
use paxsite_engine::Make;
use serde::Serialize;

use crate::{
    artifacts::{self, Source},
    icon,
    views::{self, CurrentPage, data::Summary},
};

mod field;
mod hero;
mod tokens;

use tokens::{Palette, Section, hex};

/// Preview of a non-document page, by name: `index`, `blog`, `updates`, `tags`,
/// `credits` or `404`.
pub fn page_image_path(page: &str) -> String {
    format!("/og-images/pages/{page}.png")
}

/// Preview of a tag's page.
pub fn tag_image_path(tag: &str) -> String {
    format!("/og-images/tags/{tag}.png")
}

/// A preview image.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Og {
    card: Card,
    /// Selects the part of the field shown; stable per page.
    seed: u64,
    style: Arc<Style>,
}

/// What every preview is drawn with.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Style {
    pub author: String,
    /// The text of `tokens.css`.
    pub tokens: String,
    pub icon: Source,
    /// The files at [`font_paths`].
    pub fonts: Vec<Source>,
}

impl Og {
    /// The image served at `url`.
    pub fn new(url: &str, card: Card, style: Arc<Style>) -> Self {
        Self {
            card,
            seed: fnv1a(url),
            style,
        }
    }
}

impl Make for Og {
    const KIND: &'static str = "og";
    const EXTENSION: &'static str = "png";

    fn version() -> String {
        /// To raise when upgrading `resvg`, `usvg`, `image` or `mkwebfont_hb-subset`.
        const DEPENDENCIES: u32 = 1;
        let sources = [
            include_str!("mod.rs"),
            include_str!("field.rs"),
            include_str!("hero.rs"),
            include_str!("tokens.rs"),
            include_str!("../fonts/subset.rs"),
            include_str!("../icon.rs"),
        ];
        artifacts::version(&sources, DEPENDENCIES)
    }

    fn make(&self, root: &Path) -> Result<Vec<u8>> {
        Generator::new(root, &self.style)?
            .draw(root, &self.card, self.seed)
            .with_context(|| format!("failed to draw the preview image of {:?}", self.card.title))
    }
}

/// The original of each face that previews use, from the site root.
pub fn font_paths() -> Vec<PathBuf> {
    [DISPLAY, UI, WORDMARK]
        .map(|(file, _)| Path::new(crate::fonts::SOURCE_DIR).join(file))
        .to_vec()
}

/// What a preview shows.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Card {
    look: Look,
    /// Wordmark alone, centred and large, instead of the header row and title
    /// (the front page).
    wordmark_only: bool,
    /// Label on the section's box, as in the nav; omitted where the title names it.
    label: Option<&'static str>,
    /// Drawn before the title in muted ink (a tag's `#`).
    prefix: Option<&'static str>,
    title: String,
    /// Line under the title: a document's date or a page's lede.
    subtitle: Option<String>,
    /// A document's hero image, softened into the background in place of the
    /// field.
    hero: Option<Source>,
}

impl Card {
    /// The preview of a post, an update or a note, and when that was last changed.
    pub fn document(
        summary: &Summary,
        last_modified: Option<DateTime<Utc>>,
        hero: Option<Source>,
    ) -> Self {
        let (look, section) = match summary.document_type() {
            DocumentType::Post(Stream::Blog) | DocumentType::Page => {
                (Look::Post, CurrentPage::Blog)
            }
            DocumentType::Post(Stream::Updates) => (Look::Update, CurrentPage::Updates),
            DocumentType::Note => (Look::Note, CurrentPage::Notes),
        };
        Self {
            label: Some(section.name()),
            subtitle: dates(summary.datetime, last_modified),
            hero,
            ..Self::titled(look, &summary.title)
        }
    }

    pub fn tag(tag: &str, description: Option<&str>) -> Self {
        Self {
            label: Some(CurrentPage::Tags.name()),
            prefix: Some("#"),
            subtitle: description.map(paxsite_content::markdown_to_plaintext),
            ..Self::titled(Look::Tag, tag)
        }
    }

    /// The previews of the other pages, with the names that [`page_image_path`] takes.
    pub fn pages(credits_title: &str) -> [(&'static str, Self); 6] {
        let page = |look, title: &str, subtitle: &str| Self {
            subtitle: Some(subtitle.to_string()),
            ..Self::titled(look, title)
        };
        let index = Self {
            wordmark_only: true,
            ..Self::titled(Look::Post, paxsite_content::CONFIG.name)
        };
        let credits_title = paxsite_content::markdown_to_plaintext(credits_title);
        [
            ("index", index),
            (
                "blog",
                page(Look::Post, CurrentPage::Blog.name(), views::blog::LEDE),
            ),
            (
                "updates",
                page(
                    Look::Update,
                    CurrentPage::Updates.name(),
                    views::updates::LEDE,
                ),
            ),
            (
                "tags",
                page(Look::Tag, CurrentPage::Tags.name(), views::tags::LEDE),
            ),
            (
                "credits",
                page(Look::Credits, &credits_title, views::credits::LEDE),
            ),
            (
                "404",
                page(
                    Look::Post,
                    CurrentPage::NotFound.name(),
                    views::not_found::LEDE,
                ),
            ),
        ]
    }

    fn titled(look: Look, title: &str) -> Self {
        Self {
            look,
            wordmark_only: false,
            label: None,
            prefix: None,
            title: title.to_string(),
            subtitle: None,
            hero: None,
        }
    }
}

// --- Private implementation details ---

/// Which section's colours a preview uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
enum Look {
    Post,
    Update,
    Note,
    Tag,
    Credits,
}

impl Look {
    /// Section name in the tokens.
    fn token(self) -> &'static str {
        match self {
            Look::Post => "post",
            Look::Update => "update",
            Look::Note => "note",
            Look::Tag => "tag",
            Look::Credits => "credits",
        }
    }
}

/// A document's date, plus its last-modified date if later.
fn dates(datetime: Option<DateTime<Utc>>, last_modified: Option<DateTime<Utc>>) -> Option<String> {
    datetime.map(|dt| {
        let mut date = dt.format("%Y-%m-%d").to_string();
        if let Some(lm) = last_modified
            && lm.date_naive() != dt.date_naive()
        {
            date.push_str(&format!(" · updated {}", lm.format("%Y-%m-%d")));
        }
        date
    })
}

struct Generator<'a> {
    style: &'a Style,
    fontdb: Arc<fontdb::Database>,
    fonts: Fonts,
    palette: Palette,
    header: Header,
    icon_data_url: String,
}

impl<'a> Generator<'a> {
    fn new(root: &Path, style: &'a Style) -> Result<Self> {
        let icon = icon::resized(&style.icon.read(root)?, icon::SIZE, ImageFormat::Png)?;
        let mut fontdb = fontdb::Database::new();
        let fonts = Fonts::load(&mut fontdb, root, &style.fonts)?;
        Ok(Self {
            style,
            fontdb: Arc::new(fontdb),
            fonts,
            palette: Palette::from_tokens(&style.tokens)?,
            header: Header::from_tokens(&style.tokens)?,
            icon_data_url: format!("data:image/png;base64,{}", STANDARD.encode(icon)),
        })
    }

    /// Draws `card` as PNG.
    fn draw(&self, root: &Path, card: &Card, seed: u64) -> Result<Vec<u8>> {
        let section = Section::from_tokens(&self.style.tokens, card.look.token())?;
        // A hero carries its own background; the field is drawn on the canvas alone.
        let background = match &card.hero {
            Some(hero) => hero::background(&hero.read(root)?, &self.palette)
                .with_context(|| format!("failed to soften the hero image {:?}", hero.path))?,
            None => field::render(
                IMAGE_WIDTH,
                IMAGE_HEIGHT,
                seed,
                self.palette.canvas,
                section.accent,
            ),
        };
        let size = resvg::tiny_skia::IntSize::from_wh(IMAGE_WIDTH, IMAGE_HEIGHT)
            .context("the image has no size")?;
        let mut pixmap = resvg::tiny_skia::Pixmap::from_vec(background, size)
            .context("failed to make the image's canvas")?;

        let tree = usvg::Tree::from_str(
            &self.svg(card, &section),
            &usvg::Options {
                fontdb: self.fontdb.clone(),
                ..Default::default()
            },
        )?;
        resvg::render(&tree, usvg::Transform::identity(), &mut pixmap.as_mut());
        Ok(pixmap.encode_png()?)
    }
}
const IMAGE_WIDTH: u32 = 1200;
const IMAGE_HEIGHT: u32 = 630;
/// Margin on all sides.
const PADDING: f32 = 64.0;
/// Wordmark height; the rest of the header row scales to match.
const BOX_HEIGHT: f32 = 72.0;

/// The site's faces, pre-instanced at the weights used (the renderer can't
/// vary axes).
struct Fonts {
    display: Font,
    ui: Font,
    wordmark: Font,
}

struct Font {
    /// Family name in the renderer.
    family: String,
    data: Arc<Vec<u8>>,
}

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

impl Fonts {
    /// `sources` are the files at [`font_paths`].
    fn load(db: &mut fontdb::Database, root: &Path, sources: &[Source]) -> Result<Self> {
        let [display, ui, wordmark] = sources else {
            anyhow::bail!("previews need three fonts, not {}", sources.len());
        };
        let mut load = |source: &Source, (_, axes): Instance| -> Result<Font> {
            let data = crate::fonts::static_instance(&source.read(root)?, axes)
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
    fn face(&self) -> ttf_parser::Face<'_> {
        ttf_parser::Face::parse(&self.data, 0).expect("an instanced font parses")
    }

    /// Width of `text` at `size` with `tracking` (ems) after each character.
    fn measure(&self, text: &str, size: f32, tracking: f32) -> f32 {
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
    fn baseline(&self, top: f32, line_height: f32, size: f32) -> f32 {
        let face = self.face();
        let scale = size / face.units_per_em() as f32;
        let ascent = face.ascender() as f32 * scale;
        let descent = -(face.descender() as f32) * scale;
        top + (line_height - ascent - descent) / 2.0 + ascent
    }
}

/// The header's measures in CSS pixels, from the `.site-brand` and nav box
/// tokens (`layout.css`).
struct Header {
    /// Wordmark text size, line height and letter-spacing (ems).
    brand_size: f32,
    brand_line: f32,
    brand_tracking: f32,
    /// Nav box text size and line height.
    nav_size: f32,
    nav_line: f32,
    /// `--s-2` and `--s-3`: box padding and wordmark gap.
    s2: f32,
    s3: f32,
}

impl Header {
    fn from_tokens(css: &str) -> Result<Self> {
        let rem = |name| tokens::measure(css, name).map(|v| (v * 16.0) as f32);
        let lead = tokens::measure(css, "--lead-normal")? as f32;
        let spacing = rem("--spacing")?;
        let (brand_size, nav_size) = (rem("--text-lg")?, rem("--text-sm")?);
        Ok(Self {
            brand_size,
            brand_line: brand_size * lead,
            brand_tracking: tokens::measure(css, "--tracking-display")? as f32,
            nav_size,
            nav_line: nav_size * lead,
            s2: spacing * 2.0,
            s3: spacing * 3.0,
        })
    }

    /// Wordmark height: line plus vertical padding.
    fn brand_height(&self) -> f32 {
        self.brand_line + self.s2 * 2.0
    }
}

impl Generator<'_> {
    /// The wordmark, `height` tall with top-left at `x`, `y`: icon to the box
    /// edges, then the name on `solid`.
    fn wordmark(&self, x: f32, y: f32, height: f32, solid: &str) -> String {
        let header = &self.header;
        let k = height / header.brand_height();
        let name = self.style.author.to_lowercase();
        let (name_size, tracking) = (header.brand_size * k, header.brand_tracking);
        let width = self.wordmark_width(height);
        format!(
            r#"<rect x="{x}" y="{y}" width="{width}" height="{height}" fill="{solid}"/>
  <image href="{icon}" x="{x}" y="{y}" width="{height}" height="{height}" preserveAspectRatio="xMidYMid slice"/>
  <text x="{name_x}" y="{name_y}" font-family="{family}" font-size="{name_size}" letter-spacing="{spacing}" fill="white">{name}</text>"#,
            icon = self.icon_data_url,
            name_x = x + height + header.s3 * k,
            name_y =
                self.fonts
                    .wordmark
                    .baseline(y + header.s2 * k, header.brand_line * k, name_size),
            spacing = tracking * name_size,
            family = escape_xml(&self.fonts.wordmark.family),
            name = escape_xml(&name),
        )
    }

    /// Wordmark width at `height`.
    fn wordmark_width(&self, height: f32) -> f32 {
        let header = &self.header;
        let k = height / header.brand_height();
        let name = self.style.author.to_lowercase();
        height
            + header.s3 * k * 2.0
            + self
                .fonts
                .wordmark
                .measure(&name, header.brand_size * k, header.brand_tracking)
    }

    /// Everything drawn over the field, as SVG.
    fn svg(&self, card: &Card, section: &Section) -> String {
        if card.wordmark_only {
            let height = WORDMARK_ALONE_HEIGHT;
            let width = self.wordmark_width(height);
            let wordmark = self.wordmark(
                (IMAGE_WIDTH as f32 - width) / 2.0,
                (IMAGE_HEIGHT as f32 - height) / 2.0,
                height,
                &hex(section.solid),
            );
            return format!(
                r#"<svg width="{IMAGE_WIDTH}" height="{IMAGE_HEIGHT}" xmlns="http://www.w3.org/2000/svg">
  {wordmark}
</svg>"#
            );
        }

        let (w, h) = (IMAGE_WIDTH as f32, IMAGE_HEIGHT as f32);
        let ink = hex(self.palette.ink);
        let muted = hex(self.palette.ink_muted);
        let solid = hex(section.solid);
        let header = &self.header;
        // Header row, scaled so the wordmark is BOX_HEIGHT tall.
        let k = BOX_HEIGHT / header.brand_height();

        let brand = self.wordmark(PADDING, PADDING, BOX_HEIGHT, &solid);

        // Section box, centred on the wordmark as in the header.
        let section_box = card
            .label
            .zip(section.icon_svg.as_ref())
            .map(|(label, icon)| {
                let label_size = header.nav_size * k;
                let (pad_x, pad_y) = (header.s3 * k, header.s2 * k);
                let (icon_size, icon_gap) = (label_size * 0.85, label_size * 0.3);
                let box_width = pad_x * 2.0
                    + icon_size
                    + icon_gap
                    + self.fonts.ui.measure(label, label_size, 0.0);
                let box_height = header.nav_line * k + pad_y * 2.0;
                let (box_x, box_y) = (
                    w - PADDING - box_width,
                    PADDING + (BOX_HEIGHT - box_height) / 2.0,
                );
                let label_y = self
                    .fonts
                    .ui
                    .baseline(box_y + pad_y, header.nav_line * k, label_size);
                format!(
                    r#"<rect x="{box_x}" y="{box_y}" width="{box_width}" height="{box_height}" fill="{solid}"/>
  <image href="data:image/svg+xml;base64,{icon}" x="{icon_x}" y="{icon_y}" width="{icon_size}" height="{icon_size}"/>
  <text x="{label_x}" y="{label_y}" font-family="{family}" font-size="{label_size}" fill="white">{label}</text>"#,
                    icon = STANDARD.encode(icon),
                    icon_x = box_x + pad_x,
                    // The mark is an empty inline block: its bottom sits on the
                    // baseline, lowered by `vertical-align: -0.06em`.
                    icon_y = label_y + label_size * 0.06 - icon_size,
                    label_x = box_x + pad_x + icon_size + icon_gap,
                    family = escape_xml(&self.fonts.ui.family),
                    label = escape_xml(label),
                )
            })
            .unwrap_or_default();

        // Title at the largest size fitting three lines, truncated beyond that.
        let max_width = w - PADDING * 2.0;
        let prefix = card.prefix.unwrap_or_default();
        let full_title = format!("{prefix}{}", card.title);
        let display = &self.fonts.display;
        let (title_size, lines) = TITLE_SIZES
            .iter()
            .map(|&size| (size, wrap(display, &full_title, size, max_width)))
            .find(|(_, lines)| lines.len() <= MAX_TITLE_LINES)
            .unwrap_or_else(|| {
                let size = *TITLE_SIZES.last().unwrap();
                let lines = wrap(display, &full_title, size, max_width);
                (
                    size,
                    truncate(display, lines, size, max_width, MAX_TITLE_LINES),
                )
            });
        let title_line = title_size * 1.12;

        // Subtitle, up to two lines.
        let (sub_size, sub_gap) = (28.0, 18.0);
        let sub_line = sub_size * 1.3;
        let sub_lines = card
            .subtitle
            .as_deref()
            .map(|subtitle| {
                let lines = wrap(&self.fonts.ui, subtitle, sub_size, max_width);
                truncate(
                    &self.fonts.ui,
                    lines,
                    sub_size,
                    max_width,
                    MAX_SUBTITLE_LINES,
                )
            })
            .unwrap_or_default();

        // Title and date form one block, centred below the header row.
        let sub_height = if sub_lines.is_empty() {
            0.0
        } else {
            sub_gap + sub_line * sub_lines.len() as f32
        };
        let block_height = title_line * lines.len() as f32 + sub_height;
        let space_top = PADDING + BOX_HEIGHT;
        let block_top = space_top + (h - PADDING - space_top - block_height) / 2.0;

        let title = lines
            .iter()
            .enumerate()
            .map(|(i, line)| {
                // Prefix on the first line in muted ink.
                let line = match line.strip_prefix(prefix) {
                    Some(rest) if i == 0 && !prefix.is_empty() => format!(
                        r#"<tspan fill="{muted}">{}</tspan>{}"#,
                        escape_xml(prefix),
                        escape_xml(rest)
                    ),
                    _ => escape_xml(line),
                };
                format!(
                    r#"<text x="{PADDING}" y="{y}" font-family="{family}" font-size="{title_size}" fill="{ink}">{line}</text>"#,
                    y = display.baseline(block_top + title_line * i as f32, title_line, title_size),
                    family = escape_xml(&display.family),
                )
            })
            .collect::<Vec<_>>()
            .join("\n  ");
        let subtitle = sub_lines
            .iter()
            .enumerate()
            .map(|(i, line)| {
                let top = block_top + title_line * lines.len() as f32 + sub_gap + sub_line * i as f32;
                format!(
                    r#"<text x="{PADDING}" y="{y}" font-family="{family}" font-size="{sub_size}" fill="{muted}">{line}</text>"#,
                    y = self.fonts.ui.baseline(top, sub_line, sub_size),
                    family = escape_xml(&self.fonts.ui.family),
                    line = escape_xml(line),
                )
            })
            .collect::<Vec<_>>()
            .join("\n  ");

        // Text sits on a full-width background bar that hides the field behind it.
        let bar = format!(
            r#"<rect x="0" y="{y}" width="{IMAGE_WIDTH}" height="{height}" fill="{canvas}"/>"#,
            y = block_top - BAR_MARGIN,
            height = block_height + BAR_MARGIN * 2.0,
            canvas = hex(self.palette.canvas),
        );
        format!(
            r#"<svg width="{IMAGE_WIDTH}" height="{IMAGE_HEIGHT}" xmlns="http://www.w3.org/2000/svg">
  {bar}
  {brand}
  {section_box}
  {title}
  {subtitle}
</svg>"#
        )
    }
}

/// Wordmark height when alone.
const WORDMARK_ALONE_HEIGHT: f32 = 176.0;

/// Bar extent above and below the text.
const BAR_MARGIN: f32 = 28.0;

/// Title sizes, largest first; the first that fits is used.
const TITLE_SIZES: &[f32] = &[84.0, 72.0, 60.0];
const MAX_TITLE_LINES: usize = 3;
const MAX_SUBTITLE_LINES: usize = 2;

/// `text` wrapped at spaces to lines no wider than `max_width` at `size`.
fn wrap(font: &Font, text: &str, size: f32, max_width: f32) -> Vec<String> {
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
fn truncate(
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

/// FNV-1a: stable, so a document gets the same field every build.
fn fnv1a(s: &str) -> u64 {
    s.bytes().fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
        (hash ^ byte as u64).wrapping_mul(0x0000_0100_0000_01b3)
    })
}

fn escape_xml(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{icon, styles};

    #[test]
    fn a_card_is_drawn_in_its_sections_colours() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let source = |path: PathBuf| Source {
            hash: artifacts::sha256(&std::fs::read(root.join(&path)).unwrap()),
            path,
        };
        let tokens = std::fs::read_to_string(root.join(styles::tokens_path())).unwrap();
        let style = Arc::new(Style {
            author: "Someone".into(),
            tokens: tokens.clone(),
            icon: source(icon::SOURCE.into()),
            fonts: font_paths().into_iter().map(source).collect(),
        });
        // How many of an image's pixels are nearly of a colour.
        let count = |image: &image::RgbaImage, colour: [f64; 3]| {
            let near = |a: u8, b: f64| (f64::from(a) - b * 255.0).abs() < 4.0;
            let is_near = |p: &&image::Rgba<u8>| (0..3).all(|i| near(p[i], colour[i]));
            image.pixels().filter(is_near).count()
        };
        let [post, tag] = [Look::Post, Look::Tag].map(|look| {
            let section = Section::from_tokens(&tokens, look.token()).unwrap();
            let og = Og::new("/a.png", Card::titled(look, "A title"), Arc::clone(&style));
            let image = image::load_from_memory(&og.make(root).unwrap()).unwrap();
            (image.to_rgba8(), section)
        });
        assert_eq!(post.0.dimensions(), (IMAGE_WIDTH, IMAGE_HEIGHT));
        for ((image, own), (_, other)) in [(&post, &tag), (&tag, &post)] {
            // The box behind the wordmark, and the field, which is half canvas.
            assert!(count(image, own.solid) > 1000);
            assert_eq!(count(image, other.solid), 0);
            let canvas = Palette::from_tokens(&tokens).unwrap().canvas;
            assert!(count(image, canvas) > 100_000);
            let line = std::array::from_fn(|i| canvas[i] + (own.accent[i] - canvas[i]) * 0.5);
            assert!(count(image, line) > 500, "{}", count(image, line));
        }
    }
}
