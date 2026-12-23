//! Build-time font subsetting: each face is cut to the characters the pages set in it,
//! instanced to the axes the sheet uses, and served as WOFF2.

use std::path::{Path, PathBuf};

use anyhow::Context as _;
use paxsite_engine::{Make, artifact_hash};
use serde::{Deserialize, Serialize};

use crate::artifacts;

mod subset;
mod text;
pub use text::Characters;
#[cfg(test)]
pub use text::css_content_strings;

/// One face, cut to the characters it sets.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Font {
    /// Its name in [`FACES`], which says how it is instanced.
    face: String,
    /// The SHA-256 of its original.
    source_hash: String,
    /// In order, each once.
    characters: String,
}

impl Make for Font {
    const KIND: &'static str = "font";
    const EXTENSION: &'static str = "woff2";

    fn version() -> String {
        /// To raise when upgrading `mkwebfont_hb-subset` or `ttf2woff2`.
        const DEPENDENCIES: u32 = 1;
        let sources = [include_str!("mod.rs"), include_str!("subset.rs")];
        artifacts::version(&sources, DEPENDENCIES)
    }

    fn make(&self, root: &Path) -> anyhow::Result<Vec<u8>> {
        let face = (FACES.iter())
            .find(|face| face.name == self.face)
            .with_context(|| format!("there is no face named {:?}", self.face))?;
        let source = artifacts::read_source(&root.join(face.path()), &self.source_hash)?;
        subset::cut(face, &source, &self.characters)
            .with_context(|| format!("failed to cut {}", face.source))
    }
}

impl Font {
    #[cfg(test)]
    pub fn face(&self) -> &str {
        &self.face
    }

    /// Its file, from the root of the output. The name changes with the contents, so a browser
    /// can keep it.
    pub fn output(&self) -> PathBuf {
        let hash = artifact_hash(self).expect("strings can be serialised");
        format!("fonts/{}.{hash}.{}", self.face, Self::EXTENSION).into()
    }
}

/// The original of each face, from the site root.
pub fn sources() -> impl Iterator<Item = PathBuf> {
    FACES.iter().map(Face::path)
}

/// Every face, cut to its share of `characters`. `source_hashes` are those of [`sources`].
pub fn covering(
    characters: &Characters,
    source_hashes: impl IntoIterator<Item = String>,
) -> Vec<Font> {
    FACES
        .iter()
        .zip(source_hashes)
        .map(|(face, source_hash)| Font {
            face: face.name.to_string(),
            source_hash,
            characters: characters.get(face.role).iter().collect(),
        })
        .collect()
}

/// The `@font-face` rules for `fonts`.
pub fn rules(fonts: &[Font]) -> String {
    let rules: Vec<_> = fonts
        .iter()
        .filter_map(|font| {
            let face = FACES.iter().find(|face| face.name == font.face)?;
            Some(rule(face, &font.output()))
        })
        .collect();
    rules.join("\n")
}

/// A face from `SOURCE_DIR` pinned on every axis, all glyphs kept, as TTF; for
/// renderers that can't vary axes (the preview images). `axes` must name every
/// axis the font has: a value, or `None` for the default.
pub fn static_instance(source: &str, axes: &[(&[u8; 4], Option<f32>)]) -> anyhow::Result<Vec<u8>> {
    let path = Path::new(SOURCE_DIR).join(source);
    let bytes = std::fs::read(&path).with_context(|| format!("failed to read {path:?}"))?;
    subset::static_instance(&bytes, axes).with_context(|| format!("failed to instance {path:?}"))
}

// --- Private implementation details ---

/// Original fonts and their licences.
const SOURCE_DIR: &str = "assets/source/fonts";

/// A face as the sheet uses it.
struct Face {
    /// The served file's stem.
    name: &'static str,
    /// The family `tokens.css` names.
    family: &'static str,
    italic: bool,
    /// The file under `SOURCE_DIR`.
    source: &'static str,
    /// Which text it sets.
    role: Role,
    /// How each axis is instanced; an axis not listed keeps its full range.
    /// The rule's `font-weight` follows `wght`, or is 400 without it.
    axes: &'static [Axis],
}

impl Face {
    fn path(&self) -> PathBuf {
        Path::new(SOURCE_DIR).join(self.source)
    }
}

/// Which of the sheet's faces a font is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Role {
    /// `--f-ui`, the default: everything.
    Ui,
    /// `--f-display`: headings.
    Display,
    /// `--f-body`: prose and the other reading text.
    Body,
    /// `--f-mono`: code.
    Mono,
    /// `--f-wordmark`: the site's name.
    Wordmark,
}

#[derive(Debug, Clone, Copy)]
enum Axis {
    /// Fixed at a value.
    Pin(&'static [u8; 4], f32),
    /// Fixed at the font's default.
    Default(&'static [u8; 4]),
    /// Narrowed to a range.
    Range(&'static [u8; 4], f32, f32),
}

/// Weights the sheet uses per face (tokens.css: 400, 500, 560, 600); reading
/// and UI faces also get 700 from `bolder` on `b`/`strong`. Optical size
/// follows font size, so it's narrowed to each face's type scale sizes; the
/// browser clamps outside them.
const FACES: &[Face] = &[
    Face {
        name: "source-serif-4",
        family: "Source Serif 4 Variable",
        italic: false,
        source: "sourceserif4/SourceSerif4[opsz,wght].ttf",
        role: Role::Body,
        // Prose 17px, small text down to 12px, standfirst 20px.
        axes: &[
            Axis::Range(b"wght", 400.0, 700.0),
            Axis::Range(b"opsz", 12.0, 20.0),
        ],
    },
    Face {
        name: "source-serif-4-italic",
        family: "Source Serif 4 Variable",
        italic: true,
        source: "sourceserif4/SourceSerif4-Italic[opsz,wght].ttf",
        role: Role::Body,
        axes: &[
            Axis::Range(b"wght", 400.0, 700.0),
            Axis::Range(b"opsz", 12.0, 20.0),
        ],
    },
    Face {
        name: "fraunces",
        family: "Fraunces Variable",
        italic: false,
        source: "fraunces/Fraunces[SOFT,WONK,opsz,wght].ttf",
        role: Role::Display,
        // Headings `--text-lg` (20px) to `--text-4xl` (42px).
        axes: &[
            Axis::Range(b"wght", 400.0, 600.0),
            Axis::Range(b"opsz", 20.0, 42.0),
            Axis::Default(b"SOFT"),
            Axis::Default(b"WONK"),
        ],
    },
    Face {
        name: "figtree",
        family: "Figtree Variable",
        italic: false,
        source: "figtree/Figtree[wght].ttf",
        role: Role::Ui,
        axes: &[Axis::Range(b"wght", 400.0, 700.0)],
    },
    Face {
        name: "alegreya",
        family: "Alegreya Variable",
        italic: false,
        source: "alegreya/Alegreya[wght].ttf",
        role: Role::Wordmark,
        axes: &[Axis::Pin(b"wght", 600.0)],
    },
    Face {
        name: "iosevka",
        family: "Iosevka",
        italic: false,
        source: "iosevka/Iosevka-Regular.ttf",
        role: Role::Mono,
        axes: &[],
    },
];

fn rule(face: &Face, output: &Path) -> String {
    let weight = face
        .axes
        .iter()
        .find_map(|axis| match *axis {
            Axis::Pin(b"wght", w) => Some(format!("{w}")),
            Axis::Range(b"wght", min, max) => Some(format!("{min} {max}")),
            _ => None,
        })
        .unwrap_or_else(|| "400".to_string());
    format!(
        "@font-face {{\n  font-family: '{family}';\n  font-style: {style};\n  font-weight: {weight};\n  font-display: swap;\n  src: url(/{output}) format('woff2');\n}}\n",
        family = face.family,
        style = if face.italic { "italic" } else { "normal" },
        output = output.display(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tokens() -> String {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        std::fs::read_to_string(root.join(crate::styles::DIRECTORY).join("site/tokens.css"))
            .unwrap()
    }

    #[test]
    fn every_family_is_one_the_sheet_names() {
        let tokens = tokens();
        for face in FACES {
            assert!(
                tokens.contains(&format!("'{}'", face.family)),
                "{} is not in tokens.css",
                face.family
            );
        }
    }

    #[test]
    fn every_weight_token_is_covered() {
        let weights: Vec<f32> = tokens()
            .lines()
            .filter_map(|l| l.trim().strip_prefix("--font-weight-"))
            .filter_map(|l| l.split_once(':'))
            .map(|(_, v)| v.trim().trim_end_matches(';').parse().unwrap())
            .collect();
        assert!(!weights.is_empty());
        for face in FACES.iter().filter(|f| f.role != Role::Wordmark) {
            let Some((min, max)) = face.axes.iter().find_map(|a| match *a {
                Axis::Range(b"wght", min, max) => Some((min, max)),
                _ => None,
            }) else {
                continue;
            };
            for w in &weights {
                assert!((min..=max).contains(w), "{} lacks weight {w}", face.name);
            }
        }
    }

    #[test]
    fn rules_follow_the_weight_axis() {
        let serif = rule(&FACES[0], Path::new("x.woff2"));
        assert!(serif.contains("font-weight: 400 700;"));
        assert!(serif.contains("font-display: swap;"));
        let mono = FACES.iter().find(|f| f.role == Role::Mono).unwrap();
        assert!(rule(mono, Path::new("x.woff2")).contains("font-weight: 400;"));
    }

    #[test]
    fn a_cut_has_the_characters_asked_for() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let face = FACES.iter().find(|face| face.name == "figtree").unwrap();
        let source = std::fs::read(root.join(face.path())).unwrap();
        let font = Font {
            face: face.name.into(),
            source_hash: artifacts::sha256(&source),
            characters: "ab".into(),
        };
        let whole = font.make(root).unwrap();
        assert_eq!(whole, font.make(root).unwrap());
        assert!(whole.starts_with(b"wOF2"));

        let cut = subset::instance_and_subset(face, &source, "ab").unwrap();
        let cut = ttf_parser::Face::parse(&cut, 0).unwrap();
        assert!(cut.glyph_index('a').is_some() && cut.glyph_index('b').is_some());
        assert!(cut.glyph_index('c').is_none());

        let other = Font {
            source_hash: String::new(),
            ..font
        };
        assert!(other.make(root).is_err());
    }
}
