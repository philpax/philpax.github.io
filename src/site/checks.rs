//! What is wrong with the site, apart from the errors met in rendering a page.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    path::PathBuf,
};

use paxsite_content::{INDEX_FILENAME, SitePage, Stream, notes_dir, tags_path};
use paxsite_engine::{Cx, Level, Query};

use super::{
    Dir, Gardens, OgImages, Output, Outputs, Settings, Sheet, Stamp, TextOutput, Unreadable,
    catalogue::{Catalogue, Documents},
    documents::{Declared, metadata},
    embeds::{AllEmbeds, MissingMedia},
    files::{FileHash, GitDates},
    links::{LinkErrors, RedirectTarget},
    music::Music,
    outputs::STATIC,
    posts::post_folders,
    tags::{TagIndex, TagsFile},
};
use crate::{
    diagnostics::{Diagnostic, Severity},
    fonts, gardens,
};

/// Everything wrong with the site, errors first, and each once.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct SiteReport;

impl Query for SiteReport {
    type Output = Vec<Diagnostic>;
    const LEVEL: Level = Level::above(&[
        SiteDiagnostics::LEVEL,
        Catalogue::LEVEL,
        LinkErrors::LEVEL,
        Outputs::LEVEL,
        TextOutput::LEVEL,
        FileHash::LEVEL,
    ]);

    async fn run(self, cx: Cx<Self>) -> Self::Output {
        let mut found = BTreeSet::from_iter(cx.get(SiteDiagnostics).await.iter().cloned());
        let documents = cx.get(Catalogue).await;
        let links = cx.all(documents.all().cloned().map(LinkErrors));
        found.extend(links.await.iter().flat_map(|errors| errors.iter().cloned()));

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
        found.into_iter().collect()
    }
}

/// The errors that belong to the site rather than to one page. Each leaves the rest of the
/// site as good as it was, so that it can still be looked at.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct SiteDiagnostics;

impl Query for SiteDiagnostics {
    type Output = Vec<Diagnostic>;
    const LEVEL: Level = Level::above(&[
        Catalogue::LEVEL,
        Declared::LEVEL,
        GitDates::LEVEL,
        RedirectTarget::LEVEL,
        TagsFile::LEVEL,
        TagIndex::LEVEL,
        AllEmbeds::LEVEL,
        MissingMedia::LEVEL,
        Music::LEVEL,
        OgImages::LEVEL,
        Sheet::LEVEL,
        Gardens::LEVEL,
    ]);

    async fn run(self, cx: Cx<Self>) -> Self::Output {
        let mut found = Vec::new();
        for (path, error) in cx.input(Unreadable).unwrap_or_default().iter() {
            let error = format!("it can't be read: {error}");
            found.push(Diagnostic::error(path, error));
        }
        // An empty part of the site is not an error, but losing one by accident is: the next
        // build would delete all of its pages.
        let content = Stream::ALL.map(Stream::content_dir).into_iter();
        let content = content.chain([notes_dir()]);
        for directory in content.chain(STATIC.map(PathBuf::from)) {
            if cx.input(Dir(directory.clone())).is_none() {
                found.push(Diagnostic::error(directory, "there is no such directory"));
            }
        }
        for folder in Stream::ALL
            .into_iter()
            .flat_map(|stream| post_folders(&cx, stream))
        {
            if cx.input(Stamp(folder.join(INDEX_FILENAME))).is_none() {
                let error = format!("there is no {INDEX_FILENAME} in it");
                found.push(Diagnostic::error(folder, error));
            }
        }
        // Only once the fonts have been cut are they among the outputs.
        let sources = fonts::source_paths();
        for page in SitePage::ALL.map(SitePage::path).into_iter().chain(sources) {
            if cx.input(Stamp(page.clone())).is_none() {
                found.push(Diagnostic::error(page, "there is no such file"));
            }
        }

        let documents = cx.get(Catalogue).await;
        let paths = documents.all().map(|file| file.path().to_path_buf());
        for (file, dates) in documents.all().zip(cx.all(paths.map(GitDates)).await) {
            if let Err(error) = &*dates {
                // Its page and its preview have the time of the file instead, which after a fresh
                // checkout is the time of that.
                let error = format!("its dates can't be found out: {error}");
                found.push(Diagnostic::error(file.path(), error));
            }
        }
        let posts = documents.in_sections.iter().filter(|file| !file.is_note());
        for (post, declared) in posts
            .clone()
            .zip(cx.all(posts.cloned().map(Declared)).await)
        {
            if metadata(&declared).is_some_and(|metadata| metadata.datetime.is_none()) {
                // Until it says, it is listed by when its file was committed.
                let error = "no datetime in the frontmatter";
                found.push(Diagnostic::error(post.path(), error));
            }
        }
        for redirect in &documents.redirects {
            if let Err(error) = &*cx.get(RedirectTarget(redirect.clone())).await {
                found.push(Diagnostic::error(redirect.path(), error));
            }
        }
        found.extend(shared_outputs(&documents));
        found.extend(tag_problems(&cx).await);

        let embeds = cx.get(AllEmbeds).await;
        let media = cx.all(embeds.keys().cloned().map(MissingMedia));
        for ((post, document), missing) in embeds.iter().zip(media.await) {
            for file in missing.iter() {
                let (url, file) = (&post.url, file.display());
                let error = format!("the archive of {url} has no {file}");
                found.push(Diagnostic::error(document, error));
            }
        }

        if let Err(error) = &*cx.get(Music).await {
            found.push(Diagnostic::error(paxsite_music::LIBRARY_PATH, error));
        }
        found.extend(cx.get(OgImages).await.as_ref().as_ref().err().cloned());

        let plot = cx.get(Gardens).await;
        found.extend(plot.errors.iter().cloned());
        if let (Ok(sheet), Some(names)) = (&*cx.get(Sheet).await, &plot.names) {
            let missing = gardens::named_in(sheet).into_iter();
            found.extend(missing.filter(|name| !names.contains(*name)).map(|name| {
                let error = format!("the stylesheet names the garden {name:?}, which isn't here");
                Diagnostic::error(gardens::TABLE, error)
            }));
        }
        found
    }
}

// --- Private implementation details ---

/// Documents and redirects whose page or preview would take the place of an earlier one's.
/// Their names differ, but not once they are made into URLs.
fn shared_outputs(documents: &Documents) -> Vec<Diagnostic> {
    let mut owners: HashMap<String, _> = HashMap::new();
    let mut errors = Vec::new();
    let redirects = documents.redirects.iter().map(|file| (file, false));
    for (file, has_preview) in documents.all().map(|file| (file, true)).chain(redirects) {
        let route = file.route();
        let preview = has_preview.then(|| route.preview_url());
        for output in std::iter::once(route.url()).chain(preview) {
            if let Some(owner) = owners.get(&output) {
                let owner: &PathBuf = owner;
                let error = format!("{output} is already used by {}", owner.display());
                errors.push(Diagnostic::error(file.path(), error));
            } else {
                owners.insert(output, file.path().to_path_buf());
            }
        }
    }
    errors
}

/// Tags that are used without being described, and the reverse.
async fn tag_problems<Q: Query>(cx: &Cx<Q>) -> Vec<Diagnostic> {
    let tags = cx.get(TagsFile).await;
    if let Some(error) = &tags.error {
        return vec![Diagnostic::error(tags_path(), error)];
    }
    let used = cx.get(TagIndex).await;
    let described: BTreeMap<_, _> = tags.config.descriptions.iter().collect();
    let list = |tags: Vec<&String>| {
        let quoted: Vec<_> = tags.iter().map(|tag| format!("\"{tag}\"")).collect();
        quoted.join(", ")
    };

    let mut found = Vec::new();
    let undescribed: Vec<_> = (used.keys())
        .filter(|tag| !described.contains_key(tag))
        .collect();
    if !undescribed.is_empty() {
        let error = format!("no description for {}", list(undescribed));
        found.push(Diagnostic::error(tags_path(), error));
    }
    let unused: Vec<_> = (described.into_keys())
        .filter(|tag| !used.contains_key(*tag))
        .collect();
    // Without drafts, a tag that only drafts have looks unused.
    let drafts = cx.input(Settings).is_some_and(|settings| settings.drafts);
    if drafts && !unused.is_empty() {
        found.push(Diagnostic {
            severity: Severity::Warning,
            source: Some(tags_path()),
            message: format!("described but unused: {}", list(unused)),
        });
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::site::{
        Page,
        testing::{TestSite, document, report},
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

    /// Makes one change to the fixture, which has no errors, and gives those it then has.
    async fn after(change: impl FnOnce(&TestSite)) -> Vec<String> {
        let site = TestSite::fixture();
        assert_eq!(report(&site).await, [""; 0]);
        change(&site);
        report(&site).await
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
        let errors = after(|site| site.save("content/updates/empty/image.png", "")).await;
        assert_eq!(
            errors,
            ["error: content/updates/empty: there is no index.md in it"]
        );
        // Git doesn't keep an empty directory.
        let errors = after(|site| {
            site.io().remove_all("content/updates");
            site.rescan(["content/updates".into()]);
        })
        .await;
        assert!(
            errors.contains(&"error: content/updates: there is no such directory".to_string()),
            "{errors:?}"
        );
        for directory in STATIC {
            let errors = after(|site| {
                site.io().remove_all(directory);
                site.rescan([directory.into()]);
            });
            let error = format!("error: {directory}: there is no such directory");
            assert_eq!(errors.await, [error]);
        }
        let media = "content/notes/Projects/_bluesky/3abcxyz/poster.png";
        let errors = after(|site| remove(site, media)).await;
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
            let errors = after(|site| remove(site, path)).await;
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
    async fn redirects_that_lead_nowhere() {
        let errors = after(|site| site.save("content/notes/Old.md", "#REDIRECT=Gone.md")).await;
        assert_eq!(
            errors,
            ["error: content/notes/Old.md: \
                 it redirects to \"Gone.md\", where there is no page"]
        );
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn redirects_to_a_heading() {
        let redirect = "#REDIRECT=Projects/Engine.md#parts";
        let errors = after(|site| site.save("content/notes/Old.md", redirect)).await;
        assert_eq!(
            errors,
            [
                "error: content/notes/Old.md: it redirects to \"Projects/Engine.md#parts\", \
                 but can only lead to a whole page"
            ]
        );
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn documents_that_share_an_output() {
        let errors = after(|site| {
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
        let errors = after(|site| {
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
    async fn tags_without_a_description_and_the_reverse() {
        let tagged = "+++\n[taxonomies]\ntags = [\"unheard-of\"]\n+++\n<!-- more -->";
        let errors = after(|site| site.save("content/notes/A.md", tagged)).await;
        assert_eq!(
            errors,
            ["error: content/tags.toml: no description for \"unheard-of\""]
        );
        let errors = after(|site| {
            let tags = site.io().text("content/tags.toml");
            site.save("content/tags.toml", format!("spare = \"Spare\"\n{tags}"));
        })
        .await;
        assert_eq!(
            errors,
            ["warning: content/tags.toml: described but unused: \"spare\""]
        );
        // Then nothing is known of any description.
        let errors = after(|site| site.save("content/tags.toml", "[")).await;
        assert_eq!(errors.len(), 1, "{errors:?}");
        assert!(errors[0].starts_with("error: content/tags.toml: "));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn sheet_names_only_known_gardens() {
        let errors = after(|site| {
            let table = site.io().text(gardens::TABLE);
            site.save(gardens::TABLE, table.replace("[lilas]", "[lilac]"));
        })
        .await;
        assert_eq!(
            errors,
            ["error: assets/source/gardens.toml: \
                 the stylesheet names the garden \"lilas\", which isn't here"]
        );
        // Then it isn't known which there should be.
        let errors = after(|site| site.save(gardens::TABLE, "[")).await;
        assert_eq!(errors.len(), 1, "{errors:?}");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn files_of_the_whole_site() {
        for (path, contents) in [
            ("assets/baked/music.txt", "{"),
            ("assets/styles/site/site.css", ".x { color: red; } }"),
            ("assets/scripts/website.js", "let a = ;"),
        ] {
            let errors = after(|site| site.save(path, contents)).await;
            assert_eq!(errors.len(), 1, "{path}: {errors:?}");
            assert!(
                errors[0].starts_with(&format!("error: {path}: ")),
                "{errors:?}"
            );
        }
    }
}
