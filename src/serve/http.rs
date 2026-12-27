//! Answers requests from the graph. Its outputs say what there is, and never the file system.

use std::{net::IpAddr, path::Path, sync::Arc};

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

use super::{Server, graph, live};
use crate::site::{Output, OutputPath, TextOutput, outputs, rendered_text};

pub fn router(server: Arc<Server>) -> Router {
    Router::new()
        .merge(live::router())
        .merge(graph::router())
        .fallback(respond)
        .layer(from_fn_with_state(Arc::clone(&server), check_host))
        .with_state(server)
}

/// For texts, which any edit can change.
pub const NO_STORE: [(header::HeaderName, &str); 1] = [(header::CACHE_CONTROL, "no-store")];

// --- Private implementation details ---

/// Refuses requests by a host name that isn't this machine's, unless the server is public. Any site
/// can have its own name lead here, and its scripts could then read drafts.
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

/// Not printed, or it would be for every request. The site's [errors](super::errors::Errors) have
/// it already.
fn failure(error: String) -> Response {
    (StatusCode::INTERNAL_SERVER_ERROR, NO_STORE, error).into_response()
}

/// For files. Browsers may keep them, but have to ask each time whether theirs is still right.
const NO_CACHE: HeaderValue = HeaderValue::from_static("no-cache");

impl Server {
    async fn respond(&self, request: Request) -> anyhow::Result<Response> {
        let Some(path) = OutputPath::requested(request.uri().path()) else {
            return Ok(StatusCode::BAD_REQUEST.into_response());
        };
        let engine = self.site.engine();
        let outputs = engine.get(outputs()).await.unwrap_or_default();
        let is_directory = |path: &OutputPath| {
            let index = OutputPath::at(&format!("{path}/"));
            outputs.contains_key(&index)
        };
        let text = match outputs.get(&path) {
            None if is_directory(&path) => {
                return Ok(to_directory(request.uri()));
            }
            Some(Output::Text(TextOutput::Page(_))) | None => return Ok(self.page(&path).await),
            Some(Output::Text(text)) => text,
            Some(Output::Made(artifact)) => {
                let made = self.make(&path, artifact).await?;
                return Ok(artifact_file(&path, &made, request).await);
            }
            Some(Output::File(source)) => {
                return Ok(file(&path, &self.site.root().join(source), request).await);
            }
        };
        if let Ok(rendered) = engine.get(rendered_text(text.clone())).await {
            self.good.keep(&path, &rendered, None);
        }
        Ok(match self.good.text(&path) {
            Some(text) => {
                let content_type = [(header::CONTENT_TYPE, content_type(&path))];
                (NO_STORE, content_type, text).into_response()
            }
            None => {
                let problems = self.site.problems(rendered_text(text.clone())).await;
                let problems = problems.iter().map(ToString::to_string);
                failure(problems.collect::<Vec<_>>().join("\n"))
            }
        })
    }

    async fn page(&self, path: &OutputPath) -> Response {
        let shown = self.shown(path).await;
        let html = shown.html + &self.script_tag(&shown.version);
        (shown.status, NO_STORE, Html(html)).into_response()
    }
}

/// Leads from `/foo` to `/foo/`. Temporary, since either can become something else.
fn to_directory(uri: &Uri) -> Response {
    let query = uri.query().map(|query| format!("?{query}"));
    let to = format!("{}/{}", uri.path(), query.unwrap_or_default());
    (NO_STORE, Redirect::temporary(&to)).into_response()
}

/// Its tag is the hash of what it was made from. The time of the file is left out, since it says
/// when it was last used.
async fn artifact_file(path: &OutputPath, made: &Made, request: Request) -> Response {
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

async fn file(path: &OutputPath, source: &Path, request: Request) -> Response {
    let served = ServeFile::new(source).oneshot(request).await;
    let mut response = served.unwrap_or_else(|never| match never {}).map(Body::new);
    if response.status() != StatusCode::NOT_FOUND {
        // By its name in the output, since a file in the cache has another.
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

fn content_type(path: &OutputPath) -> String {
    let path = path.as_path();
    let guess = match path.extension().and_then(|extension| extension.to_str()) {
        Some("rss") => "application/rss+xml".parse().expect("this is a media type"),
        _ => mime_guess::from_path(path).first_or_octet_stream(),
    };
    match guess.type_() {
        mime_guess::mime::TEXT => format!("{guess}; charset=utf-8"),
        _ => guess.to_string(),
    }
}
