//! What the server does with fonts.

use super::*;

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

/// The stylesheet does without it, as a browser does with a font that it can't load.
#[tokio::test(flavor = "multi_thread")]
async fn a_font_that_cannot_be_made_is_an_error() {
    let server = TestServer::start().await;
    let font = "assets/source/fonts/figtree/Figtree[wght].ttf";
    let good = std::fs::read(server.file(font)).unwrap();
    let mut tab = server.open(ENGINE_URL).await;
    server.write(font, "not a font");
    tab.reloads().await;
    while !tab.here.iter().any(|error| error.contains("failed to cut")) {
        let news = timeout(Duration::from_secs(20), tab.message()).await;
        news.expect("nothing is said of it").unwrap();
    }
    assert!(!server.text("/styles.css").await.contains("/fonts/figtree"));
    server.write(font, good);
    tab.reloads().await;
    tab.shows(&[], 0).await;
}
