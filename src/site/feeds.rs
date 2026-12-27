use paxsite_content::{
    CONFIG, SectionId, description, document_summary, generation_date, posts::posts,
};
use paxsite_engine::{Cx, query};

use super::{
    outputs::{File, Output, Rendered, TextOutput},
    resolve::resolve,
};
use crate::{
    diagnostics::Diagnostics,
    markdown,
    route::Asset,
    views::feed::{self, Item},
};

/// An RSS feed. It never has drafts, even on a site with them.
#[query]
pub async fn feed(cx: &Cx, section: SectionId) -> Rendered {
    let posts = cx.get(posts(section)).await;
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
    let xml = feed::feed(section, &items, context, date);
    Rendered::checked(cx, xml, found.take())
}

pub fn files() -> Vec<File> {
    let sections = CONFIG.sections().filter(|section| section.feed.is_some());
    let files = sections.map(|section| {
        let feed = Output::Text(TextOutput::Feed(section));
        File::new(Asset::Feed(section).output(), feed, None)
    });
    files.collect()
}
