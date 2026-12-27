//! What the server does with fonts, and what the next start knows of files.

use super::*;
use crate::{cache, site::HashIndex};

#[tokio::test(flavor = "multi_thread")]
async fn the_next_start_has_the_hashes() {
    let server = TestServer::start().await;
    let root = server.directory.path();
    let saved = || cache::load::<HashIndex>(root);
    let waiting = Instant::now();
    while saved().is_none() {
        assert!(waiting.elapsed() < Duration::from_secs(20));
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let hashes = saved().unwrap();
    assert!(hashes.len() > 10);

    let io = Arc::new(Disk { root: root.into() });
    let next = Running::start(io, OPTIONS).await;
    // Right after the start, before the site has been checked.
    let engine = next.server.site.engine();
    assert_eq!(engine.input(&HashIndex).as_deref(), Some(&hashes));
}

/// Each font is whole, so no edit to a page changes the stylesheet that others load.
#[tokio::test(flavor = "multi_thread")]
async fn a_new_character_needs_no_new_font() {
    let server = TestServer::start().await;
    let before = server.text("/styles.css").await;
    for font in before.split("url(/fonts/").skip(1) {
        let url = format!("/fonts/{}", font.split(')').next().unwrap());
        assert_eq!(server.get(&url).await.status(), StatusCode::OK);
    }
    let mut other = server.open(POST_URL).await;
    let mut tab = server.open(ENGINE_URL).await;
    server.replace(ENGINE, "There are some.", "There are ẞome.");
    tab.reloads().await;
    server.settles().await;
    other.stays().await;
    assert_eq!(server.text("/styles.css").await, before);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_font_that_cannot_be_made_is_an_error() {
    let server = TestServer::start().await;
    let font = "assets/source/fonts/figtree/Figtree[wght].ttf";
    let mut tab = server.open(ENGINE_URL).await;
    server.write(font, "not a font");
    tab.reloads().await;
    let mut tab = server.open(ENGINE_URL).await;
    let sheet = server.text("/styles.css").await;
    let (_, figtree) = sheet.split_once("url(/fonts/figtree").unwrap();
    let url = format!("/fonts/figtree{}", figtree.split(')').next().unwrap());
    assert_eq!(
        server.get(&url).await.status(),
        StatusCode::INTERNAL_SERVER_ERROR
    );
    while !tab.here.iter().any(|error| error.contains("failed to cut")) {
        let news = timeout(Duration::from_secs(20), tab.message()).await;
        news.expect("nothing is said of it").unwrap();
    }
}
