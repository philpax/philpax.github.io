//! The RSS feeds.

use paxsite_content::DocumentType;
use paxsite_engine::{Cx, Query};

use super::{
    documents::Description,
    level,
    links::resolve,
    listings::Collection,
    pages::{Rendered, generation_date},
    summaries::DocumentSummary,
};
use crate::{
    Route,
    diagnostics::{Diagnostic, Diagnostics},
    rss::{self, Channel, Item},
    views::ViewContextBase,
};

/// The feed of the posts or of the updates. It never has drafts.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Feed(pub DocumentType);

impl Query for Feed {
    type Output = Rendered;
    const LEVEL: u32 = level::PAGE;

    async fn run(self, cx: Cx<Self>) -> Self::Output {
        let paths = cx.get(Collection(self.0)).await;
        let summaries = paths.iter().cloned().map(DocumentSummary).collect();
        let mut summaries = cx.all(summaries).await;
        summaries.retain(|summary| !summary.draft);
        let descriptions = summaries.iter().map(|s| Description(s.source_path.clone()));
        let descriptions = cx.all(descriptions.collect()).await;
        let items: Vec<_> = summaries
            .into_iter()
            .zip(descriptions)
            .map(|(summary, description)| Item {
                summary,
                description,
            })
            .collect();

        let resolved = resolve(&cx, rss::needs(&items)).await;
        let found = Diagnostics::default();
        let context = ViewContextBase::new(&resolved, generation_date(&cx));
        let xml = rss::generate(context, &channel(self.0), &items, &found);
        let diagnostics = found.take();
        let publishable = !diagnostics.iter().any(Diagnostic::is_error);
        Rendered {
            text: publishable.then_some(xml),
            diagnostics,
            ..Default::default()
        }
    }
}

// --- Private implementation details ---

fn channel(document_type: DocumentType) -> Channel {
    match document_type {
        DocumentType::Update => Channel {
            route: Route::UpdatesRss,
            title_suffix: "updates",
            description: concat!(
                "More-frequent, less-formal updates from Philpax, ",
                "your friendly neighbourhood polyglot programmer/engineer, ",
                "cursed with more projects than time."
            ),
        },
        _ => Channel {
            route: Route::BlogRss,
            title_suffix: "blog",
            description: paxsite_content::CONFIG.description,
        },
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
        let feed = async || site.get(Feed(DocumentType::Blog)).await.text.unwrap();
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
        let feed = site.get(Feed(DocumentType::Blog)).await.text.unwrap();
        assert!(!feed.contains("<item>"), "{feed}");
    }
}
