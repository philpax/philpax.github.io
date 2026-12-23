//! How far changes spread. Each test makes one edit to the fixture site, asks for every page,
//! and looks at which were rendered again.

use super::{Page, testing::TestSite};

const ENGINE: &str = "content/notes/Projects/Engine.md";
const HAMMER: &str = "content/notes/Projects/Tools/Hammer.md";
const FIRST_POST: &str = "content/blog/first-post/index.md";

impl TestSite {
    /// Replaces text in a file, which must be there, and tells the site.
    fn replace(&self, path: &str, from: &str, to: &str) {
        let text = self.io().text(path);
        assert!(text.contains(from), "no {from:?} in {path}");
        self.save(path, text.replacen(from, to, 1));
    }

    /// Brings every page up to date, and gives those that were rendered, sorted.
    async fn rendered(&self) -> Vec<String> {
        for page in self.pages().await {
            self.get(page).await;
        }
        let ran = self.ran().into_iter();
        ran.filter_map(|query| {
            let page = query.strip_prefix("Document(\"content/")?;
            Some(page.strip_suffix("\")")?.to_string())
        })
        .collect()
    }

    async fn pages(&self) -> Vec<Page> {
        let documents = self.get(super::listings::DocumentPaths).await;
        documents.into_iter().map(Page::Document).collect()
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

/// Its rail has titles and dates, but no excerpts.
#[tokio::test(flavor = "multi_thread")]
async fn excerpt_edit_skips_other_notes() {
    let site = TestSite::fixture();
    site.rendered().await;
    site.replace(ENGINE, "runs **queries**", "answers questions");
    // The folder it is in lists it.
    assert_eq!(
        site.rendered().await,
        ["notes/Projects/Engine.md", "notes/Projects/index.md"]
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn note_rename_reaches_the_rail() {
    let site = TestSite::fixture();
    let all = site.rendered().await;
    let notes = all.iter().filter(|page| page.starts_with("notes/")).count();

    let text = site.io().text(HAMMER);
    let renamed = "content/notes/Projects/Tools/Mallet.md";
    site.io().remove(HAMMER);
    site.io().write(renamed, text);
    site.rescan([HAMMER.into(), renamed.into()]);
    let rendered = site.rendered().await;
    assert_eq!(rendered.len(), notes, "{rendered:?}");
    assert!(rendered.iter().all(|page| page.starts_with("notes/")));
}

#[tokio::test(flavor = "multi_thread")]
async fn date_change_does_not_reparse() {
    let site = TestSite::fixture();
    site.rendered().await;
    site.io().commit(3);
    site.rescan_head();
    for page in site.pages().await {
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
