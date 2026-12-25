//! The Bluesky posts that documents embed: their archives, and fetching those that have none.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    sync::Arc,
};

use paxsite_content::{
    CONTENT_DIR,
    bluesky::{PostUrl, archive_path, parse_archive},
    md::Component,
};
use paxsite_engine::{Cx, Level, Panicked, Query};

use super::{
    Scanner, Site,
    attachments::directory_of,
    catalogue::Catalogue,
    documents::{DocumentBody, DocumentFile, components},
    files::Text,
    inputs::Stamp,
    outputs::{Output, Part, Rank},
};
use crate::{
    diagnostics::Diagnostic,
    markdown::{Embed, Reference},
};

/// The images and videos' posters of the embedded posts, beside each page that shows them, and the
/// pictures of their authors.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct EmbedMedia;

impl Query for EmbedMedia {
    type Output = Part;
    const LEVEL: Level = Level::above(&[
        Catalogue::LEVEL,
        Embeds::LEVEL,
        BlueskyPost::LEVEL,
        MissingMedia::LEVEL,
    ]);

    async fn run(self, cx: Cx<Self>) -> Self::Output {
        let documents = cx.get(Catalogue).await;
        let embeds = cx.all(documents.all().cloned().map(Embeds)).await;
        let mut posts = Vec::new();
        for (document, embeds) in documents.all().zip(&embeds) {
            posts.extend(embeds.iter().map(|post| (document, post)));
        }
        let archives = cx.all(posts.iter().map(|(_, post)| BlueskyPost((*post).clone())));
        let archives = archives.await;
        let missing = cx.all(posts.iter().map(|(_, post)| MissingMedia((*post).clone())));
        let missing = missing.await;

        let mut media = Part::default();
        let mut reported = BTreeSet::new();
        for ((document, post), (embed, missing)) in
            posts.into_iter().zip(archives.iter().zip(missing))
        {
            let mut report = |error: String| {
                // Once, however many documents in a directory embed it.
                if reported.insert((post, error.clone())) {
                    media.problem(Diagnostic::error(document.path(), error));
                }
            };
            for file in missing.iter() {
                let file = file.display();
                report(format!("the archive of {} has no {file}", post.url));
            }
            if let Some(error) = embed.error(&post.url) {
                report(error);
            }
            // One that has yet to be fetched has no media that anybody could miss.
            let Embed::Archived(archive) = &**embed else {
                continue;
            };
            let page = directory_of(document);
            let avatar = archive.avatar_path();
            let avatar = avatar.map(|path| (path.to_path_buf(), Path::new(CONTENT_DIR).join(path)));
            let beside = archive.local_asset_filenames();
            let beside = beside.map(|name| (page.join(name), document.directory().join(name)));
            for (path, file) in beside.chain(avatar) {
                if !missing.contains(&file) {
                    let source = Some(document.path());
                    media.add(path, Rank::Document, Output::File(file), source);
                }
            }
        }
        media
    }
}

/// The Bluesky posts in a document, each once.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Embeds(pub DocumentFile);

impl Query for Embeds {
    type Output = BTreeSet<Reference>;
    const LEVEL: Level = Level::above(&[DocumentBody::LEVEL]);

    async fn run(self, cx: Cx<Self>) -> Self::Output {
        let body = cx.get(DocumentBody(self.0.clone())).await;
        let posts = components(&body.root).filter_map(|component| match component {
            Component::BlueskyPost { url } => Some(Reference {
                directory: self.0.directory().to_path_buf(),
                url: url.clone(),
            }),
            _ => None,
        });
        posts.collect()
    }
}

/// An embedded post, from the archive in the directory of the document that embeds it.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct BlueskyPost(pub Reference);

impl Query for BlueskyPost {
    type Output = Embed;
    const LEVEL: Level = Level::above(&[Text::LEVEL]);

    async fn run(self, cx: Cx<Self>) -> Self::Output {
        let Reference { directory, url } = &self.0;
        let post = match PostUrl::parse(url) {
            Ok(post) => post,
            Err(e) => return Embed::Invalid(format!("{e:#}")),
        };
        let archive = archive_path(directory, post);
        if cx.input(Stamp(archive.clone())).is_none() {
            return Embed::Missing;
        }
        let text = cx.get(Text(archive)).await;
        let text = match &*text {
            Ok(text) => text,
            Err(error) => return Embed::Invalid(format!("can't read its archive: {error}")),
        };
        match parse_archive(text, post) {
            Ok(post) => Embed::Archived(Box::new(post)),
            Err(e) => Embed::Invalid(format!("{e:#}")),
        }
    }
}

/// The media of an archived post that isn't there, from the site root.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct MissingMedia(pub Reference);

impl Query for MissingMedia {
    type Output = Vec<PathBuf>;
    const LEVEL: Level = Level::above(&[BlueskyPost::LEVEL]);

    async fn run(self, cx: Cx<Self>) -> Self::Output {
        let post = cx.get(BlueskyPost(self.0.clone())).await;
        let Embed::Archived(post) = &*post else {
            return vec![];
        };
        let mut files = post.media(&self.0.directory);
        files.retain(|file| cx.input(Stamp(file.clone())).is_none());
        files
    }
}

/// The embedded posts without an archive, which are those to fetch, each with a document that embeds
/// it. One whose archive is broken or has lost some of its media is an error of the site instead: an
/// archive is never replaced.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct MissingPosts;

impl Query for MissingPosts {
    type Output = BTreeMap<Reference, PathBuf>;
    const LEVEL: Level = Level::above(&[Catalogue::LEVEL, Embeds::LEVEL, BlueskyPost::LEVEL]);

    async fn run(self, cx: Cx<Self>) -> Self::Output {
        let documents = cx.get(Catalogue).await;
        let embeds = cx.all(documents.all().cloned().map(Embeds)).await;
        let mut posts = BTreeMap::new();
        for (document, embeds) in documents.all().zip(&embeds) {
            for post in embeds.iter() {
                let document = || document.path().to_path_buf();
                posts.entry(post.clone()).or_insert_with(document);
            }
        }
        let archives = cx.all(posts.keys().cloned().map(BlueskyPost)).await;
        let mut archives = archives.into_iter();
        posts.retain(|_, _| {
            let archive = archives.next().expect("one answer for each post");
            *archive == Embed::Missing
        });
        posts
    }
}

impl Site {
    /// Fetches every embedded post that isn't archived, and has the graph look at the new files.
    /// Gives what went wrong.
    pub async fn fetch_posts(&self, scanner: &mut Scanner) -> Result<Vec<Diagnostic>, Panicked> {
        let missing = self.engine.get(MissingPosts).await?;
        let io = Arc::clone(&self.io);
        // One after another, since posts by one author share a picture.
        let archive = move || {
            let mut files = Vec::new();
            let mut errors = Vec::new();
            for (post, document) in &*missing {
                match io.archive_post(post) {
                    Ok(archived) => files.extend(archived),
                    Err(error) => errors.push(Diagnostic::error(document, format!("{error:#}"))),
                }
            }
            (files, errors)
        };
        let (files, errors) = self.engine.blocking(archive).await;
        if !files.is_empty() {
            scanner.rescan(files);
        }
        Ok(errors)
    }

    /// What fetches one post into the archive. It can take long, and is not limited like the
    /// blocking work of queries, which would have to wait for it. The graph has to be told of the
    /// new files.
    pub fn post_fetcher(
        &self,
        post: Reference,
    ) -> impl FnOnce() -> anyhow::Result<()> + Send + use<> {
        let io = Arc::clone(&self.io);
        move || io.archive_post(&post).map(|_| ())
    }
}

#[cfg(test)]
mod tests {
    use paxsite_engine::Limits;
    use paxsite_testing::{TestDir, copy_fixture};

    use super::*;
    use crate::site::{
        Disk, Io as _, Outputs,
        outputs::Page,
        testing::{TestSite, document, report, settings},
    };

    #[tokio::test(flavor = "multi_thread")]
    async fn an_embed_is_archived_missing_or_invalid() {
        let site = TestSite::fixture();
        let embed = async |url: &str| {
            let post = BlueskyPost(Reference {
                directory: "content/notes/Projects".into(),
                url: url.into(),
            });
            site.get(post).await
        };
        let url = "https://bsky.app/profile/example.test/post/3abcxyz";
        assert!(matches!(embed(url).await, Embed::Archived(_)));
        assert_eq!(
            embed("https://bsky.app/profile/example.test/post/other").await,
            Embed::Missing
        );
        assert!(matches!(
            embed("https://example.com/").await,
            Embed::Invalid(_)
        ));
        let archive = "content/notes/Projects/_bluesky/3abcxyz/post.json";
        site.save(archive, "{");
        assert!(matches!(embed(url).await, Embed::Invalid(_)));
    }

    const POST: &str = "https://bsky.app/profile/example.test/post/3new";

    /// The fixture's archived post under another name, and the page of a note that embeds it.
    fn new_embed(site: &TestSite) -> (String, Page) {
        let archive = "content/notes/Projects/_bluesky/3abcxyz/post.json";
        let post = site.io().text(archive);
        let post = post
            .replace("An archived post", "A new post")
            .replace("3abcxyz", "3new");
        let note = "content/notes/Projects/New.md";
        let embed = format!("Text.\n\n<!-- more -->\n\n<BlueskyPost post=\"{POST}\" />");
        site.save(note, embed);
        (post, Page::Document(document(note)))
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
        let errors = report(&site).await;
        assert_eq!(errors.len(), 1, "{errors:#?}");
        site.save(poster, picture);
        site.save(archive.join("post.json"), "{");
        assert_eq!(site.fetch_posts().await, []);
        let errors = report(&site).await;
        assert_eq!(errors.len(), 1, "{errors:#?}");
    }

    /// The rest of the site is read through links, and serving it finds nothing wrong either.
    #[cfg(unix)]
    #[tokio::test(flavor = "multi_thread")]
    async fn a_build_leaves_alone_what_the_site_can_use() {
        let directory = TestDir::new("embeds");
        let root = directory.path();
        copy_fixture(root);
        let image = root.join("content/notes/Projects/_bluesky/3abcxyz/image-0.png");
        std::fs::rename(&image, root.join("elsewhere.png")).unwrap();
        std::os::unix::fs::symlink(root.join("elsewhere.png"), &image).unwrap();

        let io = Arc::new(Disk { root: root.into() });
        let (site, mut scanner) = Site::scan(io, settings(true), Limits::all_cores(), |_| {});
        assert!(site.engine().get(MissingPosts).await.unwrap().is_empty());
        assert_eq!(site.fetch_posts(&mut scanner).await.unwrap(), []);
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
            let page = Page::Document(document("content/notes/Projects/index.md"));
            assert_eq!(site.get(page).await.text, None, "{elsewhere}");
        }
    }
}
