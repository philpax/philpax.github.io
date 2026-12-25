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

use futures_util::{FutureExt as _, future::join_all};
use paxsite_content::standard_site;
use paxsite_engine::{Cx, Engine, Level, Query};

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

/// Every file of the site, by its path from the root of the output. What is wrong with them is left
/// out, so that queries which read this don't run again when only that has changed.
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

/// Whether [`Outputs`] has every file that it should. After an error in deciding which there are,
/// any can be missing.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct IsComplete;

impl Query for IsComplete {
    type Output = bool;
    const LEVEL: Level = Level::above(&[Published::LEVEL]);

    async fn run(self, cx: Cx<Self>) -> Self::Output {
        cx.get(Published).await.is_complete()
    }
}

/// What is wrong with the parts of the site, apart from what is found in rendering a text.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct PartErrors;

impl Query for PartErrors {
    type Output = Vec<Diagnostic>;
    const LEVEL: Level = Level::above(&[Published::LEVEL]);

    async fn run(self, cx: Cx<Self>) -> Self::Output {
        cx.get(Published).await.problems().to_vec()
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
            // The page itself reports what is wrong with it.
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
    /// What it says now. If a query panics, that is its error.
    pub async fn rendered(&self, engine: &Engine) -> Arc<Rendered> {
        match engine.get(self.clone()).await {
            Ok(rendered) => Arc::clone(&rendered),
            Err(panicked) => Arc::new(Rendered::failed(Diagnostic::general(panicked))),
        }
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
        let outputs = cx.get(Outputs).await;
        let paths = outputs.values().flat_map(Output::sources);
        let paths: BTreeSet<_> = paths.map(Path::to_path_buf).collect();
        let hashes = cx.all(paths.iter().cloned().map(FileHash)).await;
        let sizes = cx.all(paths.iter().cloned().map(ImageSize)).await;
        let known = paths.into_iter().zip(hashes.iter().zip(sizes));
        known
            .filter_map(|(path, (hash, image_size))| {
                let file = cx.input(Stamp(path.clone()))?.file;
                // Left out if the file has changed since, or its old state could be saved with the
                // hash of its new contents. The change is reported later, so this need not depend
                // on it.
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
            site.problem(Diagnostic::error(path, error));
        }
        let parts = [
            cx.get(CatalogueErrors).boxed(),
            cx.get(AllPages).boxed(),
            cx.get(Fonts).boxed(),
            cx.get(Cards).boxed(),
            cx.get(StaticFiles).boxed(),
            cx.get(Attachments).boxed(),
            cx.get(Previews).boxed(),
            cx.get(EmbedMedia).boxed(),
            cx.get(Icons).boxed(),
            cx.get(Gardens).boxed(),
        ];
        for part in join_all(parts).await {
            site.merge(&part);
        }
        site.merge(&feeds::part());
        site.merge(&bundles::part());
        // Points at the publication's standard.site record.
        let path = Path::new(".well-known").join(standard_site::PUBLICATION_NSID);
        let uri = Output::Text(TextOutput::Fixed(standard_site::publication_uri()));
        site.add(path, Rank::Own, uri, None);
        site
    }
}

#[cfg(test)]
mod tests {
    use paxsite_content::Stream;

    use super::*;
    use crate::site::{
        HashIndex, Io as _, Served,
        testing::{TestSite, errors_after},
    };

    #[tokio::test(flavor = "multi_thread")]
    async fn remembered_files_are_not_read_until_they_change() {
        let site = TestSite::fixture();
        let known = site.get(FileHashes).await;
        // What slow work reads is among them.
        for source in ["icon.png", "eglantine/figures/abeille.png"] {
            assert!(known.contains_key(&Path::new("assets/source").join(source)));
        }
        // These hashes are wrong, so they only come back if the files aren't read.
        let mut remembered = known.clone();
        for known in remembered.values_mut() {
            known.hash.push('0');
        }
        // One of the files has been replaced since the earlier run.
        let replaced = Path::new("content/blog/first-post/small.png");
        remembered.get_mut(replaced).unwrap().file.number += 1;
        site.engine()
            .edit(|edit| edit.set(HashIndex, remembered.clone()));
        remembered.insert(replaced.into(), known[replaced].clone());
        assert_eq!(site.get(FileHashes).await, remembered);

        // Another is reported, though nothing about it looks different.
        let reported = Path::new("content/blog/first-post/clip.mp4");
        site.rescan([reported.into()]);
        assert_eq!(site.get(FileHashes).await[reported], known[reported]);
    }

    /// The site hasn't been told of the change yet.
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

    #[tokio::test(flavor = "multi_thread")]
    async fn only_errors_in_deciding_on_the_files_can_hide_some() {
        let unused_tag = "unused = \"A tag\"\n".to_string();
        let unused_tag = unused_tag + &TestSite::fixture().io().text("content/tags.toml");
        for (path, text, expected) in [
            ("content/tags.toml", "[", false),
            // A warning.
            ("content/tags.toml", &unused_tag, true),
            ("content/notes/A.md", "[gone](Gone.md)", true),
            ("assets/styles/site.css", "@media {", true),
        ] {
            let site = TestSite::fixture();
            assert!(site.get(IsComplete).await);
            site.save(path, text);
            assert_eq!(site.get(IsComplete).await, expected, "{path}");
        }
    }

    /// Otherwise every page would be looked at again for each letter typed in a mistake.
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
