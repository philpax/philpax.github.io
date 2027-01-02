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
    // Other edits don't wait for the fetch.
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
            .file("content/_bluesky/posts/example.test/3new/post.json")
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

    // An edit elsewhere doesn't fetch it again.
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

#[tokio::test(flavor = "multi_thread")]
async fn documents_share_fetches_and_report_failures_separately() {
    let directory = TestServer::directory();
    let embed = format!("\n\n<BlueskyPost post=\"{NEW_POST}\" />\n");
    for document in [ENGINE, POST] {
        let path = directory.path().join(document);
        let text = std::fs::read_to_string(&path).unwrap();
        std::fs::write(path, text + &embed).unwrap();
    }
    let (server, fetcher) = Fetcher::over(directory).await;
    let asked = || fetcher.asked.load(Ordering::Relaxed);
    let mut engine = server.open(ENGINE_URL).await;
    let mut post = server.open(POST_URL).await;
    engine.shows(&["nobody posted that"], 1).await;
    post.shows(&["nobody posted that"], 1).await;
    assert!(engine.here[0].contains(ENGINE));
    assert!(post.here[0].contains(POST));
    assert_eq!(asked(), 1);

    // Editing a document in the same directory does not retry a post it does not embed.
    let mut projects = server.open("/notes/projects/").await;
    let path = "content/notes/Projects/index.md";
    server.write(path, server.read(path) + "\n\nMore projects.\n");
    projects.reloads().await;
    server.settles().await;
    assert_eq!(asked(), 1);

    // Saving a referring document retries the post once and clears both errors on success.
    fetcher.publish(&server);
    server.write(POST, server.read(POST) + "\n\nMore.\n");
    engine.shows(&[], 0).await;
    post.shows(&[], 0).await;
    assert!(engine.html.contains("A new post"));
    assert!(post.html.contains("A new post"));
    assert_eq!(asked(), 2);
}

/// A fetch that panics is an error like any other.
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
