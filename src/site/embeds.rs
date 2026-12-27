//! The Bluesky posts that documents embed: their archives, and those that have none.

use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
};

use paxsite_content::{
    CONTENT_DIR, DocumentFile, Reference,
    bluesky::{PostUrl, archive_path, parse_archive},
    catalogue, components, document_body,
    md::Component,
};
use paxsite_engine::{Cx, files, query};

use super::{
    attachments::directory_of,
    outputs::{File, Output},
};
use crate::{diagnostics::Diagnostic, markdown::Embed};

/// An embedded post that has to be fetched, because it has no archive. One whose archive is broken
/// or lacks media is an error of the site instead: an archive is never replaced.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct MissingPost {
    pub post: Reference,
    /// A document that embeds it.
    pub document: PathBuf,
}

/// The images and videos' posters of the embedded posts, beside each page that shows them, and the
/// pictures of their authors. Reports each [`MissingPost`].
#[query]
pub async fn embed_media(cx: &Cx) -> Vec<File> {
    let documents = cx.get(catalogue()).await;
    let embeds = cx.all(documents.all().map(embeds)).await;
    let mut posts = Vec::new();
    for (document, embeds) in documents.all().zip(&embeds) {
        posts.extend(embeds.iter().map(|post| (document, post)));
    }
    let archives = cx.all(posts.iter().map(|(_, post)| bluesky_post((*post).clone())));
    let archives = archives.await;
    let missing = cx.all(posts.iter().map(|(_, post)| missing_media((*post).clone())));
    let missing = missing.await;

    let mut media = Vec::new();
    let mut reported = BTreeSet::new();
    for ((document, post), (embed, missing)) in posts.into_iter().zip(archives.iter().zip(missing))
    {
        let mut report = |error: String| {
            // Once, however many documents in a directory embed it.
            if reported.insert((post, error.clone())) {
                cx.report(Diagnostic::error(document.path(), error));
            }
        };
        for file in missing.iter() {
            let file = file.display();
            report(format!("the archive of {} has no {file}", post.url));
        }
        let archive = match &**embed {
            Embed::Archived(archive) => archive,
            Embed::Missing => {
                cx.report(MissingPost {
                    post: post.clone(),
                    document: document.path().to_path_buf(),
                });
                continue;
            }
            Embed::Invalid(_) => {
                report(embed.error(&post.url).unwrap_or_default());
                continue;
            }
        };
        let page = directory_of(document);
        let avatar = archive.avatar_path();
        let avatar = avatar.map(|path| (path.to_path_buf(), Path::new(CONTENT_DIR).join(path)));
        let beside = archive.local_asset_filenames();
        let beside = beside.map(|name| (page.join(name), document.directory().join(name)));
        for (path, file) in beside.chain(avatar) {
            if !missing.contains(&file) {
                media.push(File::new(path, Output::File(file), Some(document.path())));
            }
        }
    }
    media
}

/// An embedded post, from the archive in the directory of the document that embeds it.
#[query]
pub async fn bluesky_post(cx: &Cx, post: Reference) -> Embed {
    let Reference { directory, url } = &post;
    let post = match PostUrl::parse(url) {
        Ok(post) => post,
        Err(e) => return Embed::Invalid(format!("{e:#}")),
    };
    let archive = cx.get(files::text(archive_path(directory, post))).await;
    let archive = match &*archive {
        Ok(archive) => archive,
        Err(error) if error.is_missing => return Embed::Missing,
        Err(error) => return Embed::Invalid(format!("can't read its archive: {error}")),
    };
    match parse_archive(archive, post) {
        Ok(post) => Embed::Archived(Box::new(post)),
        Err(e) => Embed::Invalid(format!("{e:#}")),
    }
}

// --- Private implementation details ---

/// The Bluesky posts that a document embeds.
#[query]
async fn embeds(cx: &Cx, document: DocumentFile) -> BTreeSet<Reference> {
    let body = cx.get(document_body(&document)).await;
    let posts = components(&body.root).filter_map(|component| match component {
        Component::BlueskyPost { url } => Some(Reference {
            directory: document.directory().to_path_buf(),
            url: url.clone(),
        }),
        _ => None,
    });
    posts.collect()
}

/// The media of an archived post that isn't there, from the site root.
#[query]
async fn missing_media(cx: &Cx, post: Reference) -> Vec<PathBuf> {
    let embed = cx.get(bluesky_post(post.clone())).await;
    let Embed::Archived(archive) = &*embed else {
        return vec![];
    };
    let mut media = archive.media(&post.directory);
    let mut exist = cx.all(media.iter().map(files::exists)).await.into_iter();
    media.retain(|_| !*exist.next().expect("one answer for each file"));
    media
}

#[cfg(test)]
mod tests {
    use paxsite_engine::Disk as _;

    use super::*;
    use crate::site::{
        outputs::{Page, outputs},
        tests::{TestSite, document, problems, report},
    };

    const POST: &str = "https://bsky.app/profile/example.test/post/3new";

    /// The fixture's archived post under another name, and the page of a note that embeds it.
    fn new_embed(site: &TestSite) -> (String, Page) {
        let archive = "content/notes/Projects/_bluesky/3abcxyz/post.json";
        let post = site.files().text(archive);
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
        let html = site.get(page.clone()).await.text.unwrap();
        assert!(html.contains("has not been fetched yet"));
        assert_eq!(
            problems(&site, page).await,
            [format!(
                "warning: content/notes/Projects/New.md: the Bluesky post {POST} \
                 has not been fetched yet"
            )]
        );
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn build_fetches_missing_embeds() {
        let site = TestSite::fixture();
        let (post, page) = new_embed(&site);
        assert_eq!(
            site.fetch_posts().await,
            ["error: content/notes/Projects/New.md: nobody posted that"]
        );

        site.files().publish_post(POST, &post);
        assert_eq!(site.fetch_posts().await, [""; 0]);
        let rendered = site.get(page).await;
        assert!(rendered.text.unwrap().contains("A new post"));
        // Both posts bring the picture of their author, which is the same file.
        assert_eq!(report(&site).await, [""; 0]);

        // With nothing to fetch, nothing counts as changed.
        let revision = site.engine().revision();
        assert_eq!(site.fetch_posts().await, [""; 0]);
        assert_eq!(site.engine().revision(), revision);
    }

    /// Fetching would never replace an archive, so these are errors of the site instead.
    #[tokio::test(flavor = "multi_thread")]
    async fn only_posts_without_an_archive_are_fetched() {
        let archive = Path::new("content/notes/Projects/_bluesky/3abcxyz");
        let mistakes: [&dyn Fn(&TestSite); 3] = [
            &|site| {
                let embed = "<!-- more -->\n\n<BlueskyPost post=\"https://example.com/\" />";
                site.save("content/notes/A.md", embed);
            },
            &|site| _ = site.save(archive.join("post.json"), "{"),
            &|site| _ = site.remove(archive.join("poster.png")),
        ];
        for mistake in mistakes {
            let site = TestSite::fixture();
            mistake(&site);
            assert_eq!(site.fetch_posts().await, [""; 0]);
            let errors = report(&site).await;
            assert_eq!(errors.len(), 1, "{errors:#?}");
        }
    }

    /// Neither of these pages is at the path of its document.
    #[tokio::test(flavor = "multi_thread")]
    async fn media_of_embeds_is_where_every_page_looks_for_it() {
        let site = TestSite::fixture();
        for file in ["post.json", "image-0.png", "poster.png"] {
            let archive = Path::new("_bluesky/3abcxyz").join(file);
            let bytes = site
                .files()
                .disk
                .read(&Path::new("content/notes/Projects").join(&archive));
            site.save(Path::new("content").join(archive), bytes.unwrap());
        }
        for (path, page, directory) in [
            ("content/about.md", Page::Front, ""),
            ("content/credits.md", Page::Document(document("content/credits.md")), "credits"),
        ] {
            let text = site.files().text(path);
            let post = "https://bsky.app/profile/example.test/post/3abcxyz";
            site.save(
                path,
                format!("{text}\n\n<BlueskyPost post=\"{post}\" />\n"),
            );
            let html = site.get(page.clone()).await.text.unwrap();
            assert_eq!(problems(&site, page).await, [""; 0]);
            assert!(html.contains("\"_bluesky/3abcxyz/image-0.png"));
            let image = Path::new(directory).join("_bluesky/3abcxyz/image-0.png");
            let file = Output::File("content/_bluesky/3abcxyz/image-0.png".into());
            assert_eq!(site.get(outputs()).await.get(&image), Some(&file));
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn media_of_embeds_stays_in_its_place() {
        let site = TestSite::fixture();
        let poster = "_bluesky/3abcxyz/poster.png";
        let output = Path::new("notes/projects").join(poster);
        let file = Output::File(Path::new("content/notes/Projects").join(poster));
        assert_eq!(site.get(outputs()).await[&output], file);

        let archive = "content/notes/Projects/_bluesky/3abcxyz/post.json";
        let post = site.files().text(archive);
        let image = "_bluesky/3abcxyz/image-0.png";
        // Out of the content, only out of the archive, and into another post's.
        for elsewhere in [
            "../../../tags.toml",
            "Engine.md",
            "_bluesky/3other/image-0.png",
        ] {
            site.save(archive, post.replace(image, elsewhere));
            let outputs = site.get(outputs()).await;
            assert!(!outputs.contains_key(Path::new("notes/projects").join(image).as_path()));
            let tags = Output::File("content/tags.toml".into());
            assert!(outputs.values().all(|output| *output != tags));
            let page = Page::Document(document("content/notes/Projects/index.md"));
            assert_eq!(site.get(page).await.text, None, "{elsewhere}");
        }
    }
}
