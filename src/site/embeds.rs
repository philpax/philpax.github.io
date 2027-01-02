//! The files of the Bluesky posts that documents embed.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

use paxsite_atproto::bluesky::{Embed, bluesky_post, missing_media};
use paxsite_content::{CONTENT_DIR, DocumentFile, catalogue, components, document_body};
use paxsite_engine::{Cx, Diagnostic, query};

use super::{
    outputs::{File, Output},
    paths::OutputPath,
};
use crate::views::components::BlueskyPost;

/// The shared images, video posters and avatars of the posts that documents embed.
#[query]
pub async fn embed_media(cx: &Cx) -> Vec<File> {
    let documents = cx.get(catalogue()).await;
    let embeds = cx.all(documents.all().map(embeds)).await;
    let mut posts = BTreeMap::<_, BTreeSet<_>>::new();
    for (document, embeds) in documents.all().zip(&embeds) {
        for url in embeds.iter() {
            posts.entry(url).or_default().insert(document.path());
        }
    }
    let archives = cx
        .all(posts.keys().map(|url| bluesky_post((**url).clone())))
        .await;
    let missing = cx
        .all(posts.keys().map(|url| missing_media((**url).clone())))
        .await;
    let mut media = BTreeMap::new();
    for (((url, sources), embed), missing) in posts.into_iter().zip(archives).zip(missing) {
        let Embed::Archived(archive) = &*embed else {
            continue;
        };
        for file in missing.iter() {
            let error = format!("the archive of {url} has no {}", file.display());
            for source in &sources {
                cx.report(Diagnostic::error(*source, error.clone()));
            }
        }
        for file in archive.media() {
            if !missing.contains(&file) {
                media
                    .entry(file)
                    .or_insert_with(|| sources.first().copied());
            }
        }
    }
    media
        .into_iter()
        .map(|(file, source)| {
            let path = OutputPath::new(
                file.strip_prefix(Path::new(CONTENT_DIR))
                    .expect("archive media is in content"),
            );
            File::new(path, Output::File(file), source)
        })
        .collect()
}

// --- Private implementation details ---

/// The Bluesky posts that a document embeds.
#[query]
async fn embeds(cx: &Cx, document: DocumentFile) -> BTreeSet<String> {
    let body = cx.get(document_body(&document)).await;
    let posts = components(&body.root).filter(|component| component.name == BlueskyPost::NAME);
    // The page of the document reports a tag that is wrong.
    let posts = posts.filter_map(|component| component.read::<BlueskyPost>().ok());
    let posts = posts.map(|post| post.post);
    posts.collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::site::{
        Page, outputs, rendered_page,
        tests::{TestSite, document, problems, report},
    };

    const POST: &str = "https://bsky.app/profile/example.test/post/3new";

    /// The fixture's archived post under another name, and the page of a note that embeds it.
    fn new_embed(site: &TestSite) -> (String, Page) {
        let archive = "content/_bluesky/posts/example.test/3abcxyz/post.json";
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
        let html = site.get(rendered_page(page.clone())).await.text.unwrap();
        assert!(html.contains("has not been fetched yet"));
        assert_eq!(
            problems(&site, rendered_page(page)).await,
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
        let rendered = site.get(rendered_page(page)).await;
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
        let archive = Path::new("content/_bluesky/posts/example.test/3abcxyz");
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
        let url = "/_bluesky/posts/example.test/3abcxyz/image-0.png";
        for (path, page) in [
            ("content/about.md", Page::Front),
            (
                "content/credits.md",
                Page::Document(document("content/credits.md")),
            ),
        ] {
            let text = site.files().text(path);
            let post = "https://bsky.app/profile/example.test/post/3abcxyz";
            site.save(path, format!("{text}\n\n<BlueskyPost post=\"{post}\" />\n"));
            let html = site.get(rendered_page(page.clone())).await.text.unwrap();
            assert_eq!(problems(&site, rendered_page(page)).await, [""; 0]);
            assert!(html.contains(&format!("src=\"{url}\"")), "{html}");
        }
        let outputs = site.get(outputs()).await;
        let file = Output::File(format!("content{url}").into());
        assert_eq!(outputs.get(&OutputPath::at(url)), Some(&file));
        assert_eq!(
            outputs.values().filter(|output| **output == file).count(),
            1
        );
        assert!(!outputs.contains_key(&OutputPath::at(&format!("/credits{url}"))));
        assert!(!outputs.contains_key(&OutputPath::at(&format!("/notes/projects{url}"))));
        assert!(!outputs.contains_key(&OutputPath::at(
            "/_bluesky/posts/example.test/3abcxyz/post.json"
        )));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn media_of_embeds_stays_in_its_place() {
        let site = TestSite::fixture();
        let poster = "/_bluesky/posts/example.test/3abcxyz/poster.png";
        let output = OutputPath::at(poster);
        let file = Output::File(format!("content{poster}").into());
        assert_eq!(site.get(outputs()).await[&output], file);

        let archive = "content/_bluesky/posts/example.test/3abcxyz/post.json";
        let post = site.files().text(archive);
        let image = "/_bluesky/posts/example.test/3abcxyz/image-0.png";
        // Out of the content, only out of the archive, and into another post's.
        for elsewhere in [
            "../../../tags.toml",
            "Engine.md",
            "/_bluesky/posts/example.test/3other/image-0.png",
        ] {
            site.save(archive, post.replace(image, elsewhere));
            let outputs = site.get(outputs()).await;
            assert!(!outputs.contains_key(&OutputPath::at(image)));
            let tags = Output::File("content/tags.toml".into());
            assert!(outputs.values().all(|output| *output != tags));
            let page = Page::Document(document("content/notes/Projects/index.md"));
            assert_eq!(
                site.get(rendered_page(page)).await.text,
                None,
                "{elsewhere}"
            );
        }
    }
}
