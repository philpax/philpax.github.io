//! The site's colours, marks and measures, read from the sheet's tokens. The
//! images always use the dark theme (the second `light-dark()` value).

use anyhow::Context as _;
use serde::Serialize;

/// A colour as gamma-encoded sRGB channels in 0..=1.
pub type Rgb = [f64; 3];

/// What every preview is drawn with.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Theme {
    pub palette: Palette,
    pub header: Header,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Palette {
    pub canvas: Rgb,
    pub ink: Rgb,
    pub ink_muted: Rgb,
}

/// The header's measures in CSS pixels, from the `.site-brand` and nav box
/// tokens (`layout.css`).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Header {
    /// Wordmark text size, line height and letter-spacing (ems).
    pub brand_size: f32,
    pub brand_line: f32,
    pub brand_tracking: f32,
    /// Nav box text size and line height.
    pub nav_size: f32,
    pub nav_line: f32,
    /// `--s-2` and `--s-3`: box padding and wordmark gap.
    pub s2: f32,
    pub s3: f32,
}

/// The colours and the mark of a section.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Colours {
    /// Accent for the field and text.
    pub accent: Rgb,
    /// Solid colour behind the wordmark and section box.
    pub solid: Rgb,
    /// As white SVG, if the section has one.
    pub mark: Option<String>,
}

impl Theme {
    /// Reads the text of `tokens.css`.
    pub fn parse(css: &str) -> anyhow::Result<Self> {
        let rem = |name| measure(css, name).map(|v| (v * 16.0) as f32);
        let lead = measure(css, "--lead-normal")? as f32;
        let spacing = rem("--spacing")?;
        let (brand_size, nav_size) = (rem("--text-lg")?, rem("--text-sm")?);
        Ok(Self {
            palette: Palette {
                canvas: colour(css, "--canvas-dark")?,
                ink: colour(css, "--ink")?,
                ink_muted: colour(css, "--ink-muted")?,
            },
            header: Header {
                brand_size,
                brand_line: brand_size * lead,
                brand_tracking: measure(css, "--tracking-display")? as f32,
                nav_size,
                nav_line: nav_size * lead,
                s2: spacing * 2.0,
                s3: spacing * 3.0,
            },
        })
    }
}

impl Header {
    /// Wordmark height: line plus vertical padding.
    pub fn brand_height(&self) -> f32 {
        self.brand_line + self.s2 * 2.0
    }
}

impl Colours {
    /// Those with `token` in their names, from the text of `tokens.css`.
    pub fn parse(css: &str, token: &str) -> anyhow::Result<Self> {
        let mark = format!("--icon-{token}");
        Ok(Self {
            accent: colour(css, &format!("--c-{token}"))?,
            solid: colour(css, &format!("--c-{token}-solid"))?,
            mark: value(css, &mark)
                .is_ok()
                .then(|| icon(css, &mark))
                .transpose()?,
        })
    }
}

/// A colour as `#rrggbb`.
pub fn hex(rgb: Rgb) -> String {
    let [r, g, b] = rgb.map(|c| (c.clamp(0.0, 1.0) * 255.0).round() as u8);
    format!("#{r:02x}{g:02x}{b:02x}")
}

// --- Private implementation details ---

/// A length or number token, in the unit it is written in (`1.25rem` is
/// 1.25; `-0.021em` is -0.021).
fn measure(css: &str, name: &str) -> anyhow::Result<f64> {
    let value = value(css, name)?;
    let number = value
        .strip_suffix("rem")
        .or_else(|| value.strip_suffix("em"))
        .unwrap_or(value);
    number
        .parse()
        .with_context(|| format!("{name} is not a plain length: {value}"))
}

/// A token's value: text between `name:` and the terminating `;`.
fn value<'a>(css: &'a str, name: &str) -> anyhow::Result<&'a str> {
    let start = css
        .find(&format!("{name}:"))
        .with_context(|| format!("the tokens have no {name}"))?
        + name.len()
        + 1;
    let end = css[start..]
        .find(';')
        .with_context(|| format!("{name} is not terminated"))?;
    Ok(css[start..start + end].trim())
}

/// A colour token's dark value: its last `oklch()`, with `var()`s resolved.
fn colour(css: &str, name: &str) -> anyhow::Result<Rgb> {
    let value = value(css, name)?;
    let start = value
        .rfind("oklch(")
        .with_context(|| format!("{name} is not in oklch()"))?
        + "oklch(".len();
    let inner = &value[start..];
    // The oklch's closing parenthesis: the first not closing a var().
    let mut depth = 0;
    let end = inner
        .char_indices()
        .find(|&(_, c)| {
            match c {
                '(' => depth += 1,
                ')' if depth == 0 => return true,
                ')' => depth -= 1,
                _ => {}
            }
            false
        })
        .map(|(i, _)| i)
        .with_context(|| format!("{name}'s oklch() is not closed"))?;
    let parts: Vec<f64> = inner[..end]
        .split_whitespace()
        .map(|part| number(css, part, MAX_DEPTH))
        .collect::<anyhow::Result<_>>()
        .with_context(|| format!("failed to read {name}"))?;
    let [l, c, h] = parts[..] else {
        anyhow::bail!("{name}'s oklch() does not have three parts");
    };
    Ok(oklch_to_srgb(l, c, h))
}

/// How many `var()`s can lead from one to the next. A token could name itself.
const MAX_DEPTH: usize = 8;

/// A number, a percentage (as a fraction), or a `var()` naming one.
fn number(css: &str, part: &str, depth: usize) -> anyhow::Result<f64> {
    if let Some(name) = part.strip_prefix("var(").and_then(|p| p.strip_suffix(')')) {
        let depth = depth
            .checked_sub(1)
            .with_context(|| format!("{name} has no end"))?;
        return number(css, value(css, name)?, depth);
    }
    match part.strip_suffix('%') {
        Some(percent) => Ok(percent.parse::<f64>()? / 100.0),
        None => Ok(part.parse()?),
    }
}

/// An icon token's SVG, recoloured white (masks want black).
fn icon(css: &str, name: &str) -> anyhow::Result<String> {
    let value = value(css, name)?;
    let data = value
        .strip_prefix("url(\"data:image/svg+xml,")
        .and_then(|v| v.strip_suffix("\")"))
        .with_context(|| format!("{name} is not an inline SVG"))?;
    let svg = percent_encoding::percent_decode_str(data).decode_utf8_lossy();
    Ok(svg.replace("#000", "#fff"))
}

/// OKLCH (lightness 0..=1, chroma, hue in degrees) to gamma-encoded sRGB,
/// clipped to the gamut.
fn oklch_to_srgb(l: f64, c: f64, h: f64) -> Rgb {
    let (a, b) = (c * h.to_radians().cos(), c * h.to_radians().sin());
    let l_ = l + 0.396_337_777_4 * a + 0.215_803_757_3 * b;
    let m_ = l - 0.105_561_345_8 * a - 0.063_854_172_8 * b;
    let s_ = l - 0.089_484_177_5 * a - 1.291_485_548_0 * b;
    let (l3, m3, s3) = (l_.powi(3), m_.powi(3), s_.powi(3));
    let linear = [
        4.076_741_662_1 * l3 - 3.307_711_591_3 * m3 + 0.230_969_929_2 * s3,
        -1.268_438_004_6 * l3 + 2.609_757_401_1 * m3 - 0.341_319_396_5 * s3,
        -0.004_196_086_3 * l3 - 0.703_418_614_7 * m3 + 1.707_614_701_0 * s3,
    ];
    linear.map(|v| {
        let v = v.clamp(0.0, 1.0);
        if v <= 0.003_130_8 {
            12.92 * v
        } else {
            1.055 * v.powf(1.0 / 2.4) - 0.055
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const CSS: &str = "--hue-post: 297;\n--c-post-solid: oklch(42% 0.185 var(--hue-post));\n--c-post: light-dark(var(--c-post-solid), oklch(74% 0.115 var(--hue-post)));\n--canvas-dark: oklch(17% 0.022 297);\n--icon-post: url(\"data:image/svg+xml,%3Csvg stroke='%23000'/%3E\");";

    #[test]
    fn reads_the_dark_value_and_looks_up_vars() {
        assert_eq!(
            hex(colour(CSS, "--c-post").unwrap()),
            hex(oklch_to_srgb(0.74, 0.115, 297.0))
        );
        assert_eq!(
            hex(colour(CSS, "--c-post-solid").unwrap()),
            hex(oklch_to_srgb(0.42, 0.185, 297.0))
        );
    }

    #[test]
    fn a_token_that_names_itself_is_an_error() {
        let css = "--a: oklch(42% 0.185 var(--b));\n--b: var(--b);";
        assert!(colour(css, "--a").is_err());
    }

    #[test]
    fn converts_oklch() {
        assert_eq!(hex(oklch_to_srgb(1.0, 0.0, 0.0)), "#ffffff");
        assert_eq!(hex(oklch_to_srgb(0.0, 0.0, 0.0)), "#000000");
        // CSS Color 4's own example: oklch(62.8% 0.2577 29.23) is sRGB red.
        assert_eq!(hex(oklch_to_srgb(0.628, 0.2577, 29.23)), "#ff0000");
    }

    #[test]
    fn reads_measures() {
        let css = "--text-lg: 1.25rem;\n--tracking-display: -0.021em;\n--lead-normal: 1.5;";
        assert_eq!(measure(css, "--text-lg").unwrap(), 1.25);
        assert_eq!(measure(css, "--tracking-display").unwrap(), -0.021);
        assert_eq!(measure(css, "--lead-normal").unwrap(), 1.5);
    }

    #[test]
    fn icons_are_drawn_in_white() {
        assert_eq!(icon(CSS, "--icon-post").unwrap(), "<svg stroke='#fff'/>");
    }
}
