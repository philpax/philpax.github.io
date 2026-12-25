//! Rendering Markdown for tests, without a site.

use std::{path::Path, sync::Arc};

use paxhtml::{Element, bumpalo::Bump};
use paxsite_content::{md::Node, parse_markdown};

use super::{Context, Mode, Needs, Origin, Resolved};
use crate::{diagnostics::Diagnostics, syntax::highlighter};

pub fn origin() -> Origin<'static> {
    Origin::own_page(Path::new("content/notes/Test.md"))
}

/// The HTML of a document. Panics if anything is wrong with it.
pub fn convert(markdown: &str) -> String {
    let (html, problems) = convert_with_problems(markdown);
    assert_eq!(problems, [""; 0]);
    html
}

pub fn convert_with_problems(markdown: &str) -> (String, Vec<String>) {
    render(&parse_markdown(markdown), origin(), Mode::Blocks)
}

pub fn render(root: &Node, origin: Origin, mode: Mode) -> (String, Vec<String>) {
    render_with(Resolved::default(), root, origin, mode)
}

/// Renders with `resolved`, after adding the document's highlighted code to it.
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

/// The HTML of what `render` returns, and the problems that it reported, without their files.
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
