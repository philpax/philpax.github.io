//! Build-time font subsetting: each face is cut to the characters the pages set in it,
//! instanced to the axes the sheet uses, and served as WOFF2.

use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
};

use anyhow::Context as _;
use paxsite_engine::{Make, artifact_hash};
use serde::{Deserialize, Serialize};

use crate::artifacts::{self, Source};

mod subset;
mod text;
pub use subset::static_instance;
pub use text::Characters;
#[cfg(test)]
pub use text::css_content_strings;

/// Original fonts and their licences, from the site root.
pub const SOURCE_DIR: &str = "assets/source/fonts";

/// One face, cut to the characters it sets.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Font {
    /// Its name in [`FACES`], which says how it is instanced.
    face: String,
    /// Its original.
    source: Source,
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
        subset::cut(face, &self.source.read(root)?, &self.characters)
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
            characters: characters.get(face.role).iter().collect(),
        })
        .collect()
}

/// The fonts to serve in place of `current` for pages that ask for `wanted`, or `None` if
/// `current` will do. What counts is the characters that were asked for: a font leaves out those
/// that its original doesn't have, and would never have them all.
///
/// While the site has errors, `wanted` can lack the characters of a page that can't be rendered,
/// so the new ones keep all that `current` have.
pub fn recut(current: &[Font], wanted: &[Font], has_errors: bool) -> Option<Vec<Font>> {
    let of_face = |wanted: &Font| current.iter().find(|font| font.face == wanted.face);
    let is_covered = |wanted: &Font| {
        of_face(wanted).is_some_and(|font| {
            let has: BTreeSet<char> = font.characters.chars().collect();
            font.source == wanted.source && wanted.characters.chars().all(|c| has.contains(&c))
        })
    };
    if wanted.iter().all(is_covered) {
        return None;
    }
    let mut fonts = wanted.to_vec();
    if has_errors {
        for font in &mut fonts {
            let before = of_face(font).map_or("", |font| &font.characters);
            let all: BTreeSet<char> = before.chars().chain(font.characters.chars()).collect();
            font.characters = all.into_iter().collect();
        }
    }
    Some(fonts)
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
    fn fonts_are_cut_again_for_what_was_not_asked_for() {
        let font = |characters: &str, hash: &str| Font {
            face: "figtree".into(),
            source: Source {
                path: "figtree.ttf".into(),
                hash: hash.into(),
            },
            characters: characters.into(),
        };
        let current = [font("abc", "1")];
        assert_eq!(recut(&current, &[font("ab", "1")], false), None);
        let wanted = [font("ad", "1")];
        assert_eq!(recut(&current, &wanted, false).unwrap(), wanted);
        // Whatever sets the others can't be rendered at the moment.
        let kept = [font("abcd", "1")];
        assert_eq!(recut(&current, &wanted, true).unwrap(), kept);
        assert_eq!(recut(&kept, &wanted, false), None);

        let another = [font("a", "2")];
        assert_eq!(recut(&current, &another, false).unwrap(), another);
        assert_eq!(recut(&current, &another, true).unwrap(), [font("abc", "2")]);
        assert_eq!(recut(&[], &wanted, true).unwrap(), wanted);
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
            source: Source {
                path: face.path(),
                hash: artifacts::sha256(&source),
            },
            characters: "ab".into(),
        };
        let whole = font.make(root).unwrap();
        assert_eq!(whole, font.make(root).unwrap());
        assert!(whole.starts_with(b"wOF2"));

        let cut = subset::instance_and_subset(face, &source, "ab").unwrap();
        let cut = ttf_parser::Face::parse(&cut, 0).unwrap();
        assert!(cut.glyph_index('a').is_some() && cut.glyph_index('b').is_some());
        assert!(cut.glyph_index('c').is_none());

        let mut other = font;
        other.source.hash.clear();
        assert!(other.make(root).is_err());
    }
}
