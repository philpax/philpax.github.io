//! What documents refer to: each other, images, Bluesky posts and highlighted code.

use std::path::{Path, PathBuf};

use paxsite_content::{
    CONTENT_DIR, Location,
    bluesky::{self, BlueskyPostData, shared_asset_path},
    normalize_path,
};
use paxsite_engine::{Cx, Level, Query};

use super::{
    Dir, Settings, Stamp,
    documents::{Raw, Source},
    files::{ImageSize, Text},
    music::Music,
};
use crate::{
    previews,
    resolved::{Code, Embed, Highlighted, Needs, Reference, Resolved},
    route::Route,
    syntax::highlighter,
    views::components::PrMeta,
};

/// The URL of the page that shows the document at a path. `None` if there is no such page:
/// nothing is there, it's a draft on a site without them, or it only redirects.
///
/// A published post can't link to any of those by mistake, because the link is then broken.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct LinkTarget(pub PathBuf);

impl Query for LinkTarget {
    type Output = Option<String>;
    const LEVEL: Level = Level::above(&[Raw::LEVEL]);

    async fn run(self, cx: Cx<Self>) -> Self::Output {
        let location = Location::of(&self.0)?;
        cx.input(Stamp(self.0.clone()))?;
        match &*cx.get(Raw(self.0)).await {
            Ok(Source::Document(document)) if document.metadata.draft => {
                cx.input(Settings).filter(|settings| settings.drafts)?;
            }
            Ok(Source::Redirect(_)) => return None,
            // One that can't be read has a page, which says why.
            Ok(Source::Document(_)) | Err(_) => {}
        }
        Some(Route::of(&location).url())
    }
}

/// The document that a note redirects to, or why there is none.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct RedirectTarget(pub PathBuf);

impl Query for RedirectTarget {
    type Output = Result<Location, String>;
    const LEVEL: Level = Level::above(&[Raw::LEVEL, LinkTarget::LEVEL]);

    async fn run(self, cx: Cx<Self>) -> Self::Output {
        let Ok(Source::Redirect(target)) = &*cx.get(Raw(self.0.clone())).await else {
            return Err("it does not redirect".to_string());
        };
        if target.contains('#') {
            return Err(format!(
                "it redirects to {target:?}, but can only lead to a whole page"
            ));
        }
        let path = linked_file(&Reference {
            directory: self.0.parent().unwrap_or(Path::new("")).to_path_buf(),
            url: target.clone(),
        });
        match (
            &*cx.get(LinkTarget(path.clone())).await,
            Location::of(&path),
        ) {
            (Some(_), Some(location)) => Ok(location),
            _ => Err(format!(
                "it redirects to {target:?}, where there is no page"
            )),
        }
    }
}

/// Whether an image has smaller versions of itself: it is large, and beside a document.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct NeedsPreview(pub PathBuf);

impl Query for NeedsPreview {
    type Output = bool;
    const LEVEL: Level = Level::above(&[ImageSize::LEVEL]);

    async fn run(self, cx: Cx<Self>) -> Self::Output {
        let Some(directory) = self.0.parent() else {
            return false;
        };
        let beside = cx.input(Dir(directory.to_path_buf())).unwrap_or_default();
        let has_document =
            (beside.keys()).any(|name| Location::of(&directory.join(name)).is_some());
        has_document
            && cx
                .get(ImageSize(self.0.clone()))
                .await
                .is_some_and(previews::needs_preview)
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
        let archive = match bluesky::archive_path(directory, url) {
            Ok(archive) => archive,
            Err(e) => return Embed::Invalid(format!("{e:#}")),
        };
        if cx.input(Stamp(archive.clone())).is_none() {
            return Embed::Missing;
        }
        let text = cx.get(Text(archive)).await;
        let post = (text.as_ref().as_ref())
            .map_err(Clone::clone)
            .and_then(|text| serde_json::from_str(text).map_err(|e| e.to_string()));
        match post {
            Ok(post) if !names_are_safe(&post, directory, url) => {
                Embed::Invalid("its archive names a file somewhere else".to_string())
            }
            Ok(post) => Embed::Archived(Box::new(post)),
            Err(error) => Embed::Invalid(format!("can't read its archive: {error}")),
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
        let media = post.local_asset_filenames();
        let mut files: Vec<_> = media.map(|name| self.0.directory.join(name)).collect();
        files.extend(avatar_path(post).map(|avatar| Path::new(CONTENT_DIR).join(avatar)));
        files.retain(|file| cx.input(Stamp(file.clone())).is_none());
        files
    }
}

/// The picture of a post's author, which every post by them shares, from the root of the output
/// and of `content/` alike.
pub fn avatar_path(post: &BlueskyPostData) -> Option<PathBuf> {
    let name = post.author_avatar_filename.as_deref()?;
    shared_asset_path(Path::new(""), name).ok()
}

/// Highlights a piece of code. Most of the time a page takes goes into this, so each piece is
/// done on its own, and only once.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Highlight(pub Code);

impl Query for Highlight {
    type Output = Highlighted;

    async fn run(self, _cx: Cx<Self>) -> Self::Output {
        highlighter().highlight(&self.0.grammar, &self.0.source)
    }
}

/// Reads a `<PrMeta>` tag. A post can have dozens, and parsing them would take a quarter of the
/// time it does to render one.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct PrMetaTag(pub String);

impl Query for PrMetaTag {
    type Output = Option<PrMeta>;

    async fn run(self, _cx: Cx<Self>) -> Self::Output {
        PrMeta::parse(&self.0)
    }
}

/// What [`resolve`] reads, for the queries that call it.
pub const RESOLVE_LEVEL: Level = Level::above(&[
    LinkTarget::LEVEL,
    NeedsPreview::LEVEL,
    BlueskyPost::LEVEL,
    Highlight::LEVEL,
    PrMetaTag::LEVEL,
    Music::LEVEL,
]);

/// Looks up everything that some Markdown refers to.
pub async fn resolve<Q: Query>(cx: &Cx<Q>, needs: Needs) -> Resolved {
    let mut resolved = Resolved::default();

    let links: Vec<_> = needs.links.into_iter().collect();
    let targets = links.iter().map(|link| LinkTarget(linked_file(link)));
    let targets = cx.all(targets).await;
    for (link, target) in links.into_iter().zip(targets) {
        let url = target.as_ref().as_ref().map(|page| {
            let fragment = link.url.split_once('#').map(|(_, fragment)| fragment);
            fragment.map_or_else(|| page.clone(), |fragment| format!("{page}#{fragment}"))
        });
        resolved.links.insert(link, url);
    }

    let images: Vec<_> = needs.images.into_iter().collect();
    let previews = images.iter().map(|image| NeedsPreview(linked_file(image)));
    let previews = cx.all(previews).await;
    for (image, has_preview) in images.into_iter().zip(previews) {
        resolved.previews.insert(image, *has_preview);
    }

    let embeds: Vec<_> = needs.embeds.into_iter().collect();
    let posts = cx.all(embeds.iter().cloned().map(BlueskyPost));
    for (embed, post) in embeds.iter().zip(posts.await) {
        resolved.embeds.insert(embed.clone(), post);
    }

    let code: Vec<_> = needs.code.into_iter().collect();
    let highlighted = cx.all(code.iter().cloned().map(Highlight));
    for (code, html) in code.iter().zip(highlighted.await) {
        resolved.insert_code(code.clone(), html);
    }

    let tags: Vec<_> = needs.pr_metas.into_iter().collect();
    let metas = cx.all(tags.iter().cloned().map(PrMetaTag)).await;
    resolved.pr_metas = tags.into_iter().zip(metas).collect();

    if needs.music_library {
        resolved.music_library = Some(cx.get(Music).await.as_ref().clone().ok());
    }
    resolved
}

/// The file that a relative URL leads to, from the site root.
pub fn linked_file(reference: &Reference) -> PathBuf {
    let path = reference.url.split('#').next().unwrap_or_default();
    normalize_path(&reference.directory.join(Path::new(path)))
}

// --- Private implementation details ---

/// Whether every file of a post is where an archive keeps its files.
fn names_are_safe(post: &BlueskyPostData, directory: &Path, url: &str) -> bool {
    let archive = bluesky::archive_path(directory, url).ok();
    let archive = archive.as_deref().and_then(Path::parent);
    let mut media = post
        .local_asset_filenames()
        .map(|name| directory.join(name));
    media.all(|file| file.parent() == archive && file.file_name().is_some())
        && (post.author_avatar_filename.is_none() || avatar_path(post).is_some())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::site::{
        Io as _,
        testing::{TestSite, settings},
    };

    #[tokio::test(flavor = "multi_thread")]
    async fn links_lead_to_pages_that_are_published() {
        let site = TestSite::fixture();
        let target = async |path: &str| site.get(LinkTarget(path.into())).await;
        for (path, url) in [
            // Shown on the front page.
            ("content/about.md", Some("/")),
            ("content/notes/index.md", Some("/notes/")),
            (
                "content/notes/Projects/Engine.md",
                Some("/notes/projects/engine/"),
            ),
            (
                "content/blog/unfinished/index.md",
                Some("/blog/unfinished/"),
            ),
            // A redirect, no file at all, and a file that is no document.
            ("content/notes/Projects/Motor.md", None),
            ("content/notes/Projects/Gone.md", None),
            ("content/tags.toml", None),
        ] {
            assert_eq!(target(path).await.as_deref(), url, "{path}");
        }
        site.engine()
            .edit(|edit| edit.set(Settings, settings(false)));
        assert_eq!(target("content/blog/unfinished/index.md").await, None);

        site.save("content/notes/Projects/Engine.md", "+++\nnonsense\n+++\n");
        assert!(target("content/notes/Projects/Engine.md").await.is_some());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn only_large_images_beside_documents_have_previews() {
        let site = TestSite::fixture();
        let wide = site
            .io()
            .read(Path::new("content/blog/first-post/wide.png"))
            .unwrap();
        site.save("content/blog/first-post/nested/wide.png", wide);
        for (path, expected) in [
            ("content/blog/first-post/wide.png", true),
            ("content/blog/first-post/small.png", false),
            ("content/blog/first-post/clip.mp4", false),
            ("content/blog/first-post/gone.png", false),
            // Not served, so its previews would not be either.
            ("content/blog/first-post/nested/wide.png", false),
        ] {
            assert_eq!(
                site.get(NeedsPreview(path.into())).await,
                expected,
                "{path}"
            );
        }
    }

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
}
