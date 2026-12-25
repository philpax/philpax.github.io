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

/// An RSS feed. It never has drafts, even on a site with them.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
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

        let resolved = resolve(&cx, &items).await;
        let found = Diagnostics::default();
        let context = markdown::Context {
            diagnostics: &found,
            resolved: &resolved,
        };
        let xml = feed::feed(self.0, &items, context, generation_date(&cx));
        Rendered::new(xml, found.take())
    }
}

pub fn part() -> Part {
    let mut feeds = Part::default();
    for stream in Stream::ALL {
        let feed = Output::Text(TextOutput::Feed(stream));
        feeds.add(Asset::Feed(stream).output(), Rank::Own, feed, None);
    }
    feeds
}
