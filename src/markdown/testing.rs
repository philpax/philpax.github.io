//! Rendering Markdown for tests, without a site.

use std::{path::Path, sync::Arc};

use paxhtml::{Element, bumpalo::Bump};
use paxsite_content::{md::Node, parse_markdown};

use super::{Context, Mode, Needs, Origin, Resolved};
use crate::{diagnostics::Diagnostics, syntax::highlighter};

/// The page of a note.
pub fn origin() -> Origin<'static> {
    Origin::own_page(Path::new("content/notes/Test.md"))
}

/// The HTML of a document that refers to no other files, which has nothing wrong with it.
pub fn convert(markdown: &str) -> String {
    let (html, problems) = convert_with_problems(markdown);
    assert_eq!(problems, [""; 0]);
    html
}

/// The HTML of a document, and what is wrong with it.
pub fn convert_with_problems(markdown: &str) -> (String, Vec<String>) {
    render(&parse_markdown(markdown), origin(), Mode::Blocks)
}

pub fn render(root: &Node, origin: Origin, mode: Mode) -> (String, Vec<String>) {
    render_with(Resolved::default(), root, origin, mode)
}

/// Renders with what was looked up, and with the code, which this highlights.
pub fn render_with(
    mut resolved: Resolved,
    root: &Node,
    origin: Origin,
    mode: Mode,
) -> (String, Vec<String>) {
    let mut needs = Needs::default();
    needs.add(root, origin.source_path());
    for code in needs.code {
        let html = highlighter().highlight(&code.grammar, &code.source);
        resolved.insert_code(code, Arc::new(html));
    }
    with_context(&resolved, |bump, context| {
        super::render(bump, context, root, origin, mode)
    })
}

/// The HTML of an element, and the problems that were met in making it, without their file.
pub fn with_context(
    resolved: &Resolved,
    render: impl for<'a> FnOnce(&'a Bump, Context<'a>) -> Element<'a>,
) -> (String, Vec<String>) {
    let bump = Bump::new();
    let diagnostics = Diagnostics::default();
    let context = Context {
        diagnostics: &diagnostics,
        resolved,
    };
    let element = render(&bump, context);
    let html = paxhtml::Document::new(&bump, [element])
        .write_to_string()
        .unwrap();
    let problems = diagnostics.take().into_iter().map(|mut problem| {
        problem.source = None;
        problem.to_string()
    });
    (html, problems.collect())
}
