//! How far changes spread. Each test makes one edit to the fixture site, asks for every page,
//! and looks at which were rendered again.
#![allow(clippy::disallowed_methods, clippy::disallowed_types)]

use std::{
    collections::HashMap,
    io::{Cursor, Result},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::Instant,
};

use paxsite_content::{DocumentType, FileDates, about_path, credits_path};
use paxsite_engine::Limits;

use super::{
    Disk, Feed, FileState, HeadCommit, Io, Page, Pages, Settings, Site, SiteReport,
    io::Readable,
    listings::DocumentPaths,
    testing::{Memory, TestSite, settings},
};
use crate::resolved::Reference;

const ENGINE: &str = "content/notes/Projects/Engine.md";
const FIRST_POST: &str = "content/blog/first-post/index.md";

impl TestSite {
    /// Replaces text in a file, which must be there, and tells the site.
    fn replace(&self, path: &str, from: &str, to: &str) {
        let text = self.io().text(path);
        assert!(text.contains(from), "no {from:?} in {path}");
        self.save(path, text.replacen(from, to, 1));
    }

    /// Brings every page and feed up to date, and gives those that were rendered, sorted.
    /// Documents go by their path in `content/`, and tags as `#tag`.
    async fn rendered(&self) -> Vec<String> {
        let mut names = HashMap::new();
        for page in self.get(Pages).await.into_values() {
            let name = match &page {
                Page::Document(path) => path.strip_prefix("content").unwrap().display().to_string(),
                Page::Tag(tag) => format!("#{tag}"),
                page => format!("{page:?}"),
            };
            names.insert(format!("{page:?}"), name);
            self.get(page).await;
        }
        for feed in [DocumentType::Blog, DocumentType::Update].map(Feed) {
            names.insert(format!("{feed:?}"), format!("{feed:?}"));
            self.get(feed).await;
        }
        let ran = self.ran().into_iter();
        ran.filter_map(|query| names.get(&query).cloned()).collect()
    }

    async fn errors(&self) -> Vec<String> {
        let found = self.get(SiteReport).await;
        let errors = found.iter().filter(|found| found.is_error());
        errors.map(ToString::to_string).collect()
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn body_edit_renders_only_that_page() {
    let site = TestSite::fixture();
    assert!(site.rendered().await.len() > 10);
    assert_eq!(site.rendered().await, [""; 0]);

    site.replace(ENGINE, "There are some.", "There are three.");
    assert_eq!(site.rendered().await, ["notes/Projects/Engine.md"]);
    site.replace(FIRST_POST, "Third, loose", "Third, looser");
    assert_eq!(site.rendered().await, ["blog/first-post/index.md"]);
}

/// Each edit gives it a new date, which nothing but its own preview image shows.
#[tokio::test(flavor = "multi_thread")]
async fn edit_of_an_uncommitted_post_renders_only_that_page() {
    let site = TestSite::fixture();
    let post = "content/blog/new/index.md";
    let text = site.io().text(FIRST_POST);
    site.save(post, text.replace("The first post", "Another post"));
    assert!(site.rendered().await.contains(&"Feed(Blog)".to_string()));
    site.replace(post, "Third, loose", "Third, looser");
    assert_eq!(site.rendered().await, ["blog/new/index.md"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn tag_description_edit_renders_only_that_tag() {
    let site = TestSite::fixture();
    site.rendered().await;
    site.replace("content/tags.toml", "Short reports", "Brief reports");
    assert_eq!(site.rendered().await, ["#news"]);
}

/// Its rail has titles and dates, but no excerpts.
#[tokio::test(flavor = "multi_thread")]
async fn excerpt_edit_skips_other_notes_and_front_page() {
    let site = TestSite::fixture();
    site.rendered().await;
    site.replace(ENGINE, "runs **queries**", "answers questions");
    // The folder it is in lists it, and so do the tag it has and the front page.
    assert_eq!(
        site.rendered().await,
        [
            "notes/Projects/Engine.md",
            "notes/Projects/index.md",
            "Front",
            "#building"
        ]
    );

    // Newer notes take its place on the front page.
    for n in 0..6 {
        let path = format!("content/notes/New/{n}.md");
        site.save(&path, "New.\n\n<!-- more -->\n");
    }
    site.rendered().await;
    site.replace(ENGINE, "answers questions", "asks them");
    assert_eq!(
        site.rendered().await,
        [
            "notes/Projects/Engine.md",
            "notes/Projects/index.md",
            "#building"
        ]
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn note_rename_reaches_rail_tags_and_parent() {
    let site = TestSite::fixture();
    let all = site.rendered().await;
    let notes = all.iter().filter(|page| page.starts_with("notes/")).count();

    let text = site.io().text(ENGINE);
    let renamed = "content/notes/Projects/Machine.md";
    site.io().remove(ENGINE);
    site.io().write(renamed, text);
    site.rescan([ENGINE.into(), renamed.into()]);
    let rendered = site.rendered().await;
    // The parent is one of them. A post links to the old name, and a note redirects to it.
    let (notes_rendered, others): (Vec<_>, Vec<_>) = rendered
        .into_iter()
        .partition(|page| page.starts_with("notes/"));
    assert_eq!(notes_rendered.len(), notes);
    assert_eq!(
        others,
        [
            "blog/first-post/index.md",
            "Front",
            "Redirect(\"content/notes/Projects/Motor.md\")",
            "#building",
            "Tags"
        ]
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn post_title_edit_skips_notes() {
    let site = TestSite::fixture();
    site.rendered().await;
    site.replace(FIRST_POST, "The first post", "The very first post");
    assert_eq!(
        site.rendered().await,
        [
            "Blog",
            "blog/first-post/index.md",
            "Feed(Blog)",
            "Front",
            "#building",
            "#news"
        ]
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn date_change_does_not_reparse() {
    let site = TestSite::fixture();
    site.rendered().await;
    site.io().commit(3);
    site.rescan_head();
    for page in site.get(Pages).await.into_values() {
        site.get(page).await;
    }
    let ran = site.ran();
    assert!(ran.iter().any(|query| query.starts_with("Document(")));
    for parsing in ["Text(", "Raw(", "DocumentBody(", "Highlight("] {
        assert!(
            !ran.iter().any(|query| query.starts_with(parsing)),
            "{parsing}"
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn heading_rename_rechecks_inbound_links() {
    let site = TestSite::fixture();
    site.save(
        "content/notes/A.md",
        "[to its heading](B.md#one)\n\n<!-- more -->",
    );
    site.save("content/notes/B.md", "# One\n\n<!-- more -->");
    site.save("content/notes/C.md", "[to the page](B.md)\n\n<!-- more -->");
    assert_eq!(site.errors().await, [""; 0]);
    site.ran();

    site.save("content/notes/B.md", "# Two\n\n<!-- more -->");
    assert_eq!(
        site.errors().await,
        ["error: content/notes/A.md: broken anchor 'B.md#one' → '/notes/b/#one'"]
    );
    let mut checked = site.ran();
    checked.retain(|query| query.starts_with("LinkErrors("));
    assert_eq!(checked, ["LinkErrors(\"content/notes/A.md\")"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn link_to_draft_follows_drafts_setting() {
    let site = TestSite::fixture();
    let link = "[soon](../blog/unfinished/index.md)\n\n<!-- more -->";
    site.save("content/notes/A.md", link);
    assert_eq!(site.errors().await, [""; 0]);
    site.engine()
        .edit(|edit| edit.set(Settings, settings(false)));
    assert_eq!(
        site.errors().await,
        ["error: content/notes/A.md: broken .md link '../blog/unfinished/index.md'"]
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn link_to_new_redirect_is_an_error() {
    let site = TestSite::fixture();
    site.save("content/notes/A.md", "[old](B.md)\n\n<!-- more -->");
    site.save("content/notes/B.md", "Text.\n\n<!-- more -->");
    assert_eq!(site.errors().await, [""; 0]);
    site.save("content/notes/B.md", "#REDIRECT=Projects/Engine.md");
    for drafts in [true, false] {
        site.engine()
            .edit(|edit| edit.set(Settings, settings(drafts)));
        assert_eq!(
            site.errors().await,
            ["error: content/notes/A.md: broken .md link 'B.md'"]
        );
    }
}

const POST: &str = "https://bsky.app/profile/example.test/post/3new";

/// The fixture's archived post under another name, and a note that embeds it.
fn new_embed(site: &TestSite) -> (String, Page) {
    let archive = "content/notes/Projects/_bluesky/3abcxyz/post.json";
    let post = site.io().text(archive);
    let post = post
        .replace("An archived post", "A new post")
        .replace("3abcxyz", "3new");
    let note = "content/notes/Projects/New.md";
    let embed = format!("Text.\n\n<!-- more -->\n\n<BlueskyPost post=\"{POST}\" />");
    site.save(note, embed);
    (post, Page::Document(note.into()))
}

#[tokio::test(flavor = "multi_thread")]
async fn missing_embed_is_a_placeholder() {
    let site = TestSite::fixture();
    let (_, page) = new_embed(&site);
    let rendered = site.get(page).await;
    assert!(rendered.text.unwrap().contains("has not been fetched yet"));
    let found: Vec<_> = rendered
        .diagnostics
        .iter()
        .map(ToString::to_string)
        .collect();
    assert_eq!(
        found,
        [format!(
            "warning: content/notes/Projects/New.md: the Bluesky post {POST} \
             has not been fetched yet"
        )]
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn build_fetches_missing_embeds() {
    let mut site = TestSite::fixture();
    let (post, page) = new_embed(&site);
    let errors = site.fetch_posts().await;
    let errors: Vec<_> = errors.iter().map(ToString::to_string).collect();
    assert_eq!(
        errors,
        ["error: content/notes/Projects/New.md: nobody posted that"]
    );

    site.io().publish_post(POST, &post);
    assert_eq!(site.fetch_posts().await, []);
    let rendered = site.get(page).await;
    assert!(rendered.text.unwrap().contains("A new post"));
    assert_eq!(rendered.diagnostics, []);

    // With nothing to fetch, nothing counts as changed.
    let revision = site.engine().revision();
    assert_eq!(site.fetch_posts().await, []);
    assert_eq!(site.engine().revision(), revision);

    // One that is broken or has lost some of its media is an error of the site, and not one of
    // fetching too.
    let archive = Path::new("content/notes/Projects/_bluesky/3abcxyz");
    let poster = archive.join("poster.png");
    let picture = site.io().read(&poster).unwrap();
    site.io().remove(&poster);
    site.rescan([poster.clone()]);
    assert_eq!(site.fetch_posts().await, []);
    let errors = site.errors().await;
    assert_eq!(errors.len(), 1, "{errors:#?}");
    site.save(poster, picture);
    site.save(archive.join("post.json"), "{");
    assert_eq!(site.fetch_posts().await, []);
    let errors = site.errors().await;
    assert_eq!(errors.len(), 1, "{errors:#?}");
}

/// The site's own files, some of them edited, without writing to any.
struct Edited {
    disk: Disk,
    edits: Mutex<HashMap<PathBuf, (Vec<u8>, FileState)>>,
}

impl Io for Edited {
    fn list(&self, directory: &Path) -> Result<Vec<String>> {
        self.disk.list(directory)
    }

    fn stamp(&self, file: &Path) -> Result<FileState> {
        match self.edits.lock().unwrap().get(file) {
            Some((_, state)) => Ok(*state),
            None => self.disk.stamp(file),
        }
    }

    fn open(&self, file: &Path) -> Result<Box<dyn Readable>> {
        match self.edits.lock().unwrap().get(file) {
            Some((contents, _)) => Ok(Box::new(Cursor::new(contents.clone()))),
            None => self.disk.open(file),
        }
    }

    fn head(&self) -> Option<HeadCommit> {
        self.disk.head()
    }

    fn commit_dates(&self, file: &Path, commit: &str) -> Option<FileDates> {
        self.disk.commit_dates(file, commit)
    }

    fn archive_post(&self, post: &Reference) -> anyhow::Result<()> {
        self.disk.archive_post(post)
    }
}

/// How long an edit takes to reach the HTML of its page, for the pages that take longest.
/// Run it alone and optimised:
///
/// ```sh
/// cargo test --release -- --ignored --nocapture time_edits_on_real_content
/// ```
#[tokio::test(flavor = "multi_thread")]
#[ignore = "a measurement, on the site's own content"]
async fn time_edits_on_real_content() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let io = Arc::new(Edited {
        disk: Disk { root: root.into() },
        edits: Mutex::default(),
    });
    let shared = Arc::clone(&io) as Arc<dyn Io>;
    let limits = Limits::all_cores();
    let (site, scanner) = Site::scan(shared, root, settings(true), limits, |_| {});
    let scanner = Mutex::new(scanner);
    let engine = site.engine();

    let cold = Instant::now();
    let paths = engine.get(DocumentPaths).await.unwrap();
    engine.get(SiteReport).await.unwrap();
    let mut documents: Vec<PathBuf> = paths
        .iter()
        .filter(|path| **path != about_path() && **path != credits_path())
        .cloned()
        .collect();
    for path in &documents {
        engine.get(Page::Document(path.clone())).await.unwrap();
    }
    println!("every page, from nothing: {:?}", cold.elapsed());

    let median_of = async |path: &Path, edits: usize| {
        let text = io.disk.read(path).unwrap();
        let mut times = Vec::new();
        for n in 0..edits {
            let edited = [&text, format!("\n\nEdit {n}.\n").as_bytes()].concat();
            let state = FileState {
                size: edited.len() as u64,
                modified: chrono::Utc::now(),
                changed: (0, 0),
                number: 0,
            };
            io.edits
                .lock()
                .unwrap()
                .insert(path.into(), (edited, state));
            let start = Instant::now();
            scanner.lock().unwrap().rescan([path.into()]);
            let page = engine.get(Page::Document(path.into())).await.unwrap();
            times.push(start.elapsed());
            assert!(page.text.as_ref().unwrap().contains(&format!("Edit {n}.")));
        }
        times.sort();
        times[times.len() / 2]
    };
    let mut medians = HashMap::new();
    for path in &documents {
        medians.insert(path.clone(), median_of(path, 5).await);
    }
    documents.sort_by_key(|path| std::cmp::Reverse(medians[path]));
    for path in documents.iter().take(5) {
        println!("{:?}: {}", median_of(path, 50).await, path.display());
    }
}

/// How much sooner every page is there with all cores than with one. Each is parsed and rendered
/// from files that are in memory. Run it alone and optimised:
///
/// ```sh
/// cargo test --release -- --ignored --nocapture render_scales_with_cores
/// ```
#[test]
#[ignore = "a measurement, on the site's own content"]
fn render_scales_with_cores() {
    let io = Arc::new(Memory::real());
    let time = |workers: usize| {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(workers)
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async {
            let site = TestSite::with(Arc::clone(&io), settings(true));
            let pages = site.get(Pages).await;
            // It takes as long as many others together, and no other page can help it.
            let music = Page::Document("content/notes/Media/Music.md".into());
            let pages = pages.values().filter(|page| **page != music);

            // One that has seen nothing yet.
            let site = TestSite::with(Arc::clone(&io), settings(true));
            let start = Instant::now();
            let rendered = pages.map(|page| site.engine().get(page.clone()));
            let rendered = futures_util::future::try_join_all(rendered).await.unwrap();
            assert!(rendered.len() > 100);
            start.elapsed()
        })
    };
    let median = |workers: usize| {
        let mut times: Vec<_> = (0..15).map(|_| time(workers)).collect();
        times.sort();
        times[times.len() / 2]
    };
    let cores = std::thread::available_parallelism().unwrap().get();
    // The first run also builds the highlighter's tables.
    time(cores);
    let mut workers = 1;
    let one = median(1);
    println!("1 worker: {one:?}");
    while workers < cores {
        workers = (workers * 2).min(cores);
        let time = median(workers);
        let ratio = one.as_secs_f64() / time.as_secs_f64();
        println!("{workers} workers: {time:?}, {ratio:.1} times faster");
        if workers == cores && cores >= 16 {
            assert!(ratio >= 8.0);
        }
    }
}
