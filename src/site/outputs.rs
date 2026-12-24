//! Every file that is published, and where it comes from.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    sync::Arc,
};

use paxsite_content::{CONFIG, CONTENT_DIR, DocumentType, Location, Stream, about_path};
use paxsite_engine::{Cx, Engine, Level, Made, Query};

use super::{
    Feed, FontCut, Gardens, Icons, OgImages, Page, Pages, Previews, SiteIo, Stamp,
    documents::{Embeds, files_beside},
    files::{FileHash, ImageSize, KnownFile, KnownFiles, files_in},
    links::{BlueskyPost, avatar_path},
    listings::DocumentPaths,
};
use crate::{
    fonts::{self, Font},
    gardens::Garden,
    icon::{self, Icon},
    og_image::Og,
    previews::Preview,
    resolved::{Embed, Reference},
    route::Asset,
};

/// Every file of the site, by its path from the root of the output. Nothing else says what
/// exists: a build deletes whatever this leaves out.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Outputs;

/// The directories whose files are published as they are, from the site root. Where both have a
/// file at the same path, the first one's is.
pub const STATIC: [&str; 2] = ["static", "assets/baked/static"];

/// What a file is made from.
#[derive(Debug, Clone, PartialEq)]
pub enum Output {
    Page(Page),
    /// A page's elements as JSON, beside the page.
    #[cfg(feature = "dump_tree")]
    Tree(Page),
    Feed(Feed),
    Stylesheet,
    Script,
    Text(String),
    Artifact(Artifact),
    /// A copy of a file, given from the site root.
    File(PathBuf),
}

/// Slow work, of any kind.
#[derive(Debug, Clone, PartialEq)]
pub enum Artifact {
    Font(Font),
    Preview(Preview),
    Og(Og),
    Icon(Icon),
    Garden(Garden),
}

impl Artifact {
    pub async fn make(self, engine: &Engine) -> anyhow::Result<Made> {
        match self {
            Artifact::Font(make) => engine.make(Arc::new(make)).await,
            Artifact::Preview(make) => engine.make(Arc::new(make)).await,
            Artifact::Og(make) => engine.make(Arc::new(make)).await,
            Artifact::Icon(make) => engine.make(Arc::new(make)).await,
            Artifact::Garden(make) => engine.make(Arc::new(make)).await,
        }
    }
}

impl Query for Outputs {
    type Output = BTreeMap<PathBuf, Output>;
    const LEVEL: Level = Level::above(&[
        Pages::LEVEL,
        Previews::LEVEL,
        OgImages::LEVEL,
        Icons::LEVEL,
        Gardens::LEVEL,
        DocumentPaths::LEVEL,
        Embeds::LEVEL,
        BlueskyPost::LEVEL,
    ]);

    async fn run(self, cx: Cx<Self>) -> Self::Output {
        // Where two share a path, the first is kept: what is made for certain pages or named by
        // a hash, then what was put in its place by hand, and then the rest.
        let mut outputs = BTreeMap::new();
        let mut add = |path: PathBuf, output| {
            outputs.entry(path).or_insert(output);
        };

        for (path, page) in cx.get(Pages).await.iter() {
            #[cfg(feature = "dump_tree")]
            add(path.with_extension("json"), Output::Tree(page.clone()));
            add(path.clone(), Output::Page(page.clone()));
        }
        for stream in Stream::ALL {
            add(Asset::Feed(stream).output(), Output::Feed(Feed(stream)));
        }
        add(Asset::Stylesheet.output(), Output::Stylesheet);
        add(Asset::Script.output(), Output::Script);
        // Points at the publication's standard.site record.
        if let Some(uri) = CONFIG.publication_uri() {
            let path = ".well-known/site.standard.publication".into();
            add(path, Output::Text(uri));
        }

        for font in cx.input(FontCut).unwrap_or_default().iter() {
            let artifact = Artifact::Font(font.clone());
            add(font.output(), Output::Artifact(artifact));
        }
        for (path, preview) in cx.get(Previews).await.iter() {
            let artifact = Artifact::Preview(preview.clone());
            add(path.clone(), Output::Artifact(artifact));
        }
        for (path, og) in cx.get(OgImages).await.iter().flatten() {
            let artifact = Artifact::Og(og.clone());
            add(path.clone(), Output::Artifact(artifact));
        }

        let [static_files, baked] = STATIC.map(Path::new);
        for file in files_in(&cx, static_files) {
            let path = file.strip_prefix(static_files).unwrap_or(&file);
            add(path.to_path_buf(), Output::File(file.clone()));
        }
        for (path, file) in document_files(&cx).await {
            add(path, Output::File(file));
        }
        for file in files_in(&cx, baked) {
            let path = file.strip_prefix(baked).unwrap_or(&file);
            add(path.to_path_buf(), Output::File(file.clone()));
        }
        for (path, icon) in cx.get(Icons).await.iter() {
            let artifact = Artifact::Icon(icon.clone());
            add(path.clone(), Output::Artifact(artifact));
        }
        for (path, garden) in cx.get(Gardens).await.gardens.iter() {
            let artifact = Artifact::Garden(garden.clone());
            add(path.clone(), Output::Artifact(artifact));
        }
        outputs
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
        let mut paths: BTreeSet<_> = fonts::source_paths().collect();
        paths.insert(icon::SOURCE.into());
        paths.extend(outputs.values().filter_map(|output| match output {
            Output::File(path) => Some(path.clone()),
            _ => None,
        }));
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

/// The files beside documents, and the media of the posts embedded in them: the path of each in
/// the output, and the file.
async fn document_files<Q: Query>(cx: &Cx<Q>) -> Vec<(PathBuf, PathBuf)> {
    let paths = cx.get(DocumentPaths).await;
    let embeds = cx.all(paths.iter().cloned().map(Embeds)).await;

    let mut files = Vec::new();
    for (path, embeds) in paths.iter().zip(embeds) {
        let directory = path.parent().unwrap_or(Path::new(""));
        let posts = embeds.iter().map(|url| {
            BlueskyPost(Reference {
                directory: directory.to_path_buf(),
                url: url.clone(),
            })
        });
        let posts = cx.all(posts).await;
        let posts = posts.iter().filter_map(|post| match &**post {
            Embed::Archived(post) => Some(&**post),
            _ => None,
        });
        files.extend(posts.clone().filter_map(|post| {
            let avatar = avatar_path(post)?;
            Some((avatar.clone(), Path::new(CONTENT_DIR).join(avatar)))
        }));

        let Some(location) = Location::of(path) else {
            continue;
        };
        let output = match *path == about_path() {
            // It is a part of the front page.
            true => PathBuf::new(),
            false => location.route_path().dir_path(Path::new("")),
        };
        // Beside the pages about the site and its credits is everything else.
        if location.document_type != DocumentType::Page {
            for file in files_beside(cx, path) {
                files.push((output.join(file.file_name().unwrap_or_default()), file));
            }
        }
        let media = posts.flat_map(|post| post.local_asset_filenames());
        files.extend(media.map(|name| (output.join(name), directory.join(name))));
    }
    // Media that isn't there is an error of the site (see `MissingMedia`).
    files.retain(|(_, file)| cx.input(Stamp(file.clone())).is_some());
    files
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::site::{HashIndex, Io as _, testing::TestSite};

    #[tokio::test(flavor = "multi_thread")]
    async fn remembered_files_are_not_read_again() {
        let site = TestSite::fixture();
        let known = site.get(FileHashes).await;
        let hashed = |site: &TestSite| {
            let ran = site.ran().into_iter();
            ran.filter(|query| query.starts_with("FileHash(")).count()
        };
        assert!(hashed(&site) > 10);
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

    #[tokio::test(flavor = "multi_thread")]
    async fn a_page_comes_before_a_file_at_its_path() {
        let site = TestSite::fixture();
        site.save("static/blog/index.html", "Not this.");
        site.save("static/other/index.html", "But this.");
        site.save("static/icon.png", "And this.");
        let outputs = site.get(Outputs).await;
        assert_eq!(
            outputs[Path::new("blog/index.html")],
            Output::Page(Page::Stream(Stream::Blog))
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

    /// Neither of these pages is at the path of its document.
    #[tokio::test(flavor = "multi_thread")]
    async fn media_of_embeds_is_where_every_page_looks_for_it() {
        let site = TestSite::fixture();
        for file in ["post.json", "image-0.png", "poster.png"] {
            let archive = Path::new("_bluesky/3abcxyz").join(file);
            let bytes = site
                .io()
                .read(&Path::new("content/notes/Projects").join(&archive));
            site.save(Path::new("content").join(archive), bytes.unwrap());
        }
        for (document, page, directory) in [
            ("content/about.md", Page::Front, ""),
            ("content/credits.md", Page::Credits, "credits"),
        ] {
            let text = site.io().text(document);
            let post = "https://bsky.app/profile/example.test/post/3abcxyz";
            site.save(
                document,
                format!("{text}\n\n<BlueskyPost post=\"{post}\" />\n"),
            );
            let page = site.get(page).await;
            assert_eq!(page.diagnostics, []);
            assert!(
                page.text
                    .unwrap()
                    .contains("\"_bluesky/3abcxyz/image-0.png")
            );
            let image = Path::new(directory).join("_bluesky/3abcxyz/image-0.png");
            let file = Output::File("content/_bluesky/3abcxyz/image-0.png".into());
            assert_eq!(site.get(Outputs).await.get(&image), Some(&file));
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn media_of_embeds_stays_in_its_place() {
        let site = TestSite::fixture();
        let poster = "_bluesky/3abcxyz/poster.png";
        let output = Path::new("notes/projects").join(poster);
        let file = Output::File(Path::new("content/notes/Projects").join(poster));
        assert_eq!(site.get(Outputs).await[&output], file);

        let archive = "content/notes/Projects/_bluesky/3abcxyz/post.json";
        let post = site.io().text(archive);
        let image = "_bluesky/3abcxyz/image-0.png";
        // Out of the content, only out of the archive, and into another post's.
        for elsewhere in [
            "../../../tags.toml",
            "Engine.md",
            "_bluesky/3other/image-0.png",
        ] {
            site.save(archive, post.replace(image, elsewhere));
            let outputs = site.get(Outputs).await;
            assert!(!outputs.contains_key(Path::new("notes/projects").join(image).as_path()));
            let tags = Output::File("content/tags.toml".into());
            assert!(outputs.values().all(|output| *output != tags));
            let page = Page::Document("content/notes/Projects/index.md".into());
            assert_eq!(site.get(page).await.text, None, "{elsewhere}");
        }
    }
}
