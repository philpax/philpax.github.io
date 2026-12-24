//! Answers requests from the graph. What is there is looked up in [`Outputs`], and never on
//! the file system.

use std::{
    net::IpAddr,
    path::{Component, Path, PathBuf},
    sync::Arc,
};

use anyhow::Context as _;
use axum::{
    Router,
    body::Body,
    extract::{Request, State},
    http::{HeaderValue, StatusCode, Uri, header, uri::Authority},
    middleware::{Next, from_fn_with_state},
    response::{Html, IntoResponse, Redirect, Response},
    routing::get,
};
use paxsite_engine::Made;
use tower::ServiceExt as _;
use tower_http::services::ServeFile;

use super::{Server, live};
use crate::{
    diagnostics::Diagnostic,
    site::{Output, Outputs, Script, Stylesheet},
};

pub fn router(server: Arc<Server>) -> Router {
    Router::new()
        .route("/__live", get(live::connect))
        .route("/__live.js", get(async || script(live::SCRIPT)))
        .fallback(respond)
        .layer(from_fn_with_state(Arc::clone(&server), check_host))
        .with_state(server)
}

/// The path in the output that a URL's path names, or `None` if it leads out of there.
pub fn output_path(path: &str) -> Option<PathBuf> {
    let path = percent_encoding::percent_decode_str(path);
    let path = path.decode_utf8().ok()?;
    let path = path.strip_prefix('/')?;
    let is_directory = path.is_empty() || path.ends_with('/');
    let mut path = PathBuf::from(path);
    if is_directory {
        path.push(INDEX);
    }
    let mut parts = path.components();
    parts
        .all(|part| matches!(part, Component::Normal(_)))
        .then_some(path)
}

// --- Private implementation details ---

/// Refuses requests by a name that isn't this machine's, unless others are let in anyway. Any site
/// can have its own name lead here, and would then be able to read drafts from the browser.
async fn check_host(State(server): State<Arc<Server>>, request: Request, next: Next) -> Response {
    let host = request.headers().get(header::HOST);
    let host = host.and_then(|host| Authority::try_from(host.as_bytes()).ok());
    let is_local = host.is_some_and(|host| {
        let host = host.host().trim_matches(['[', ']']);
        host == "localhost" || host.ends_with(".localhost") || host.parse::<IpAddr>().is_ok()
    });
    match is_local || server.is_public {
        true => next.run(request).await,
        false => (StatusCode::FORBIDDEN, "This name needs --public").into_response(),
    }
}

async fn respond(State(server): State<Arc<Server>>, request: Request) -> Response {
    server.respond(request).await.unwrap_or_else(|error| {
        let error = format!("{error:#}");
        eprintln!("error: {error}");
        (StatusCode::INTERNAL_SERVER_ERROR, NO_STORE, error).into_response()
    })
}

fn script(source: &'static str) -> Response {
    let content_type = [(header::CONTENT_TYPE, "text/javascript; charset=utf-8")];
    (NO_STORE, content_type, source).into_response()
}

/// For what is made anew by each edit.
const NO_STORE: [(header::HeaderName, &str); 1] = [(header::CACHE_CONTROL, "no-store")];

/// For files. Browsers may keep them, and ask each time whether theirs is still right.
const NO_CACHE: HeaderValue = HeaderValue::from_static("no-cache");

impl Server {
    async fn respond(&self, request: Request) -> anyhow::Result<Response> {
        let Some(path) = output_path(request.uri().path()) else {
            return Ok(StatusCode::BAD_REQUEST.into_response());
        };
        let engine = self.site.engine();
        // If this panics, the page says so.
        let outputs = engine.get(Outputs).await.unwrap_or_default();
        let output = match outputs.get(&path) {
            None if outputs.contains_key(&path.join(INDEX)) => {
                return Ok(to_directory(request.uri()));
            }
            None => self.missed_output(&path).await,
            output => output.cloned(),
        };
        let text = match &output {
            Some(Output::Page(_)) | None => return Ok(self.page(path).await),
            Some(Output::Artifact(artifact)) => {
                let made = self.make(&path, artifact).await?;
                return Ok(artifact_file(&path, &made, request).await);
            }
            Some(Output::File(source)) => {
                return Ok(file(&path, &self.root.join(source), request).await);
            }
            Some(output) => self.text(output).await?,
        };
        let text = text.context("this is neither a file nor a text")?;
        let text = self.or_last_good(&path, text);
        let text = text.map_err(anyhow::Error::msg)?;
        let content_type = [(header::CONTENT_TYPE, content_type(&path))];
        Ok((NO_STORE, content_type, text).into_response())
    }

    /// What an output that is neither a page nor a file holds, or what is wrong with it. `None` if
    /// it is one of those.
    pub async fn text(&self, output: &Output) -> anyhow::Result<Option<Result<String, String>>> {
        let engine = self.site.engine();
        let bundle =
            |bundle: &Result<String, Diagnostic>| bundle.clone().map_err(|error| error.to_string());
        Ok(Some(match output {
            Output::Stylesheet => bundle(&*engine.get(Stylesheet).await?),
            Output::Script => bundle(&*engine.get(Script).await?),
            #[cfg(feature = "dump_tree")]
            Output::Tree(page) => {
                let page = engine.get(page.clone()).await?;
                Ok(page.tree.clone().unwrap_or_default())
            }
            Output::Feed(feed) => {
                let feed = engine.get(feed.clone()).await?;
                (feed.text.clone()).ok_or_else(|| "this feed has errors".to_string())
            }
            Output::Text(text) => Ok(text.clone()),
            Output::Page(_) | Output::File(_) | Output::Artifact(_) => return Ok(None),
        }))
    }

    /// The page at `path`, or the one that says there is none. In place of one with errors, or
    /// one that is missing because of them, it is the last one without. That has the version of
    /// the page as it is now, or the browser would reload it forever.
    async fn page(&self, path: PathBuf) -> Response {
        let page = self.served(&path).await;
        let rendered = &page.rendered;
        let (status, html) = match &rendered.text {
            Some(html) if page.is_there => {
                self.remember_page(&path, rendered);
                (StatusCode::OK, html.clone())
            }
            now => {
                let last = self.last_good_page(&path, &page).await;
                let last = last.and_then(|last| last.text.clone());
                match (now, last) {
                    (None, Some(last)) => (StatusCode::INTERNAL_SERVER_ERROR, last),
                    (Some(_), Some(last)) => (StatusCode::OK, last),
                    (Some(not_found), None) => (StatusCode::NOT_FOUND, not_found.clone()),
                    (None, None) => {
                        let errors = error_page(&rendered.diagnostics);
                        (StatusCode::INTERNAL_SERVER_ERROR, errors)
                    }
                }
            }
        };
        let html = html + &live::script_tag(&page.version);
        (status, NO_STORE, Html(html)).into_response()
    }
}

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

/// What a directory's URL shows.
const INDEX: &str = "index.html";

/// Leads from `/foo` to `/foo/`. Not for good, since either can become something else.
fn to_directory(uri: &Uri) -> Response {
    let query = uri.query().map(|query| format!("?{query}"));
    let to = format!("{}/{}", uri.path(), query.unwrap_or_default());
    (NO_STORE, Redirect::temporary(&to)).into_response()
}

/// The file that slow work made, served as `path`. It is told apart by what it was made from. Its
/// time doesn't say when it was made, but when it was last used.
async fn artifact_file(path: &Path, made: &Made, request: Request) -> Response {
    let tag = format!("\"{}\"", made.hash);
    let tag = HeaderValue::try_from(tag).expect("a hash is a header's value");
    let is_known = request.headers().get(header::IF_NONE_MATCH) == Some(&tag);
    let mut response = match is_known {
        true => StatusCode::NOT_MODIFIED.into_response(),
        false => file(path, &made.path, request).await,
    };
    let headers = response.headers_mut();
    headers.remove(header::LAST_MODIFIED);
    headers.insert(header::ETAG, tag);
    headers.insert(header::CACHE_CONTROL, NO_CACHE);
    response
}

/// The file at `source`, served as `path`. Browsers have to ask each time whether theirs is
/// still right, since an image can be replaced.
async fn file(path: &Path, source: &Path, request: Request) -> Response {
    let served = ServeFile::new(source).oneshot(request).await;
    let mut response = served.unwrap_or_else(|never| match never {}).map(Body::new);
    if response.status() != StatusCode::NOT_FOUND {
        // By its own name: what slow work makes has another in the cache.
        let content_type = content_type(path).parse();
        let content_type = content_type.expect("a media type is a header's value");
        response
            .headers_mut()
            .insert(header::CONTENT_TYPE, content_type);
    }
    let headers = response.headers_mut();
    headers.insert(header::CACHE_CONTROL, NO_CACHE);
    response
}

fn content_type(path: &Path) -> String {
    let guess = match path.extension().and_then(|extension| extension.to_str()) {
        Some("rss") => "application/rss+xml".parse().expect("this is a media type"),
        _ => mime_guess::from_path(path).first_or_octet_stream(),
    };
    match guess.type_() {
        mime_guess::mime::TEXT => format!("{guess}; charset=utf-8"),
        _ => guess.to_string(),
    }
}
