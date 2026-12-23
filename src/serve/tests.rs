//! The real server, over a copy of the fixture site on disk.

use std::path::{Path, PathBuf};

use reqwest::{StatusCode, header, redirect::Policy};

use super::*;
use crate::test_dir::TestDir;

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
        let io = Arc::new(Disk { root: root.into() });
        let options = Options {
            port: 0,
            public: false,
            drafts: true,
        };
        let client = reqwest::Client::builder().redirect(Policy::none());
        Self {
            running: start(root, io, options).await.unwrap(),
            client: client.build().unwrap(),
            directory,
        }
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
}

fn copy_fixture(root: &Path) {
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
