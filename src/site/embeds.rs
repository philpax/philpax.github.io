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
    catalogue::Catalogue,
    documents::{DocumentBody, DocumentFile, components},
    files::Text,
    inputs::Stamp,
};
use crate::{
    diagnostics::Diagnostic,
    markdown::{Embed, Reference},
};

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

/// Every embedded post, with a document that embeds it.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct AllEmbeds;

impl Query for AllEmbeds {
    type Output = BTreeMap<Reference, PathBuf>;
    const LEVEL: Level = Level::above(&[Catalogue::LEVEL, Embeds::LEVEL]);

    async fn run(self, cx: Cx<Self>) -> Self::Output {
        let documents = cx.get(Catalogue).await;
        let embeds = cx.all(documents.all().cloned().map(Embeds)).await;
        let mut all = BTreeMap::new();
        for (document, posts) in documents.all().zip(embeds) {
            for post in posts.iter() {
                let document = || document.path().to_path_buf();
                all.entry(post.clone()).or_insert_with(document);
            }
        }
        all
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
        let mut files = post.media(Path::new(CONTENT_DIR), &self.0.directory);
        files.retain(|file| cx.input(Stamp(file.clone())).is_none());
        files
    }
}

/// The embedded posts without an archive, each with a document that embeds it.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct MissingPosts;

impl Query for MissingPosts {
    type Output = BTreeMap<Reference, PathBuf>;
    const LEVEL: Level = Level::above(&[AllEmbeds::LEVEL, BlueskyPost::LEVEL]);

    async fn run(self, cx: Cx<Self>) -> Self::Output {
        let embeds = cx.get(AllEmbeds).await;
        let posts = cx.all(embeds.keys().cloned().map(BlueskyPost)).await;
        let posts = embeds.iter().zip(posts);
        let missing = posts.filter(|(_, post)| **post == Embed::Missing);
        missing
            .map(|((post, document), _)| (post.clone(), document.clone()))
            .collect()
    }
}

impl Site {
    /// Fetches every embedded post that isn't archived, checks the archives of the others, and
    /// looks again at those that changed. Gives what went wrong, apart from what the graph
    /// reports by itself.
    pub async fn fetch_posts(&self, scanner: &mut Scanner) -> Result<Vec<Diagnostic>, Panicked> {
        let mut embeds = BTreeMap::clone(&*self.engine.get(AllEmbeds).await?);
        for post in embeds.keys().cloned().collect::<Vec<_>>() {
            let is_invalid = matches!(
                &*self.engine.get(BlueskyPost(post.clone())).await?,
                Embed::Invalid(_)
            );
            let missing = self.engine.get(MissingMedia(post.clone())).await?;
            if is_invalid || !missing.is_empty() {
                embeds.remove(&post);
            }
        }
        let io = Arc::clone(&self.io);
        // One after another, since posts by one author share a picture.
        let archive = move || {
            let mut files = Vec::new();
            let mut errors = Vec::new();
            for (post, document) in &embeds {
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
    use super::*;
    use crate::site::{
        Io as _, Page,
        testing::{TestSite, document, report},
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
}
