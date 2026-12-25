//! Every file that is published. Nothing else says what exists: a build deletes whatever this leaves
//! out.
//!
//! Each subject gives its own [`Part`]. They are put together here, which is where it shows if two
//! have a file at the same path.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    sync::Arc,
};

use paxsite_content::standard_site;
use paxsite_engine::{Cx, Engine, Level, Panicked, Query};

use super::{
    attachments::Attachments,
    bundles::{self, Script},
    cards::Cards,
    catalogue::CatalogueErrors,
    embeds::EmbedMedia,
    feeds::{self, Feed},
    files::{FileHash, ImageSize, KnownFile, KnownFiles},
    fonts::{Fonts, Stylesheet},
    gardens::Gardens,
    icons::Icons,
    inputs::{Stamp, Unreadable},
    io::SiteIo,
    outputs::{Output, Page, Part, Rank, Rendered, TextOutput},
    pages::AllPages,
    previews::Previews,
    static_files::StaticFiles,
};
use crate::diagnostics::Diagnostic;

/// Every file of the site, by its path from the root of the output. It says nothing of what is
/// wrong with any, so whoever reads it doesn't run again when only that has changed.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Outputs;

impl Query for Outputs {
    type Output = BTreeMap<PathBuf, Output>;
    const LEVEL: Level = Level::above(&[Published::LEVEL]);

    async fn run(self, cx: Cx<Self>) -> Self::Output {
        let published = cx.get(Published).await;
        let outputs = published.outputs();
        outputs
            .map(|(path, output)| (path.clone(), output.clone()))
            .collect()
    }
}

/// Whether there can be outputs missing, because something that decides which there are is wrong.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct IsIncomplete;

impl Query for IsIncomplete {
    type Output = bool;
    const LEVEL: Level = Level::above(&[Published::LEVEL]);

    async fn run(self, cx: Cx<Self>) -> Self::Output {
        !cx.get(Published).await.is_complete()
    }
}

/// What is wrong with the parts of the site, apart from what is found in rendering a text.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct PartErrors;

impl Query for PartErrors {
    type Output = Vec<Diagnostic>;
    const LEVEL: Level = Level::above(&[Published::LEVEL]);

    async fn run(self, cx: Cx<Self>) -> Self::Output {
        cx.get(Published).await.diagnostics().cloned().collect()
    }
}

/// Shared with the query that rendered it, since a page can be large.
impl Query for TextOutput {
    type Output = Arc<Rendered>;
    const LEVEL: Level =
        Level::above(&[Page::LEVEL, Feed::LEVEL, Stylesheet::LEVEL, Script::LEVEL]);

    async fn run(self, cx: Cx<Self>) -> Self::Output {
        match self {
            Self::Page(page) => cx.get(page).await,
            // Whatever is wrong with the page is said of the page.
            #[cfg(feature = "dump_tree")]
            Self::Tree(page) => {
                let tree = cx.get(page).await.tree.clone();
                Arc::new(Rendered::new(tree.unwrap_or_default(), vec![]))
            }
            Self::Feed(stream) => cx.get(Feed(stream)).await,
            Self::Stylesheet => cx.get(Stylesheet).await,
            Self::Script => cx.get(Script).await,
            Self::Fixed(text) => Arc::new(Rendered::new(text, vec![])),
        }
    }
}

impl TextOutput {
    pub async fn rendered(&self, engine: &Engine) -> Result<Arc<Rendered>, Panicked> {
        let rendered = engine.get(self.clone()).await?;
        Ok(Arc::clone(&rendered))
    }
}

/// What is known of every file that is published as it is, or that slow work reads. Saved for
/// the next run (see [`super::HashIndex`]).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct FileHashes;

impl Query for FileHashes {
    type Output = KnownFiles;
    const LEVEL: Level = Level::above(&[Outputs::LEVEL, FileHash::LEVEL, ImageSize::LEVEL]);

    async fn run(self, cx: Cx<Self>) -> Self::Output {
        let mut paths = BTreeSet::new();
        for output in cx.get(Outputs).await.values() {
            match output {
                Output::Text(_) => {}
                Output::Made(artifact) => {
                    let sources = artifact.sources().into_iter();
                    paths.extend(sources.map(|source| source.path.clone()));
                }
                Output::File(path) => _ = paths.insert(path.clone()),
            }
        }
        let hashes = cx.all(paths.iter().cloned().map(FileHash)).await;
        let sizes = cx.all(paths.iter().cloned().map(ImageSize)).await;
        let known = paths.into_iter().zip(hashes.iter().zip(sizes));
        known
            .filter_map(|(path, (hash, image_size))| {
                let file = cx.input(Stamp(path.clone()))?.file;
                // Not if it has changed since then, or the hash could be that of another file.
                // It is reported in its turn, so nothing depends on this answer staying right.
                cx.io::<SiteIo>()
                    .stamp(&path)
                    .ok()
                    .filter(|now| *now == file)?;
                let known = KnownFile {
                    file,
                    hash: Option::clone(hash)?,
                    image_size: *image_size,
                };
                Some((path, known))
            })
            .collect()
    }
}

// --- Private implementation details ---

/// Everything together.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct Published;

impl Query for Published {
    type Output = Part;
    const LEVEL: Level = Level::above(&[
        CatalogueErrors::LEVEL,
        AllPages::LEVEL,
        Fonts::LEVEL,
        Cards::LEVEL,
        StaticFiles::LEVEL,
        Attachments::LEVEL,
        Previews::LEVEL,
        EmbedMedia::LEVEL,
        Icons::LEVEL,
        Gardens::LEVEL,
    ]);

    async fn run(self, cx: Cx<Self>) -> Self::Output {
        let mut site = Part::default();
        for (path, error) in cx.input(Unreadable).unwrap_or_default().iter() {
            let error = format!("it can't be read: {error}");
            site.gap(Diagnostic::error(path, error));
        }
        let (catalogue, pages, fonts, cards, files, attachments, previews, media, icons, gardens) = futures_util::join!(
            cx.get(CatalogueErrors),
            cx.get(AllPages),
            cx.get(Fonts),
            cx.get(Cards),
            cx.get(StaticFiles),
            cx.get(Attachments),
            cx.get(Previews),
            cx.get(EmbedMedia),
            cx.get(Icons),
            cx.get(Gardens)
        );
        for part in [
            catalogue,
            pages,
            Arc::new(feeds::part()),
            Arc::new(bundles::part()),
            fonts,
            cards,
            files,
            attachments,
            previews,
            media,
            icons,
            gardens,
        ] {
            site.merge(&part);
        }
        // Points at the publication's standard.site record.
        if let Some(uri) = standard_site::publication_uri() {
            let path = Path::new(".well-known").join(standard_site::PUBLICATION_NSID);
            let uri = Output::Text(TextOutput::Fixed(uri));
            site.add(path, Rank::Own, uri, None);
        }
        site
    }
}

#[cfg(test)]
mod tests {
    use paxsite_content::Stream;

    use super::*;
    use crate::site::{
        HashIndex, Io as _, Served, SiteReport,
        testing::{TestSite, errors_after},
    };

    #[tokio::test(flavor = "multi_thread")]
    async fn remembered_files_are_not_read_again() {
        let site = TestSite::fixture();
        let known = site.get(FileHashes).await;
        assert!(site.ran().of::<FileHash>().len() > 10);
        // What slow work reads is among them.
        for source in ["icon.png", "eglantine/figures/abeille.png"] {
            assert!(known.contains_key(&Path::new("assets/source").join(source)));
        }
        // Read as they are, if at all, these would have other hashes.
        let mut changed = known.clone();
        for known in changed.values_mut() {
            known.hash.push('0');
        }
        site.engine()
            .edit(|edit| edit.set(HashIndex, changed.clone()));
        assert_eq!(site.get(FileHashes).await, changed);

        let image = Path::new("content/blog/first-post/small.png");
        site.save(image, site.io().read(image).unwrap());
        assert_eq!(site.get(FileHashes).await[image].hash, known[image].hash);
    }

    /// Whoever replaced it has yet to be heard of.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_file_that_has_just_changed_is_not_remembered() {
        let site = TestSite::fixture();
        let image = Path::new("content/blog/first-post/small.png");
        let modified = site.engine().input(&Stamp(image.into())).unwrap();
        let bytes = site.io().read(image).unwrap();
        site.io().write_at(image, bytes, modified.file.modified);
        let known = site.get(FileHashes).await;
        assert!(!known.contains_key(image) && known.len() > 10);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn unparsable_document_stays_in_outputs() {
        let site = TestSite::fixture();
        let before = site.get(Outputs).await;
        site.save("content/blog/second-post/index.md", "+++\nnonsense\n+++\n");
        let after = site.get(Outputs).await;
        let gone: Vec<_> = before
            .keys()
            .filter(|path| !after.contains_key(*path))
            .collect();
        // Its title and tags aren't known, so neither is where they led.
        assert!(
            gone.iter()
                .all(|path| !path.starts_with("blog/second-post")),
            "{gone:?}"
        );
        assert!(after.contains_key(Path::new("blog/second-post/index.html")));
    }

    /// Whatever can hide a file, and what can't.
    #[tokio::test(flavor = "multi_thread")]
    async fn the_site_knows_when_files_can_be_missing() {
        let archive = "content/notes/Projects/_bluesky/3abcxyz/post.json";
        let is_incomplete = async |change: &dyn Fn(&TestSite)| {
            let site = TestSite::fixture();
            assert!(!site.get(IsIncomplete).await);
            change(&site);
            assert_ne!(site.get(SiteReport).await, []);
            site.get(IsIncomplete).await
        };
        for (path, text, expected) in [
            (
                "content/blog/first-post/index.md",
                "+++\nnonsense\n+++\n",
                true,
            ),
            ("content/notes/Old.md", "#REDIRECT=Gone.md", true),
            ("content/updates/empty/image.png", "", true),
            ("content/tags.toml", "[", true),
            ("assets/source/gardens.toml", "[", true),
            ("assets/styles/site/tokens.css", "", true),
            // The images in it are missed on the last good page.
            (archive, "{", true),
            ("content/notes/A.md", "[gone](Gone.md)", false),
            ("assets/baked/music.txt", "{", false),
            ("assets/styles/site/site.css", "@media {", false),
            ("assets/scripts/website.js", "let a = ;", false),
        ] {
            let found = is_incomplete(&|site| site.save(path, text)).await;
            assert_eq!(found, expected, "{path}");
        }
        for directory in ["static", "content/updates"] {
            let remove = |site: &TestSite| {
                site.io().remove_all(directory);
                site.rescan([directory.into()]);
            };
            assert!(is_incomplete(&remove).await, "{directory}");
        }
    }

    /// Or every page would be looked at again for each letter of a mistake.
    #[tokio::test(flavor = "multi_thread")]
    async fn another_message_does_not_reach_what_reads_the_outputs() {
        let site = TestSite::fixture();
        let page = Served("blog/index.html".into());
        site.save("content/tags.toml", "nonsense");
        let before = site.get(PartErrors).await;
        site.get(page.clone()).await;
        site.ran();
        site.save("content/tags.toml", "more nonsense");
        assert_ne!(site.get(PartErrors).await, before);
        site.get(page).await;
        let ran = site.ran();
        assert!(!ran.of::<Published>().is_empty() && ran.of::<Served>().is_empty());
        assert!(ran.of::<Page>().is_empty());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_file_in_the_way_of_a_preview_is_an_error() {
        let errors = errors_after(|site| {
            site.save("content/blog/first-post/wide_preview.png", "by hand");
        })
        .await;
        assert_eq!(
            errors,
            [
                "error: content/blog/first-post/wide.png: /blog/first-post/wide_preview.png is \
                 already used by content/blog/first-post/wide_preview.png"
            ]
        );
        // One in `static/` takes the place of either on purpose.
        let static_file = "static/blog/first-post/wide.png";
        assert_eq!(
            errors_after(|site| site.save(static_file, "")).await,
            [""; 0]
        );
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_page_comes_before_a_file_at_its_path() {
        let site = TestSite::fixture();
        site.save("static/blog/index.html", "Not this.");
        site.save("static/other/index.html", "But this.");
        site.save("static/icon.png", "And this.");
        let outputs = site.get(Outputs).await;
        assert_eq!(
            outputs[Path::new("blog/index.html")],
            Output::page(Page::Stream(Stream::Blog))
        );
        assert_eq!(
            outputs[Path::new("other/index.html")],
            Output::File("static/other/index.html".into())
        );
        assert_eq!(
            outputs[Path::new("icon.png")],
            Output::File("static/icon.png".into())
        );
    }
}
