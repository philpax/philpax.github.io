//! What an open page shows while something is wrong with the site.

use futures_util::future::join_all;

use super::*;
use crate::site::{Rendered, SiteState, WholeSite};

/// The tags of a post that can't be read aren't known, and one of its tags is on no other document.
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

    // The tag is really gone from the mended post.
    server.write(POST, text.replace("\"solo\"", "\"news\""));
    server.write("content/tags.toml", tags);
    tab.shows(&[], 0).await;
    server.settles().await;
    let status = server.get("/tags/solo/").await.status();
    assert_eq!(status, StatusCode::NOT_FOUND);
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
        ("assets/source/gardens.toml", ["nonsense", "more nonsense"]),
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
    *server.running.panics.lock() = format!("Document({panics:?})");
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
    // One character that no font has been cut for.
    server.replace(POST, "\n+++\n", "\n+++\n\nЖ\n");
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

    let ran = &server.running.server.queries;
    server.replace(ENGINE, "There are some.", "There are three.");
    tab.reloads().await;
    server.settles().await;
    let ran = ran.load(Ordering::Relaxed);
    assert!(ran < 60, "{ran} queries ran");
}

/// The page is only kept because the tags can't be read. Its own note has no error.
#[tokio::test(flavor = "multi_thread")]
async fn a_page_deleted_during_an_error_goes_once_it_is_mended() {
    let server = TestServer::start().await;
    let hammer = "content/notes/Projects/Tools/Hammer.md";
    let mut tab = server.open("/notes/projects/tools/hammer/").await;
    let tags = server.read("content/tags.toml");
    server.write("content/tags.toml", "nonsense");
    tab.shows(&["content/tags.toml"], 0).await;
    server.settles().await;
    std::fs::remove_file(server.file(hammer)).unwrap();
    // With an error in the site, it could be missing by mistake.
    tab.stays().await;
    server.write("content/tags.toml", tags);
    tab.reloads().await;
    assert!(tab.html.contains("404"));
    tab.shows(&[], 0).await;
    // The site has been without errors since, so a new error doesn't bring it back.
    server.settles().await;
    server.write("content/tags.toml", "more nonsense");
    tab.shows(&["content/tags.toml"], 0).await;
    let status = server.get("/notes/projects/tools/hammer/").await.status();
    assert_eq!(status, StatusCode::NOT_FOUND);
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

/// It reloads for a change to an image on it, and for a newer good version.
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
    // As if the error had been gone for a moment, and the page had changed meanwhile.
    let page = Rendered {
        text: Some(without_version(&tab.html) + "<p>Another version.</p>"),
        ..Rendered::default()
    };
    let path = Path::new("blog/first-post/index.html");
    (server.running.server.good).keep(path, &Arc::new(page));
    server.replace(ENGINE, "There are some.", "There are three.");
    tab.reloads().await;
    assert!(tab.html.contains("Another version."));
    tab.shows(&["hero.txt"], 0).await;
    server.settles().await;
    tab.stays().await;
}

impl Running {
    /// As if the site had been without errors for a moment, with the outputs that it has now.
    async fn is_complete_as_it_is(&self) {
        let site = self.server.site.engine().get(WholeSite).await.unwrap();
        let mut site = SiteState::clone(&site);
        site.is_complete = true;
        self.server.remember_site(&site).await;
    }
}

/// The site was without errors for a moment, and the page wasn't in it.
#[tokio::test(flavor = "multi_thread")]
async fn a_missed_page_goes_once_the_site_is_known_to_do_without_it() {
    let server = TestServer::start().await;
    let mut tab = server.open(ENGINE_URL).await;
    server.write("content/tags.toml", "nonsense");
    tab.shows(&["content/tags.toml"], 0).await;
    std::fs::remove_file(server.file(ENGINE)).unwrap();
    tab.stays().await;
    server.settles().await;
    assert_eq!(server.get(ENGINE_URL).await.status(), StatusCode::OK);
    server.running.is_complete_as_it_is().await;
    server.write(POST, server.read(POST) + "\n\nMore.\n");
    tab.reloads().await;
    assert_eq!(server.get(ENGINE_URL).await.status(), StatusCode::NOT_FOUND);
}

/// The same for a file that pages use.
#[tokio::test(flavor = "multi_thread")]
async fn a_missed_file_goes_once_the_site_is_known_to_do_without_it() {
    let server = TestServer::start().await;
    let (table, garden) = ("assets/source/gardens.toml", "/margins/lilas.svg");
    let mut tab = server.open(ENGINE_URL).await;
    let before = server.text(garden).await;
    server.write(table, "nonsense");
    tab.shows(&[table], 0).await;
    server.settles().await;
    tab.stays().await;
    assert_eq!(server.text(garden).await, before);
    server.running.is_complete_as_it_is().await;
    server.write(POST, server.read(POST) + "\n\nMore.\n");
    tab.reloads().await;
    assert_eq!(server.get(garden).await.status(), StatusCode::NOT_FOUND);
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
