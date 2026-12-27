//! The RSS feeds.

use std::collections::BTreeSet;

use paxsite_content::{CONFIG, SectionId, generation_date};
use paxsite_engine::{Cx, query};

use super::{
    outputs::{File, Output, Rendered, TextOutput},
    route::Asset,
};
use crate::views::feed::{self, Item};

/// The RSS feed of a section.
#[query]
pub async fn feed(cx: &Cx, section: SectionId) -> Rendered {
    let (items, date) = futures_util::join!(Item::load_all(cx, section), generation_date(cx));
    let xml = feed::feed(section, &items, date);
    Rendered::new(xml, BTreeSet::new()).unless_errors(cx)
}

pub fn files() -> Vec<File> {
    let sections = CONFIG.sections().filter(|section| section.feed.is_some());
    let files = sections.map(|section| {
        let feed = Output::Text(TextOutput::Feed(section));
        File::new(Asset::Feed(section).output(), feed, None)
    });
    files.collect()
}
