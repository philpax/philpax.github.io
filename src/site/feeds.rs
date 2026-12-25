//! The RSS feeds.

use paxsite_content::Stream;
use paxsite_engine::{Cx, Level, Query};

use super::{
    documents::Description,
    inputs::generation_date,
    outputs::{Output, Part, Rank, Rendered, TextOutput},
    posts::Posts,
    resolve::{RESOLVE_LEVEL, resolve},
    summaries::DocumentSummary,
};
use crate::{
    diagnostics::Diagnostics,
    markdown,
    route::Asset,
    views::feed::{self, Item},
};

/// The feed of a stream. It never has drafts.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Feed(pub Stream);

impl Query for Feed {
    type Output = Rendered;
    const LEVEL: Level = Level::above(&[
        Posts::LEVEL,
        DocumentSummary::LEVEL,
        Description::LEVEL,
        RESOLVE_LEVEL,
    ]);

    async fn run(self, cx: Cx<Self>) -> Self::Output {
        let posts = cx.get(Posts(self.0)).await;
        let summaries = cx.all(posts.iter().cloned().map(DocumentSummary)).await;
        let posts = posts.iter().zip(summaries);
        let posts: Vec<_> = posts.filter(|(_, summary)| !summary.draft).collect();
        let descriptions = posts.iter().map(|(post, _)| Description((*post).clone()));
        let descriptions = cx.all(descriptions).await;
        let items: Vec<_> = posts
            .into_iter()
            .map(|(_, summary)| summary)
            .zip(descriptions)
            .map(|(summary, description)| Item {
                summary,
                description,
            })
            .collect();

        let resolved = resolve(&cx, feed::needs(&items)).await;
        let found = Diagnostics::default();
        let context = markdown::Context {
            diagnostics: &found,
            resolved: &resolved,
        };
        let xml = feed::feed(self.0, &items, context, generation_date(&cx));
        Rendered::new(xml, found.take())
    }
}

/// The feed of every stream.
pub fn part() -> Part {
    let mut feeds = Part::default();
    for stream in Stream::ALL {
        let feed = Output::Text(TextOutput::Feed(stream));
        feeds.add(Asset::Feed(stream).output(), Rank::Own, feed, None);
    }
    feeds
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::site::testing::TestSite;

    const POST: &str = "content/blog/a/index.md";

    fn post(more: &str, description: &str, rest: &str) -> String {
        format!(
            "+++\ntitle = \"A\"\ndatetime = 2025-01-01T00:00:00Z\n{more}\n+++\n\
             {description}\n\n<!-- more -->\n\n{rest}"
        )
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn only_edits_to_what_a_feed_shows_write_it_again() {
        let site = TestSite::of(&[(POST, &post("", "Before.", "Rest."))]);
        // Otherwise each edit gives it a new date.
        site.io().commit(1);
        site.rescan_head();
        let feed = async || site.get(Feed(Stream::Blog)).await.text.unwrap();
        assert!(feed().await.contains("Before."));
        site.ran();

        site.save(POST, post("", "Before.", "Another rest."));
        feed().await;
        assert!(site.ran().of::<Feed>().is_empty());
        site.save(POST, post("", "After.", "Another rest."));
        assert!(feed().await.contains("After."));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn drafts_are_left_out() {
        let site = TestSite::of(&[(POST, &post("draft = true", "Text.", ""))]);
        let feed = site.get(Feed(Stream::Blog)).await.text.unwrap();
        assert!(!feed.contains("<item>"), "{feed}");
    }
}
