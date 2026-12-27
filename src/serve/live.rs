//! The browsers with a page open, which are told when it is out of date and what is wrong.

use std::{
    collections::{BTreeSet, HashMap},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
};

use axum::{
    Router,
    extract::{
        State, WebSocketUpgrade,
        ws::{Message, WebSocket},
    },
    http::{HeaderMap, StatusCode, Uri, header},
    response::{IntoResponse, Response},
    routing::get,
};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};

use super::{Server, errors::news, http::NO_STORE};
use crate::site::{paths::output_path, served};

pub fn router() -> Router<Arc<Server>> {
    let content_type = [(header::CONTENT_TYPE, "text/javascript; charset=utf-8")];
    let script = (NO_STORE, content_type, include_str!("live.js"));
    Router::new()
        .route(SCRIPT, get(async move || script))
        .route(SOCKET, get(connect))
}

impl Server {
    /// Added to a page as it is sent, so that the page in the graph stays what a build writes.
    pub fn script_tag(&self, version: &str) -> String {
        let version = format!("{}-{version}", self.start);
        format!(
            "<script src=\"{SCRIPT}\" data-socket=\"{SOCKET}\" data-version=\"{version}\"></script>"
        )
    }
}

/// What the server says to `live.js`, as JSON.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum News {
    /// Sent first, once the server knows of the page.
    Open,
    Reload,
    /// Sent when the errors change, without a reload. A new page is taken to show none.
    Errors {
        /// In the page, or in the whole site.
        here: Vec<String>,
        /// How many there are in other documents.
        elsewhere: usize,
    },
}

/// The pages that are open in a browser, by their paths in the output.
#[derive(Default)]
pub struct OpenPages {
    paths: Mutex<HashMap<u64, PathBuf>>,
    next: AtomicU64,
}

impl OpenPages {
    /// Each once.
    pub fn paths(&self) -> BTreeSet<PathBuf> {
        self.paths.lock().values().cloned().collect()
    }

    /// Adds a page until the result is dropped.
    fn add(&self, path: PathBuf) -> impl Drop {
        struct Open<'a>(&'a OpenPages, u64);
        impl Drop for Open<'_> {
            fn drop(&mut self) {
                self.0.paths.lock().remove(&self.1);
            }
        }
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        self.paths.lock().insert(id, path);
        Open(self, id)
    }
}

// --- Private implementation details ---

const SCRIPT: &str = "/__live.js";
const SOCKET: &str = "/__live";

/// Only the server's own pages may connect. Those of other sites could find out what is being
/// written.
async fn connect(
    State(server): State<Arc<Server>>,
    headers: HeaderMap,
    upgrade: WebSocketUpgrade,
) -> Response {
    let origin = headers
        .get(header::ORIGIN)
        .map(|origin| origin.to_str().ok());
    let origin = origin.map(|origin| origin?.parse::<Uri>().ok()?.authority().cloned());
    let host = headers
        .get(header::HOST)
        .and_then(|host| host.to_str().ok());
    if let Some(origin) = origin
        && origin.as_ref().map(|origin| origin.as_str()) != host
    {
        return StatusCode::FORBIDDEN.into_response();
    }
    upgrade.on_upgrade(async move |socket| {
        // The browser going away is the usual end.
        let _ = server.talk(socket).await;
    })
}

/// The first and only thing that a page says.
#[derive(Deserialize)]
struct Hello {
    /// Of its URL.
    path: String,
    /// What [`Server::script_tag`] gave it.
    version: String,
}

impl Server {
    async fn talk(&self, mut socket: WebSocket) -> Result<(), axum::Error> {
        let Some(Message::Text(hello)) = socket.recv().await.transpose()? else {
            return Ok(());
        };
        let Ok(hello) = serde_json::from_str::<Hello>(&hello) else {
            return Ok(());
        };
        let Some(path) = output_path(&hello.path, Path::new("")) else {
            return Ok(());
        };

        // A page from an earlier server is out of date even if it looks the same: this one can
        // render it in another way, and has none of the last good versions.
        let version = hello.version.strip_prefix(&self.start);
        let version = version.and_then(|version| version.strip_prefix('-'));
        let version = version.unwrap_or_default();

        let _open = self.open.add(path.clone());
        tell(&mut socket, &News::Open).await?;
        // The page can have changed on its way to the browser. The first result is compared too.
        let mut pages = self.site.engine().subscribe(served(&path));
        let mut errors = self.errors.subscribe();
        let mut page = None;
        let mut told = News::Errors {
            here: vec![],
            elsewhere: 0,
        };
        loop {
            tokio::select! {
                // If it panicked, there is nothing newer to show.
                now = pages.next() => {
                    if self.shown(&path).await.version != version {
                        self.log.reloaded();
                        return tell(&mut socket, &News::Reload).await;
                    }
                    page = Some(now.unwrap_or_default());
                }
                changed = errors.changed() => if changed.is_err() {
                    return Ok(());
                },
                said = socket.recv() => if said.transpose()?.is_none() {
                    return Ok(());
                },
            }
            // Until the page is known, so is not which errors are its own.
            if let Some(page) = &page {
                let all = Arc::clone(&errors.borrow_and_update());
                let news = news(&all, page.source.as_deref());
                if news != told {
                    tell(&mut socket, &news).await?;
                    told = news;
                }
            }
        }
    }
}

async fn tell(socket: &mut WebSocket, news: &News) -> Result<(), axum::Error> {
    let news = serde_json::to_string(news).expect("news can be serialised");
    socket.send(Message::Text(news.into())).await
}
