//! Everything that is wrong with the site.

use std::{collections::BTreeSet, path::PathBuf};

use paxsite_engine::{Cx, Level, Query};

use super::{
    catalogue::Catalogue,
    files::FileHash,
    gardens::UnknownGardens,
    inputs::Stamp,
    links::LinkErrors,
    music::Music,
    outputs::{Output, TextOutput},
    published::{Outputs, PartErrors},
};
use crate::diagnostics::{Diagnostic, Severity};

/// Errors first, and each once.
///
/// What is wrong with a file of the output is found by going through all of them, and what is
/// wrong with a part of the site is said by the part. Only what no file shows is asked for by
/// name.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct SiteReport;

impl Query for SiteReport {
    type Output = Vec<Diagnostic>;
    const LEVEL: Level = Level::above(&[
        PartErrors::LEVEL,
        Outputs::LEVEL,
        TextOutput::LEVEL,
        FileHash::LEVEL,
        Catalogue::LEVEL,
        LinkErrors::LEVEL,
        UnknownGardens::LEVEL,
        Music::LEVEL,
    ]);

    async fn run(self, cx: Cx<Self>) -> Self::Output {
        let mut found = BTreeSet::from_iter(cx.get(PartErrors).await.iter().cloned());

        let outputs = cx.get(Outputs).await;
        let (mut texts, mut files) = (Vec::new(), BTreeSet::new());
        for output in outputs.values() {
            match output {
                Output::Text(text) => texts.push(text.clone()),
                // Anything else that is wrong with it shows once it is made.
                Output::Made(artifact) => {
                    files.extend(artifact.sources().into_iter().map(|source| &source.path));
                }
                Output::File(path) => _ = files.insert(path),
            }
        }
        for text in cx.try_all(texts).await {
            match text {
                Ok(text) => found.extend(text.diagnostics.iter().cloned()),
                Err(panicked) => {
                    found.insert(Diagnostic {
                        severity: Severity::Error,
                        source: None,
                        message: panicked.to_string(),
                    });
                }
            }
        }
        let hashes = files.iter().map(|path| FileHash(PathBuf::clone(path)));
        let hashes = cx.all(hashes).await;
        for (path, hash) in files.into_iter().zip(hashes) {
            if hash.is_none() {
                let error = match cx.input(Stamp(path.clone())) {
                    Some(_) => "it can't be read",
                    None => "there is no such file",
                };
                found.insert(Diagnostic::error(path, error));
            }
        }

        let documents = cx.get(Catalogue).await;
        let links = cx.all(documents.all().cloned().map(LinkErrors));
        found.extend(links.await.iter().flat_map(|errors| errors.iter().cloned()));
        found.extend(cx.get(UnknownGardens).await.iter().cloned());
        if let Err(error) = &*cx.get(Music).await {
            found.insert(Diagnostic::error(paxsite_music::LIBRARY_PATH, error));
        }
        found.into_iter().collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::site::{
        outputs::Page,
        static_files,
        testing::{TestSite, document, errors_after, report},
    };

    #[tokio::test(flavor = "multi_thread")]
    async fn a_document_that_cannot_be_read_is_reported() {
        let site = TestSite::fixture();
        let errors = async || {
            let mut found = site.get(SiteReport).await;
            found.retain(Diagnostic::is_error);
            found
        };
        assert_eq!(errors().await, []);
        let path = "content/updates/small-news/index.md";
        site.save(path, "No frontmatter.");
        let error = "invalid markdown file: missing front matter";
        assert_eq!(errors().await, [Diagnostic::error(path, error)]);
    }

    fn remove(site: &TestSite, path: &str) {
        site.io().remove(path);
        site.rescan([path.into()]);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn dates_that_git_cannot_say_are_errors_until_it_can() {
        let site = TestSite::fixture();
        site.io().break_git(true);
        // Nothing asks about an old commit again.
        site.io().commit(5);
        site.rescan_head();
        let note = "content/notes/Projects/Engine.md";
        let error =
            |path: &str| format!("error: {path}: its dates can't be found out: Git is broken");
        let found = report(&site).await;
        let documents = site.get(Catalogue).await.all().count();
        assert_eq!(found.len(), documents, "{found:#?}");
        assert!(found.contains(&error(note)), "{found:#?}");

        // One that was never committed is no error, and one is asked about again once it is saved.
        site.io().break_git(false);
        site.save("content/notes/New.md", "New.\n\n<!-- more -->\n");
        site.save(note, site.io().text(note));
        let found = report(&site).await;
        assert_eq!(found.len(), documents - 1, "{found:#?}");
        assert!(!found.contains(&error(note)), "{found:#?}");
        site.io().commit(6);
        site.rescan_head();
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
        let errors = errors_after(|site| {
            site.io().remove_all("content/updates");
            site.rescan(["content/updates".into()]);
        })
        .await;
        assert!(
            errors.contains(&"error: content/updates: there is no such directory".to_string()),
            "{errors:?}"
        );
        for (directory, _) in static_files::DIRECTORIES {
            let errors = errors_after(|site| {
                site.io().remove_all(directory);
                site.rescan([directory.into()]);
            });
            let error = format!("error: {directory}: there is no such directory");
            assert_eq!(errors.await, [error]);
        }
        let media = "content/notes/Projects/_bluesky/3abcxyz/poster.png";
        let errors = errors_after(|site| remove(site, media)).await;
        assert_eq!(
            errors,
            [format!(
                "error: content/notes/Projects/index.md: the archive of \
                 https://bsky.app/profile/example.test/post/3abcxyz has no {media}"
            )]
        );
        for path in [
            "content/credits.md",
            "assets/source/icon.png",
            "assets/source/fonts/figtree/Figtree[wght].ttf",
        ] {
            let errors = errors_after(|site| remove(site, path)).await;
            assert_eq!(errors, [format!("error: {path}: there is no such file")]);
        }
    }

    /// However many pages list it. They have it by the date of its file meanwhile.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_post_without_a_date_is_reported_once() {
        let site = TestSite::fixture();
        let path = "content/updates/small-news/index.md";
        let text = site.io().text(path);
        let undated: Vec<_> = text
            .lines()
            .filter(|line| !line.starts_with("datetime"))
            .collect();
        site.save(path, undated.join("\n"));
        let error = format!("error: {path}: no datetime in the frontmatter");
        assert_eq!(report(&site).await, [error]);
        for page in [Page::Front, Page::Document(document(path))] {
            let html = site.get(page).await.text.unwrap();
            assert!(html.contains("<time datetime=\"2025-01-01T00:00:00+00:00\">"));
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn documents_that_share_an_output() {
        let errors = errors_after(|site| {
            for name in ["C++", "C", "A/B", "A-B"] {
                site.save(format!("content/notes/{name}.md"), "<!-- more -->");
            }
        })
        .await;
        assert_eq!(
            errors,
            [
                "error: content/notes/A-B.md: /og-images/notes/a-b.png is already used by \
                 content/notes/A/B.md",
                "error: content/notes/C++.md: /notes/c/ is already used by content/notes/C.md",
                "error: content/notes/C++.md: /og-images/notes/c.png is already used by \
                 content/notes/C.md",
            ]
        );
    }

    /// A folder's own page and a note beside the folder have the same address.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_redirect_that_shares_an_address() {
        let errors = errors_after(|site| {
            site.save("content/notes/X/index.md", "<!-- more -->");
            site.save("content/notes/X.md", "#REDIRECT=Projects/Engine.md");
        })
        .await;
        assert_eq!(
            errors,
            ["error: content/notes/X.md: /notes/x/ is already used by \
                 content/notes/X/index.md"]
        );
    }

    /// The page is there without its library, and says nothing of it.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_page_does_without_a_broken_library() {
        let site = TestSite::fixture();
        site.save("assets/baked/music.txt", "{");
        let page = site
            .get(Page::Document(document("content/notes/Media/Music.md")))
            .await;
        assert_eq!(page.diagnostics, []);
        assert!(page.text.is_some());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn files_of_the_whole_site() {
        for (path, contents) in [
            ("assets/baked/music.txt", "{"),
            ("assets/styles/site/site.css", ".x { color: red; } }"),
            ("assets/scripts/website.js", "let a = ;"),
        ] {
            let errors = errors_after(|site| site.save(path, contents)).await;
            assert_eq!(errors.len(), 1, "{path}: {errors:?}");
            assert!(
                errors[0].starts_with(&format!("error: {path}: ")),
                "{errors:?}"
            );
        }
    }
}
