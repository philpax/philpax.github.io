//! Bluesky posts that are fetched while the site is served.

use super::*;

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
