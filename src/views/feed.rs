//! The RSS feed of a section.

use std::sync::Arc;

use chrono::{DateTime, Utc};
use futures_util::future::join_all;
use paxhtml::bumpalo::Bump;
use paxsite_content::{
    CONFIG, DocumentFile, SectionId, Summary, description, document_summary, posts::posts,
};
use paxsite_engine::Cx;

use super::tree::{Origin, Text, prepare};
use crate::site::route::{Asset, absolute};

pub struct Item {
    pub summary: Arc<Summary>,
    /// What comes before the separator.
    pub description: Text,
}

impl Item {
    /// A feed never has drafts, even on a site with them.
    pub async fn load_all(cx: &Cx, section: SectionId) -> Vec<Self> {
        let posts = cx.get(posts(section)).await;
        let items = join_all(posts.iter().map(|post| Self::load(cx, post))).await;
        items.into_iter().flatten().collect()
    }

    async fn load(cx: &Cx, post: &DocumentFile) -> Option<Self> {
        let summary = cx.get(document_summary(post)).await;
        if summary.draft {
            return None;
        }
        let description = cx.get(description(post)).await;
        Some(Self {
            description: prepare(cx, &description, Origin::feed(post.path())).await,
            summary,
        })
    }
}

pub fn feed(section: SectionId, items: &[Item], generation_date: DateTime<Utc>) -> String {
    let atom_ext = rss::extension::atom::AtomExtensionBuilder::default()
        .link(rss::extension::atom::Link {
            rel: "self".into(),
            href: absolute(&Asset::Feed(section).url()),
            mime_type: Some("application/rss+xml".to_string()),
            ..Default::default()
        })
        .build();
    let items = items.iter().map(build_item);
    let channel = rss::ChannelBuilder::default()
        .title(format!("{} [{}]", CONFIG.name, section.name))
        .link(CONFIG.base_url)
        .atom_ext(atom_ext)
        .description(section.feed.clone().unwrap_or_default())
        .language(CONFIG.language.to_string())
        .last_build_date(generation_date.to_rfc2822())
        .generator("paxsite".to_string())
        .items(items.collect::<Vec<_>>())
        .build();

    let xml = channel
        .pretty_write_to(Vec::new(), b' ', 2)
        .expect("writing to memory succeeds");
    String::from_utf8(xml).expect("the feed is made of strings")
}

// --- Private implementation details ---

fn build_item(item: &Item) -> rss::Item {
    let summary = &item.summary;
    let url = absolute(&summary.url_path());
    let bump = Bump::new();
    let description = paxhtml::Document::new(&bump, [item.description.blocks(&bump)])
        .write_to_string()
        .expect("writing to memory succeeds");

    let guid = rss::GuidBuilder::default()
        .value(url.clone())
        .permalink(false)
        .build();
    rss::ItemBuilder::default()
        .title(summary.title.clone())
        .link(url)
        .guid(guid)
        .description(description)
        .author(CONFIG.author.to_string())
        .pub_date(summary.datetime.to_rfc2822())
        .build()
}
