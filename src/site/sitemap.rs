//! What crawlers read: the list of the site's pages, and which files they may visit.

use std::{collections::BTreeSet, fmt::Write as _};

use chrono::{DateTime, Utc};
use futures_util::future::join_all;
use paxsite_content::document_summary;
use paxsite_engine::{Cx, query};
use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};

use super::{
    outputs::{File, Output, Page, Rendered, TextOutput, outputs},
    paths::OutputPath,
    route::{Asset, absolute},
};

/// The sitemap: every page but drafts, and those that only lead to another.
#[query]
pub async fn sitemap(cx: &Cx) -> Rendered {
    let outputs = cx.get(outputs()).await;
    let entries = outputs
        .iter()
        .map(|(path, output)| Entry::load(cx, path, output));
    let entries: Vec<_> = join_all(entries).await.into_iter().flatten().collect();
    Rendered::new(xml(&entries), BTreeSet::new())
}

pub fn files() -> Vec<File> {
    let robots = format!(
        "User-agent: *\nAllow: /\n\nSitemap: {}\n",
        absolute(&Asset::Sitemap.url())
    );
    let file = |asset: Asset, text| File::new(asset.output(), Output::Text(text), None);
    vec![
        file(Asset::Sitemap, TextOutput::Sitemap),
        file(Asset::Robots, TextOutput::Fixed(robots)),
    ]
}

// --- Private implementation details ---

struct Entry {
    url: String,
    /// Only of a note: when a post was last changed isn't known.
    last_modified: Option<DateTime<Utc>>,
}

impl Entry {
    /// `None` if search engines shouldn't list it.
    async fn load(cx: &Cx, path: &OutputPath, output: &Output) -> Option<Self> {
        let page = match output {
            Output::Text(TextOutput::Page(page)) => page,
            // A page that is published as it is.
            Output::File(_) => {
                let url = path.to_string();
                return url.ends_with('/').then(|| Self {
                    url: absolute(&url),
                    last_modified: None,
                });
            }
            Output::Text(_) | Output::Made(_) => return None,
        };
        let url = page.route()?.canonical_url()?;
        let last_modified = match page {
            Page::Document(document) => {
                let summary = cx.get(document_summary(document)).await;
                if summary.draft {
                    return None;
                }
                summary.last_modified
            }
            _ => None,
        };
        Some(Self { url, last_modified })
    }
}

/// What a URL can have as it is. Nothing that XML would need escaped is among it.
const ESCAPED: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b':')
    .remove(b'/')
    .remove(b'-')
    .remove(b'.')
    .remove(b'_')
    .remove(b'~');

fn xml(entries: &[Entry]) -> String {
    let mut xml = String::from(concat!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n",
        "<urlset xmlns=\"http://www.sitemaps.org/schemas/sitemap/0.9\">\n",
    ));
    for entry in entries {
        let url = utf8_percent_encode(&entry.url, ESCAPED);
        let last_modified = entry.last_modified.map_or_else(String::new, |date| {
            format!("<lastmod>{}</lastmod>", date.date_naive())
        });
        writeln!(xml, "  <url><loc>{url}</loc>{last_modified}</url>")
            .expect("writing to memory succeeds");
    }
    xml.push_str("</urlset>\n");
    xml
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::site::tests::{TestSite, post};

    #[tokio::test(flavor = "multi_thread")]
    async fn only_pages_worth_finding_are_listed() {
        let site = TestSite::fixture();
        site.save("content/blog/new/index.md", post("New", 1, ""));
        site.save(
            "content/blog/draft/index.md",
            post("Draft", 1, "draft = true"),
        );
        site.save("static/a & b/index.html", "A page of its own.");
        let sitemap = site.get(sitemap()).await.text.unwrap();
        let lists = |url: &str| sitemap.contains(&format!("<loc>https://philpax.me{url}</loc>"));
        for url in [
            "/",
            "/blog/",
            "/blog/new/",
            "/tags/news/",
            "/notes/projects/engine/",
            "/a%20%26%20b/",
        ] {
            assert!(lists(url), "{url} is missing:\n{sitemap}");
        }
        for url in ["/blog/draft/", "/about/", "/404.html", "/styles.css"] {
            assert!(!lists(url), "{url} is listed:\n{sitemap}");
        }
    }
}
