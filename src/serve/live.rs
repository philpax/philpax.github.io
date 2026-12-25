//! The browsers with a page open, which are told when it is out of date.

use std::{
    collections::HashMap,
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
use futures_util::future::join_all;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use tokio::sync::mpsc;

use super::{Server, http::NO_STORE};
use crate::paths::output_path;

/// Where pages get the script and connect to. It is told of the second by its tag.
pub fn router() -> Router<Arc<Server>> {
    let content_type = [(header::CONTENT_TYPE, "text/javascript; charset=utf-8")];
    let script = (NO_STORE, content_type, include_str!("live.js"));
    Router::new()
        .route(SCRIPT, get(async move || script))
        .route(SOCKET, get(connect))
}

impl Server {
    /// The part of a page that runs the script, which is added as the page is sent. The page in
    /// the graph stays what a build writes.
    pub fn script_tag(&self, version: &str) -> String {
        let version = format!("{}-{version}", self.start);
        format!(
            "<script src=\"{SCRIPT}\" data-socket=\"{SOCKET}\" data-version=\"{version}\"></script>"
        )
    }

    /// Prints what is wrong, and shows it on every open page, wherever that has changed.
    pub async fn tell_everyone(&self) {
        self.errors.print();
        join_all(self.browsers.paths().into_iter().map(async |path| {
            let shown = self.shown(&path).await;
            self.errors.tell(&self.browsers, &path, &shown.page);
        }))
        .await;
    }
}

/// What the server says to a page.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum News {
    /// Said first, once the server knows of the page.
    Open,
    Reload,
    /// What is wrong, unless it is nothing and always was. The page can stay as it is while this
    /// changes.
    Errors {
        /// With the page, or with the whole site.
        here: Vec<String>,
        /// How many there are in other documents.
        elsewhere: usize,
    },
}

/// Every page that is open in a browser.
#[derive(Default)]
pub struct Browsers {
    open: Mutex<HashMap<u64, OpenPage>>,
    next: AtomicU64,
}

struct OpenPage {
    /// In the output.
    path: PathBuf,
    /// What the browser has.
    version: String,
    /// What it was last told of the errors.
    errors: News,
    news: mpsc::UnboundedSender<News>,
}

impl Browsers {
    /// The paths of the pages that are open.
    pub fn paths(&self) -> Vec<PathBuf> {
        let mut paths: Vec<_> = (self.open.lock().values())
            .map(|page| page.path.clone())
            .collect();
        paths.sort();
        paths.dedup();
        paths
    }

    /// Reloads each browser that has another version of the page at `path` than this. Gives how
    /// many that were. Each is told once, since it comes back as another.
    pub fn reload_others(&self, path: &Path, version: &str) -> usize {
        let is_outdated = |page: &OpenPage| page.path == path && page.version != version;
        let mut open = self.open.lock();
        let outdated: Vec<_> = open.extract_if(|_, page| is_outdated(page)).collect();
        for (_, page) in &outdated {
            // One that has just gone needs no news.
            let _ = page.news.send(News::Reload);
        }
        outdated.len()
    }

    /// Tells each browser with the page at `path` of errors, or that there are none any more,
    /// unless it knows.
    pub fn tell(&self, path: &Path, errors: &News) {
        for page in self.open.lock().values_mut() {
            if page.path == path && page.errors != *errors {
                page.errors = errors.clone();
                let _ = page.news.send(errors.clone());
            }
        }
    }
}

// --- Private implementation details ---

/// The URLs that are the server's own, and not the site's.
const SCRIPT: &str = "/__live.js";
const SOCKET: &str = "/__live";

/// Answers a page's request for a connection. Only the server's own pages get one: others could
/// find out what is being written.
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

/// What a page says first, and the only thing it says.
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

        let (sender, mut news) = mpsc::unbounded_channel();
        let _ = sender.send(News::Open);
        // One from another start is out of date whatever it looks like: this server could make
        // it in another way, and doesn't have what the other one kept.
        let version = hello.version.strip_prefix(&self.start);
        let version = version.and_then(|version| version.strip_prefix('-'));
        let _open = self.open(OpenPage {
            path: path.clone(),
            version: version.unwrap_or_default().to_string(),
            errors: News::Errors {
                here: vec![],
                elsewhere: 0,
            },
            news: sender,
        });
        // The page can have changed on its way to the browser. Only now is it certain that the
        // next change is not missed.
        let shown = self.shown(&path).await;
        self.browsers.reload_others(&path, &shown.version);
        self.errors.tell(&self.browsers, &path, &shown.page);
        loop {
            tokio::select! {
                news = news.recv() => match news {
                    Some(news) => {
                        let news = serde_json::to_string(&news).expect("news can be serialised");
                        socket.send(Message::Text(news.into())).await?;
                    }
                    // It has been told to reload.
                    None => return Ok(()),
                },
                said = socket.recv() => if said.transpose()?.is_none() {
                    return Ok(());
                },
            }
        }
    }

    /// Adds a page to those that are open, until the result is dropped.
    fn open(&self, page: OpenPage) -> impl Drop {
        struct Open<'a>(&'a Browsers, u64);
        impl Drop for Open<'_> {
            fn drop(&mut self) {
                self.0.open.lock().remove(&self.1);
            }
        }
        let id = self.browsers.next.fetch_add(1, Ordering::Relaxed);
        self.browsers.open.lock().insert(id, page);
        Open(&self.browsers, id)
    }
}
