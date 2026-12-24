//! Answers requests from the graph. What is there is looked up in [`Outputs`], and never on
//! the file system.

use std::{
    net::IpAddr,
    path::{Component, Path, PathBuf},
    sync::Arc,
};

use axum::{
    Router,
    body::Body,
    extract::{Request, State},
    http::{HeaderValue, StatusCode, Uri, header, uri::Authority},
    middleware::{Next, from_fn_with_state},
    response::{Html, IntoResponse, Redirect, Response},
};
use paxsite_engine::Made;
use tower::ServiceExt as _;
use tower_http::services::ServeFile;

use super::{Server, live};
use crate::site::{Output, Outputs, TextOutput};

pub fn router(server: Arc<Server>) -> Router {
    Router::new()
        .merge(live::router())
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

/// For what is made anew by each edit.
pub const NO_STORE: [(header::HeaderName, &str); 1] = [(header::CACHE_CONTROL, "no-store")];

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
    let response = server.respond(request).await;
    response.unwrap_or_else(|error| failure(format!("{error:#}")))
}

/// Says why there is no answer. That isn't printed, or it would be for every request: it is among
/// the site's [errors](super::errors::Errors).
fn failure(error: String) -> Response {
    (StatusCode::INTERNAL_SERVER_ERROR, NO_STORE, error).into_response()
}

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
            // It can be missing because of an error.
            None if self.is_incomplete().await => self.good.output(&path),
            output => output.cloned(),
        };
        let rendered = match &output {
            Some(Output::Text(TextOutput::Page(_))) | None => return Ok(self.page(&path).await),
            Some(Output::Text(text)) => text.rendered(engine).await?,
            Some(Output::Made(artifact)) => {
                let made = self.make(&path, artifact).await?;
                return Ok(artifact_file(&path, &made, request).await);
            }
            Some(Output::File(source)) => {
                return Ok(file(&path, &self.site.root().join(source), request).await);
            }
        };
        let rendered = self.good.keep_or_last(&path, rendered);
        Ok(match &rendered.text {
            Some(text) => {
                let content_type = [(header::CONTENT_TYPE, content_type(&path))];
                (NO_STORE, content_type, text.clone()).into_response()
            }
            None => {
                let errors = rendered.diagnostics.iter().map(ToString::to_string);
                failure(errors.collect::<Vec<_>>().join("\n"))
            }
        })
    }

    /// The page at `path`, with the script that reloads it.
    async fn page(&self, path: &Path) -> Response {
        let shown = self.shown(path).await;
        let html = shown.html().into_owned() + &self.script_tag(&shown.version);
        (shown.status, NO_STORE, Html(html)).into_response()
    }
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
