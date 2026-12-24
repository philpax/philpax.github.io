//! Where everything on a preview goes: the wordmark, the section's box, and the page's title and
//! subtitle, as SVG to draw over its background.

use base64::{Engine as _, engine::general_purpose::STANDARD};

use super::{
    Card, IMAGE_HEIGHT, IMAGE_WIDTH, Title,
    text::{Fonts, truncate, wrap},
    tokens::{Colours, Header, Rgb, Theme},
};

/// What there is to arrange a preview with.
pub struct Layout<'a> {
    pub author: &'a str,
    pub theme: &'a Theme,
    pub fonts: &'a Fonts,
    pub icon_data_url: &'a str,
}

impl Layout<'_> {
    /// Everything drawn over the background.
    pub fn svg(&self, card: &Card, colours: &Colours) -> String {
        let contents = match card {
            Card::Wordmark => self.wordmark_alone(&hex(colours.solid)),
            Card::Title(title) => self.title(title, colours),
        };
        format!(
            r#"<svg width="{IMAGE_WIDTH}" height="{IMAGE_HEIGHT}" xmlns="http://www.w3.org/2000/svg">
  {contents}
</svg>"#
        )
    }
}

/// A colour as `#rrggbb`.
pub fn hex(rgb: Rgb) -> String {
    let [r, g, b] = rgb.map(|c| (c.clamp(0.0, 1.0) * 255.0).round() as u8);
    format!("#{r:02x}{g:02x}{b:02x}")
}

// --- Private implementation details ---

const WIDTH: f32 = IMAGE_WIDTH as f32;
const HEIGHT: f32 = IMAGE_HEIGHT as f32;
/// Margin on all sides.
const PADDING: f32 = 64.0;
/// Wordmark height; the rest of the header row scales to match.
const BOX_HEIGHT: f32 = 72.0;
/// Wordmark height when alone.
const WORDMARK_ALONE_HEIGHT: f32 = 176.0;

/// Title sizes, largest first; the first that fits is used.
const TITLE_SIZES: [f32; 3] = [84.0, 72.0, 60.0];
const MAX_TITLE_LINES: usize = 3;
const SUBTITLE_SIZE: f32 = 28.0;
const SUBTITLE_GAP: f32 = 18.0;
const MAX_SUBTITLE_LINES: usize = 2;
/// Bar extent above and below the text.
const BAR_MARGIN: f32 = 28.0;

impl Layout<'_> {
    fn wordmark_alone(&self, solid: &str) -> String {
        let height = WORDMARK_ALONE_HEIGHT;
        let width = self.wordmark_width(height);
        self.wordmark(
            (WIDTH - width) / 2.0,
            (HEIGHT - height) / 2.0,
            height,
            solid,
        )
    }

    /// The header row, and the title and subtitle in one block, centred below it.
    fn title(&self, title: &Title, colours: &Colours) -> String {
        let solid = hex(colours.solid);
        let brand = self.wordmark(PADDING, PADDING, BOX_HEIGHT, &solid);
        let section_box = (title.label.zip(colours.mark.as_deref()))
            .map(|(label, mark)| self.section_box(label, mark, &solid))
            .unwrap_or_default();

        let palette = &self.theme.palette;
        let (ink, muted) = (hex(palette.ink), hex(palette.ink_muted));
        let max_width = WIDTH - PADDING * 2.0;
        // At the largest size that fits, and cut short if none does.
        let prefix = title.prefix.unwrap_or_default();
        let text = format!("{prefix}{}", title.text);
        let display = &self.fonts.display;
        let (size, lines) = TITLE_SIZES
            .iter()
            .map(|&size| (size, wrap(display, &text, size, max_width)))
            .find(|(_, lines)| lines.len() <= MAX_TITLE_LINES)
            .unwrap_or_else(|| {
                let [.., size] = TITLE_SIZES;
                let lines = wrap(display, &text, size, max_width);
                let lines = truncate(display, lines, size, max_width, MAX_TITLE_LINES);
                (size, lines)
            });
        let line_height = size * 1.12;
        let title_height = line_height * lines.len() as f32;

        let ui = &self.fonts.ui;
        let subtitle_line_height = SUBTITLE_SIZE * 1.3;
        let subtitle = title.subtitle.as_deref().map(|subtitle| {
            let lines = wrap(ui, subtitle, SUBTITLE_SIZE, max_width);
            truncate(ui, lines, SUBTITLE_SIZE, max_width, MAX_SUBTITLE_LINES)
        });
        let subtitle = subtitle.unwrap_or_default();
        let subtitle_height = match subtitle.is_empty() {
            true => 0.0,
            false => SUBTITLE_GAP + subtitle_line_height * subtitle.len() as f32,
        };

        let height = title_height + subtitle_height;
        let space_top = PADDING + BOX_HEIGHT;
        let top = space_top + (HEIGHT - PADDING - space_top - height) / 2.0;
        // A full-width bar under the text hides the field behind it.
        let bar = format!(
            r#"<rect x="0" y="{y}" width="{IMAGE_WIDTH}" height="{height}" fill="{canvas}"/>"#,
            y = top - BAR_MARGIN,
            height = height + BAR_MARGIN * 2.0,
            canvas = hex(palette.canvas),
        );

        let title = lines.iter().enumerate().map(|(i, line)| {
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
                r#"<text x="{PADDING}" y="{y}" font-family="{family}" font-size="{size}" fill="{ink}">{line}</text>"#,
                y = display.baseline(top + line_height * i as f32, line_height, size),
                family = escape_xml(&display.family),
            )
        });
        let subtitle = subtitle.iter().enumerate().map(|(i, line)| {
            let top = top + title_height + SUBTITLE_GAP + subtitle_line_height * i as f32;
            format!(
                r#"<text x="{PADDING}" y="{y}" font-family="{family}" font-size="{SUBTITLE_SIZE}" fill="{muted}">{line}</text>"#,
                y = ui.baseline(top, subtitle_line_height, SUBTITLE_SIZE),
                family = escape_xml(&ui.family),
                line = escape_xml(line),
            )
        });
        [bar, brand, section_box]
            .into_iter()
            .chain(title)
            .chain(subtitle)
            .collect::<Vec<_>>()
            .join("\n  ")
    }

    /// The section's name and mark, on the right, centred on the wordmark as in the header.
    fn section_box(&self, label: &str, mark: &str, solid: &str) -> String {
        let header = &self.theme.header;
        let ui = &self.fonts.ui;
        // The header row, scaled so that the wordmark is `BOX_HEIGHT` tall.
        let k = BOX_HEIGHT / brand_height(header);
        let size = header.nav_size * k;
        let (pad_x, pad_y) = (header.s3 * k, header.s2 * k);
        let (mark_size, mark_gap) = (size * 0.85, size * 0.3);
        let width = pad_x * 2.0 + mark_size + mark_gap + ui.measure(label, size, 0.0);
        let height = header.nav_line * k + pad_y * 2.0;
        let (x, y) = (
            WIDTH - PADDING - width,
            PADDING + (BOX_HEIGHT - height) / 2.0,
        );
        let baseline = ui.baseline(y + pad_y, header.nav_line * k, size);
        format!(
            r#"<rect x="{x}" y="{y}" width="{width}" height="{height}" fill="{solid}"/>
  <image href="data:image/svg+xml;base64,{mark}" x="{mark_x}" y="{mark_y}" width="{mark_size}" height="{mark_size}"/>
  <text x="{label_x}" y="{baseline}" font-family="{family}" font-size="{size}" fill="white">{label}</text>"#,
            mark = STANDARD.encode(mark),
            mark_x = x + pad_x,
            // The mark is an empty inline block: its bottom sits on the baseline, lowered by
            // `vertical-align: -0.06em`.
            mark_y = baseline + size * 0.06 - mark_size,
            label_x = x + pad_x + mark_size + mark_gap,
            family = escape_xml(&ui.family),
            label = escape_xml(label),
        )
    }

    /// The wordmark, `height` tall with top-left at `x`, `y`: icon to the box
    /// edges, then the name on `solid`.
    fn wordmark(&self, x: f32, y: f32, height: f32, solid: &str) -> String {
        let header = &self.theme.header;
        let k = height / brand_height(header);
        let name = self.author.to_lowercase();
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
        let header = &self.theme.header;
        let k = height / brand_height(header);
        let name = self.author.to_lowercase();
        height
            + header.s3 * k * 2.0
            + self
                .fonts
                .wordmark
                .measure(&name, header.brand_size * k, header.brand_tracking)
    }
}

/// The height of the wordmark in the site's header: a line and the padding above and below it.
fn brand_height(header: &Header) -> f32 {
    header.brand_line + header.s2 * 2.0
}

fn escape_xml(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}
