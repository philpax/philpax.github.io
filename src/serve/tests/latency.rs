//! How soon a browser hears of an edit. Only measured when asked to.

use paxsite_testing::copy;

use super::*;

impl TestServer {
    /// The fastest and the median time of 50 edits of a file, from closing it until the page at
    /// `url` is told to reload. On a busy machine, the fastest says more of the server. Each edit
    /// comes once there is nothing left to do for the last one, or as soon as the page is open
    /// again.
    async fn latency(&self, path: &str, url: &str, is_idle: bool) -> [Duration; 2] {
        let text = self.read(path);
        // Without its files, which take longer than the edit.
        let open = async || self.connect(url, self.text(url).await).await;
        let mut tab = open().await;
        let mut times = Vec::new();
        for n in 0..50 {
            if is_idle {
                self.settles().await;
            }
            let mut file = std::fs::File::create(self.file(path)).unwrap();
            let edited = format!("{text}\n\nEdit {n}.\n");
            std::io::Write::write_all(&mut file, edited.as_bytes()).unwrap();
            let start = Instant::now();
            drop(file);
            let news = tab.news().await.unwrap();
            times.push(start.elapsed());
            assert_eq!(news["type"], "reload");
            tab = open().await;
            assert!(tab.html.contains(&format!("Edit {n}.")));
        }
        self.write(path, text);
        times.sort();
        [times[0], times[times.len() / 2]]
    }
}

/// How long it takes from closing a saved file until a browser hears of it, with the site's own
/// content. Run it alone:
///
/// ```sh
/// cargo test --profile serve -- --ignored --nocapture reload_latency_on_real_content
/// ```
#[tokio::test(flavor = "multi_thread")]
#[ignore = "a measurement, on the site's own content"]
async fn reload_latency_on_real_content() {
    let repository = Path::new(env!("CARGO_MANIFEST_DIR"));
    let directory = TestDir::new("latency");
    let root = directory.path();
    // A clone, so that dates come from Git, with what may not be committed yet.
    let clone = ["clone", "-q", repository.to_str().unwrap(), "."];
    git(root, &clone);
    std::fs::remove_dir_all(root.join("assets")).unwrap();
    copy(&repository.join("assets"), &root.join("assets"));
    let cache = repository.join(crate::layout::CACHE);
    for kept in ["artifacts", "hashes.json", "fonts.json"] {
        if cache.join(kept).exists() {
            copy(
                &cache.join(kept),
                &root.join(crate::layout::CACHE).join(kept),
            );
        }
    }
    let server = TestServer::over(directory).await;

    for (path, url) in [
        (
            "content/updates/the-big-claude-down/index.md",
            "/updates/the-big-claude-down/",
        ),
        ("content/notes/Media/Music.md", "/notes/media/music/"),
    ] {
        for (is_idle, when) in [(true, "idle"), (false, "still checking the site")] {
            server.settles().await;
            let [fastest, median] = server.latency(path, url, is_idle).await;
            println!("median {median:?}, fastest {fastest:?} while {when}: {path}");
        }
    }
}
