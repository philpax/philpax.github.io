use std::sync::Arc;

use paxhtml::bumpalo::Bump;
use paxsite_content::md::Node;

use crate::{
    Route,
    diagnostics::Diagnostics,
    markdown::MarkdownConverter,
    resolved::Needs,
    views::{ViewContextBase, data::Summary},
};

/// What a feed says of itself.
pub struct Channel {
    pub route: Route,
    pub title_suffix: &'static str,
    pub description: &'static str,
}

/// A post or an update in a feed.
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

pub fn generate(
    context: ViewContextBase<'_>,
    channel: &Channel,
    items: &[Item],
    diagnostics: &Diagnostics,
) -> String {
    let items = items
        .iter()
        .map(|item| build_item(context, item, diagnostics))
        .collect::<Vec<_>>();

    let atom_ext = rss::extension::atom::AtomExtensionBuilder::default()
        .link(rss::extension::atom::Link {
            rel: "self".into(),
            href: channel.route.abs_url(context.website_base_url),
            mime_type: Some("application/rss+xml".to_string()),
            ..Default::default()
        })
        .build();

    let rss_channel = rss::ChannelBuilder::default()
        .title(format!(
            "{} [{}]",
            context.website_name, channel.title_suffix
        ))
        .link(context.website_base_url)
        .atom_ext(atom_ext)
        .description(channel.description)
        .language("en-AU".to_string())
        .last_build_date(context.generation_date.to_rfc2822())
        .generator("paxsite".to_string())
        .items(items)
        .build();

    let xml = rss_channel
        .pretty_write_to(Vec::new(), b' ', 2)
        .expect("writing to memory succeeds");
    String::from_utf8(xml).expect("the feed is made of strings")
}

// --- Private implementation details ---

fn build_item(
    context: ViewContextBase<'_>,
    Item {
        summary,
        description,
    }: &Item,
    diagnostics: &Diagnostics,
) -> rss::Item {
    let bump = Bump::new();
    let url = format!("{}{}", context.website_base_url, summary.url_path());

    let guid = rss::GuidBuilder::default()
        .value(url.clone())
        .permalink(false)
        .build();

    let description = paxhtml::Document::new(
        &bump,
        [
            MarkdownConverter::new(context.with_bump(&bump, diagnostics), &summary.source_path)
                .with_document_base_url(url.clone())
                .with_website_base_url(context.website_base_url)
                .convert(description, None),
        ],
    )
    .write_to_string()
    .unwrap();

    rss::ItemBuilder::default()
        .title(summary.title.clone())
        .link(url)
        .guid(guid)
        .description(description)
        .author(context.website_author.to_string())
        .pub_date(summary.datetime.map(|d| d.to_rfc2822()))
        .build()
}
