//! What an open page shows while something is wrong with the site.

use futures_util::future::join_all;

use super::*;

/// The tags of a post that can't be read aren't known. Its page and those that list it stay.
#[tokio::test(flavor = "multi_thread")]
async fn a_broken_post_keeps_its_page_and_its_index() {
    let server = TestServer::start().await;
    let mut tab = server.open(POST_URL).await;
    server.write(POST, "+++\n<nonsense>\n+++\n");
    tab.shows(&[POST], 0).await;
    server.settles().await;
    for url in ["/tags/building/", "/tags/", "/blog/", "/"] {
        assert_eq!(server.get(url).await.status(), StatusCode::OK, "{url}");
    }
    tab.stays().await;
    assert_eq!(tab.reloaded, 0);
}

/// The last good version of whatever is broken is still served, so a reload would show nothing new.
#[tokio::test(flavor = "multi_thread")]
async fn no_page_reloads_for_an_error_or_once_it_is_mended() {
    let server = TestServer::start().await;
    // While the tags can't be read, aliases aren't resolved, which changes the pages that show one.
    server.replace(POST, "\"older-making\", ", "");
    let mut tabs = Vec::new();
    for url in ["/", "/blog/", POST_URL, ENGINE_URL, "/credits/", "/gone/"] {
        tabs.push(server.open(url).await);
    }
    for (path, broken) in [
        ("assets/styles/page.css", ["@media {", "@media }"]),
        ("assets/scripts/website.js", ["let a = ;", "let a = = ;"]),
        ("content/tags.toml", ["nonsense", "more nonsense"]),
        (ENGINE, ["<PrMeta />", "<PrMeta />\n\n<PrMeta />"]),
    ] {
        let text = server.read(path);
        for broken in broken {
            let broken = match path {
                ENGINE => format!("{text}\n\n{broken}\n"),
                _ => broken.to_string(),
            };
            server.write(path, broken);
            let shown =
                tabs.iter_mut()
                    .map(async |tab| match path == ENGINE && tab.path != ENGINE_URL {
                        true => tab.shows(&[], 1).await,
                        false => tab.shows(&[path], 0).await,
                    });
            join_all(shown).await;
            server.settles().await;
        }
        server.write(path, text);
        join_all(tabs.iter_mut().map(|tab| tab.shows(&[], 0))).await;
        server.settles().await;
    }
    for mut tab in tabs {
        tab.stays().await;
        assert_eq!(tab.reloaded, 0, "{}", tab.path);
    }
}

/// Without a reload, on every open page.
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

#[tokio::test(flavor = "multi_thread")]
async fn panicking_page_leaves_others_reloading() {
    let server = TestServer::start().await;
    let mut other = server.open(ENGINE_URL).await;
    let panics = "content/notes/Panics.md";
    *server.running.panics.lock() = format!("RenderedPage(Document({panics:?}))");
    server.write(panics, "Text.\n\n<!-- more -->\n");
    other.shows(&["panicked: this is a test"], 0).await;
    let mut tab = server.open("/notes/panics/").await;
    tab.shows(&["panicked: this is a test"], 0).await;
    assert!(tab.html.contains("this is a test"));
    server.settles().await;
    tab.stays().await;

    server.replace(ENGINE, "There are some.", "There are three.");
    other.reloads().await;
    assert!(other.html.contains("There are three."));
    std::fs::remove_file(server.file(panics)).unwrap();
    other.shows(&[], 0).await;
    tab.shows(&[], 0).await;
}

/// A panic in making the stylesheet is treated like an error in its source. The fonts that the last
/// good one names are still served as well.
#[tokio::test(flavor = "multi_thread")]
async fn panicking_sheet_keeps_the_last_good_one() {
    let server = TestServer::start().await;
    let mut tab = server.open(ENGINE_URL).await;
    let before = server.text("/styles.css").await;
    let sheet = "assets/styles/page.css";
    let css = server.read(sheet) + "\n.newer { color: red; }\n";
    *server.running.panics.lock() = "Stylesheet".to_string();
    server.write(sheet, &css);
    tab.shows(&["panicked: this is a test"], 0).await;
    server.settles().await;
    assert_eq!(server.text("/styles.css").await, before);
    for font in before.split("url(/fonts/").skip(1) {
        let font = font.split(')').next().unwrap();
        let status = server.get(&format!("/fonts/{font}")).await.status();
        assert_eq!(status, StatusCode::OK, "{font}");
    }

    server.running.panics.lock().clear();
    server.write(sheet, css);
    tab.shows(&[], 0).await;
    server.settles().await;
    assert!(server.text("/styles.css").await.contains(".newer"));
}

/// Slow work only starts, and so only fails, once its file is requested.
#[tokio::test(flavor = "multi_thread")]
async fn work_that_fails_is_shown_until_it_is_done() {
    let server = TestServer::start().await;
    let image = "content/blog/first-post/wide.png";
    let url = "/blog/first-post/wide_small.png";
    let good = std::fs::read(server.file(image)).unwrap();
    let mut tab = server.open(POST_URL).await;
    // The size in its header is still there, so the page still wants previews of it.
    server.write(image, &good[..good.len() - 20]);
    tab.reloads().await;
    assert_eq!(
        server.get(url).await.status(),
        StatusCode::INTERNAL_SERVER_ERROR
    );
    tab.shows(&["wide_preview.png", "wide_small.png"], 0).await;
    server.write(image, &good);
    tab.shows(&[], 0).await;
    assert_eq!(server.get(url).await.status(), StatusCode::OK);

    // The failure is also forgotten once nothing needs the file.
    server.write(image, &good[..good.len() - 20]);
    tab.reloads().await;
    assert_eq!(
        server.get(url).await.status(),
        StatusCode::INTERNAL_SERVER_ERROR
    );
    tab.shows(&["wide_preview.png", "wide_small.png"], 0).await;
    std::fs::remove_file(server.file(image)).unwrap();
    tab.shows(&[], 0).await;
}

/// An edit finds the errors that it causes in other documents, and runs few queries again.
#[tokio::test(flavor = "multi_thread")]
async fn the_rest_of_the_site_is_checked_after_an_edit() {
    let server = TestServer::start().await;
    let mut tab = server.open(ENGINE_URL).await;
    let mut post = server.open(POST_URL).await;
    post.shows(&[], 0).await;

    server.replace(ENGINE, "# How it works", "# How it runs");
    tab.reloads().await;
    server.settles().await;
    let link = "../../notes/Projects/Engine.md#how-it-works";
    let error =
        format!("error: {POST}: broken anchor '{link}' → '/notes/projects/engine/#how-it-works'");
    post.shows(&[&error], 0).await;

    let ran = &server.running.ran;
    ran.store(0, Ordering::Relaxed);
    server.replace(ENGINE, "There are some.", "There are three.");
    tab.reloads().await;
    server.settles().await;
    let ran = ran.load(Ordering::Relaxed);
    assert!(ran < 60, "{ran} queries ran");
}

/// Versions that nobody opened count as well.
#[tokio::test(flavor = "multi_thread")]
async fn the_last_good_version_is_the_last_one_there_was() {
    let server = TestServer::start().await;
    let sheet = "assets/styles/page.css";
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

/// To a tab that was open before the error, and to one that is opened during it.
#[tokio::test(flavor = "multi_thread")]
async fn a_broken_page_is_served_as_it_was_until_it_is_mended() {
    let server = TestServer::start().await;
    let mut tab = server.open(ENGINE_URL).await;
    let text = server.read(ENGINE);
    server.write(ENGINE, "+++\n<nonsense>\n+++\n");
    tab.shows(&["<nonsense>"], 0).await;
    let error = &tab.here[0];
    assert!(error.contains(ENGINE), "{error}");
    let status = server.get(ENGINE_URL).await.status();
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
    let mut late = server.open(ENGINE_URL).await;
    assert_eq!(without_version(&late.html), without_version(&tab.html));
    late.shows(&["<nonsense>"], 0).await;

    server.write(ENGINE, text.replace("There are some.", "There are three."));
    for tab in [&mut tab, &mut late] {
        tab.reloads().await;
        assert!(tab.html.contains("There are three."));
        tab.shows(&[], 0).await;
        tab.stays().await;
        assert_eq!(tab.reloaded, 1);
    }
    let status = server.get(ENGINE_URL).await.status();
    assert_eq!(status, StatusCode::OK);
}
