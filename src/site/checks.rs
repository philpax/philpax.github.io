//! What is wrong with the site, apart from the errors met in rendering a page.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    path::{Path, PathBuf},
};

use paxsite_content::{INDEX_FILENAME, Location, SitePage, Stream, notes_dir, tags_path};
use paxsite_engine::{Cx, Level, Query};

use super::{
    Dir, Gardens, OgImages, Output, Outputs, Settings, Sheet, Stamp, TextOutput, Unreadable,
    documents::{Anchors, Links},
    files::{FileHash, GitDates},
    links::{LinkTarget, MissingMedia, RedirectTarget, linked_file},
    listings::{AllEmbeds, DocumentPaths, NotePaths, TagIndex, post_folders},
    music::Music,
    outputs::STATIC,
    summaries::TagsFile,
};
use crate::{
    diagnostics::{Diagnostic, Severity},
    fonts, gardens,
    markdown::{Reference, Url},
    route::Route,
};

/// Everything wrong with the site, errors first, and each once.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct SiteReport;

impl Query for SiteReport {
    type Output = Vec<Diagnostic>;
    const LEVEL: Level = Level::above(&[
        SiteDiagnostics::LEVEL,
        DocumentPaths::LEVEL,
        LinkErrors::LEVEL,
        Outputs::LEVEL,
        TextOutput::LEVEL,
        FileHash::LEVEL,
    ]);

    async fn run(self, cx: Cx<Self>) -> Self::Output {
        let mut found = BTreeSet::from_iter(cx.get(SiteDiagnostics).await.iter().cloned());
        let paths = cx.get(DocumentPaths).await;
        let links = cx.all(paths.iter().cloned().map(LinkErrors));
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

/// The links in a document that lead to no page, or to no heading of one.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct LinkErrors(pub PathBuf);

impl Query for LinkErrors {
    type Output = Vec<Diagnostic>;
    const LEVEL: Level = Level::above(&[
        Links::LEVEL,
        LinkTarget::LEVEL,
        DocumentUrls::LEVEL,
        Anchors::LEVEL,
    ]);

    async fn run(self, cx: Cx<Self>) -> Self::Output {
        let mut errors = Vec::new();
        for url in cx.get(Links(self.0.clone())).await.iter() {
            if let Some(error) = link_error(&cx, &self.0, url).await {
                errors.push(Diagnostic::error(&self.0, error));
            }
        }
        errors
    }
}

/// The errors that belong to the site rather than to one page. Each leaves the rest of the
/// site as good as it was, so that it can still be looked at.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct SiteDiagnostics;

impl Query for SiteDiagnostics {
    type Output = Vec<Diagnostic>;
    const LEVEL: Level = Level::above(&[
        DocumentPaths::LEVEL,
        GitDates::LEVEL,
        NotePaths::LEVEL,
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

        let documents = cx.get(DocumentPaths).await;
        let dates = cx.all(documents.iter().cloned().map(GitDates));
        for (path, dates) in documents.iter().zip(dates.await) {
            if let Err(error) = &*dates {
                // Its page and its preview have the time of the file instead, which after a fresh
                // checkout is the time of that.
                let error = format!("its dates can't be found out: {error}");
                found.push(Diagnostic::error(path, error));
            }
        }

        let redirects = cx.get(NotePaths).await.redirects();
        for path in &redirects {
            if let Err(error) = &*cx.get(RedirectTarget(path.clone())).await {
                found.push(Diagnostic::error(path, error));
            }
        }
        found.extend(shared_outputs(&documents, &redirects));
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

/// The file of each document by its page's URL.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct DocumentUrls;

impl Query for DocumentUrls {
    type Output = HashMap<String, PathBuf>;
    const LEVEL: Level = Level::above(&[DocumentPaths::LEVEL]);

    async fn run(self, cx: Cx<Self>) -> Self::Output {
        let paths = cx.get(DocumentPaths).await;
        let urls = paths
            .iter()
            .filter_map(|path| Some((Location::of(path)?.url_path(), path.clone())));
        urls.collect()
    }
}

/// What is wrong with the link to `url` in the document at `path`, if anything is.
async fn link_error<Q: Query>(cx: &Cx<Q>, path: &Path, url: &str) -> Option<String> {
    let (target, fragment) = match Url::of(url) {
        Url::Document { fragment, .. } => {
            let file = linked_file(&Reference {
                directory: path.parent().unwrap_or(Path::new("")).to_path_buf(),
                url: url.to_string(),
            });
            if cx.get(LinkTarget(file.clone())).await.is_none() {
                return Some(format!("broken .md link '{url}'"));
            }
            (file, fragment?)
        }
        Url::Fragment(fragment) => (path.to_path_buf(), fragment),
        Url::Site { path, fragment } => {
            let fragment = fragment?;
            // Anything else that is served has no headings that are known.
            (cx.get(DocumentUrls).await.get(path)?.clone(), fragment)
        }
        Url::External | Url::File { .. } => return None,
    };
    if fragment.is_empty() {
        return None;
    }
    let anchors = cx.get(Anchors(target.clone())).await;
    if Option::as_ref(&anchors)?.contains(fragment) {
        return None;
    }
    let page = Location::of(&target)?.url_path();
    Some(format!("broken anchor '{url}' → '{page}#{fragment}'"))
}

/// Documents and redirects whose page or preview would take the place of an earlier one's.
/// Their names differ, but not once they are made into URLs.
fn shared_outputs(documents: &[PathBuf], redirects: &[PathBuf]) -> Vec<Diagnostic> {
    let mut owners: HashMap<String, &Path> = HashMap::new();
    let mut errors = Vec::new();
    let documents = documents.iter().map(|path| (path, true));
    for (path, has_preview) in documents.chain(redirects.iter().map(|path| (path, false))) {
        let Some(location) = Location::of(path) else {
            continue;
        };
        let route = Route::of(&location);
        let preview = has_preview.then(|| route.preview_url());
        for output in std::iter::once(route.url()).chain(preview) {
            if let Some(owner) = owners.get(&output) {
                let error = format!("{output} is already used by {}", owner.display());
                errors.push(Diagnostic::error(path, error));
            } else {
                owners.insert(output, path);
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
    use crate::site::{Page, testing::TestSite};

    /// What is wrong with a site, apart from the one thing that is with the fixture on purpose.
    async fn report(site: &TestSite) -> Vec<String> {
        let found = site.get(SiteReport).await;
        let mut found: Vec<_> = found.iter().map(Diagnostic::to_string).collect();
        found.retain(|found| !found.contains("unsupported language 'pug'"));
        found
    }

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
        let documents = site.get(DocumentPaths).await;
        assert_eq!(found.len(), documents.len(), "{found:#?}");
        assert!(found.contains(&error(note)), "{found:#?}");

        // One that was never committed is no error, and one is asked about again once it is saved.
        site.io().break_git(false);
        site.save("content/notes/New.md", "New.\n\n<!-- more -->\n");
        site.save(note, site.io().text(note));
        let found = report(&site).await;
        assert_eq!(found.len(), documents.len() - 1, "{found:#?}");
        assert!(!found.contains(&error(note)), "{found:#?}");
        site.io().commit(6);
        site.rescan_head();
        assert_eq!(report(&site).await, [""; 0]);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn links_are_checked_against_pages_and_their_headings() {
        let site = TestSite::fixture();
        site.save(
            "content/notes/Deep/A.md",
            "<!-- more -->\n\n# One `two`\n\n## Three",
        );
        site.save(
            "content/notes/Deep/B.md",
            "<!-- more -->\n\n# Here\n\n\
             [a](A.md) [b](A.md#one-two) [c](../Deep/A.md#three) [d](#here) \
             [e](/notes/deep/a/#three) [f](../../blog/first-post/index.md) \
             [g](https://example.com/A.md#gone) [h](/styles.css#gone) [i](A.md#)\n\n\
             [j](Gone.md) [k](A.md#gone) [l](#gone) [m](/notes/deep/a/#gone) \
             [n](../A.md#three)",
        );
        assert_eq!(
            report(&site).await,
            [
                "broken .md link '../A.md#three'",
                "broken .md link 'Gone.md'",
                "broken anchor '#gone' → '/notes/deep/b/#gone'",
                "broken anchor '/notes/deep/a/#gone' → '/notes/deep/a/#gone'",
                "broken anchor 'A.md#gone' → '/notes/deep/a/#gone'",
            ]
            .map(|error| format!("error: content/notes/Deep/B.md: {error}"))
        );
        // Which headings it has is no longer known, so links to them are left alone.
        site.save("content/notes/Deep/A.md", "+++\nnonsense\n+++\n");
        let mut found = report(&site).await;
        assert!(
            found
                .remove(0)
                .starts_with("error: content/notes/Deep/A.md: ")
        );
        assert_eq!(
            found,
            [
                "broken .md link '../A.md#three'",
                "broken .md link 'Gone.md'",
                "broken anchor '#gone' → '/notes/deep/b/#gone'",
            ]
            .map(|error| format!("error: content/notes/Deep/B.md: {error}"))
        );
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
            .get(Page::Document("content/notes/Media/Music.md".into()))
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
