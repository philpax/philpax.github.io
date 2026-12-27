//! Which files the site has, and what comes before what at one path.

use std::path::Path;

use paxsite_content::SectionId;

use super::*;
use crate::site::{
    Output,
    outputs::{Page, outputs},
};

#[tokio::test(flavor = "multi_thread")]
async fn unparsable_document_stays_in_outputs() {
    let site = TestSite::fixture();
    let before = site.get(outputs()).await;
    site.save("content/blog/second-post/index.md", "+++\nnonsense\n+++\n");
    let after = site.get(outputs()).await;
    // Its title and tags aren't known, so neither is where they led.
    let own = before
        .keys()
        .filter(|path| path.starts_with("blog/second-post"));
    let gone: Vec<_> = own.filter(|path| !after.contains_key(*path)).collect();
    assert!(gone.is_empty(), "{gone:?}");
    assert!(after.contains_key(Path::new("blog/second-post/index.html")));
}

#[tokio::test(flavor = "multi_thread")]
async fn documents_that_share_an_output() {
    let errors = errors_after(|site| {
        for name in ["C++", "C", "A/B", "A-B"] {
            site.save(format!("content/notes/{name}.md"), "<!-- more -->");
        }
    });
    assert_eq!(
        errors.await,
        [
            "error: content/notes/A-B.md: /og-images/notes/a-b.png is already used by \
             content/notes/A/B.md",
            "error: content/notes/C++.md: /notes/c/ is already used by content/notes/C.md",
        ]
    );
}

/// A folder's own page and a note beside the folder have the same address.
#[tokio::test(flavor = "multi_thread")]
async fn a_redirect_that_shares_an_address() {
    let errors = errors_after(|site| {
        site.save("content/notes/X/index.md", "<!-- more -->");
        site.save("content/notes/X.md", "#REDIRECT=Projects/Engine.md");
    });
    assert_eq!(
        errors.await,
        ["error: content/notes/X.md: /notes/x/ is already used by content/notes/X/index.md"]
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_file_in_the_way_of_another_is_an_error() {
    for (path, error) in [
        (
            "content/blog/first-post/wide_preview.png",
            "content/blog/first-post/wide.png: /blog/first-post/wide_preview.png is already used \
             by content/blog/first-post/wide_preview.png",
        ),
        (
            "static/blog/index.html",
            "static/blog/index.html: /blog/ is already used by another part of the site",
        ),
        (
            "static/icon.png",
            "assets/source/icon.png: /icon.png is already used by static/icon.png",
        ),
    ] {
        let errors = errors_after(|site| site.save(path, "by hand")).await;
        assert_eq!(errors, [format!("error: {error}")]);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn static_files_are_where_they_are_in_their_directory() {
    let site = TestSite::fixture();
    site.save("static/other/index.html", "A page of its own.");
    let outputs = site.get(outputs()).await;
    let static_page = Output::File("static/other/index.html".into());
    assert_eq!(outputs[Path::new("other/index.html")], static_page);
    let posts = Output::page(Page::Index(SectionId::named("blog")));
    assert_eq!(outputs[Path::new("blog/index.html")], posts);
}
