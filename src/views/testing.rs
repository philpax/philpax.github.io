//! Plain data for tests of the views, and rendering without a site.

use std::{path::PathBuf, sync::Arc};

use chrono::TimeZone as _;
use paxhtml::{Element, bumpalo::Bump};
use paxsite_content::{Location, display_name_to_filename, parse_markdown};

use super::{
    ViewContext,
    data::{Body, DocumentPage, Summary},
};
use crate::{
    diagnostics::Diagnostics,
    markdown::{self, Resolved},
};

/// The HTML of an element whose Markdown refers to nothing, and the errors in it.
pub fn render(view: impl for<'a> FnOnce(ViewContext<'a>) -> Element<'a>) -> (String, Vec<String>) {
    render_with(&Resolved::default(), view)
}

pub fn render_with(
    resolved: &Resolved,
    view: impl for<'a> FnOnce(ViewContext<'a>) -> Element<'a>,
) -> (String, Vec<String>) {
    render_any(resolved, |context| {
        paxhtml::Document::new(context.bump, [view(context)])
    })
}

/// Like [`render`], for a whole page.
pub fn render_document(
    view: impl for<'a> FnOnce(ViewContext<'a>) -> paxhtml::Document<'a>,
) -> (String, Vec<String>) {
    render_any(&Resolved::default(), view)
}

/// A post at `content/blog/<slug>/index.md`, from 2025-01-01.
pub fn post(slug: &str) -> Summary {
    summary(format!("content/blog/{slug}/index.md").into())
}

/// A note in the folders before its name.
pub fn note(path: &[&str]) -> Summary {
    let file = display_name_to_filename(&path.join("/"));
    summary(format!("content/notes/{file}.md").into())
}

/// The document at a path, from the site root. Its file need not exist.
pub fn summary(source_path: PathBuf) -> Summary {
    let location = Location::of(&source_path).expect("the path is a document's");
    let date = |day| chrono::Utc.with_ymd_and_hms(2025, 1, day, 0, 0, 0).unwrap();
    let title = location.title();
    Summary {
        source_path,
        location,
        title_markdown: parse_markdown(&title),
        title,
        short: None,
        excerpt: None,
        datetime: date(1),
        last_modified: Some(date(2)),
        tags: None,
        status: None,
        authored_by: None,
        draft: false,
        standard_site_uri: None,
    }
}

/// The page of a document with the given Markdown, around the separator if there is a `rest`.
pub fn document_page(summary: Summary, description: &str, rest: Option<&str>) -> DocumentPage {
    let text = [description, rest.unwrap_or_default()].join("\n\n");
    let body = Body {
        word_count: text.split_whitespace().count(),
        root: parse_markdown(&text),
        description: parse_markdown(description),
        has_separator: rest.is_some(),
    };
    DocumentPage {
        summary: Arc::new(summary),
        body: Arc::new(body),
        hero_alt: None,
        folders: Arc::default(),
        children: vec![],
    }
}

// --- Private implementation details ---

fn render_any(
    resolved: &Resolved,
    view: impl for<'a> FnOnce(ViewContext<'a>) -> paxhtml::Document<'a>,
) -> (String, Vec<String>) {
    let bump = Bump::new();
    let diagnostics = Diagnostics::default();
    let context = ViewContext {
        bump: &bump,
        markdown: markdown::Context {
            diagnostics: &diagnostics,
            resolved,
        },
        generation_date: chrono::DateTime::UNIX_EPOCH,
    };
    let html = view(context).write_to_string().unwrap();
    let errors = diagnostics
        .take()
        .iter()
        .filter(|diagnostic| diagnostic.is_error())
        .map(ToString::to_string)
        .collect();
    (html, errors)
}
