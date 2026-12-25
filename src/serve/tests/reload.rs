//! Which open pages are reloaded after a change, and when.

use super::*;

#[tokio::test(flavor = "multi_thread")]
async fn vim_style_save() {
    // An attempt only counts if the note was gone for no longer than an editor would take.
    for _ in 0..20 {
        if save_like_vim().await < Duration::from_millis(40) {
            return;
        }
    }
    panic!("this machine is too busy to save a file in 40ms");
}

/// Moves a note away and writes it again. Returns how long it was gone. If that was short enough,
/// checks that its page was served all the while and reloads once.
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

/// The server has to know of a page before it compares versions, or it misses an edit in between.
#[tokio::test(flavor = "multi_thread")]
async fn a_page_is_open_before_it_is_compared() {
    let (server, fetcher) = Fetcher::serve().await;
    let html = server.text(ENGINE_URL).await;
    fetcher.is_reading.store(true, Ordering::Relaxed);
    server.replace(ENGINE, "There are some.", "There are three.");
    tokio::time::sleep(Duration::from_millis(200)).await;
    // The server can't tell yet whether this is the newest version, since it can't read the note.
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

/// Even if it looks the same, since the new server could have been built from other code.
#[tokio::test(flavor = "multi_thread")]
async fn a_page_from_before_a_restart_reloads() {
    let mut server = TestServer::start().await;
    let html = server.text(ENGINE_URL).await;
    let root = server.directory.path();
    let io = Arc::new(Disk { root: root.into() });
    server.running = Running::start(io, OPTIONS).await;
    server.settles().await;
    let now = server.text(ENGINE_URL).await;
    assert_eq!(without_version(&now), without_version(&html));
    let mut tab = server.connect(ENGINE_URL, html).await;
    tab.reloads().await;
    tab.stays().await;
}

/// Editors write a file in place, or move a new one there. The new one can have any name.
#[tokio::test(flavor = "multi_thread")]
async fn a_save_reloads_the_page_once() {
    let server = TestServer::start().await;
    let mut tab = server.open(ENGINE_URL).await;
    let mut other = server.open(POST_URL).await;
    let text = server.read(ENGINE);
    let modified = std::time::SystemTime::now();
    let in_place = |text: &str| {
        // With the size and the time of the last one, as two quick saves can have.
        let mut file = std::fs::File::create(server.file(ENGINE)).unwrap();
        std::io::Write::write_all(&mut file, text.as_bytes()).unwrap();
        file.set_modified(modified).unwrap();
    };
    let by_renaming = |temporary: &str, text: &str| {
        let temporary = format!("content/notes/Projects/{temporary}");
        server.write(&temporary, text);
        std::fs::rename(server.file(&temporary), server.file(ENGINE)).unwrap();
    };
    for (word, save) in [
        ("here", &in_place as &dyn Fn(&str)),
        ("gone", &in_place),
        ("back", &|text| by_renaming("Engine.md.tmp", text)),
        ("done", &|text| by_renaming("sedXyZ1", text)),
    ] {
        save(&text.replace("some", word));
        tab.reloads().await;
        assert!(tab.html.contains(&format!("There are {word}.")), "{word}");
        tab.stays().await;
    }
    other.stays().await;
}

/// The version of a page includes each of these in a way of its own.
#[tokio::test(flavor = "multi_thread")]
async fn a_page_reloads_for_every_kind_of_file_it_loads() {
    let server = TestServer::start().await;
    let image = "content/blog/first-post/small.png";
    let sheet = "assets/styles/page.css";
    let gardens = "assets/source/gardens.toml";
    let mut tab = server.open(POST_URL).await;
    let mut other = server.open(ENGINE_URL).await;
    // Whatever follows the end of a PNG file is not part of the picture.
    let edited_image = [&std::fs::read(server.file(image)).unwrap()[..], b"0"].concat();
    let edited_sheet = server.read(sheet) + "\n.added { color: red; }\n";
    let edited_gardens = server.read(gardens).replace("0.55", "0.45");
    for (path, contents, is_everywhere) in [
        (image, edited_image, false),
        (sheet, edited_sheet.into(), true),
        (
            "assets/scripts/website.js",
            b"window.added = 1;".into(),
            true,
        ),
        (gardens, edited_gardens.into(), true),
    ] {
        server.write(path, contents);
        tab.reloads().await;
        match is_everywhere {
            true => other.reloads().await,
            false => other.stays().await,
        }
    }
}

/// At whatever moment an edit comes, the browser ends up with it.
#[tokio::test(flavor = "multi_thread")]
async fn edit_while_a_page_is_being_served_reloads() {
    let server = TestServer::start().await;
    let text = server.read(ENGINE);
    for n in 0..10 {
        let edited = format!("Edit {n}.");
        let edit = async {
            tokio::time::sleep(Duration::from_micros(300 * n)).await;
            server.write(ENGINE, text.replace("There are some.", &edited));
        };
        let open = async {
            let html = server.text(ENGINE_URL).await;
            server.connect(ENGINE_URL, html).await
        };
        let (mut tab, ()) = tokio::join!(open, edit);
        while !tab.html.contains(&edited) {
            tab.reloads().await;
        }
    }
}
