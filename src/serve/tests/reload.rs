//! Which open pages are reloaded after a change, and when.

use reqwest::header;

use super::*;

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
