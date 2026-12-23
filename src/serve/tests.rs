//! The real server, over a copy of the fixture site on disk.

use std::{
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use futures_util::{SinkExt as _, StreamExt as _};
use reqwest::{StatusCode, header, redirect::Policy};
use tokio::{net::TcpStream, time::timeout};
use tokio_tungstenite::{
    MaybeTlsStream, WebSocketStream,
    tungstenite::{self, client::IntoClientRequest as _},
};

use super::*;
use crate::test_dir::TestDir;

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
        Self::over(directory).await
    }

    /// A server for the site in a directory.
    async fn over(directory: TestDir) -> Self {
        let root = directory.path();
        let io = Arc::new(Disk { root: root.into() });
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

    /// The median time over 50 edits of a file, from closing it until the page at `url` is told
    /// to reload.
    async fn median_latency(&self, path: &str, url: &str) -> Duration {
        let text = self.read(path);
        let mut tab = self.open(url).await;
        let mut times = Vec::new();
        for n in 0..50 {
            tokio::time::sleep(Duration::from_millis(100)).await;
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
        times[times.len() / 2]
    }

    async fn open(&self, path: &str) -> Tab<'_> {
        let html = self.get(path).await.text().await.unwrap();
        self.connect(path, html).await
    }

    /// A tab that has been sent `html`, and only now runs its script.
    async fn connect(&self, path: &str, html: String) -> Tab<'_> {
        let version = html.split("data-version=\"").nth(1);
        let version = version.expect("the page has a version").split('"').next();
        let hello = serde_json::json!({ "path": path, "version": version });
        let url = format!("ws://{}/__live", self.running.address);
        let (mut socket, _) = tokio_tungstenite::connect_async(url).await.unwrap();
        let hello = tungstenite::Message::text(hello.to_string());
        socket.send(hello).await.unwrap();
        let mut tab = Tab {
            server: self,
            path: path.to_string(),
            html,
            socket,
        };
        assert_eq!(tab.news().await.unwrap()["type"], "boot");
        tab
    }
}

/// A page open in a browser.
struct Tab<'a> {
    server: &'a TestServer,
    path: String,
    html: String,
    socket: WebSocketStream<MaybeTlsStream<TcpStream>>,
}

impl Tab<'_> {
    /// What the server says next, or `None` if it hangs up.
    async fn news(&mut self) -> Option<serde_json::Value> {
        match self.socket.next().await?.unwrap() {
            tungstenite::Message::Text(news) => Some(serde_json::from_str(&news).unwrap()),
            _ => None,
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
        assert!(response.headers().contains_key(header::CACHE_CONTROL));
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

    let image = "/blog/first-post/small.png";
    let response = server.get(image).await;
    assert_eq!(response.headers()[header::CACHE_CONTROL], "no-cache");
    let tag = response.headers()[header::ETAG].clone();
    let again = server.request(image).header(header::IF_NONE_MATCH, tag);
    assert_eq!(
        again.send().await.unwrap().status(),
        StatusCode::NOT_MODIFIED
    );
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

#[tokio::test(flavor = "multi_thread")]
async fn a_page_with_errors_reloads_once_they_are_gone() {
    let server = TestServer::start().await;
    let mut tab = server.open(ENGINE_URL).await;
    let text = server.read(ENGINE);
    server.write(ENGINE, "+++\n<nonsense>\n+++\n");
    tab.reloads().await;
    let status = server.get(ENGINE_URL).await.status();
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
    assert!(tab.html.contains("Engine.md") && tab.html.contains("&lt;nonsense>"));
    tab.stays().await;
    server.write(ENGINE, text);
    tab.reloads().await;
    assert!(tab.html.contains("There are some."));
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
        let median = server.median_latency(path, url).await;
        println!("{median:?}: {path}");
    }
}

/// An edit forgets no more than it has to, and finds what is wrong elsewhere.
#[tokio::test(flavor = "multi_thread")]
async fn the_rest_of_the_site_is_checked_after_an_edit() {
    let server = TestServer::start().await;
    let mut tab = server.open(ENGINE_URL).await;
    let errors = || -> Vec<String> {
        let printed = server.running.server.printed.lock();
        let errors = printed.iter().filter(|found| found.is_error());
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
