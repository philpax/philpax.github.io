//! What is served for a page and for the files that it names.

use std::{
    borrow::Cow,
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::Arc,
};

use axum::http::StatusCode;
use futures_util::future::join_all;

use super::Server;
use crate::{
    artifacts::sha256,
    diagnostics::Diagnostic,
    site::{
        FileHash, IsComplete, Output, Outputs, Rendered, Sent, SentText, Served, ServedPage,
        TextOutput,
    },
};

/// What is served for a page: the page itself, or if it has errors or is missing because of one,
/// the last good one.
pub struct Shown {
    pub status: StatusCode,
    /// The same for as long as the browser would get the same: the HTML, and the contents of every
    /// file that it and the stylesheet name. An open page with another version reloads, so nothing
    /// else may change this, such as an error.
    pub version: String,
    /// The page as it is now, with its errors.
    pub page: Arc<ServedPage>,
    /// Served in its place.
    last_good: Option<Arc<Rendered>>,
}

impl Shown {
    pub fn html(&self) -> Cow<'_, str> {
        html(&self.page, self.last_good.as_deref())
    }
}

/// The outputs that there are now, and the last complete ones for as long as an error can hide
/// some.
pub struct Available {
    now: Arc<BTreeMap<PathBuf, Output>>,
    before: Option<Arc<BTreeMap<PathBuf, Output>>>,
}

impl Available {
    pub fn get(&self, path: &Path) -> Option<&Output> {
        let before = || self.before.as_ref()?.get(path);
        self.now.get(path).or_else(before)
    }
}

impl Server {
    /// `path` is in the output, and there needn't be a page.
    pub async fn shown(&self, path: &Path) -> Shown {
        let (page, available) = futures_util::join!(self.page_at(path), self.available());
        let has_errors = page.rendered.text.is_none();
        if page.is_there {
            self.good.keep(path, &page.rendered);
        }
        let is_missed = has_errors || (!page.is_there && available.before.is_some());
        let last_good = is_missed.then(|| self.good.rendered(path)).flatten();
        let status = match has_errors {
            true => StatusCode::INTERNAL_SERVER_ERROR,
            false if page.is_there || last_good.is_some() => StatusCode::OK,
            false => StatusCode::NOT_FOUND,
        };
        let version = match (&last_good, &page.sent) {
            (None, Some(sent)) => self.version(sent, &available).await,
            _ => {
                let html = html(&page, last_good.as_deref());
                self.version(&Sent::of(&html, path), &available).await
            }
        };
        Shown {
            status,
            version,
            page,
            last_good,
        }
    }

    /// The page as it is now, even if the last good one is served. If a query panicked, that is an
    /// error of the page.
    pub async fn page_at(&self, path: &Path) -> Arc<ServedPage> {
        let page = self.site.engine().get(Served(path.to_path_buf())).await;
        page.unwrap_or_else(|panicked| Arc::new(ServedPage::failed(Diagnostic::general(panicked))))
    }

    pub async fn available(&self) -> Available {
        let engine = self.site.engine();
        let (now, is_complete) = futures_util::join!(engine.get(Outputs), engine.get(IsComplete));
        // If these panic, everything counts as missing.
        let is_complete = is_complete.is_ok_and(|is_complete| *is_complete);
        Available {
            now: now.unwrap_or_default(),
            before: (!is_complete).then(|| self.good.outputs()),
        }
    }
}

// --- Private implementation details ---

fn html<'a>(page: &'a ServedPage, last_good: Option<&'a Rendered>) -> Cow<'a, str> {
    let rendered = last_good.unwrap_or(&page.rendered);
    match &rendered.text {
        Some(html) => html.into(),
        None => error_page(&rendered.diagnostics).into(),
    }
}

/// For a page that has had errors ever since the server started.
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
    async fn version(&self, html: &Sent, available: &Available) -> String {
        let mut parts = html.hash.clone();
        let mut seen = html.names.clone();
        let mut next = Vec::from_iter(html.names.iter().cloned());
        while !next.is_empty() {
            let loaded = join_all(next.iter().map(|path| self.loaded(path, available))).await;
            next.clear();
            for Sent { hash, names } in loaded {
                // A file that isn't there has no hash, so the version changes once it is.
                parts.push(' ');
                parts.push_str(&hash);
                next.extend(names.into_iter().filter(|name| seen.insert(name.clone())));
            }
        }
        sha256(parts.as_bytes())[..16].to_string()
    }

    /// What a browser gets for a file that a page or a sheet names.
    async fn loaded(&self, path: &Path, available: &Available) -> Sent {
        let engine = self.site.engine();
        let hash = match available.get(path) {
            Some(Output::File(source)) => {
                let hash = engine.get(FileHash(source.clone())).await;
                hash.ok().and_then(|hash| Option::clone(&hash))
            }
            Some(Output::Made(artifact)) => artifact.hash().ok(),
            Some(Output::Text(text @ (TextOutput::Stylesheet | TextOutput::Script))) => {
                let now = engine.get(SentText(text.clone(), path.to_path_buf())).await;
                if let Some(now) = now.ok().and_then(|now| Option::clone(&now)) {
                    return now;
                }
                let last = self.good.rendered(path);
                let last = last.as_ref().and_then(|last| last.text.as_ref());
                return last.map_or_else(Sent::default, |text| Sent::of(text, path));
            }
            // Pages and feeds are only linked to.
            Some(Output::Text(_)) | None => None,
        };
        Sent {
            hash: hash.unwrap_or_default(),
            ..Sent::default()
        }
    }
}
