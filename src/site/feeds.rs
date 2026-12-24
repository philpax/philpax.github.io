//! The RSS feeds.

use paxsite_content::Stream;
use paxsite_engine::{Cx, Level, Query};

use super::{
    documents::Description,
    links::{RESOLVE_LEVEL, resolve},
    listings::Collection,
    pages::{Rendered, generation_date},
    summaries::DocumentSummary,
};
use crate::{
    diagnostics::{Diagnostic, Diagnostics},
    markdown,
    views::feed::{self, Item},
};

/// The feed of a stream. It never has drafts.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Feed(pub Stream);

impl Query for Feed {
    type Output = Rendered;
    const LEVEL: Level = Level::above(&[
        Collection::LEVEL,
        DocumentSummary::LEVEL,
        Description::LEVEL,
        RESOLVE_LEVEL,
    ]);

    async fn run(self, cx: Cx<Self>) -> Self::Output {
        let paths = cx.get(Collection(self.0)).await;
        let mut summaries = cx.all(paths.iter().cloned().map(DocumentSummary)).await;
        summaries.retain(|summary| !summary.draft);
        let descriptions = summaries.iter().map(|s| Description(s.source_path.clone()));
        let descriptions = cx.all(descriptions).await;
        let items: Vec<_> = summaries
            .into_iter()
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
        let diagnostics = found.take();
        let publishable = !diagnostics.iter().any(Diagnostic::is_error);
        Rendered {
            text: publishable.then_some(xml),
            diagnostics,
            ..Default::default()
        }
    }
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
        assert!(!site.ran().contains(&"Feed(Blog)".to_string()));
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
