//! The RSS feed of a stream.

use std::sync::Arc;

use chrono::{DateTime, Utc};
use paxhtml::bumpalo::Bump;
use paxsite_content::{CONFIG, Stream, md::Node};

use super::{ViewContext, data::Summary};
use crate::{
    diagnostics::Diagnostics,
    markdown::MarkdownConverter,
    resolved::{Needs, Resolved},
    route::{Asset, absolute},
};

/// A post in a feed.
pub struct Item {
    pub summary: Arc<Summary>,
    /// The Markdown before the separator.
    pub description: Arc<Node>,
}

/// Lists what the descriptions of `items` refer to.
pub fn needs(items: &[Item]) -> Needs {
    let mut needs = Needs::default();
    for item in items {
        needs.add(&item.description, &item.summary.source_path);
    }
    needs
}

/// The XML of the feed of `stream`.
pub fn feed(
    stream: Stream,
    items: &[Item],
    resolved: &Resolved,
    generation_date: DateTime<Utc>,
    diagnostics: &Diagnostics,
) -> String {
    let (name, description) = match stream {
        Stream::Blog => ("blog", CONFIG.description),
        Stream::Updates => (
            "updates",
            concat!(
                "More-frequent, less-formal updates from Philpax, ",
                "your friendly neighbourhood polyglot programmer/engineer, ",
                "cursed with more projects than time."
            ),
        ),
    };
    let atom_ext = rss::extension::atom::AtomExtensionBuilder::default()
        .link(rss::extension::atom::Link {
            rel: "self".into(),
            href: absolute(&Asset::Feed(stream).url()),
            mime_type: Some("application/rss+xml".to_string()),
            ..Default::default()
        })
        .build();
    let items = items.iter().map(|item| {
        let bump = Bump::new();
        let context = ViewContext {
            bump: &bump,
            diagnostics,
            resolved,
            generation_date,
        };
        build_item(context, item)
    });
    let channel = rss::ChannelBuilder::default()
        .title(format!("{} [{name}]", CONFIG.name))
        .link(CONFIG.base_url)
        .atom_ext(atom_ext)
        .description(description)
        .language("en-AU".to_string())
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

fn build_item(context: ViewContext, item: &Item) -> rss::Item {
    let summary = &item.summary;
    let url = absolute(&summary.url_path());
    let description = MarkdownConverter::new(context, &summary.source_path)
        .with_document_base_url(url.clone())
        .with_website_base_url(CONFIG.base_url)
        .convert(&item.description, None);
    let description = paxhtml::Document::new(context.bump, [description])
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
        .pub_date(summary.datetime.map(|date| date.to_rfc2822()))
        .build()
}
