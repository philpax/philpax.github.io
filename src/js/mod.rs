use std::path::Path;

use oxc::{
    allocator::Allocator,
    ast::ast::Program,
    codegen::{Codegen, CodegenOptions, CommentOptions},
    minifier::{MangleOptions, Minifier, MinifierOptions},
    parser::{ParseOptions, Parser},
    semantic::SemanticBuilder,
    span::SourceType,
};

use crate::diagnostics::Diagnostic;

/// Where the scripts are, from the site root.
pub const DIRECTORY: &str = "assets/scripts";

/// The scripts on every page, in the order they run.
pub const FILES: [&str; 3] = ["website.js", "bluesky.js", "shader.js"];

/// Reloads a page when the development server restarts.
pub const RELOAD: &str = include_str!("reload.js");

/// Joins `scripts`, given by name and source, and minifies the result.
pub fn bundle(scripts: &[(String, String)]) -> Result<String, Diagnostic> {
    // Each is parsed on its own first, so that an error is placed in its file.
    for (name, source) in scripts {
        parse(&Allocator::default(), name, source)?;
    }

    let joined = scripts
        .iter()
        .map(|(_, source)| source.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    let allocator = Allocator::default();
    let mut program = parse(&allocator, "the joined scripts", &joined)?;
    let minified = Minifier::new(MinifierOptions {
        // The scripts share the page's global scope, so top-level names stay.
        mangle: Some(MangleOptions {
            top_level: Some(false),
            ..Default::default()
        }),
        ..Default::default()
    })
    .minify(&allocator, &mut program);
    Ok(Codegen::new()
        .with_options(CodegenOptions {
            minify: true,
            comments: CommentOptions::disabled(),
            ..Default::default()
        })
        .with_scoping(minified.scoping)
        .build(&program)
        .code)
}

// --- Private implementation details ---

/// Parses a classic script, not a module, and finds everything that would keep a browser from
/// running it.
fn parse<'a>(
    allocator: &'a Allocator,
    name: &str,
    source: &'a str,
) -> Result<Program<'a>, Diagnostic> {
    let parsed = Parser::new(allocator, source, SourceType::script())
        .with_options(ParseOptions {
            parse_regular_expression: true,
            ..Default::default()
        })
        .parse();
    let mut errors = parsed.diagnostics;
    if errors.is_empty() {
        // Names declared twice and the like, which the grammar allows.
        errors = SemanticBuilder::new()
            .with_check_syntax_error(true)
            .build(&parsed.program)
            .diagnostics;
    }
    let Some(error) = errors.first() else {
        return Ok(parsed.program);
    };
    let place = error.labels.first().map(|label| {
        let before = &source[..source.floor_char_boundary(label.offset() as usize)];
        let line = before.matches('\n').count() + 1;
        let column = before.rsplit('\n').next().unwrap_or("").chars().count() + 1;
        format!("line {line}, column {column}: ")
    });
    Err(Diagnostic::error(
        Path::new(DIRECTORY).join(name),
        format!("{}{}", place.unwrap_or_default(), error.message),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scripts_are_joined_and_minified() {
        let scripts = [
            (
                "a.js".to_string(),
                "// A comment.\nfunction shared(value) { return value + 1; }".to_string(),
            ),
            (
                "b.js".to_string(),
                "window.result = shared( 1 );".to_string(),
            ),
        ];
        let script = bundle(&scripts).unwrap();
        assert!(
            !script.contains("comment") && !script.contains('\n'),
            "{script}"
        );
        assert!(script.contains("function shared("), "{script}");
        assert!(script.contains("window.result=shared(1)"), "{script}");
    }

    #[test]
    fn errors_name_the_file_and_line() {
        let scripts = [
            ("a.js".to_string(), "let a = 1;".to_string()),
            ("b.js".to_string(), "let b = 2;\n  let c = ;".to_string()),
        ];
        let error = bundle(&scripts).unwrap_err();
        assert_eq!(
            error.source.as_deref(),
            Some(Path::new("assets/scripts/b.js"))
        );
        assert!(error.message.starts_with("line 2, column 11: "), "{error}");
    }

    /// A browser refuses the whole script for any of these.
    #[test]
    fn scripts_that_would_not_run_are_errors() {
        let error = |scripts: &[&str]| {
            let scripts: Vec<_> = (scripts.iter().enumerate())
                .map(|(n, source)| (format!("{n}.js"), source.to_string()))
                .collect();
            bundle(&scripts).unwrap_err().to_string()
        };
        for source in ["let a; let a;", "break;", "let a = /(/;", "return;"] {
            assert!(error(&[source]).contains("0.js: "), "{source}");
        }
        // Each is good on its own.
        let error = error(&["const same = 1;", "const same = 2;"]);
        assert!(
            error.contains("joined") && error.contains("same"),
            "{error}"
        );
    }

    #[test]
    fn the_sites_scripts_bundle() {
        let directory = Path::new(env!("CARGO_MANIFEST_DIR")).join(DIRECTORY);
        let scripts = FILES.map(|file| {
            let source = std::fs::read_to_string(directory.join(file)).unwrap();
            (file.to_string(), source)
        });
        let source: usize = scripts.iter().map(|(_, source)| source.len()).sum();
        let script = bundle(&scripts).unwrap();
        assert!(
            script.len() < source * 3 / 4,
            "{} of {source}",
            script.len()
        );
    }
}
