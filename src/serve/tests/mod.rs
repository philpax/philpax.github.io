//! Tests of the real server, over a copy of the fixture site on disk.

mod errors;
mod fonts;
mod http;
mod latency;
mod posts;
mod reload;

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, AtomicUsize, Ordering},
    time::{Duration, Instant},
};

use futures_util::{SinkExt as _, StreamExt as _};
use parking_lot::Mutex;
use paxsite_content::bluesky::{PostUrl, archive_path};
use paxsite_engine::{Entries, FileState, Readable};
use paxsite_testing::{TestDir, copy_fixture, git};
use reqwest::{StatusCode, redirect::Policy};
use tokio::{net::TcpStream, sync::watch, time::timeout};
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream, tungstenite};

use super::*;
use crate::{
    git::{FileDates, HeadCommit},
    markdown::Reference,
};

const OPTIONS: Options = Options {
    port: 0,
    public: false,
    drafts: true,
    verbose: false,
};

const ENGINE: &str = "content/notes/Projects/Engine.md";
const ENGINE_URL: &str = "/notes/projects/engine/";
const POST: &str = "content/blog/first-post/index.md";
const POST_URL: &str = "/blog/first-post/";

/// A server that has started. Dropping this stops it.
struct Running {
    address: SocketAddr,
    server: Arc<Server>,
    /// The newest revision with nothing left to do.
    settled: watch::Receiver<Option<Revision>>,
    /// How many queries have started.
    ran: Arc<AtomicUsize>,
    /// The query to panic in, by its `Debug` text.
    panics: Arc<Mutex<String>>,
    _tasks: JoinSet<anyhow::Result<()>>,
}

impl Running {
    /// Serves the site at `root`.
    async fn over(root: &Path, options: Options) -> Self {
        let disk = Arc::new(LocalDisk { root: root.into() });
        let outside = Arc::new(RealOutside(root.into()));
        Self::start(disk, outside, options).await
    }

    async fn start(disk: Arc<dyn Disk>, outside: Arc<dyn Outside>, options: Options) -> Self {
        let (sender, settled) = watch::channel(None);
        let panics = Arc::<Mutex<String>>::default();
        let panicking = Arc::clone(&panics);
        let ran = Arc::new(AtomicUsize::new(0));
        let count = Arc::clone(&ran);
        let hooks = Hooks {
            on_query: Box::new(move |query| {
                count.fetch_add(1, Ordering::Relaxed);
                let is_it = format!("{query:?}") == *panicking.lock();
                assert!(!is_it, "this is a test");
            }),
            on_settled: Box::new(move |revision| _ = sender.send_replace(Some(revision))),
        };
        let listener = listen(&options).await.unwrap();
        let address = listener.local_addr().unwrap();
        let (server, follower) = open(disk, outside, &options, hooks).unwrap();
        Self {
            address,
            server: Arc::clone(&server),
            settled,
            ran,
            panics,
            _tasks: run(server, listener, follower),
        }
    }
}

struct TestServer {
    running: Running,
    client: reqwest::Client,
    directory: TestDir,
}

impl TestServer {
    async fn start() -> Self {
        Self::over(Self::directory()).await
    }

    /// The fixture site, committed to a new repository.
    fn directory() -> TestDir {
        let directory = TestDir::new("serve");
        let root = directory.path();
        copy_fixture(root);
        for arguments in [
            &["init", "-q"][..],
            &["add", "-A"],
            &["commit", "-q", "-m", "Fixture"],
        ] {
            git(root, arguments);
        }
        directory
    }

    async fn over(directory: TestDir) -> Self {
        let running = Running::over(directory.path(), OPTIONS).await;
        Self::with(directory, running).await
    }

    async fn with(directory: TestDir, running: Running) -> Self {
        let client = reqwest::Client::builder().redirect(Policy::none());
        let server = Self {
            running,
            client: client.build().unwrap(),
            directory,
        };
        server.settles().await;
        server
    }

    /// Waits until there is nothing left to do for the changes that the server knows of.
    async fn settles(&self) {
        let newest = || Some(self.running.server.site.engine().revision());
        let mut settled = self.running.settled.clone();
        let settled = settled.wait_for(|settled| *settled == newest());
        let settled = timeout(Duration::from_secs(60), settled).await;
        settled.expect("the server is still busy").unwrap();
    }

    async fn get(&self, path: &str) -> reqwest::Response {
        self.request(path).send().await.unwrap()
    }

    fn request(&self, path: &str) -> reqwest::RequestBuilder {
        let url = format!("http://{}{path}", self.running.address);
        self.client.get(url)
    }

    async fn text(&self, path: &str) -> String {
        let response = self.get(path).await;
        assert_eq!(response.status(), StatusCode::OK, "{path}");
        response.text().await.unwrap()
    }

    fn file(&self, path: &str) -> PathBuf {
        self.directory.path().join(path)
    }

    fn read(&self, path: &str) -> String {
        std::fs::read_to_string(self.file(path)).unwrap()
    }

    fn write(&self, path: &str, contents: impl AsRef<[u8]>) {
        std::fs::write(self.file(path), contents).unwrap();
    }

    fn replace(&self, path: &str, from: &str, to: &str) {
        let text = self.read(path);
        assert!(text.contains(from), "no {from:?} in {path}");
        self.write(path, text.replacen(from, to, 1));
    }

    async fn open(&self, path: &str) -> Tab<'_> {
        let html = self.get(path).await.text().await.unwrap();
        let loaded = self.load(path, &html).await;
        let tab = self.connect(path, html).await;
        Tab {
            loaded: Some(loaded),
            ..tab
        }
    }

    /// Everything that a browser has once it shows a page: its HTML, and the files that it and the
    /// stylesheet name, by their URLs.
    async fn load(&self, path: &str, html: &str) -> BTreeMap<String, Vec<u8>> {
        let page = format!("http://{}{path}", self.running.address);
        let mut loaded = BTreeMap::from([(page, without_version(html).into_bytes())]);
        while let Some(url) = loaded.iter().find_map(|(from, contents)| {
            let from = reqwest::Url::parse(from).unwrap();
            let text = String::from_utf8_lossy(contents);
            let named = [" src=\"", " href=\"", " poster=\"", "url("]
                .iter()
                .flat_map(|start| text.split(start).skip(1));
            let mut urls = named.filter_map(|rest| {
                let url = from.join(rest.split(['"', ')', '#']).next()?).ok()?;
                let is_file = url.path().rsplit('/').next()?.contains('.');
                let is_loaded = is_file && !url.path().ends_with(".rss");
                (is_loaded && url.origin() == from.origin()).then_some(url.to_string())
            });
            urls.find(|url| !loaded.contains_key(url))
        }) {
            let response = self.client.get(&url).send().await.unwrap();
            loaded.insert(url, response.bytes().await.unwrap().into());
        }
        loaded
    }

    /// A tab that has been sent `html`, and only now runs its script.
    async fn connect(&self, path: &str, html: String) -> Tab<'_> {
        let mut tab = self.greet(path, html).await;
        assert_eq!(tab.news().await.unwrap()["type"], "open");
        tab
    }

    /// Like [`Self::connect`], but doesn't wait for an answer.
    async fn greet(&self, path: &str, html: String) -> Tab<'_> {
        let (version, url) = (script_data(&html, "version"), script_data(&html, "socket"));
        let hello = serde_json::json!({ "path": path, "version": version });
        let url = format!("ws://{}{url}", self.running.address);
        let (mut socket, _) = tokio_tungstenite::connect_async(url).await.unwrap();
        let hello = tungstenite::Message::text(hello.to_string());
        socket.send(hello).await.unwrap();
        Tab {
            server: self,
            path: path.to_string(),
            html,
            loaded: None,
            reloaded: 0,
            socket,
            here: vec![],
            elsewhere: 0,
        }
    }
}

/// A page open in a simulated browser.
struct Tab<'a> {
    server: &'a TestServer,
    path: String,
    html: String,
    /// See [`TestServer::load`]. `None` for a tab that was only given the HTML.
    loaded: Option<BTreeMap<String, Vec<u8>>>,
    reloaded: usize,
    socket: WebSocketStream<MaybeTlsStream<TcpStream>>,
    /// The errors it shows, and how many it says are elsewhere.
    here: Vec<String>,
    elsewhere: u64,
}

impl Tab<'_> {
    /// The next message, or `None` if the server hangs up. Those with errors are noted and skipped.
    async fn news(&mut self) -> Option<serde_json::Value> {
        loop {
            let news = self.message().await?;
            if news["type"] != "errors" {
                return Some(news);
            }
        }
    }

    async fn message(&mut self) -> Option<serde_json::Value> {
        let tungstenite::Message::Text(news) = self.socket.next().await?.unwrap() else {
            return None;
        };
        let news: serde_json::Value = serde_json::from_str(&news).unwrap();
        if news["type"] == "errors" {
            self.here = serde_json::from_value(news["here"].clone()).unwrap();
            self.elsewhere = news["elsewhere"].as_u64().unwrap();
        }
        Some(news)
    }

    /// Waits until the page shows as many errors as there are `parts`, one with each of them in it,
    /// and the number of errors `elsewhere`, and until that has lasted a moment. Reloads the page
    /// whenever it is told to.
    async fn shows(&mut self, parts: &[&str], elsewhere: u64) {
        let shows = |tab: &Self| {
            tab.here.len() == parts.len()
                && tab.elsewhere == elsewhere
                && (parts.iter()).all(|part| tab.here.iter().any(|error| error.contains(part)))
        };
        let waiting = Instant::now();
        loop {
            let left = match shows(self) {
                true => Duration::from_millis(200),
                false => Duration::from_secs(20).saturating_sub(waiting.elapsed()),
            };
            match timeout(left, self.message()).await {
                Ok(news) => {
                    if news.expect("the server hung up")["type"] == "reload" {
                        self.reload().await;
                    }
                }
                Err(_) if shows(self) => return,
                Err(_) => panic!("it shows {:?} and {} elsewhere", self.here, self.elsewhere),
            }
        }
    }

    async fn reloads(&mut self) {
        let news = timeout(Duration::from_secs(20), self.news()).await;
        let news = news.expect("no reload came").expect("the server hung up");
        assert_eq!(news["type"], "reload", "{news}");
        self.reload().await;
    }

    /// Opens the page again. Fails if nothing on it is new: a reader loses their place in a reload.
    async fn reload(&mut self) {
        let new = self.server.open(&self.path).await;
        assert!(new.loaded != self.loaded, "{} is the same", self.path);
        *self = Tab {
            reloaded: self.reloaded + 1,
            ..new
        };
    }

    /// Checks that no reload comes for longer than the watcher ever waits.
    async fn stays(&mut self) {
        let news = timeout(Duration::from_millis(400), self.news()).await;
        assert!(news.is_err(), "{news:?}");
    }
}

/// The `data-` attribute `name` of the script's tag.
fn script_data<'a>(html: &'a str, name: &str) -> &'a str {
    let value = html.split(&format!("data-{name}=\"")).nth(1);
    let value = value.and_then(|value| value.split('"').next());
    value.expect("the page runs the script")
}

fn without_version(html: &str) -> String {
    html.split("<script src=\"/__live")
        .next()
        .unwrap()
        .to_string()
}

/// The site on disk, with Bluesky posts that can be fetched without a network.
struct Fetcher {
    disk: LocalDisk,
    outside: RealOutside,
    /// Their archives, by URL.
    posts: Mutex<BTreeMap<String, String>>,
    /// Holds up every fetch.
    is_slow: AtomicBool,
    /// Holds up reading [`ENGINE`].
    is_reading: AtomicBool,
    asked: AtomicUsize,
}

impl Fetcher {
    async fn serve() -> (TestServer, Arc<Self>) {
        let directory = TestServer::directory();
        let fetcher = Arc::new(Self {
            disk: LocalDisk {
                root: directory.path().into(),
            },
            outside: RealOutside(directory.path().into()),
            posts: Mutex::default(),
            is_slow: AtomicBool::new(false),
            is_reading: AtomicBool::new(false),
            asked: AtomicUsize::new(0),
        });
        let outside = Arc::clone(&fetcher) as Arc<dyn Outside>;
        let running = Running::start(Arc::clone(&fetcher) as _, outside, OPTIONS).await;
        (TestServer::with(directory, running).await, fetcher)
    }

    /// Lets [`NEW_POST`] be fetched.
    fn publish(&self, server: &TestServer) {
        let post = server.read("content/notes/Projects/_bluesky/3abcxyz/post.json");
        let post = post
            .replace("An archived post", "A new post")
            .replace("3abcxyz", "3new");
        self.posts.lock().insert(NEW_POST.to_string(), post);
    }
}

/// Gives up after a while, or a test that fails before it clears `held` would never end.
fn wait_while(held: &AtomicBool) {
    let waiting = Instant::now();
    while held.load(Ordering::Relaxed) && waiting.elapsed() < Duration::from_secs(20) {
        std::thread::sleep(Duration::from_millis(1));
    }
}

const NEW_POST: &str = "https://bsky.app/profile/example.test/post/3new";

impl Disk for Fetcher {
    fn root(&self) -> &Path {
        self.disk.root()
    }
    fn list(&self, directory: &Path) -> std::io::Result<Entries> {
        self.disk.list(directory)
    }
    fn state(&self, file: &Path) -> std::io::Result<FileState> {
        self.disk.state(file)
    }
    fn open(&self, file: &Path) -> std::io::Result<Box<dyn Readable>> {
        if file == Path::new(ENGINE) {
            wait_while(&self.is_reading);
        }
        self.disk.open(file)
    }
}

impl Outside for Fetcher {
    fn head(&self) -> Option<HeadCommit> {
        self.outside.head()
    }
    fn commit_dates(&self, file: &Path, commit: &str) -> anyhow::Result<Option<FileDates>> {
        self.outside.commit_dates(file, commit)
    }
    fn archive_post(&self, post: &Reference) -> anyhow::Result<Vec<PathBuf>> {
        self.asked.fetch_add(1, Ordering::Relaxed);
        wait_while(&self.is_slow);
        assert!(!post.url.ends_with("3panic"), "this is a test");
        let posts = self.posts.lock().clone();
        let archive = posts.get(&post.url).context("nobody posted that")?;
        let path = archive_path(&post.directory, PostUrl::parse(&post.url)?);
        let file = self.disk.root.join(&path);
        std::fs::create_dir_all(file.parent().unwrap())?;
        let media = ["image-0.png", "poster.png"];
        for media in media {
            std::fs::write(file.with_file_name(media), "media")?;
        }
        std::fs::write(file, archive)?;
        let media = media.map(|media| path.with_file_name(media));
        Ok(media.into_iter().chain([path]).collect())
    }
}
