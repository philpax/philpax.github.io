//! Build-time font subsetting: each face is cut to the characters the pages set in it,
//! instanced to the axes the sheet uses, and served as WOFF2.

use std::path::{Path, PathBuf};

use anyhow::Context as _;
use paxsite_engine::{Artifact, Make, Source, artifact_hash};
use serde::Serialize;

use crate::artifacts;

mod axes;
mod subset;
mod text;
pub use axes::{Axis, instance};
pub use text::Characters;
use text::Role;
#[cfg(test)]
pub use text::css_content_strings;

/// Original fonts and their licences, from the site root.
pub const SOURCE_DIR: &str = "assets/source/fonts";

/// A font that the stylesheet names.
#[derive(Debug, Clone, PartialEq)]
pub struct FontFile {
    face: &'static Face,
    /// From the root of the output.
    pub path: PathBuf,
    /// The original, from the site root.
    pub source: PathBuf,
    pub font: Artifact,
}

/// The original of each face, from the site root.
pub fn source_paths() -> impl Iterator<Item = PathBuf> {
    FACES.iter().map(Face::path)
}

/// Every face, cut to its share of `characters`. `sources` are the files at [`source_paths`], in
/// the same order.
pub fn cut(characters: &Characters, sources: Vec<Source>) -> Vec<FontFile> {
    let faces = FACES.iter().zip(sources);
    let files = faces.map(|(face, source)| {
        let characters = characters.of_role(face.role).collect();
        let axes = face.axes;
        let path = source.path.clone();
        file(
            face,
            path,
            CutFont {
                source,
                axes,
                characters,
            },
        )
    });
    files.collect()
}

/// Every face with all of its characters, and otherwise the same as if it were cut. Making these
/// takes less time than cutting, and they don't depend on the pages. They are many times larger.
pub fn whole(sources: Vec<Source>) -> Vec<FontFile> {
    let faces = FACES.iter().zip(sources);
    let files = faces.map(|(face, source)| {
        let axes = face.axes;
        file(face, source.path.clone(), WholeFont { source, axes })
    });
    files.collect()
}

/// The `@font-face` rules for `fonts`.
pub fn rules(fonts: &[FontFile]) -> String {
    let rules: Vec<_> = fonts
        .iter()
        .map(|font| rule(font.face, &font.path))
        .collect();
    rules.join("\n")
}

// --- Private implementation details ---

/// One face, cut to the characters that the pages set in it.
#[derive(Debug, Clone, PartialEq, Serialize)]
struct CutFont {
    source: Source,
    axes: &'static [Axis],
    /// In order, each once.
    characters: String,
}

impl Make for CutFont {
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
        let cut = subset::cut(&self.source.read(root)?, self.axes, &self.characters);
        cut.with_context(|| failure(&self.source))
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
struct WholeFont {
    source: Source,
    axes: &'static [Axis],
}

impl Make for WholeFont {
    const KIND: &'static str = "font";
    const EXTENSION: &'static str = "ttf";

    fn version() -> String {
        CutFont::version()
    }

    fn sources(&self) -> Vec<&Source> {
        vec![&self.source]
    }

    fn make(&self, root: &Path) -> anyhow::Result<Vec<u8>> {
        let whole = axes::instance(&self.source.read(root)?, self.axes);
        whole.with_context(|| failure(&self.source))
    }
}

fn failure(source: &Source) -> String {
    let file = source.path.strip_prefix(SOURCE_DIR);
    format!("failed to cut {}", file.unwrap_or(&source.path).display())
}

/// The name has a hash of what the font is made from, so a browser can keep the file.
fn file<M: Make>(face: &'static Face, source: PathBuf, font: M) -> FontFile {
    let hash = artifact_hash(&font).expect("strings can be serialised");
    FontFile {
        face,
        path: format!("fonts/{}.{hash}.{}", face.name, M::EXTENSION).into(),
        source,
        font: Artifact::new(font),
    }
}

#[derive(Debug, PartialEq)]
struct Face {
    /// The served file's stem.
    name: &'static str,
    /// The family `tokens.css` names.
    family: &'static str,
    italic: bool,
    /// The file under `SOURCE_DIR`.
    source: &'static str,
    role: Role,
    /// An axis that isn't here keeps its full range. The face's `font-weight` in the sheet is that of the weight axis, or 400
    /// without one.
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

fn rule(face: &Face, output: &Path) -> String {
    let weight = face
        .axes
        .iter()
        .find_map(|axis| match *axis {
            Axis::Pin(WEIGHT, w) => Some(format!("{w}")),
            Axis::Range(WEIGHT, min, max) => Some(format!("{min} {max}")),
            _ => None,
        })
        .unwrap_or_else(|| "400".to_string());
    let format = match output
        .extension()
        .is_some_and(|extension| extension == "ttf")
    {
        true => "truetype",
        false => "woff2",
    };
    format!(
        "@font-face {{\n  font-family: '{family}';\n  font-style: {style};\n  font-weight: {weight};\n  font-display: swap;\n  src: url(/{output}) format('{format}');\n}}\n",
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

    /// Browsers set the optical size to the font size in CSS pixels.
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
        for (name, weight) in [
            ("figtree", "font-weight: 400 700;"),
            ("alegreya", "font-weight: 600;"),
            ("iosevka", "font-weight: 400;"),
        ] {
            let face = FACES.iter().find(|face| face.name == name).unwrap();
            let rule = rule(face, Path::new("x.woff2"));
            assert!(rule.contains(weight), "{rule}");
        }
    }

    /// A page looks the same with either, as far as its characters go.
    #[test]
    fn a_cut_has_the_characters_asked_for_and_a_whole_font_has_all() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let face = FACES.iter().find(|face| face.name == "figtree").unwrap();
        let read = std::fs::read(root.join(face.path())).unwrap();
        let source = Source {
            path: face.path(),
            hash: artifacts::sha256(&read),
        };
        let cut = CutFont {
            source: source.clone(),
            axes: face.axes,
            characters: "ab".into(),
        };
        let packed = cut.make(root).unwrap();
        assert_eq!(packed, cut.make(root).unwrap());
        assert!(packed.starts_with(b"wOF2"));

        let axes = face.axes;
        let whole = WholeFont { source, axes }.make(root).unwrap();
        let cut = subset::instance_and_subset(&read, face.axes, "ab").unwrap();
        let [cut, whole] = [&cut, &whole].map(|font| ttf_parser::Face::parse(font, 0).unwrap());
        assert!(cut.glyph_index('b').is_some() && cut.glyph_index('c').is_none());
        assert!(whole.glyph_index('b').is_some() && whole.glyph_index('Ж').is_none());
        assert_eq!(whole.number_of_glyphs(), {
            ttf_parser::Face::parse(&read, 0)
                .unwrap()
                .number_of_glyphs()
        });
        let weights = |font: &ttf_parser::Face| {
            let axis = font.variation_axes().into_iter().next().unwrap();
            (axis.min_value, axis.max_value)
        };
        assert_eq!(weights(&whole), weights(&cut));
    }
}
