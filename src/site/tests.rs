//! How far changes spread. Each test makes one edit to the fixture site, asks for every page,
//! and looks at which were rendered again.

use std::path::Path;

use super::{
    Feed, Io as _, Output, Outputs, Page, Settings, SiteReport,
    checks::LinkErrors,
    documents::{DocumentBody, Raw},
    files::Text,
    links::Highlight,
    testing::{Ran, TestSite, settings},
};

const ENGINE: &str = "content/notes/Projects/Engine.md";
const FIRST_POST: &str = "content/blog/first-post/index.md";

impl TestSite {
    /// Replaces text in a file, which must be there, and tells the site.
    fn replace(&self, path: &str, from: &str, to: &str) {
        let text = self.io().text(path);
        assert!(text.contains(from), "no {from:?} in {path}");
        self.save(path, text.replacen(from, to, 1));
    }

    /// Brings every text of the output up to date, and gives the queries that ran.
    async fn render(&self) -> Ran {
        for output in self.get(Outputs).await.into_values() {
            if let Output::Text(text) = output {
                self.get(text).await;
            }
        }
        self.ran()
    }

    /// Like [`Self::render`], but gives the pages and feeds that were rendered, sorted. Documents
    /// go by their path in `content/`, and tags as `#tag`.
    async fn rendered(&self) -> Vec<String> {
        let ran = self.render().await;
        let pages = ran.of::<Page>().into_iter().map(|page| match page {
            Page::Document(path) => path.strip_prefix("content").unwrap().display().to_string(),
            Page::Tag(tag) => format!("#{tag}"),
            page => format!("{page:?}"),
        });
        let feeds = ran.of::<Feed>().into_iter();
        let mut names: Vec<_> = pages.chain(feeds.map(|feed| format!("{feed:?}"))).collect();
        names.sort();
        names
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
            "#building",
            "Front",
            "notes/Projects/Engine.md",
            "notes/Projects/index.md",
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
            "#building",
            "notes/Projects/Engine.md",
            "notes/Projects/index.md",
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
            "#building",
            "Front",
            "Redirect(\"content/notes/Projects/Motor.md\")",
            "Tags",
            "blog/first-post/index.md",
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
            "#building",
            "#news",
            "Feed(Blog)",
            "Front",
            "Stream(Blog)",
            "blog/first-post/index.md",
        ]
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn date_change_does_not_reparse() {
    let site = TestSite::fixture();
    site.rendered().await;
    site.io().commit(3);
    site.rescan_head();
    let ran = site.render().await;
    assert!(ran.of::<Page>().len() > 10);
    assert!(ran.of::<Text>().is_empty() && ran.of::<Raw>().is_empty());
    assert!(ran.of::<DocumentBody>().is_empty() && ran.of::<Highlight>().is_empty());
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
    let ran = site.ran();
    let checked = ran.of::<LinkErrors>();
    assert_eq!(checked, [&LinkErrors("content/notes/A.md".into())]);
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
