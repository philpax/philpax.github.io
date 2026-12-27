use paxsite_content::Stream;
use paxsite_engine::{Cx, query};

use super::{
    context::generation_date,
    documents::description,
    outputs::{File, Output, Rendered, TextOutput},
    posts::posts,
    resolve::resolve,
    summaries::document_summary,
};
use crate::{
    diagnostics::Diagnostics,
    markdown,
    route::Asset,
    views::feed::{self, Item},
};

/// An RSS feed. It never has drafts, even on a site with them.
#[query]
pub async fn feed(cx: &Cx, stream: Stream) -> Rendered {
    let posts = cx.get(posts(stream)).await;
    let summaries = cx.all(posts.iter().map(document_summary)).await;
    let posts = posts.iter().zip(summaries);
    let posts: Vec<_> = posts.filter(|(_, summary)| !summary.draft).collect();
    let descriptions = posts.iter().map(|(post, _)| description(*post));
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

    let (resolved, date) = futures_util::join!(resolve(cx, &items), generation_date(cx));
    let found = Diagnostics::default();
    let context = markdown::Context {
        diagnostics: &found,
        resolved: &resolved,
    };
    let xml = feed::feed(stream, &items, context, date);
    Rendered::checked(cx, xml, found.take())
}

pub fn files() -> Vec<File> {
    let file = |stream| {
        let feed = Output::Text(TextOutput::Feed(stream));
        File::new(Asset::Feed(stream).output(), feed, None)
    };
    Stream::ALL.map(file).to_vec()
}
