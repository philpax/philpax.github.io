//! Build-time font subsetting: each face is cut to the characters the pages set in it,
//! instanced to the axes the sheet uses, and served as WOFF2.

use std::path::{Path, PathBuf};

use anyhow::Context as _;
use paxsite_engine::{Make, Source, artifact_hash};
use serde::{Deserialize, Serialize};

use crate::artifacts;

mod axes;
mod subset;
mod text;
pub use axes::{Axis, static_instance};
pub use text::Characters;
use text::Role;
#[cfg(test)]
pub use text::css_content_strings;

/// Original fonts and their licences, from the site root.
pub const SOURCE_DIR: &str = "assets/source/fonts";

/// One face, cut to the characters it sets.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Font {
    /// The served file's stem, which is also its name in [`FACES`].
    pub face: String,
    /// Its original.
    pub source: Source,
    /// How it is instanced. An axis that isn't here keeps its full range.
    pub axes: Vec<Axis>,
    /// In order, each once.
    pub characters: String,
}

impl Make for Font {
    const KIND: &'static str = "font";
    const EXTENSION: &'static str = "woff2";

    fn version() -> String {
        let sources = [include_str!("axes.rs"), include_str!("subset.rs")];
        let crates = ["mkwebfont_hb-subset", "ttf2woff2", "brotli"];
        artifacts::version(&sources, &crates)
    }

    fn sources(&self) -> Vec<&Source> {
        vec![&self.source]
    }

    fn make(&self, root: &Path) -> anyhow::Result<Vec<u8>> {
        let path = &self.source.path;
        subset::cut(&self.source.read(root)?, &self.axes, &self.characters).with_context(|| {
            let file = path.strip_prefix(SOURCE_DIR).unwrap_or(path);
            format!("failed to cut {}", file.display())
        })
    }
}

impl Font {
    /// Its file, from the root of the output. The name changes with the contents, so a browser
    /// can keep it.
    pub fn output(&self) -> PathBuf {
        let hash = artifact_hash(self).expect("strings can be serialised");
        format!("fonts/{}.{hash}.{}", self.face, Self::EXTENSION).into()
    }
}

/// The original of each face, from the site root.
pub fn source_paths() -> impl Iterator<Item = PathBuf> {
    FACES.iter().map(Face::path)
}

/// Every face, cut to its share of `characters`. `sources` are the files at [`source_paths`].
pub fn covering(characters: &Characters, sources: Vec<Source>) -> Vec<Font> {
    FACES
        .iter()
        .zip(sources)
        .map(|(face, source)| Font {
            face: face.name.to_string(),
            source,
            axes: face.axes.to_vec(),
            characters: characters.of_role(face.role).collect(),
        })
        .collect()
}

/// The `@font-face` rules for `fonts`.
pub fn rules(fonts: &[Font]) -> String {
    let rules: Vec<_> = fonts
        .iter()
        .filter_map(|font| {
            let face = FACES.iter().find(|face| face.name == font.face)?;
            Some(rule(face, &font.axes, &font.output()))
        })
        .collect();
    rules.join("\n")
}

// --- Private implementation details ---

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
    /// See [`Font::axes`]. The rule's `font-weight` follows the weight, or is 400 without it.
    axes: &'static [Axis],
}

impl Face {
    fn path(&self) -> PathBuf {
        Path::new(SOURCE_DIR).join(self.source)
    }
}

const WEIGHT: [u8; 4] = *b"wght";
const OPTICAL_SIZE: [u8; 4] = *b"opsz";

/// Weights the sheet uses per face (tokens.css: 400, 500, 560, 600); reading
/// and UI faces also get the 700 that browsers give `b` and `strong`. Optical
/// size follows font size, so it's narrowed to each face's type scale sizes;
/// the browser clamps outside them.
const FACES: &[Face] = &[
    Face {
        name: "source-serif-4",
        family: "Source Serif 4 Variable",
        italic: false,
        source: "sourceserif4/SourceSerif4[opsz,wght].ttf",
        role: Role::Body,
        // Prose 17px, small text down to 12px, standfirst 20px.
        axes: &[
            Axis::Range(WEIGHT, 400.0, 700.0),
            Axis::Range(OPTICAL_SIZE, 12.0, 20.0),
        ],
    },
    Face {
        name: "source-serif-4-italic",
        family: "Source Serif 4 Variable",
        italic: true,
        source: "sourceserif4/SourceSerif4-Italic[opsz,wght].ttf",
        role: Role::Body,
        axes: &[
            Axis::Range(WEIGHT, 400.0, 700.0),
            Axis::Range(OPTICAL_SIZE, 12.0, 20.0),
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
            Axis::Range(WEIGHT, 400.0, 600.0),
            Axis::Range(OPTICAL_SIZE, 20.0, 42.0),
            Axis::Default(*b"SOFT"),
            Axis::Default(*b"WONK"),
        ],
    },
    Face {
        name: "figtree",
        family: "Figtree Variable",
        italic: false,
        source: "figtree/Figtree[wght].ttf",
        role: Role::Ui,
        axes: &[Axis::Range(WEIGHT, 400.0, 700.0)],
    },
    Face {
        name: "alegreya",
        family: "Alegreya Variable",
        italic: false,
        source: "alegreya/Alegreya[wght].ttf",
        role: Role::Wordmark,
        axes: &[Axis::Pin(WEIGHT, 600.0)],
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

fn rule(face: &Face, axes: &[Axis], output: &Path) -> String {
    let weight = axes
        .iter()
        .find_map(|axis| match *axis {
            Axis::Pin(WEIGHT, w) => Some(format!("{w}")),
            Axis::Range(WEIGHT, min, max) => Some(format!("{min} {max}")),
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
        crate::styles::site_sources()["tokens.css"].clone()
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
                Axis::Range(WEIGHT, min, max) => Some((min, max)),
                _ => None,
            }) else {
                continue;
            };
            for w in &weights {
                assert!((min..=max).contains(w), "{} lacks weight {w}", face.name);
            }
        }
    }

    /// A browser asks for the optical size that the text's size is in pixels.
    #[test]
    fn optical_sizes_are_those_of_the_type_scale() {
        let tokens = tokens();
        let pixels = |token: &str| -> f32 {
            let (_, value) = tokens.split_once(&format!("{token}: ")).unwrap();
            let (rem, _) = value.split_once("rem;").unwrap();
            rem.parse::<f32>().unwrap() * 16.0
        };
        for face in FACES {
            let range = face.axes.iter().find_map(|axis| match *axis {
                Axis::Range(OPTICAL_SIZE, min, max) => Some((min, max)),
                _ => None,
            });
            // The smallest and the largest size that the sheet sets the face in.
            let sizes = match face.role {
                Role::Body => Some(("--text-xs", "--text-lg")),
                Role::Display => Some(("--text-lg", "--text-4xl")),
                Role::Ui | Role::Mono | Role::Wordmark => None,
            };
            let sizes = sizes.map(|(least, most)| (pixels(least), pixels(most)));
            assert_eq!(range, sizes, "{}", face.name);
        }
    }

    #[test]
    fn rules_follow_the_weight_axis() {
        let size = Axis::Range(OPTICAL_SIZE, 12.0, 20.0);
        for (weight, expected) in [
            (
                Some(Axis::Range(WEIGHT, 300.0, 800.0)),
                "font-weight: 300 800;",
            ),
            (Some(Axis::Pin(WEIGHT, 560.0)), "font-weight: 560;"),
            (None, "font-weight: 400;"),
        ] {
            let axes: Vec<_> = [size].into_iter().chain(weight).collect();
            let rule = rule(&FACES[0], &axes, Path::new("x.woff2"));
            assert!(rule.contains(expected), "{rule}");
        }
    }

    #[test]
    fn a_cut_has_the_characters_asked_for() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let face = FACES.iter().find(|face| face.name == "figtree").unwrap();
        let source = std::fs::read(root.join(face.path())).unwrap();
        let font = Font {
            face: face.name.into(),
            source: Source {
                path: face.path(),
                hash: artifacts::sha256(&source),
            },
            axes: face.axes.to_vec(),
            characters: "ab".into(),
        };
        let whole = font.make(root).unwrap();
        assert_eq!(whole, font.make(root).unwrap());
        assert!(whole.starts_with(b"wOF2"));

        let cut = subset::instance_and_subset(&source, face.axes, "ab").unwrap();
        let cut = ttf_parser::Face::parse(&cut, 0).unwrap();
        assert!(cut.glyph_index('a').is_some() && cut.glyph_index('b').is_some());
        assert!(cut.glyph_index('c').is_none());
    }
}
