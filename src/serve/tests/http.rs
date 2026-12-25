//! What is answered to a request, and to whom.

use reqwest::header;
use tokio_tungstenite::tungstenite::client::IntoClientRequest as _;

use super::*;
use crate::site::Output;

#[tokio::test(flavor = "multi_thread")]
async fn every_output_is_served() {
    let server = TestServer::start().await;
    let engine = server.running.server.site.engine();
    let outputs = engine.get(crate::site::Outputs).await.unwrap();
    let requests = outputs.keys().map(async |path| {
        let response = server.get(&format!("/{}", path.display())).await;
        assert_eq!(response.status(), StatusCode::OK, "{path:?}");
        // Browsers may keep files, but not what an edit can change.
        let is_file = matches!(outputs[path], Output::File(_) | Output::Made(_));
        let kept = response.headers()[header::CACHE_CONTROL].to_str().unwrap();
        let expected = if is_file { "no-cache" } else { "no-store" };
        assert_eq!(kept, expected, "{path:?}");
        assert!(!response.bytes().await.unwrap().is_empty(), "{path:?}");
    });
    futures_util::future::join_all(requests).await;
}

/// Since the server started, there has been no good one to serve instead.
#[tokio::test(flavor = "multi_thread")]
async fn a_broken_sheet_answers_with_what_is_wrong() {
    let directory = TestServer::directory();
    let sheet = "assets/styles/page.css";
    std::fs::write(directory.path().join(sheet), "@media {").unwrap();
    let server = TestServer::over(directory).await;
    let response = server.get("/styles.css").await;
    assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
    let error = response.text().await.unwrap();
    assert!(error.starts_with(&format!("error: {sheet}: ")), "{error}");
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

    // The second is made, and each request for it changes the time of its file.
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

#[tokio::test(flavor = "multi_thread")]
async fn other_sites_cannot_listen() {
    let server = TestServer::start().await;
    let address = server.running.address;
    let html = server.text("/").await;
    let url = script_data(&html, "socket");
    let connect = async |origin: String| {
        let mut request = format!("ws://{address}{url}")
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

/// The owner of another name can point it at this machine, and could then read the site from the
/// browser of whoever visits.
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
        let running = Running::start(io, options).await;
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
