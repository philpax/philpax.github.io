//! What is served for a page.

use std::{borrow::Cow, path::Path, sync::Arc};

use axum::http::StatusCode;

use super::Server;
use crate::{
    artifacts::sha256,
    diagnostics::Diagnostic,
    route::Asset,
    site::{FilesVersion, IsIncomplete, Rendered, Script, Served, ServedPage, Stylesheet},
};

/// What is served for a page. The page itself, unless it has errors or is missing because of one:
/// then it is the last one without. A browser reloads whenever its version isn't this one any more,
/// so all of it is decided at once.
pub struct Shown {
    pub status: StatusCode,
    /// Changes whenever anything that is served for the page does.
    pub version: String,
    /// The page as it is, which says what is wrong with it.
    pub page: Arc<ServedPage>,
    /// What is served in its place.
    last_good: Option<Arc<Rendered>>,
}

impl Shown {
    pub fn html(&self) -> Cow<'_, str> {
        let rendered = self.last_good.as_ref().unwrap_or(&self.page.rendered);
        match &rendered.text {
            Some(html) => html.into(),
            None => error_page(&rendered.diagnostics).into(),
        }
    }
}

impl Server {
    /// What is served for the page at a path in the output, or for one that isn't there. If a query
    /// panicked, that is an error of the page.
    pub async fn shown(&self, path: &Path) -> Shown {
        let engine = self.site.engine();
        // At once, since a browser is waiting to hear of the page.
        let (page, is_incomplete, sheet, script) = futures_util::join!(
            engine.get(Served(path.to_path_buf())),
            self.is_incomplete(),
            engine.get(Stylesheet),
            engine.get(Script)
        );
        let page = page
            .unwrap_or_else(|panicked| Arc::new(ServedPage::failed(Diagnostic::general(panicked))));
        let has_errors = page.rendered.text.is_none();
        if page.is_there {
            self.good.keep(path, &page.rendered);
        }
        let is_missed = has_errors || (!page.is_there && is_incomplete);
        let last_good = is_missed.then(|| self.good.rendered(path)).flatten();
        let status = match has_errors {
            true => StatusCode::INTERNAL_SERVER_ERROR,
            false if page.is_there || last_good.is_some() => StatusCode::OK,
            false => StatusCode::NOT_FOUND,
        };

        // What the graph has is all there is to say, unless something else is served.
        let mut parts = vec![page.version.clone()];
        if let Some(html) = last_good.as_ref().and_then(|last| last.text.as_ref()) {
            parts.push(sha256(html.as_bytes()));
            parts.push(self.files_version(FilesVersion::of_page(html, path)).await);
        }
        let is_good = |bundle: Result<Arc<Rendered>, _>| bundle.is_ok_and(|b| b.text.is_some());
        if !is_good(sheet)
            && let Some(last) = self.good.rendered(&Asset::Stylesheet.output())
            && let Some(css) = &last.text
        {
            parts.push(sha256(css.as_bytes()));
            parts.push(self.files_version(FilesVersion::of_sheet(css)).await);
        }
        if !is_good(script)
            && let Some(last) = self.good.rendered(&Asset::Script.output())
            && let Some(script) = &last.text
        {
            parts.push(sha256(script.as_bytes()));
        }
        if is_incomplete {
            // Files that are missed are those of the last complete site.
            parts.push(self.good.generation().to_string());
        }
        let version = match &parts[..] {
            [version] => version.clone(),
            parts => sha256(parts.join(" ").as_bytes())[..16].to_string(),
        };
        Shown {
            status,
            version,
            page,
            last_good,
        }
    }

    /// Whether what isn't there can be missing because of an error.
    pub async fn is_incomplete(&self) -> bool {
        // If even this panics, something is missing.
        let is_incomplete = self.site.engine().get(IsIncomplete).await;
        is_incomplete.map_or(true, |is_incomplete| *is_incomplete)
    }
}

// --- Private implementation details ---

/// Stands in for a page that hasn't been without errors since the server started.
fn error_page(errors: &[Diagnostic]) -> String {
    let errors: Vec<_> = errors
        .iter()
        .map(|error| escape(&error.to_string()))
        .collect();
    format!(
        "<!DOCTYPE html>\n<html><head><meta charset=\"utf-8\"><title>Errors</title></head>\
         <body><h1>This page has errors</h1><pre>{}</pre></body></html>",
        errors.join("\n")
    )
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;")
}

impl Server {
    async fn files_version(&self, files: FilesVersion) -> String {
        let version = self.site.engine().get(files).await;
        version.map_or_else(
            |panicked| panicked.to_string(),
            |version| version.to_string(),
        )
    }
}
