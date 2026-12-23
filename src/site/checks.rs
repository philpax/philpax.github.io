//! What is wrong with the site, apart from the errors met in rendering a page.

use std::{
    collections::{BTreeMap, HashMap},
    path::{Path, PathBuf},
};

use paxsite_content::{
    DocumentType, INDEX_FILENAME, Location, about_path, credits_path, tags_path,
};
use paxsite_engine::{Cx, Query};

use super::{
    Script, Settings, Sheet, Stamp,
    documents::{Anchors, Links},
    level,
    links::{LinkTarget, RedirectTarget, linked_file},
    listings::{DocumentPaths, NotePaths, TagIndex, post_folders, redirects},
    music::{Music, music_path},
    summaries::TagsFile,
};
use crate::{
    diagnostics::{Diagnostic, Severity},
    markdown::is_document_link,
    resolved::Reference,
};

/// Everything wrong with the site that isn't found by rendering a page.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct SiteReport;

impl Query for SiteReport {
    type Output = Vec<Diagnostic>;
    const LEVEL: u32 = level::REPORT;

    async fn run(self, cx: Cx<Self>) -> Self::Output {
        let paths = cx.get(DocumentPaths).await;
        let links = cx.all(paths.iter().cloned().map(LinkErrors).collect());
        let mut found = Vec::clone(&*cx.get(SiteDiagnostics).await);
        found.extend(links.await.iter().flat_map(|errors| errors.iter().cloned()));
        found
    }
}

/// The links in a document that lead to no page, or to no heading of one.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct LinkErrors(pub PathBuf);

impl Query for LinkErrors {
    type Output = Vec<Diagnostic>;
    const LEVEL: u32 = level::LIST + 2;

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
    const LEVEL: u32 = level::LIST + 2;

    async fn run(self, cx: Cx<Self>) -> Self::Output {
        let mut found = Vec::new();
        for folder in [DocumentType::Blog, DocumentType::Update]
            .into_iter()
            .flat_map(|document_type| post_folders(&cx, document_type))
        {
            if cx.input(Stamp(folder.join(INDEX_FILENAME))).is_none() {
                let error = format!("there is no {INDEX_FILENAME} in it");
                found.push(Diagnostic::error(folder, error));
            }
        }
        for page in [about_path(), credits_path()] {
            if cx.input(Stamp(page.clone())).is_none() {
                found.push(Diagnostic::error(page, "there is no such file"));
            }
        }

        for path in redirects(&*cx.get(NotePaths).await) {
            if let Err(error) = &*cx.get(RedirectTarget(path.clone())).await {
                found.push(Diagnostic::error(path, error));
            }
        }
        found.extend(shared_outputs(&cx.get(DocumentPaths).await));
        found.extend(tag_problems(&cx).await);

        if let Err(error) = &*cx.get(Music).await {
            found.push(Diagnostic::error(music_path(), error));
        }
        found.extend(cx.get(Sheet).await.as_ref().as_ref().err().cloned());
        found.extend(cx.get(Script).await.as_ref().as_ref().err().cloned());
        found
    }
}

// --- Private implementation details ---

/// The file of each document by its page's URL.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct DocumentUrls;

impl Query for DocumentUrls {
    type Output = HashMap<String, PathBuf>;
    const LEVEL: u32 = level::LIST + 1;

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
    let (page, fragment) = match url.split_once('#') {
        Some((page, fragment)) => (page, Some(fragment)),
        None => (url, None),
    };
    let fragment = fragment.filter(|fragment| !fragment.is_empty());
    let target = if is_document_link(url) {
        let file = linked_file(&Reference {
            directory: path.parent().unwrap_or(Path::new("")).to_path_buf(),
            url: url.to_string(),
        });
        if cx.get(LinkTarget(file.clone())).await.is_none() {
            return Some(format!("broken .md link '{url}'"));
        }
        fragment?;
        file
    } else if page.is_empty() {
        fragment?;
        path.to_path_buf()
    } else if page.starts_with('/') {
        fragment?;
        // Anything else that is served has no headings that are known.
        cx.get(DocumentUrls).await.get(page)?.clone()
    } else {
        return None;
    };

    let fragment = fragment?;
    let anchors = cx.get(Anchors(target.clone())).await;
    if Option::as_ref(&anchors)?.contains(fragment) {
        return None;
    }
    let page = Location::of(&target)?.url_path();
    Some(format!("broken anchor '{url}' → '{page}#{fragment}'"))
}

/// Documents whose page or preview would be written over an earlier document's. Their names
/// differ, but not once they are made into URLs.
fn shared_outputs(paths: &[PathBuf]) -> Vec<Diagnostic> {
    let mut owners: HashMap<String, &Path> = HashMap::new();
    let mut errors = Vec::new();
    for path in paths {
        let Some(location) = Location::of(path) else {
            continue;
        };
        for output in [location.url_path(), location.og_image_path()] {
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
    use crate::site::testing::TestSite;

    async fn report(site: &TestSite) -> Vec<String> {
        let found = site.get(SiteReport).await;
        found.iter().map(Diagnostic::to_string).collect()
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
    async fn links_are_checked_against_pages_and_their_headings() {
        let site = TestSite::fixture();
        site.save("content/notes/Deep/A.md", "# One `two`\n\n## Three");
        site.save(
            "content/notes/Deep/B.md",
            "# Here\n\n\
             [a](A.md) [b](A.md#one-two) [c](../Deep/A.md#three) [d](#here) \
             [e](/notes/deep/a/#three) [f](../../blog/first-post/index.md) \
             [g](https://example.com/A.md#gone) [h](/styles.css#gone) [i](A.md#)\n\n\
             [j](Gone.md) [k](A.md#gone) [l](#gone) [m](/notes/deep/a/#gone) \
             [n](../A.md#three)",
        );
        assert_eq!(
            report(&site).await,
            [
                "broken .md link 'Gone.md'",
                "broken anchor 'A.md#gone' → '/notes/deep/a/#gone'",
                "broken anchor '#gone' → '/notes/deep/b/#gone'",
                "broken anchor '/notes/deep/a/#gone' → '/notes/deep/a/#gone'",
                "broken .md link '../A.md#three'",
            ]
            .map(|error| format!("error: content/notes/Deep/B.md: {error}"))
        );
        // Which headings it has is no longer known, so links to them are left alone.
        site.save("content/notes/Deep/A.md", "+++\nnonsense\n+++\n");
        assert_eq!(
            report(&site).await,
            [
                "broken .md link 'Gone.md'",
                "broken anchor '#gone' → '/notes/deep/b/#gone'",
                "broken .md link '../A.md#three'",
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
        let errors = after(|site| remove(site, "content/credits.md")).await;
        assert_eq!(errors, ["error: content/credits.md: there is no such file"]);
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
    async fn documents_that_share_an_output() {
        let errors = after(|site| {
            site.save("content/notes/C++.md", "");
            site.save("content/notes/C.md", "");
            site.save("content/notes/A/B.md", "");
            site.save("content/notes/A-B.md", "");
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

    #[tokio::test(flavor = "multi_thread")]
    async fn tags_without_a_description_and_the_reverse() {
        let tagged = "+++\n[taxonomies]\ntags = [\"unheard-of\"]\n+++\n";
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
    async fn files_of_the_whole_site() {
        for (path, contents) in [
            ("assets/baked/music.json", "{"),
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
