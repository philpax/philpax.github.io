//! The RSS feed of a stream.

use std::sync::Arc;

use chrono::{DateTime, Utc};
use paxhtml::bumpalo::Bump;
use paxsite_content::{CONFIG, Stream, md::Node};

use super::data::{Gathered, Summary};
use crate::{
    markdown::{self, Mode, Needs, Origin},
    route::{Asset, absolute},
};

/// A post in a feed.
pub struct Item {
    pub summary: Arc<Summary>,
    /// The Markdown before the separator.
    pub description: Arc<Node>,
}

impl Gathered for Item {
    fn add_needs(&self, needs: &mut Needs) {
        let Self {
            summary,
            description,
        } = self;
        summary.add_needs(needs);
        needs.add(description, &summary.source_path);
    }
}

/// The XML of the feed of `stream`.
pub fn feed(
    stream: Stream,
    items: &[Item],
    context: markdown::Context,
    generation_date: DateTime<Utc>,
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
    let items = items.iter().map(|item| build_item(context, item));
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

fn build_item(context: markdown::Context, item: &Item) -> rss::Item {
    let summary = &item.summary;
    let url = absolute(&summary.url_path());
    let bump = Bump::new();
    let origin = Origin::feed(&summary.source_path);
    let description = markdown::render(&bump, context, &item.description, origin, Mode::Blocks);
    let description = paxhtml::Document::new(&bump, [description])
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
