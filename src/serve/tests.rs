//! The real server, over a copy of the fixture site on disk.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::atomic::AtomicBool,
    time::{Duration, Instant},
};

use futures_util::{SinkExt as _, StreamExt as _};
use paxsite_content::{
    FileDates,
    bluesky::{PostUrl, archive_path},
};
use reqwest::{StatusCode, header, redirect::Policy};
use tokio::{net::TcpStream, time::timeout};
use tokio_tungstenite::{
    MaybeTlsStream, WebSocketStream,
    tungstenite::{self, client::IntoClientRequest as _},
};

use super::*;
use crate::{
    resolved::Reference,
    site::{FileState, HeadCommit, Output, Readable, Rendered, SiteState, WholeSite},
    test_dir::TestDir,
};

const OPTIONS: Options = Options {
    port: 0,
    public: false,
    drafts: true,
    verbose: false,
};

/// A server for a site of its own.
struct TestServer {
    running: Running,
    client: reqwest::Client,
    directory: TestDir,
}

impl TestServer {
    async fn start() -> Self {
        Self::over(Self::directory()).await
    }

    /// The fixture, in a repository.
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

    /// A server for the site in a directory.
    async fn over(directory: TestDir) -> Self {
        let root = directory.path().to_path_buf();
        Self::with(directory, Arc::new(Disk { root })).await
    }

    async fn with(directory: TestDir, io: Arc<dyn Io>) -> Self {
        let root = directory.path();
        let client = reqwest::Client::builder().redirect(Policy::none());
        let server = Self {
            running: start(root, io, OPTIONS).await.unwrap(),
            client: client.build().unwrap(),
            directory,
        };
        server.settles().await;
        server
    }

    /// Waits until there is nothing left to do for the changes that the server knows of.
    async fn settles(&self) {
        let server = &self.running.server;
        let newest = || Some(server.site.engine().revision());
        let mut settled = server.settled.subscribe();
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

    /// Writes a file in place.
    fn write(&self, path: &str, contents: impl AsRef<[u8]>) {
        std::fs::write(self.file(path), contents).unwrap();
    }

    /// Replaces text in a file, which must be there.
    fn replace(&self, path: &str, from: &str, to: &str) {
        let text = self.read(path);
        assert!(text.contains(from), "no {from:?} in {path}");
        self.write(path, text.replacen(from, to, 1));
    }

    /// The fastest and the median time of 50 edits of a file, from closing it until the page at
    /// `url` is told to reload. On a busy machine, the fastest says more of the server. Each edit comes once there is nothing left to do for the last one, or as soon
    /// as the page is open again.
    async fn latency(&self, path: &str, url: &str, is_idle: bool) -> [Duration; 2] {
        let text = self.read(path);
        let mut tab = self.open(url).await;
        let mut times = Vec::new();
        for n in 0..50 {
            if is_idle {
                self.settles().await;
            }
            let mut file = std::fs::File::create(self.file(path)).unwrap();
            let edited = format!("{text}\n\nEdit {n}.\n");
            std::io::Write::write_all(&mut file, edited.as_bytes()).unwrap();
            let start = Instant::now();
            drop(file);
            let news = tab.news().await.unwrap();
            times.push(start.elapsed());
            assert_eq!(news["type"], "reload");
            tab = self.open(url).await;
            assert!(tab.html.contains(&format!("Edit {n}.")));
        }
        self.write(path, text);
        times.sort();
        [times[0], times[times.len() / 2]]
    }

    async fn open(&self, path: &str) -> Tab<'_> {
        let html = self.get(path).await.text().await.unwrap();
        self.connect(path, html).await
    }

    /// A tab that has been sent `html`, and only now runs its script.
    async fn connect(&self, path: &str, html: String) -> Tab<'_> {
        let mut tab = self.greet(path, html).await;
        assert_eq!(tab.news().await.unwrap()["type"], "open");
        tab
    }

    /// Like [`Self::connect`], but doesn't wait for an answer.
    async fn greet(&self, path: &str, html: String) -> Tab<'_> {
        let version = html.split("data-version=\"").nth(1);
        let version = version.expect("the page has a version").split('"').next();
        let hello = serde_json::json!({ "path": path, "version": version });
        let url = format!("ws://{}/__live", self.running.address);
        let (mut socket, _) = tokio_tungstenite::connect_async(url).await.unwrap();
        let hello = tungstenite::Message::text(hello.to_string());
        socket.send(hello).await.unwrap();
        Tab {
            server: self,
            path: path.to_string(),
            html,
            socket,
            here: vec![],
            elsewhere: 0,
        }
    }
}

/// A page open in a browser.
struct Tab<'a> {
    server: &'a TestServer,
    path: String,
    html: String,
    socket: WebSocketStream<MaybeTlsStream<TcpStream>>,
    /// The errors it shows, and how many it says are elsewhere.
    here: Vec<String>,
    elsewhere: u64,
}

impl Tab<'_> {
    /// What the server says next, or `None` if it hangs up. Errors are only noted.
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

    /// Waits until the page shows this many errors, one of them with each of `parts`, and says
    /// how many others there are, and goes on doing so. It is reloaded as often as it is told to
    /// be, and shows nothing until it hears of the errors again.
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
                        *self = self.server.open(&self.path).await;
                    }
                }
                Err(_) if shows(self) => return,
                Err(_) => panic!("it shows {:?} and {} elsewhere", self.here, self.elsewhere),
            }
        }
    }

    /// Waits to be told to reload, and does so.
    async fn reloads(&mut self) {
        let news = timeout(Duration::from_secs(20), self.news()).await;
        let news = news.expect("no reload came").expect("the server hung up");
        assert_eq!(news["type"], "reload", "{news}");
        *self = self.server.open(&self.path).await;
    }

    /// Checks that nothing is said for longer than anything waits.
    async fn stays(&mut self) {
        let news = timeout(Duration::from_millis(400), self.news()).await;
        assert!(news.is_err(), "{news:?}");
    }
}

fn copy(from: &Path, to: &Path) {
    if from.is_dir() {
        std::fs::create_dir_all(to).unwrap();
        for entry in std::fs::read_dir(from).unwrap() {
            let entry = entry.unwrap();
            copy(&entry.path(), &to.join(entry.file_name()));
        }
    } else {
        std::fs::create_dir_all(to.parent().unwrap()).unwrap();
        std::fs::copy(from, to).unwrap();
    }
}

fn copy_fixture(root: &Path) {
    let repository = Path::new(env!("CARGO_MANIFEST_DIR"));
    copy(&repository.join("tests/fixture"), root);
    for shared in crate::site::FIXTURE_SHARES {
        copy(&repository.join(shared), &root.join(shared));
    }
}

fn git(root: &Path, arguments: &[&str]) {
    let status = std::process::Command::new("git")
        .args(["-c", "user.name=Test", "-c", "user.email=test@example.com"])
        .args([
            "-c",
            "core.hooksPath=/dev/null",
            "-c",
            "commit.gpgsign=false",
        ])
        .args(arguments)
        .current_dir(root)
        .status();
    assert!(status.unwrap().success(), "git {arguments:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn every_output_is_served() {
    let server = TestServer::start().await;
    let engine = server.running.server.site.engine();
    let outputs = engine.get(crate::site::Outputs).await.unwrap();
    let requests = outputs.keys().map(async |path| {
        let response = server.get(&format!("/{}", path.display())).await;
        assert_eq!(response.status(), StatusCode::OK, "{path:?}");
        // What can change with every edit is never kept.
        let is_file = matches!(outputs[path], Output::File(_) | Output::Artifact(_));
        let kept = response.headers()[header::CACHE_CONTROL].to_str().unwrap();
        let expected = if is_file { "no-cache" } else { "no-store" };
        assert_eq!(kept, expected, "{path:?}");
        assert!(!response.bytes().await.unwrap().is_empty(), "{path:?}");
    });
    futures_util::future::join_all(requests).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn urls_lead_where_they_would_on_the_site() {
    let server = TestServer::start().await;
    assert!(server.text("/").await.contains("<!DOCTYPE html>"));
    assert!(
        server
            .text("/notes/projects/engine/?a=b")
            .await
            .contains("queries")
    );
    // A static file's directory too.
    let demo = std::fs::read_to_string(server.file("static/experimental/demo/index.html"));
    assert_eq!(server.text("/experimental/demo/").await, demo.unwrap());

    let response = server.get("/notes/projects?a=b").await;
    assert_eq!(response.status(), StatusCode::TEMPORARY_REDIRECT);
    assert_eq!(response.headers()[header::LOCATION], "/notes/projects/?a=b");

    for path in ["/gone/", "/gone.png", "/notes/gone"] {
        let response = server.get(path).await;
        assert_eq!(response.status(), StatusCode::NOT_FOUND, "{path}");
        assert!(
            response.text().await.unwrap().contains("/styles.css"),
            "{path}"
        );
    }
    for path in ["/%2e%2e/Cargo.toml", "/blog/..%2f..%2fassets/", "/%ff"] {
        let status = server.get(path).await.status();
        assert!(status.is_client_error(), "{path}: {status}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn files_have_their_types_and_can_be_asked_for_in_part() {
    let server = TestServer::start().await;
    for (path, expected) in [
        ("/", "text/html; charset=utf-8"),
        ("/styles.css", "text/css; charset=utf-8"),
        ("/blog.rss", "application/rss+xml"),
        ("/favicon.ico", "image/x-icon"),
        ("/margins/ancolie.svg", "image/svg+xml"),
        ("/blog/first-post/wide_small.png", "image/png"),
        ("/blog/first-post/clip.mp4", "video/mp4"),
    ] {
        let response = server.get(path).await;
        assert_eq!(response.headers()[header::CONTENT_TYPE], expected, "{path}");
    }

    let clip = server.request("/blog/first-post/clip.mp4");
    let part = clip
        .header(header::RANGE, "bytes=0-1")
        .send()
        .await
        .unwrap();
    assert_eq!(part.status(), StatusCode::PARTIAL_CONTENT);
    assert_eq!(part.bytes().await.unwrap().len(), 2);

    // The second is made, and kept in a file that every request touches.
    for image in [
        "/blog/first-post/small.png",
        "/blog/first-post/wide_small.png",
    ] {
        let response = server.get(image).await;
        assert_eq!(response.headers()[header::CACHE_CONTROL], "no-cache");
        let tag = response.headers()[header::ETAG].clone();
        tokio::time::sleep(Duration::from_millis(20)).await;
        let again = server.request(image).header(header::IF_NONE_MATCH, tag);
        let status = again.send().await.unwrap().status();
        assert_eq!(status, StatusCode::NOT_MODIFIED, "{image}");
    }
}

const ENGINE: &str = "content/notes/Projects/Engine.md";
const ENGINE_URL: &str = "/notes/projects/engine/";
const POST: &str = "content/blog/first-post/index.md";
const POST_URL: &str = "/blog/first-post/";

#[tokio::test(flavor = "multi_thread")]
async fn in_place_save() {
    let server = TestServer::start().await;
    let mut tab = server.open(ENGINE_URL).await;
    let mut other = server.open(POST_URL).await;
    server.replace(ENGINE, "There are some.", "There are three.");
    tab.reloads().await;
    assert!(tab.html.contains("There are three."));
    tab.stays().await;
    other.stays().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn rename_save() {
    let server = TestServer::start().await;
    let mut tab = server.open(ENGINE_URL).await;
    let text = server
        .read(ENGINE)
        .replace("There are some.", "There are three.");
    // Some give the new file a name that nothing recognises.
    for (temporary, text) in [
        ("Engine.md.tmp", text.clone()),
        ("sedXyZ1", text + "\n\nMore.\n"),
    ] {
        let temporary = format!("content/notes/Projects/{temporary}");
        server.write(&temporary, text);
        std::fs::rename(server.file(&temporary), server.file(ENGINE)).unwrap();
        tab.reloads().await;
        tab.stays().await;
    }
    assert!(tab.html.contains("There are three.") && tab.html.contains("More."));
}

#[tokio::test(flavor = "multi_thread")]
async fn vim_style_save() {
    // Only one that takes no longer than an editor does says anything.
    for _ in 0..20 {
        if save_like_vim().await < Duration::from_millis(40) {
            return;
        }
    }
    panic!("this machine is too busy to save a file in 40ms");
}

/// Moves a note away and writes it again. Gives how long it was gone. If that wasn't long, checks
/// that the page never went away with it, and is reloaded once.
async fn save_like_vim() -> Duration {
    let server = TestServer::start().await;
    let mut tab = server.open(ENGINE_URL).await;
    let text = server
        .read(ENGINE)
        .replace("There are some.", "There are three.");
    let backup = server.file(&format!("{ENGINE}~"));

    let start = Instant::now();
    std::fs::rename(server.file(ENGINE), &backup).unwrap();
    let meanwhile = server.get(ENGINE_URL).await.status();
    server.write(ENGINE, text);
    let gone = start.elapsed();
    if gone < Duration::from_millis(40) {
        assert_eq!(meanwhile, StatusCode::OK);
        tab.reloads().await;
        assert!(tab.html.contains("There are three."));
        std::fs::remove_file(backup).unwrap();
        tab.stays().await;
    }
    gone
}

/// Breaks a document, checks that its page is still there and says what is wrong, and mends it.
async fn keeps_last_good_page(server: &TestServer, path: &str, broken: &str, error: &str) {
    let url = format!(
        "/{}/",
        path.trim_start_matches("content/")
            .trim_end_matches("/index.md")
    );
    let url = match path {
        ENGINE => ENGINE_URL,
        _ => &url,
    };
    let mut tab = server.open(url).await;
    let (text, html) = (server.read(path), without_version(&tab.html));
    server.write(path, broken);
    tab.shows(&[error], 0).await;
    let status = server.get(url).await.status();
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
    server.settles().await;
    tab.stays().await;
    tab.shows(&[error], 0).await;
    assert!(tab.here[0].contains(path), "{:?}", tab.here);
    assert_eq!(without_version(&tab.html), html);

    server.write(path, text);
    tab.shows(&[], 0).await;
    assert_eq!(without_version(&tab.html), html);
    server.settles().await;
    tab.stays().await;
    assert_eq!(server.get(url).await.status(), StatusCode::OK);
}

fn without_version(html: &str) -> String {
    html.split("<script src=\"/__live.js\"")
        .next()
        .unwrap()
        .to_string()
}

#[tokio::test(flavor = "multi_thread")]
async fn broken_document_keeps_last_good_page() {
    let server = TestServer::start().await;
    let broken = server.read(ENGINE) + "\n\n<PrMeta />\n";
    keeps_last_good_page(&server, ENGINE, &broken, "PrMeta").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn bad_frontmatter_keeps_last_good_page() {
    let server = TestServer::start().await;
    let broken = "+++\n<nonsense>\n+++\n";
    keeps_last_good_page(&server, ENGINE, broken, "<nonsense>").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn missing_hero_text_keeps_last_good_page() {
    let server = TestServer::start().await;
    let text = "content/blog/first-post/hero.txt";
    let before = server.read(text);
    let mut tab = server.open(POST_URL).await;
    let html = without_version(&tab.html);
    std::fs::remove_file(server.file(text)).unwrap();
    tab.shows(&["hero.txt"], 0).await;
    assert_eq!(without_version(&tab.html), html);
    server.write(text, before);
    tab.shows(&[], 0).await;
    assert_eq!(without_version(&tab.html), html);
}

/// Nobody knows its tags any more, and it is the only one with one of them.
#[tokio::test(flavor = "multi_thread")]
async fn broken_post_keeps_its_index_and_tag_pages() {
    let server = TestServer::start().await;
    let tags = server.read("content/tags.toml");
    server.write("content/tags.toml", format!("solo = \"Alone\"\n{tags}"));
    server.replace(POST, "\"news\"", "\"solo\"");
    let mut tab = server.open("/tags/solo/").await;
    while !tab.html.contains(POST_URL) {
        tab.reloads().await;
    }
    server.settles().await;
    let html = without_version(&tab.html);

    let text = server.read(POST);
    server.write(POST, "+++\n<nonsense>\n+++\n");
    tab.shows(&[], 1).await;
    assert_eq!(without_version(&tab.html), html);
    for url in ["/tags/solo/", "/tags/building/", "/tags/", "/blog/", "/"] {
        assert_eq!(server.get(url).await.status(), StatusCode::OK, "{url}");
    }
    server.settles().await;
    tab.stays().await;

    // Without the error, it is gone.
    server.write(POST, text.replace("\"solo\"", "\"news\""));
    server.write("content/tags.toml", tags);
    tab.shows(&[], 0).await;
    server.settles().await;
    let status = server.get("/tags/solo/").await.status();
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test(flavor = "multi_thread")]
async fn broken_css_keeps_last_good_sheet() {
    let server = TestServer::start().await;
    keeps_last_good_bundle(
        &server,
        "assets/styles/site/page.css",
        "/styles.css",
        "@media {",
    )
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn broken_js_keeps_last_good_script() {
    let server = TestServer::start().await;
    keeps_last_good_bundle(
        &server,
        "assets/scripts/website.js",
        "/scripts.js",
        "let a = ;",
    )
    .await;
}

async fn keeps_last_good_bundle(server: &TestServer, path: &str, url: &str, broken: &str) {
    let mut tab = server.open(ENGINE_URL).await;
    let (text, before) = (server.read(path), server.text(url).await);
    server.write(path, broken);
    tab.shows(&[path], 0).await;
    assert_eq!(server.text(url).await, before);
    server.write(path, text);
    tab.shows(&[], 0).await;
    assert_eq!(server.text(url).await, before);
}

/// They are told of without a reload, on whatever page is open.
#[tokio::test(flavor = "multi_thread")]
async fn open_pages_show_and_clear_site_errors() {
    let server = TestServer::start().await;
    let mut tab = server.open(POST_URL).await;
    let mut other = server.open("/updates/").await;
    let page = "content/notes/New.md";
    server.write(
        page,
        "[gone](Gone.md) and [more](More.md)\n\n<!-- more -->\n",
    );
    // Those of another document are only counted.
    tab.shows(&[], 2).await;
    other.shows(&[], 2).await;
    let mut new = server.open("/notes/new/").await;
    new.shows(&["Gone.md", "More.md"], 0).await;

    let tags = server.read("content/tags.toml");
    server.write("content/tags.toml", "nonsense");
    tab.shows(&["content/tags.toml"], 2).await;
    server.write("content/tags.toml", tags);
    std::fs::remove_file(server.file(page)).unwrap();
    tab.shows(&[], 0).await;
    other.shows(&[], 0).await;
    new.shows(&[], 0).await;
    assert_eq!(
        server.get("/notes/new/").await.status(),
        StatusCode::NOT_FOUND
    );
}

/// A page that has had errors ever since the server started has nothing else to show.
#[tokio::test(flavor = "multi_thread")]
async fn failing_page_does_not_reload_in_a_loop() {
    let server = TestServer::start().await;
    server.write("content/notes/New.md", "+++\n<nonsense>\n+++\n");
    let mut tab = server.open("/notes/new/").await;
    tab.shows(&["New.md"], 0).await;
    assert!(tab.html.contains("&lt;nonsense>"));
    server.settles().await;
    for _ in 0..3 {
        tab = server.open("/notes/new/").await;
        tab.shows(&["New.md"], 0).await;
        tab.stays().await;
    }
}

/// The name of a note whose page panics in this module's tests.
const PANICS: &str = "content/notes/Panics.md";

/// Called with each query that a server runs, as a part of it.
pub fn on_query(query: &dyn Debug) {
    if format!("{query:?}") == format!("Document({PANICS:?})") {
        panic!("this is a test");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn panicking_page_leaves_others_reloading() {
    let server = TestServer::start().await;
    let mut other = server.open(ENGINE_URL).await;
    server.write(PANICS, "Text.\n\n<!-- more -->\n");
    other.shows(&["panicked: this is a test"], 0).await;
    let mut tab = server.open("/notes/panics/").await;
    tab.shows(&["panicked: this is a test"], 0).await;
    assert!(tab.html.contains("this is a test"));
    server.settles().await;
    tab.stays().await;

    server.replace(ENGINE, "There are some.", "There are three.");
    other.reloads().await;
    assert!(other.html.contains("There are three."));
    std::fs::remove_file(server.file(PANICS)).unwrap();
    other.shows(&[], 0).await;
    tab.shows(&[], 0).await;
}

/// The gardens in the table are served for as long as it can't be read, or asks for a plant
/// that doesn't exist.
#[tokio::test(flavor = "multi_thread")]
async fn unknown_plant_shows_in_overlay() {
    let server = TestServer::start().await;
    let table = "assets/source/gardens.toml";
    let mut tab = server.open(ENGINE_URL).await;
    let (text, before) = (server.read(table), server.text("/margins/lilas.svg").await);
    for (broken, error) in [
        (text.replace("du lilas", "du plastique"), "du plastique"),
        ("nonsense".to_string(), table),
    ] {
        server.write(table, broken);
        tab.shows(&[error], 0).await;
        assert_eq!(server.text("/margins/lilas.svg").await, before);
    }
    server.write(table, text);
    tab.shows(&[], 0).await;
}

/// It is only found out once somebody asks for it.
#[tokio::test(flavor = "multi_thread")]
async fn work_that_fails_is_shown_until_it_is_done() {
    let server = TestServer::start().await;
    let image = "content/blog/first-post/wide.png";
    let url = "/blog/first-post/wide_small.png";
    let good = std::fs::read(server.file(image)).unwrap();
    let mut tab = server.open(POST_URL).await;
    // It still says how large it is.
    server.write(image, &good[..good.len() - 20]);
    tab.reloads().await;
    assert_eq!(
        server.get(url).await.status(),
        StatusCode::INTERNAL_SERVER_ERROR
    );
    tab.shows(&["wide_small.png"], 0).await;
    server.write(image, &good);
    tab.shows(&[], 0).await;
    assert_eq!(server.get(url).await.status(), StatusCode::OK);

    // It can also be that nobody wants it any more.
    server.write(image, &good[..good.len() - 20]);
    tab.reloads().await;
    assert_eq!(
        server.get(url).await.status(),
        StatusCode::INTERNAL_SERVER_ERROR
    );
    tab.shows(&["wide_small.png"], 0).await;
    std::fs::remove_file(server.file(image)).unwrap();
    tab.shows(&[], 0).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn reads_do_not_reload() {
    let server = TestServer::start().await;
    let mut tab = server.open(ENGINE_URL).await;
    let revision = server.running.server.site.engine().revision();
    server.read(ENGINE);
    std::fs::read_dir(server.file("content/notes"))
        .unwrap()
        .count();
    tab.stays().await;
    assert_eq!(server.running.server.site.engine().revision(), revision);
}

#[tokio::test(flavor = "multi_thread")]
async fn css_edit_reloads() {
    let server = TestServer::start().await;
    let mut tab = server.open(ENGINE_URL).await;
    let sheet = "assets/styles/site/page.css";
    server.write(sheet, server.read(sheet) + "\n.added { color: red; }\n");
    tab.reloads().await;
    assert!(server.text("/styles.css").await.contains(".added"));
}

#[tokio::test(flavor = "multi_thread")]
async fn js_edit_reloads() {
    let server = TestServer::start().await;
    let mut tab = server.open(ENGINE_URL).await;
    server.write("assets/scripts/website.js", "window.added = 1;");
    tab.reloads().await;
    assert!(server.text("/scripts.js").await.contains("window.added="));
}

#[tokio::test(flavor = "multi_thread")]
async fn same_size_image_edit_reloads() {
    let server = TestServer::start().await;
    let image = "content/blog/first-post/small.png";
    let mut tab = server.open(POST_URL).await;
    let mut other = server.open(ENGINE_URL).await;
    // Whatever follows the end of a PNG file is not part of the picture.
    let mut bytes = std::fs::read(server.file(image)).unwrap();
    bytes.push(0);
    server.write(image, &bytes);
    tab.reloads().await;
    other.stays().await;
    let response = server.get("/blog/first-post/small.png").await;
    assert_eq!(response.headers()[header::CACHE_CONTROL], "no-cache");
    assert_eq!(response.bytes().await.unwrap(), bytes);
}

#[tokio::test(flavor = "multi_thread")]
async fn same_length_quick_saves_both_reload() {
    let server = TestServer::start().await;
    let mut tab = server.open(ENGINE_URL).await;
    let text = server.read(ENGINE);
    let modified = std::time::SystemTime::now();
    for word in ["here", "gone", "back"] {
        // At the same time, as far as the file says.
        let mut file = std::fs::File::create(server.file(ENGINE)).unwrap();
        std::io::Write::write_all(&mut file, text.replace("some", word).as_bytes()).unwrap();
        file.set_modified(modified).unwrap();
        drop(file);
        tab.reloads().await;
        assert!(tab.html.contains(&format!("There are {word}.")), "{word}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn edit_during_page_load_reloads() {
    let server = TestServer::start().await;
    let html = server.text(ENGINE_URL).await;
    server.replace(ENGINE, "There are some.", "There are three.");
    // Long enough for the edit to be over before the browser is heard of.
    tokio::time::sleep(Duration::from_millis(200)).await;
    let mut tab = server.connect(ENGINE_URL, html).await;
    tab.reloads().await;
    assert!(tab.html.contains("There are three."));
    tab.stays().await;
}

/// Whenever an edit comes, a browser ends up with the last one.
#[tokio::test(flavor = "multi_thread")]
async fn edit_while_a_page_is_being_served_reloads() {
    let server = TestServer::start().await;
    let text = server.read(ENGINE);
    let write = |n: usize| {
        server.write(
            ENGINE,
            text.replace("There are some.", &format!("Edit {n}.")),
        )
    };
    write(0);
    let mut tab = server.open(ENGINE_URL).await;
    for n in 1..=30 {
        let edit = async {
            tokio::time::sleep(Duration::from_micros(300 * (n as u64 % 10))).await;
            write(n);
        };
        let (opened, ()) = tokio::join!(server.open(ENGINE_URL), edit);
        tab = opened;
    }
    while !tab.html.contains("Edit 30.") {
        tab.reloads().await;
    }
    tab.stays().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn tag_description_edit_reloads() {
    let server = TestServer::start().await;
    let mut tab = server.open("/tags/news/").await;
    let mut other = server.open(ENGINE_URL).await;
    server.replace("content/tags.toml", "Short reports", "Brief reports");
    tab.reloads().await;
    assert!(tab.html.contains("Brief reports"));
    other.stays().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn garden_edit_reloads() {
    let server = TestServer::start().await;
    let mut tab = server.open(ENGINE_URL).await;
    let before = server.text("/margins/lilas.svg").await;
    server.replace("assets/source/gardens.toml", "0.55", "0.45");
    tab.reloads().await;
    server.write(
        "assets/source/gardens.toml",
        server
            .read("assets/source/gardens.toml")
            .replace("0.55", "0.75"),
    );
    tab.reloads().await;
    assert!(server.text("/margins/lilas.svg").await != before);
}

#[tokio::test(flavor = "multi_thread")]
async fn added_and_deleted_documents() {
    let server = TestServer::start().await;
    let url = "/notes/fresh/sub/new/";
    assert_eq!(server.get(url).await.status(), StatusCode::NOT_FOUND);
    let mut tab = server.open(url).await;
    // In directories that aren't there yet, and so aren't watched.
    std::fs::create_dir_all(server.file("content/notes/Fresh/Sub")).unwrap();
    server.write(
        "content/notes/Fresh/Sub/New.md",
        "First.\n\n<!-- more -->\n",
    );
    tab.reloads().await;
    assert!(tab.html.contains("First."));

    tokio::time::sleep(Duration::from_millis(600)).await;
    server.write(
        "content/notes/Fresh/Sub/New.md",
        "Second.\n\n<!-- more -->\n",
    );
    tab.reloads().await;
    assert!(tab.html.contains("Second."));
    std::fs::remove_dir_all(server.file("content/notes/Fresh")).unwrap();
    tab.reloads().await;
    assert_eq!(server.get(url).await.status(), StatusCode::NOT_FOUND);
}

#[tokio::test(flavor = "multi_thread")]
async fn new_commit_updates_dates() {
    let server = TestServer::start().await;
    let mut tab = server.open(ENGINE_URL).await;
    let head = server
        .running
        .server
        .site
        .engine()
        .input(&crate::site::Head);
    server.replace(ENGINE, "There are some.", "There are three.");
    tab.reloads().await;
    // Dates have whole seconds.
    tokio::time::sleep(Duration::from_secs(1)).await;
    git(
        server.directory.path(),
        &["commit", "-q", "-a", "-m", "Another"],
    );
    tab.reloads().await;
    assert_ne!(
        server
            .running
            .server
            .site
            .engine()
            .input(&crate::site::Head),
        head
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn other_sites_cannot_listen() {
    let server = TestServer::start().await;
    let address = server.running.address;
    let connect = async |origin: String| {
        let mut request = format!("ws://{address}/__live")
            .into_client_request()
            .unwrap();
        request
            .headers_mut()
            .insert("origin", origin.parse().unwrap());
        tokio_tungstenite::connect_async(request).await.is_ok()
    };
    assert!(connect(format!("http://{address}")).await);
    assert!(!connect("https://example.com".to_string()).await);
    assert!(!connect("null".to_string()).await);
}

/// Their owners could make their own names lead here, and the browser would take it for theirs.
#[tokio::test(flavor = "multi_thread")]
async fn only_names_of_this_machine_are_answered() {
    let directory = TestServer::directory();
    let root = directory.path();
    for is_public in [false, true] {
        let io = Arc::new(Disk { root: root.into() });
        let options = Options {
            public: is_public,
            ..OPTIONS
        };
        let running = start(root, io, options).await.unwrap();
        let port = running.address.port();
        let status = async |host: &str| {
            let request = reqwest::Client::new().get(format!("http://127.0.0.1:{port}/"));
            let request = request.header(header::HOST, format!("{host}:{port}"));
            request.send().await.unwrap().status()
        };
        for host in [
            "localhost",
            "paxsite.localhost",
            "127.0.0.1",
            "[::1]",
            "192.168.1.2",
        ] {
            assert_eq!(status(host).await, StatusCode::OK, "{host}");
        }
        let others = match is_public {
            true => StatusCode::OK,
            false => StatusCode::FORBIDDEN,
        };
        assert_eq!(status("evil.example").await, others);
    }
}

/// How long it takes from closing a saved file until a browser hears of it, with the site's own
/// content. Run it alone:
///
/// ```sh
/// cargo test --profile serve -- --ignored --nocapture reload_latency_on_real_content
/// ```
#[tokio::test(flavor = "multi_thread")]
#[ignore = "a measurement, on the site's own content"]
async fn reload_latency_on_real_content() {
    let repository = Path::new(env!("CARGO_MANIFEST_DIR"));
    let directory = TestDir::new("latency");
    let root = directory.path();
    // A clone, so that dates come from Git, with what may not be committed yet.
    let clone = ["clone", "-q", repository.to_str().unwrap(), "."];
    git(root, &clone);
    std::fs::remove_dir_all(root.join("assets")).unwrap();
    copy(&repository.join("assets"), &root.join("assets"));
    let cache = repository.join(crate::site::CACHE_DIRECTORY);
    for kept in ["artifacts", "hashes.json", "fonts.json"] {
        if cache.join(kept).exists() {
            copy(
                &cache.join(kept),
                &root.join(crate::site::CACHE_DIRECTORY).join(kept),
            );
        }
    }
    let server = TestServer::over(directory).await;

    for (path, url) in [
        (
            "content/updates/the-big-claude-down/index.md",
            "/updates/the-big-claude-down/",
        ),
        ("content/notes/Media/Music.md", "/notes/media/music/"),
    ] {
        for (is_idle, when) in [(true, "idle"), (false, "still checking the site")] {
            server.settles().await;
            let [fastest, median] = server.latency(path, url, is_idle).await;
            println!("median {median:?}, fastest {fastest:?} while {when}: {path}");
        }
    }
}

/// An edit forgets no more than it has to, and finds what is wrong elsewhere.
#[tokio::test(flavor = "multi_thread")]
async fn the_rest_of_the_site_is_checked_after_an_edit() {
    let server = TestServer::start().await;
    let mut tab = server.open(ENGINE_URL).await;
    let errors = || -> Vec<String> {
        let found = Arc::clone(&server.running.server.errors.lock().site);
        let errors = found.iter().filter(|found| found.is_error());
        errors.map(ToString::to_string).collect()
    };
    assert_eq!(errors(), [""; 0]);

    server.replace(ENGINE, "# How it works", "# How it runs");
    tab.reloads().await;
    server.settles().await;
    let link = "../../notes/Projects/Engine.md#how-it-works";
    let error =
        format!("error: {POST}: broken anchor '{link}' → '/notes/projects/engine/#how-it-works'");
    assert_eq!(errors(), [error]);

    let ran = &server.running.server.queries;
    server.replace(ENGINE, "There are some.", "There are three.");
    tab.reloads().await;
    server.settles().await;
    let ran = ran.load(Ordering::Relaxed);
    assert!(ran < 60, "{ran} queries ran");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_next_start_has_the_hashes_and_the_fonts() {
    let server = TestServer::start().await;
    let root = server.directory.path();
    let fonts = || cache::load::<Vec<Font>>(root, cache::FONTS);
    let waiting = Instant::now();
    while fonts().is_none() {
        assert!(waiting.elapsed() < Duration::from_secs(20));
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let hashes = cache::load::<KnownFiles>(root, cache::HASHES).unwrap();
    assert!(hashes.len() > 10);

    let io = Arc::new(Disk { root: root.into() });
    let next = start(root, io, OPTIONS).await.unwrap();
    // From the start, and not only once the site has been looked at.
    let engine = next.server.site.engine();
    let cut = engine.input(&FontCut).unwrap();
    assert_eq!(Some(Vec::clone(&cut)), fonts());
    assert_eq!(engine.input(&HashIndex).as_deref(), Some(&hashes));
}

/// Emoji, for one, come from the reader's own fonts.
#[tokio::test(flavor = "multi_thread")]
async fn character_no_font_has_cuts_once() {
    let server = TestServer::start().await;
    let cut = || server.running.server.site.engine().input(&FontCut).unwrap();
    let before = cut();
    let mut tab = server.open(ENGINE_URL).await;
    server.replace(ENGINE, "There are some.", "There are some 🦀.");
    tab.reloads().await;
    server.settles().await;
    let after = cut();
    assert_ne!(before, after);
    let mut tab = server.open(ENGINE_URL).await;
    let sheet = server.text("/styles.css").await;
    for font in after.iter() {
        let path = format!("/{}", font.output().display());
        assert!(sheet.contains(&path));
        assert_eq!(server.get(&path).await.status(), StatusCode::OK);
    }

    server.replace(ENGINE, "There are some 🦀.", "There are some 🦀🦀.");
    tab.reloads().await;
    server.settles().await;
    server.replace(ENGINE, "There are some 🦀🦀.", "There are some.");
    tab.reloads().await;
    server.settles().await;
    tab.stays().await;
    assert_eq!(cut(), after);
}

/// The site on disk, with posts that can be fetched without a network.
struct Fetcher {
    disk: Disk,
    /// Their archives, by their URL.
    posts: Mutex<BTreeMap<String, String>>,
    /// Whether posts stay on their way.
    is_slow: AtomicBool,
    /// Whether the contents of [`ENGINE`] do.
    is_reading: AtomicBool,
    asked: AtomicUsize,
}

impl Fetcher {
    async fn serve() -> (TestServer, Arc<Self>) {
        let directory = TestServer::directory();
        let fetcher = Arc::new(Self {
            disk: Disk {
                root: directory.path().to_path_buf(),
            },
            posts: Mutex::default(),
            is_slow: AtomicBool::new(false),
            is_reading: AtomicBool::new(false),
            asked: AtomicUsize::new(0),
        });
        let io = Arc::clone(&fetcher) as Arc<dyn Io>;
        (TestServer::with(directory, io).await, fetcher)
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

/// Not for ever, or a test that fails before it lets go would never end.
fn wait_while(held: &AtomicBool) {
    let waiting = Instant::now();
    while held.load(Ordering::Relaxed) && waiting.elapsed() < Duration::from_secs(20) {
        std::thread::sleep(Duration::from_millis(1));
    }
}

const NEW_POST: &str = "https://bsky.app/profile/example.test/post/3new";

impl Io for Fetcher {
    fn list(&self, directory: &Path) -> std::io::Result<Vec<String>> {
        self.disk.list(directory)
    }
    fn stamp(&self, file: &Path) -> std::io::Result<FileState> {
        self.disk.stamp(file)
    }
    fn open(&self, file: &Path) -> std::io::Result<Box<dyn Readable>> {
        if file == Path::new(ENGINE) {
            wait_while(&self.is_reading);
        }
        self.disk.open(file)
    }
    fn head(&self) -> Option<HeadCommit> {
        self.disk.head()
    }
    fn commit_dates(&self, file: &Path, commit: &str) -> Option<FileDates> {
        self.disk.commit_dates(file, commit)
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

#[tokio::test(flavor = "multi_thread")]
async fn new_embed_appears_once_fetched() {
    let (server, fetcher) = Fetcher::serve().await;
    fetcher.publish(&server);
    let mut tab = server.open(ENGINE_URL).await;
    fetcher.is_slow.store(true, Ordering::Relaxed);
    let text = server.read(ENGINE);
    server.write(
        ENGINE,
        format!("{text}\n\n<BlueskyPost post=\"{NEW_POST}\" />\n"),
    );
    tab.reloads().await;
    assert!(tab.html.contains("has not been fetched yet"));
    // Nothing waits for it.
    server.replace(ENGINE, "There are some.", "There are three.");
    tab.reloads().await;
    assert!(tab.html.contains("There are three."));

    fetcher.is_slow.store(false, Ordering::Relaxed);
    while !tab.html.contains("A new post") {
        tab.reloads().await;
    }
    server.settles().await;
    tab.shows(&[], 0).await;
    tab.stays().await;
    assert!(
        server
            .file("content/notes/Projects/_bluesky/3new/post.json")
            .exists()
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn failed_fetch_is_reported_and_retried() {
    let (server, fetcher) = Fetcher::serve().await;
    let asked = || fetcher.asked.load(Ordering::Relaxed);
    let mut tab = server.open(ENGINE_URL).await;
    let text = server.read(ENGINE);
    let text = format!("{text}\n\n<BlueskyPost post=\"{NEW_POST}\" />\n");
    server.write(ENGINE, &text);
    tab.shows(&["nobody posted that"], 0).await;
    assert!(tab.here[0].contains(ENGINE), "{:?}", tab.here);
    assert!(tab.html.contains("has not been fetched yet"));
    assert_eq!(asked(), 1);

    // It isn't asked for again because of something else.
    let mut other = server.open(POST_URL).await;
    server.write(POST, server.read(POST) + "\n\nMore.\n");
    other.reloads().await;
    server.settles().await;
    tab.stays().await;
    assert_eq!(asked(), 1);

    fetcher.publish(&server);
    server.write(ENGINE, text + "\n");
    tab.shows(&[], 0).await;
    while !tab.html.contains("A new post") {
        tab.reloads().await;
    }
    server.settles().await;
    assert_eq!(asked(), 2);
}

/// Leaving out the embed is as good as fetching it. One that panics is only another failure.
#[tokio::test(flavor = "multi_thread")]
async fn an_error_of_fetching_goes_with_the_embed() {
    let (server, fetcher) = Fetcher::serve().await;
    let mut tab = server.open(ENGINE_URL).await;
    let text = server.read(ENGINE);
    for (rkey, error) in [("3new", "nobody posted that"), ("3panic", "panicked")] {
        let post = format!("https://bsky.app/profile/example.test/post/{rkey}");
        server.write(
            ENGINE,
            format!("{text}\n\n<BlueskyPost post=\"{post}\" />\n"),
        );
        tab.shows(&[error], 0).await;
        server.write(ENGINE, &text);
        tab.shows(&[], 0).await;
    }
    assert_eq!(fetcher.asked.load(Ordering::Relaxed), 2);
}

/// A page has to be known before it is compared, or an edit in between would pass it by.
#[tokio::test(flavor = "multi_thread")]
async fn a_page_is_open_before_it_is_compared() {
    let (server, fetcher) = Fetcher::serve().await;
    let html = server.text(ENGINE_URL).await;
    fetcher.is_reading.store(true, Ordering::Relaxed);
    server.replace(ENGINE, "There are some.", "There are three.");
    tokio::time::sleep(Duration::from_millis(200)).await;
    // Nobody can say yet whether this is the newest.
    let mut tab = server.greet(ENGINE_URL, html).await;
    let paths = || server.running.server.browsers.paths();
    let waiting = Instant::now();
    while paths().is_empty() {
        assert!(
            waiting.elapsed() < Duration::from_secs(5),
            "it isn't known yet"
        );
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    fetcher.is_reading.store(false, Ordering::Relaxed);
    assert_eq!(tab.news().await.unwrap()["type"], "open");
    tab.reloads().await;
    assert!(tab.html.contains("There are three."));
}

/// It was kept because of the tags, and the note itself has nothing to say about them.
#[tokio::test(flavor = "multi_thread")]
async fn a_page_deleted_during_an_error_goes_once_it_is_mended() {
    let server = TestServer::start().await;
    let hammer = "content/notes/Projects/Tools/Hammer.md";
    let mut tab = server.open("/notes/projects/tools/hammer/").await;
    let tags = server.read("content/tags.toml");
    server.write("content/tags.toml", "nonsense");
    tab.shows(&["content/tags.toml"], 0).await;
    server.settles().await;
    let html = without_version(&tab.html);
    std::fs::remove_file(server.file(hammer)).unwrap();
    // The page is another now, though it looks the same.
    tab.reloads().await;
    assert_eq!(without_version(&tab.html), html);
    server.write("content/tags.toml", tags);
    tab.shows(&[], 0).await;
    while !tab.html.contains("404") {
        tab.reloads().await;
    }
    // Once the site is known to do without it, no error brings it back.
    server.settles().await;
    server.write("content/tags.toml", "more nonsense");
    tab.shows(&["content/tags.toml"], 0).await;
    let status = server.get("/notes/projects/tools/hammer/").await.status();
    assert_eq!(status, StatusCode::NOT_FOUND);
}

/// Everything there is has been looked at, whether or not anybody opened it.
#[tokio::test(flavor = "multi_thread")]
async fn the_last_good_version_is_the_last_one_there_was() {
    let server = TestServer::start().await;
    let sheet = "assets/styles/site/page.css";
    let css = server.read(sheet);
    let mut tab = server.open(POST_URL).await;
    server.write(sheet, format!("{css}\n.newer {{ color: red; }}\n"));
    tab.reloads().await;
    server.replace(ENGINE, "There are some.", "There are three.");
    tokio::time::sleep(Duration::from_millis(200)).await;
    server.settles().await;

    server.write(sheet, "@media {");
    server.write(ENGINE, "+++\n<nonsense>\n+++\n");
    tab.shows(&[sheet], 1).await;
    assert!(server.text("/styles.css").await.contains(".newer"));
    let page = server.get(ENGINE_URL).await.text().await.unwrap();
    assert!(page.contains("There are three."));
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn pages_of_an_unreadable_directory_are_kept() {
    use std::os::unix::fs::PermissionsExt as _;

    let server = TestServer::start().await;
    let directory = server.file("content/notes/Projects");
    let allow = |mode| {
        std::fs::set_permissions(&directory, std::fs::Permissions::from_mode(mode)).unwrap();
    };
    let mut tab = server.open(ENGINE_URL).await;
    allow(0o000);
    let is_root = std::fs::read_dir(&directory).is_ok();
    // Permissions aren't watched.
    std::fs::rename(&directory, server.file("content/notes/Away")).unwrap();
    std::fs::rename(server.file("content/notes/Away"), &directory).unwrap();
    if !is_root {
        tab.shows(&["content/notes/Projects"], 2).await;
        let status = server.get(ENGINE_URL).await.status();
        allow(0o755);
        assert_eq!(status, StatusCode::OK);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn fonts_that_cannot_be_cut_leave_the_last_ones() {
    let server = TestServer::start().await;
    let cut = || server.running.server.site.engine().input(&FontCut).unwrap();
    let before = cut();
    let font = "assets/source/fonts/figtree/Figtree[wght].ttf";
    let good = std::fs::read(server.file(font)).unwrap();
    let mut tab = server.open(ENGINE_URL).await;
    server.write(font, "not a font");
    while !tab.here.iter().any(|error| error.contains("failed to cut")) {
        let news = timeout(Duration::from_secs(20), tab.message()).await;
        if news.expect("nothing is said of it").unwrap()["type"] == "reload" {
            tab = server.open(ENGINE_URL).await;
        }
    }
    assert_eq!(cut(), before);
    server.write(font, good);
    tab.shows(&[], 0).await;
    assert_eq!(cut(), before);
}

#[tokio::test(flavor = "multi_thread")]
async fn fonts_keep_their_characters_and_names_during_errors() {
    let server = TestServer::start().await;
    let cut = || {
        let cut = server.running.server.site.engine().input(&FontCut).unwrap();
        serde_json::to_string(&*cut).unwrap()
    };
    let mut tab = server.open(POST_URL).await;
    let engine = server.read(ENGINE);
    server.write(ENGINE, engine.replace("There are some.", "There are ẞome."));
    while !cut().contains('ẞ') {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    // The only page with that character can't say so any more.
    server.write(ENGINE, "+++\n<nonsense>\n+++\n");
    server.write(POST, server.read(POST) + "\n\nЖ\n");
    tab.reloads().await;
    while !cut().contains('Ж') {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(cut().contains('ẞ'));

    // The last good sheet names the fonts it was made with.
    server.settles().await;
    let sheet = "assets/styles/site/page.css";
    let (css, before) = (server.read(sheet), cut());
    server.write(sheet, "@media {");
    server.write(POST, server.read(POST) + "\n\nЩ\n");
    tab.shows(&[sheet], 1).await;
    server.settles().await;
    assert_eq!(cut(), before);
    let served = server.text("/styles.css").await;
    for font in served.split("url(/fonts/").skip(1) {
        let font = font.split(')').next().unwrap();
        let status = server.get(&format!("/fonts/{font}")).await.status();
        assert_eq!(status, StatusCode::OK, "{font}");
    }
    server.write(sheet, css);
    while !cut().contains('Щ') {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// What an open page already shows isn't sent to it after every edit.
#[tokio::test(flavor = "multi_thread")]
async fn errors_are_told_once() {
    let server = TestServer::start().await;
    let mut tab = server.open(POST_URL).await;
    server.write("content/tags.toml", "nonsense");
    tab.shows(&["content/tags.toml"], 0).await;
    server.settles().await;
    while timeout(Duration::from_millis(200), tab.message())
        .await
        .is_ok()
    {}
    server.replace(ENGINE, "There are some.", "There are three.");
    tokio::time::sleep(Duration::from_millis(200)).await;
    server.settles().await;
    let news = timeout(Duration::from_millis(400), tab.message()).await;
    assert!(news.is_err(), "{news:?}");
}

/// Also one that never heard of the last server, and that looks the same.
#[tokio::test(flavor = "multi_thread")]
async fn a_page_from_before_a_restart_reloads() {
    let mut server = TestServer::start().await;
    let html = server.text(ENGINE_URL).await;
    let root = server.directory.path();
    let io = Arc::new(Disk { root: root.into() });
    server.running = start(root, io, OPTIONS).await.unwrap();
    server.settles().await;
    let now = server.text(ENGINE_URL).await;
    assert_eq!(without_version(&now), without_version(&html));
    let mut tab = server.connect(ENGINE_URL, html).await;
    tab.reloads().await;
    tab.stays().await;
}

/// What is served in place of a page with an error uses files too, and can itself be another.
#[tokio::test(flavor = "multi_thread")]
async fn a_last_good_page_reloads_once_it_is_another() {
    let server = TestServer::start().await;
    let text = "content/blog/first-post/hero.txt";
    let mut tab = server.open(POST_URL).await;
    std::fs::remove_file(server.file(text)).unwrap();
    tab.shows(&["hero.txt"], 0).await;

    let image = "content/blog/first-post/small.png";
    let mut bytes = std::fs::read(server.file(image)).unwrap();
    bytes.push(0);
    server.write(image, &bytes);
    tab.reloads().await;
    tab.shows(&["hero.txt"], 0).await;
    // Its error was gone for a moment, and is back. The same files are on the page.
    let page = Rendered {
        text: Some(without_version(&tab.html) + "<p>Another version.</p>"),
        ..Rendered::default()
    };
    let path = Path::new("blog/first-post/index.html");
    (server.running.server).remember_page(path, &Arc::new(page));
    server.replace(ENGINE, "There are some.", "There are three.");
    tab.reloads().await;
    assert!(tab.html.contains("Another version."));
    tab.shows(&["hero.txt"], 0).await;
    server.settles().await;
    tab.stays().await;
}

/// The site without the page was complete for a moment.
#[tokio::test(flavor = "multi_thread")]
async fn a_missed_page_goes_once_the_site_is_known_to_do_without_it() {
    let server = TestServer::start().await;
    let mut tab = server.open(ENGINE_URL).await;
    server.write("content/tags.toml", "nonsense");
    tab.shows(&["content/tags.toml"], 0).await;
    std::fs::remove_file(server.file(ENGINE)).unwrap();
    tab.reloads().await;
    assert!(tab.html.contains("There are some."));
    let inside = &server.running.server;
    let mut without = SiteState::clone(&inside.site.engine().get(WholeSite).await.unwrap());
    without.is_complete = true;
    // It also decides which files are served that are missed now, on every page.
    let other = Path::new("index.html");
    let before = inside.shown(other).await.version;
    inside.remember_site(&without).await;
    assert_ne!(inside.shown(other).await.version, before);
    let before = inside.shown(other).await.version;
    inside.remember_site(&without).await;
    assert_eq!(inside.shown(other).await.version, before);
    server.write(POST, server.read(POST) + "\n\nMore.\n");
    while tab.html.contains("There are some.") {
        tab.reloads().await;
    }
    assert_eq!(server.get(ENGINE_URL).await.status(), StatusCode::NOT_FOUND);
}
