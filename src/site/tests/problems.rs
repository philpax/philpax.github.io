//! What is wrong with a site, and what isn't.

use paxsite_content::catalogue;

use super::*;
use crate::site::{Page, rendered_page, static_files::DIRECTORIES};

#[tokio::test(flavor = "multi_thread")]
async fn a_document_that_cannot_be_read_says_why() {
    for (contents, error) in [
        (&b"+++\nunknown = 1\n+++\n"[..], "invalid frontmatter: "),
        (&[0xff], "the file is not UTF-8 text"),
    ] {
        let errors = errors_after(|site| site.save("content/notes/A.md", contents)).await;
        assert_eq!(errors.len(), 1, "{errors:?}");
        let error = format!("error: content/notes/A.md: {error}");
        assert!(errors[0].starts_with(&error), "{errors:?}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn dates_that_git_cannot_say_are_errors_until_it_can() {
    let site = TestSite::fixture();
    site.files().repository.set_broken(true);
    // Dates are only asked for again after a new commit.
    site.commit(5);
    let note = "content/notes/Projects/Engine.md";
    let error = |path: &str| format!("error: {path}: its dates can't be found out: Git is broken");
    let before = report(&site).await;
    let posts_and_notes = site.get(catalogue()).await.in_sections;
    for document in posts_and_notes {
        let error = error(&document.path().display().to_string());
        assert!(before.contains(&error), "{before:#?}");
    }

    // A file without commits is no error, and saving a file asks for its dates again.
    site.files().repository.set_broken(false);
    site.save("content/notes/New.md", "New.\n\n<!-- more -->\n");
    site.save(note, site.files().text(note));
    let found = report(&site).await;
    assert_eq!(found.len(), before.len() - 1, "{found:#?}");
    assert!(!found.contains(&error(note)), "{found:#?}");
    site.commit(6);
    assert_eq!(report(&site).await, [""; 0]);
}

#[tokio::test(flavor = "multi_thread")]
async fn posts_and_pages_that_are_not_there() {
    let errors = errors_after(|site| site.save("content/updates/empty/image.png", "")).await;
    assert_eq!(
        errors,
        ["error: content/updates/empty: there is no index.md in it"]
    );
    // Git doesn't keep an empty directory.
    let errors = errors_after(|site| site.remove("content/updates")).await;
    let error = "error: content/updates: there is no such directory";
    assert!(errors.contains(&error.to_string()), "{errors:?}");
    for directory in DIRECTORIES {
        let error = format!("error: {directory}: there is no such directory");
        assert_eq!(errors_after(|site| site.remove(directory)).await, [error]);
    }
    let media = "content/_bluesky/posts/example.test/3abcxyz/poster.png";
    assert_eq!(
        errors_after(|site| site.remove(media)).await,
        [format!(
            "error: content/notes/Projects/index.md: the archive of \
             https://bsky.app/profile/example.test/post/3abcxyz has no {media}"
        )]
    );
    let credits = "content/credits.md";
    let error = format!("error: {credits}: there is no such file");
    assert_eq!(errors_after(|site| site.remove(credits)).await, [error]);
}

/// Otherwise the files in it would count as deleted, and go from the site.
#[tokio::test(flavor = "multi_thread")]
async fn a_directory_that_cannot_be_read_is_an_error_until_it_can() {
    let site = TestSite::fixture();
    let directory = "content/notes/Projects";
    site.files().disk.lock(directory, true);
    site.changed(directory);
    let errors = report(&site).await;
    let error = format!("error: {directory}: it can't be read: permission denied");
    assert!(errors.contains(&error), "{errors:?}");
    site.files().disk.lock(directory, false);
    site.changed(directory);
    assert_eq!(report(&site).await, [""; 0]);
}

/// Meanwhile every page shows it with the date of its file.
#[tokio::test(flavor = "multi_thread")]
async fn a_post_without_a_date_is_reported_once() {
    let site = TestSite::fixture();
    let path = "content/updates/small-news/index.md";
    let text = site.files().text(path);
    let lines = text.lines().filter(|line| !line.starts_with("datetime"));
    site.save(path, lines.collect::<Vec<_>>().join("\n"));
    let error = format!("error: {path}: no datetime in the frontmatter");
    assert_eq!(report(&site).await, [error]);
    for page in [Page::Front, Page::Document(document(path))] {
        let html = site.get(rendered_page(page)).await.text.unwrap();
        assert!(html.contains("<time datetime=\"2025-01-01T00:00:00+00:00\">"));
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn files_of_the_whole_site() {
    for (path, contents) in [
        // The page of the library does without it, and doesn't report it again.
        ("assets/baked/music.txt", "{"),
        ("assets/styles/site.css", ".x { color: red; } }"),
        ("assets/scripts/website.js", "let a = ;"),
    ] {
        let errors = errors_after(|site| site.save(path, contents)).await;
        assert_eq!(errors.len(), 1, "{path}: {errors:?}");
        assert!(
            errors[0].starts_with(&format!("error: {path}: ")),
            "{errors:?}"
        );
    }
    let icon = "assets/source/icon.png";
    let error = format!("error: {icon}: there is no such file");
    assert_eq!(errors_after(|site| site.remove(icon)).await, [error]);
}

/// The stylesheet does without it. The images that are drawn with it are not.
#[tokio::test(flavor = "multi_thread")]
async fn a_font_that_is_not_there() {
    let font = "assets/source/fonts/figtree/Figtree[wght].ttf";
    let errors = errors_after(|site| site.remove(font)).await;
    let expected = |error: &str| format!("error: {font}: {error}");
    assert!(
        errors.contains(&expected("there is no such file")),
        "{errors:?}"
    );
    assert!(
        errors.iter().all(|error| error.starts_with(&expected(""))),
        "{errors:?}"
    );
}
