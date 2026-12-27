//! What is sent for a page: the page itself, or if it has errors, the last version without.

use std::{
    collections::{BTreeMap, HashMap},
    sync::Arc,
};

use axum::http::StatusCode;
use parking_lot::Mutex;
use paxsite_engine::Diagnostic;

use super::{
    Server,
    served::{ServedPage, served, version},
};
use crate::site::{Output, OutputPath, Rendered};

/// What a browser gets for a page.
pub struct Shown {
    pub status: StatusCode,
    pub html: String,
    /// The same for as long as the browser would get the same: the HTML, and the contents of every
    /// file that it and the stylesheet name. An open page with another version reloads, so nothing
    /// else may change this, such as an error.
    pub version: String,
}

impl Server {
    /// There needn't be a page at `path`.
    pub async fn shown(&self, path: &OutputPath) -> Shown {
        let page = self.page_at(path).await;
        if let Some(html) = &page.rendered.text {
            let files = page.files.iter();
            let files = files.map(|(file, now)| self.good.file_version(file, now.as_deref()));
            let version = version(html, files);
            if page.is_there {
                self.good.keep(path, &page.rendered, Some(&version));
            }
            return Shown {
                status: match page.is_there {
                    true => StatusCode::OK,
                    false => StatusCode::NOT_FOUND,
                },
                html: html.clone(),
                version,
            };
        }
        let status = StatusCode::INTERNAL_SERVER_ERROR;
        if let Some((html, version)) = self.good.page(path) {
            return Shown {
                status,
                html,
                version,
            };
        }
        // It has had errors ever since the server started.
        let html = error_page(self.site.problems(served(path)).await.iter());
        Shown {
            status,
            version: version(&html, []),
            html,
        }
    }

    /// The page as it is now, even if the last good one is sent.
    pub async fn page_at(&self, path: &OutputPath) -> Arc<ServedPage> {
        let page = self.site.engine().get(served(path)).await;
        page.unwrap_or_default()
    }

    /// Keeps whatever has no errors, to be sent in place of a later version that has some. Forgets
    /// what isn't in the site any more.
    pub async fn keep_good_versions(&self, outputs: &BTreeMap<OutputPath, Output>) {
        for (path, output) in outputs {
            if let Output::Text(text) = output
                && let Ok(rendered) = self.site.engine().get(text.clone()).await
            {
                self.good.keep(path, &rendered, None);
            }
        }
        self.good.forget_others(outputs);
    }
}

/// The last versions without errors.
#[derive(Default)]
pub struct LastGood(Mutex<Kept>);

impl LastGood {
    /// Does nothing if `rendered` has errors. `version` is that of a page, and can be left out for
    /// as long as nobody has asked for it.
    pub fn keep(&self, path: &OutputPath, rendered: &Arc<Rendered>, version: Option<&str>) {
        if rendered.text.is_none() {
            return;
        }
        let texts = &mut self.0.lock().texts;
        let text = texts.entry(path.clone()).or_default();
        if version.is_some() || text.rendered != *rendered {
            *text = Text {
                rendered: Arc::clone(rendered),
                version: version.map(ToString::to_string),
            };
        }
    }

    pub fn text(&self, path: &OutputPath) -> Option<String> {
        self.0.lock().texts.get(path)?.rendered.text.clone()
    }

    /// The HTML and the version of a page.
    fn page(&self, path: &OutputPath) -> Option<(String, String)> {
        let kept = self.0.lock();
        let page = kept.texts.get(path)?;
        let html = page.rendered.text.clone()?;
        let version = page.version.clone();
        let version = version.unwrap_or_else(|| self::version(&html, []));
        Some((html, version))
    }

    /// `now`, or if the file has errors, its last version without.
    fn file_version(&self, path: &OutputPath, now: Option<&str>) -> String {
        let files = &mut self.0.lock().files;
        let Some(now) = now else {
            return files.get(path).cloned().unwrap_or_default();
        };
        files.insert(path.clone(), now.to_string());
        now.to_string()
    }

    fn forget_others(&self, outputs: &BTreeMap<OutputPath, Output>) {
        let Kept { texts, files } = &mut *self.0.lock();
        texts.retain(|path, _| outputs.contains_key(path));
        files.retain(|path, _| outputs.contains_key(path));
    }
}

// --- Private implementation details ---

#[derive(Default)]
struct Kept {
    /// Pages, feeds and what pages load.
    texts: HashMap<OutputPath, Text>,
    /// The versions of what pages load.
    files: HashMap<OutputPath, String>,
}

#[derive(Default)]
struct Text {
    rendered: Arc<Rendered>,
    /// See [`Shown::version`]. For other texts there is none.
    version: Option<String>,
}

fn error_page<'a>(errors: impl Iterator<Item = &'a Diagnostic>) -> String {
    let errors = errors.filter(|error| error.is_error());
    let errors: Vec<_> = errors.map(|error| escape(&error.to_string())).collect();
    format!(
        "<!DOCTYPE html>\n<html><head><meta charset=\"utf-8\"><title>Errors</title></head>\
         <body><h1>This page has errors</h1><pre>{}</pre></body></html>",
        errors.join("\n")
    )
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;")
}
