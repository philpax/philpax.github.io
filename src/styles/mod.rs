use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

use lightningcss::{
    bundler::{Bundler, ResolveResult, SourceProvider},
    error::ErrorLocation,
    rules::{CssRule, CssRuleList, Location},
    stylesheet::{MinifyOptions, ParserOptions, PrinterOptions, StyleSheet},
};

use crate::{diagnostics::Diagnostic, syntax::SyntaxHighlighter};

/// Where the sheet's source files are, from the site root.
pub const DIRECTORY: &str = "assets/styles";

/// The sheet's design tokens, from the site root. The preview images are drawn with them too.
pub fn tokens_path() -> PathBuf {
    Path::new(DIRECTORY).join("site/tokens.css")
}

/// The sheet's source files, by path from [`DIRECTORY`].
pub type Sources = BTreeMap<String, String>;

/// Where in [`DIRECTORY`] there are source files.
pub const FOLDERS: [&str; 2] = ["", "site/"];

/// Bundles the document styles, `site/` (with its `@import`s) and the highlighter's token
/// colours into one minified sheet. The `@font-face` rules come from `crate::fonts` and are
/// prepended by the caller.
pub fn bundle(sources: &Sources, syntax: &SyntaxHighlighter) -> Result<String, Diagnostic> {
    let files = Files {
        sources,
        syntax: syntax_css(syntax),
    };
    // No browser targets, so newer syntax such as `light-dark()` and `@scope` is kept.
    let mut sheet = Bundler::new(&files, None, ParserOptions::default())
        .bundle(Path::new(ENTRY))
        .map_err(|error| {
            // It reads the files side by side, and gives whichever error it comes to first.
            first_error(&files, ENTRY, &mut BTreeSet::new())
                .unwrap_or_else(|| diagnostic(error.kind.to_string(), error.loc))
        })?;
    if let Some(at) = unreadable_media(&sheet.rules) {
        let location = ErrorLocation {
            filename: sheet.sources[at.source_index as usize].clone(),
            line: at.line,
            column: at.column,
        };
        return Err(diagnostic(
            "this media query can't be read".to_string(),
            Some(location),
        ));
    }
    sheet
        .minify(MinifyOptions::default())
        .map_err(|error| diagnostic(error.kind.to_string(), error.loc))?;
    let printed = sheet
        .to_css(PrinterOptions {
            minify: true,
            ..Default::default()
        })
        .map_err(|error| diagnostic(error.kind.to_string(), error.loc))?;
    Ok(printed.code)
}

// --- Private implementation details ---

/// The file the bundle starts from, which only imports the others.
const ENTRY: &str = "entry.css";
const ENTRY_SOURCE: &str =
    "@import './document.css'; @import './site/site.css'; @import './syntax.css';";
/// The highlighter's generated theme.
const SYNTAX: &str = "syntax.css";

/// The files the bundler reads: the sheet's sources and the two that are generated.
struct Files<'a> {
    sources: &'a Sources,
    syntax: String,
}

impl Files<'_> {
    fn get(&self, name: &str) -> Option<&str> {
        match name {
            ENTRY => Some(ENTRY_SOURCE),
            SYNTAX => Some(&self.syntax),
            _ => self.sources.get(name).map(String::as_str),
        }
    }
}

#[derive(Debug)]
struct NoSuchFile(String);
impl std::fmt::Display for NoSuchFile {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "no such file: {DIRECTORY}/{}", self.0)
    }
}
impl std::error::Error for NoSuchFile {}

impl SourceProvider for Files<'_> {
    type Error = NoSuchFile;

    fn read<'a>(&'a self, file: &Path) -> Result<&'a str, Self::Error> {
        let name = file.to_string_lossy();
        self.get(&name).ok_or_else(|| NoSuchFile(name.into_owned()))
    }

    fn resolve(&self, specifier: &str, importer: &Path) -> Result<ResolveResult, Self::Error> {
        let directory = importer.parent().unwrap_or(Path::new(""));
        let path = paxsite_content::normalize_path(&directory.join(specifier));
        // Checked here, so that the error is placed at the import.
        self.read(&path)?;
        Ok(ResolveResult::File(path))
    }
}

/// The first error in reading order, in the file `name` and those it imports that are not in
/// `seen`.
fn first_error(files: &Files, name: &str, seen: &mut BTreeSet<String>) -> Option<Diagnostic> {
    let options = ParserOptions {
        filename: name.to_string(),
        ..Default::default()
    };
    let sheet = match StyleSheet::parse(files.get(name)?, options) {
        Ok(sheet) => sheet,
        Err(error) => return Some(diagnostic(error.kind.to_string(), error.loc)),
    };
    sheet.rules.0.iter().find_map(|rule| {
        let CssRule::Import(import) = rule else {
            return None;
        };
        match files.resolve(&import.url, Path::new(name)) {
            Ok(ResolveResult::File(path)) => {
                let path = path.to_string_lossy().into_owned();
                let is_new = seen.insert(path.clone());
                is_new.then(|| first_error(files, &path, seen)).flatten()
            }
            Ok(_) => None,
            Err(error) => {
                let location = ErrorLocation {
                    filename: name.to_string(),
                    line: import.loc.line,
                    column: import.loc.column,
                };
                Some(diagnostic(error.to_string(), Some(location)))
            }
        }
    })
}

/// The first `@media` rule without a query. Lightning CSS leaves out a query that it can't read,
/// and the rules inside would then always apply. A browser would never apply them.
fn unreadable_media(rules: &CssRuleList) -> Option<Location> {
    rules.0.iter().find_map(|rule| {
        let nested = match rule {
            CssRule::Media(media) if media.query.media_queries.is_empty() => {
                return Some(media.loc);
            }
            CssRule::Media(rule) => &rule.rules,
            CssRule::Supports(rule) => &rule.rules,
            CssRule::Container(rule) => &rule.rules,
            CssRule::LayerBlock(rule) => &rule.rules,
            CssRule::Scope(rule) => &rule.rules,
            CssRule::StartingStyle(rule) => &rule.rules,
            CssRule::Style(rule) => &rule.rules,
            _ => return None,
        };
        unreadable_media(nested)
    })
}

/// A problem at a place in the sheet's sources, whose lines Lightning CSS counts from 0.
fn diagnostic(message: String, location: Option<ErrorLocation>) -> Diagnostic {
    match location.filter(|at| ![ENTRY, SYNTAX].contains(&at.filename.as_str())) {
        Some(at) => Diagnostic::error(
            Path::new(DIRECTORY).join(at.filename),
            format!("line {}, column {}: {message}", at.line + 1, at.column),
        ),
        None => Diagnostic::error(DIRECTORY, message),
    }
}

/// The highlighter's colours. Light is the default; dark follows the system
/// preference unless `<html>` pins `light`, or a `dark` class pins dark.
///
/// The theme's background and foreground become `--code-background` and
/// `--code-color`. Its other custom properties (e.g. `--accent`) would repaint
/// the site, so they are dropped.
fn syntax_css(syntax: &SyntaxHighlighter) -> String {
    const SCOPE: &str = ".site";
    let light = theme_rules(&syntax.light_theme_css(SCOPE));
    let dark_system = theme_rules(&syntax.dark_theme_css(&format!(":root:not(.light) {SCOPE}")));
    let dark_pinned = theme_rules(&syntax.dark_theme_css(&format!(":root.dark {SCOPE}")));
    // Light rules apply in both themes, so tokens only the light theme colours
    // need resetting in dark.
    let dark_system = reset_missing_tokens(&dark_system, &light);
    let dark_pinned = reset_missing_tokens(&dark_pinned, &light);
    format!(
        "/* Syntax highlighting. */\n{light}\n@media (prefers-color-scheme: dark) {{\n{dark_system}}}\n{dark_pinned}"
    )
}

/// Appends rules for `tokens` to `theme`'s block.
fn add_tokens(theme: &str, tokens: &[(&str, &str)]) -> String {
    let rules: String = tokens
        .iter()
        .map(|(name, colour)| format!("  {name} {{ color: {colour}; }}\n"))
        .collect();
    let end = theme.rfind('}').expect("a theme's rules end its block");
    format!("{}{rules}{}", &theme[..end], &theme[end..])
}

/// Token elements a theme colours: `a-k` for `  a-k { color: … }`.
fn token_names(css: &str) -> std::collections::BTreeSet<&str> {
    css.lines()
        .filter_map(|line| line.trim_start().split_once(" {"))
        .map(|(name, _)| name)
        .filter(|name| name.starts_with("a-"))
        .collect()
}

/// Resets each token that `other` colours but `theme` doesn't to the block's
/// text colour.
fn reset_missing_tokens(theme: &str, other: &str) -> String {
    let own = token_names(theme);
    let resets = token_names(other)
        .into_iter()
        .filter(|name| !own.contains(name))
        .map(|name| (name, "inherit"))
        .collect::<Vec<_>>();
    add_tokens(theme, &resets)
}

/// Renames the block's background and foreground to the sheet's custom
/// properties and drops its others.
fn theme_rules(css: &str) -> String {
    css.lines()
        .filter(|line| !line.trim_start().starts_with("--"))
        .map(|line| {
            let indent = &line[..line.len() - line.trim_start().len()];
            let line = line.trim_start();
            if let Some(value) = line.strip_prefix("background:") {
                format!("{indent}--code-background:{value}\n")
            } else if let Some(value) = line.strip_prefix("color:") {
                format!("{indent}--code-color:{value}\n")
            } else {
                format!("{indent}{line}\n")
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The site's own.
    fn site_sources() -> Sources {
        let directory = Path::new(env!("CARGO_MANIFEST_DIR")).join(DIRECTORY);
        let mut sources = Sources::new();
        for folder in FOLDERS {
            for entry in std::fs::read_dir(directory.join(folder)).unwrap() {
                let path = entry.unwrap().path();
                if path.extension().is_some_and(|extension| extension == "css") {
                    let name = path.file_name().unwrap().to_str().unwrap();
                    let source = std::fs::read_to_string(&path).unwrap();
                    sources.insert(format!("{folder}{name}"), source);
                }
            }
        }
        sources
    }

    /// The smallest set of files that bundles, with `site` as `site/site.css`.
    fn sources(site: &str) -> Sources {
        Sources::from([
            ("document.css".into(), "html { height: 100%; }".into()),
            ("site/site.css".into(), site.into()),
            ("site/a.css".into(), ".a { color: red; }".into()),
        ])
    }

    #[test]
    fn files_are_bundled_in_order() {
        let css = bundle(
            &sources("@import './a.css'; .b { color: blue; }"),
            &SyntaxHighlighter::default(),
        )
        .unwrap();
        let at = |text: &str| {
            css.find(text)
                .unwrap_or_else(|| panic!("no {text} in {css}"))
        };
        assert!(at("html{height:100%}") < at(".a{color:red}"));
        assert!(at(".a{color:red}") < at(".b{color:"));
        assert!(at(".b{color:") < at("--code-background"));
        assert!(!css.contains("@import"));
    }

    #[test]
    fn errors_name_the_file_and_line() {
        let syntax = SyntaxHighlighter::default();
        let error = bundle(&sources("\n@import './gone.css';"), &syntax).unwrap_err();
        assert_eq!(
            error.to_string(),
            "error: assets/styles/site/site.css: line 2, column 1: \
             no such file: assets/styles/site/gone.css"
        );
        let error = bundle(&sources("\n\n.x { color: red; } }"), &syntax).unwrap_err();
        assert_eq!(
            error.source.as_deref(),
            Some(Path::new("assets/styles/site/site.css"))
        );
        assert!(error.message.starts_with("line 3, "), "{error}");
    }

    /// There is no such file as the one that imports it.
    #[test]
    fn a_missing_first_file_is_not_placed_in_one_that_is_generated() {
        let mut sources = sources("");
        sources.remove("document.css");
        let error = bundle(&sources, &SyntaxHighlighter::default()).unwrap_err();
        assert_eq!(
            error.to_string(),
            "error: assets/styles: no such file: assets/styles/document.css"
        );
    }

    /// Whichever the bundler finds first, which varies.
    #[test]
    fn of_several_errors_the_first_is_given() {
        let mut sources = sources("@import './a.css';\n@import './gone.css';");
        sources.insert("site/a.css".into(), "\n.a { color: red; } }".into());
        let syntax = SyntaxHighlighter::default();
        for _ in 0..50 {
            let error = bundle(&sources, &syntax).unwrap_err().to_string();
            assert!(error.contains("site/a.css: line 2, "), "{error}");
        }
    }

    #[test]
    fn media_queries_that_cannot_be_read_are_errors() {
        let syntax = SyntaxHighlighter::default();
        for query in ["(width >)", "screen and"] {
            let nested = format!(".x {{\n  @media {query} {{ color: red; }}\n}}");
            let error = bundle(&sources(&nested), &syntax).unwrap_err();
            assert_eq!(
                error.to_string(),
                "error: assets/styles/site/site.css: line 2, column 3: \
                 this media query can't be read"
            );
        }
        assert!(
            bundle(
                &sources("@media (width > 1px) { a { color: red; } }"),
                &syntax
            )
            .is_ok()
        );
    }

    #[test]
    fn minified_sheet_keeps_modern_rules() {
        let sources = site_sources();
        let source: String = sources.values().map(String::as_str).collect();
        let css = bundle(&sources, &SyntaxHighlighter::default()).unwrap();
        // Each of them, and not only one of each kind.
        for rule in ["@scope", "@container", "@property", "@media", "@supports"] {
            let count = |css: &str| css.matches(rule).count();
            assert!(count(&source) > 0, "the sheet no longer uses {rule}");
            assert!(count(&css) >= count(&source), "minifying lost a {rule}");
        }
        for rule in ["@layer", "light-dark(", "color-mix(", "oklch("] {
            assert!(source.contains(rule), "the sheet no longer uses {rule}");
            assert!(css.contains(rule), "minifying lost {rule}");
        }
        assert!(css.len() < source.len());
    }

    /// Lightning CSS folds `animation-timeline` into the `animation` shorthand, and browsers
    /// then drop the whole declaration.
    #[test]
    fn scroll_timelines_stay_out_of_the_shorthand() {
        let css = bundle(&site_sources(), &SyntaxHighlighter::default()).unwrap();
        let shorthands: Vec<_> = css
            .split(['{', '}', ';'])
            .filter(|declaration| declaration.starts_with("animation:"))
            .filter(|declaration| declaration.contains("scroll(") || declaration.contains("view("))
            .collect();
        assert_eq!(shorthands, [""; 0]);
        assert!(css.contains("animation-timeline:scroll("));
    }

    #[test]
    fn content_strings_survive_minifying() {
        let sources = site_sources();
        let characters = |css: &str| -> std::collections::BTreeSet<char> {
            crate::fonts::css_content_strings(css).chars().collect()
        };
        let source: String = sources.values().map(String::as_str).collect();
        let css = bundle(&sources, &SyntaxHighlighter::default()).unwrap();
        assert!(!characters(&source).is_empty());
        assert_eq!(characters(&css), characters(&source));
    }

    #[test]
    fn tokens_only_one_theme_colours_are_reset_in_the_other() {
        let dark = ".d {\n  a-k { color: #fff; }\n}\n";
        let light = ".l {\n  a-k { color: #000; }\n  a-p { color: #111; }\n}\n";
        assert_eq!(
            reset_missing_tokens(dark, light),
            ".d {\n  a-k { color: #fff; }\n  a-p { color: inherit; }\n}\n"
        );
    }

    #[test]
    fn theme_rules_keep_tokens_and_rename_the_block_colours() {
        let css = ".x {\n  background: #fff;\n  --bg: #fff;\n  color: #000;\n  --accent: #f00;\n  a-k { color: #123; }\n}\n";
        assert_eq!(
            theme_rules(css),
            ".x {\n  --code-background: #fff;\n  --code-color: #000;\n  a-k { color: #123; }\n}\n"
        );
    }
}
