//! Documents: their text, their Markdown, and small facts about it that rarely change when
//! the rest does.

use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
};

use paxsite_content::{
    Location, Source, is_document_asset,
    md::{Component, Node},
};
use paxsite_engine::{Cx, Level, Query};

use super::{Dir, EntryKind, files::Text};
use crate::{markdown, views::data::Body};

/// What a document's file says, or why it can't be read.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Raw(pub PathBuf);

impl Query for Raw {
    type Output = Result<Source, String>;
    const LEVEL: Level = Level::above(&[Text::LEVEL]);

    async fn run(self, cx: Cx<Self>) -> Self::Output {
        let location = Location::of(&self.0).ok_or("no document can be here")?;
        let text = cx.get(Text(self.0)).await;
        let text = text.as_ref().as_ref()?;
        Source::parse(text, &location).map_err(|e| format!("{e:#}"))
    }
}

/// A document's Markdown. Empty if it can't be read, or only redirects.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct DocumentBody(pub PathBuf);

impl Query for DocumentBody {
    type Output = Body;
    const LEVEL: Level = Level::above(&[Raw::LEVEL]);

    async fn run(self, cx: Cx<Self>) -> Self::Output {
        match &*cx.get(Raw(self.0)).await {
            Ok(Source::Document(document)) => Body::parse(
                &document.description_raw,
                document.rest_of_content_raw.as_deref(),
            ),
            _ => Body::parse("", None),
        }
    }
}

/// A document's Markdown before the separator, which is all that a feed shows of it.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Description(pub PathBuf);

impl Query for Description {
    type Output = Node;
    const LEVEL: Level = Level::above(&[DocumentBody::LEVEL]);

    async fn run(self, cx: Cx<Self>) -> Self::Output {
        cx.get(DocumentBody(self.0)).await.description.clone()
    }
}

/// The fragments that links to a document can have, or `None` if it can't be read.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Anchors(pub PathBuf);

impl Query for Anchors {
    type Output = Option<BTreeSet<String>>;
    const LEVEL: Level = Level::above(&[Raw::LEVEL, DocumentBody::LEVEL]);

    async fn run(self, cx: Cx<Self>) -> Self::Output {
        cx.get(Raw(self.0.clone())).await.as_ref().as_ref().ok()?;
        let body = cx.get(DocumentBody(self.0)).await;
        Some(markdown::Anchors::of(&body.root).into_all().collect())
    }
}

/// The URL of every link in a document, as it is written.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Links(pub PathBuf);

impl Query for Links {
    type Output = Vec<String>;
    const LEVEL: Level = Level::above(&[DocumentBody::LEVEL]);

    async fn run(self, cx: Cx<Self>) -> Self::Output {
        let body = cx.get(DocumentBody(self.0)).await;
        let links = body.root.descendants().filter_map(|node| match node {
            Node::Link(link) => Some(link.url.clone()),
            _ => None,
        });
        links.collect()
    }
}

/// The URLs of the Bluesky posts in a document.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Embeds(pub PathBuf);

impl Query for Embeds {
    type Output = Vec<String>;
    const LEVEL: Level = Level::above(&[DocumentBody::LEVEL]);

    async fn run(self, cx: Cx<Self>) -> Self::Output {
        let body = cx.get(DocumentBody(self.0)).await;
        let posts = components(&body.root).filter_map(|component| match component {
            Component::BlueskyPost { url } => Some(url.clone()),
            _ => None,
        });
        // Each of them once.
        BTreeSet::from_iter(posts).into_iter().collect()
    }
}

/// Whether a document shows the music library.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct UsesMusicLibrary(pub PathBuf);

impl Query for UsesMusicLibrary {
    type Output = bool;
    const LEVEL: Level = Level::above(&[DocumentBody::LEVEL]);

    async fn run(self, cx: Cx<Self>) -> Self::Output {
        let body = cx.get(DocumentBody(self.0)).await;
        components(&body.root).any(|component| *component == Component::MusicLibrary)
    }
}

/// The files beside a document that are served with it. Every note in a folder has all of the
/// folder's.
pub fn files_beside<Q: Query>(cx: &Cx<Q>, document: &Path) -> Vec<PathBuf> {
    let directory = document.parent().unwrap_or(Path::new(""));
    let entries = cx.input(Dir(directory.to_path_buf())).unwrap_or_default();
    entries
        .iter()
        .filter(|(name, kind)| **kind == EntryKind::File && is_document_asset(name))
        .map(|(name, _)| directory.join(name))
        .collect()
}

// --- Private implementation details ---

fn components(root: &Node) -> impl Iterator<Item = &Component> {
    root.descendants().filter_map(|node| match node {
        Node::Component(component) => Some(component),
        _ => None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::site::testing::TestSite;

    const NOTE: &str = "content/notes/A.md";

    #[tokio::test(flavor = "multi_thread")]
    async fn a_broken_document_is_empty_and_says_why() {
        let site = TestSite::of(&[
            ("content/blog/a/index.md", "No frontmatter."),
            ("content/notes/Old.md", "#REDIRECT=A.md\n"),
            (NOTE, "+++\nunknown = 1\n+++\n\n# Heading"),
        ]);
        let error = site.get(Raw("content/blog/a/index.md".into())).await;
        assert_eq!(
            error,
            Err("invalid markdown file: missing front matter".to_string())
        );
        let redirect = site.get(Raw("content/notes/Old.md".into())).await;
        assert_eq!(redirect, Ok(Source::Redirect("A.md".into())));

        let error = site.get(Raw(NOTE.into())).await.unwrap_err();
        assert!(error.starts_with("invalid note frontmatter: "), "{error}");
        assert_eq!(site.get(DocumentBody(NOTE.into())).await.word_count, 0);
        // Not known, rather than none.
        assert_eq!(site.get(Anchors(NOTE.into())).await, None);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn facts_are_found_anywhere_in_the_body() {
        let site = TestSite::of(&[(
            NOTE,
            "[a](b.md) text.\n\n<!-- more -->\n\n# One `two`\n\n- [c](#one-two)\n\n\
             <MusicLibrary />\n\n<BlueskyPost post=\"https://bsky.app/profile/a.test/post/1\" />",
        )]);
        assert_eq!(site.get(Links(NOTE.into())).await, ["b.md", "#one-two"]);
        assert_eq!(
            site.get(Anchors(NOTE.into())).await,
            Some(BTreeSet::from(["one-two".to_string()]))
        );
        assert!(site.get(UsesMusicLibrary(NOTE.into())).await);
        assert_eq!(
            site.get(Embeds(NOTE.into())).await,
            ["https://bsky.app/profile/a.test/post/1"]
        );
    }
}
