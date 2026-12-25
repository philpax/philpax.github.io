//! The images that stand for pages where they are shared: which page has which.

use std::sync::Arc;

use chrono::{DateTime, Utc};
use paxsite_content::{CONFIG, HERO_IMAGE, SitePage, Stream, md::plain_text};
use paxsite_engine::{Cx, Level, Query};

use super::{
    documents::DocumentFile,
    files::{Dates, SOURCES_LEVEL, Text, sources},
    inputs::Dir,
    outputs::{Output, Page, Part, Rank},
    pages::Pages,
    summaries::DocumentSummary,
    tags::TagDescription,
};
use crate::{
    diagnostics::Diagnostic,
    icon,
    og_image::{self, Card, Colours, Og, Style, Theme, Title},
    section::Section,
    styles,
    views::{data::Summary, not_found},
};

/// The image of every page. There are none if they can't be drawn.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Cards;

impl Query for Cards {
    type Output = Part;
    const LEVEL: Level = Level::above(&[Text::LEVEL, SOURCES_LEVEL, Pages::LEVEL, PageCard::LEVEL]);

    async fn run(self, cx: Cx<Self>) -> Self::Output {
        let mut images = Part::default();
        let tokens = cx.get(Text(styles::tokens_path())).await;
        let look = (tokens.as_ref().as_ref())
            .map_err(Clone::clone)
            .and_then(|tokens| Look::parse(tokens).map_err(|error| format!("{error:#}")));
        let look = match look {
            Ok(look) => look,
            Err(error) => {
                images.gap(Diagnostic::error(styles::tokens_path(), error));
                return images;
            }
        };
        let style = Arc::new(Style {
            author: CONFIG.author.to_string(),
            theme: look.theme,
            icon: sources(&cx, vec![icon::SOURCE.into()]).await.remove(0),
            fonts: sources(&cx, og_image::font_paths()).await,
        });

        let pages = cx.get(Pages).await;
        let cards = cx.all(pages.values().cloned().map(PageCard)).await;
        for (page, card) in pages.values().zip(cards) {
            let (Some(route), Some(card)) = (page.route(), Option::clone(&card)) else {
                continue;
            };
            let source = match page {
                Page::Document(document) => Some(document.path()),
                _ => None,
            };
            let url = route.preview_url();
            // Outside the sections, a page has the colours of the blog.
            let section = route.section().unwrap_or(Section::Stream(Stream::Blog));
            let (_, colours) = (look.sections.iter())
                .find(|(other, _)| *other == section)
                .expect("each section has colours");
            let path = url.trim_start_matches('/').into();
            let og = Og::new(&url, card, Arc::clone(colours), Arc::clone(&style));
            images.add(path, Rank::Own, Output::made(og), source);
        }
        images
    }
}

// --- Private implementation details ---

struct Look {
    theme: Theme,
    sections: Vec<(Section, Arc<Colours>)>,
}

impl Look {
    fn parse(tokens: &str) -> anyhow::Result<Self> {
        let sections = Section::ALL.into_iter().map(|section| {
            let colours = Colours::parse(tokens, section.token())?;
            Ok((section, Arc::new(colours)))
        });
        Ok(Self {
            theme: Theme::parse(tokens)?,
            sections: sections.collect::<anyhow::Result<_>>()?,
        })
    }
}

/// What is on the image of a page. `None` only for one that leads to another, whose image it has.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct PageCard(Page);

impl Query for PageCard {
    type Output = Option<Card>;
    const LEVEL: Level = Level::above(&[
        DocumentSummary::LEVEL,
        TagDescription::LEVEL,
        Dates::LEVEL,
        SOURCES_LEVEL,
    ]);

    async fn run(self, cx: Cx<Self>) -> Self::Output {
        let titled = |text: &str, subtitle: Option<&str>| {
            Card::Title(Title {
                text: text.to_string(),
                subtitle: subtitle.map(ToString::to_string),
                ..Default::default()
            })
        };
        let index = |section: Section| titled(section.name(), section.lede());
        Some(match self.0 {
            Page::Front => Card::Wordmark,
            Page::Stream(stream) => index(Section::Stream(stream)),
            Page::Tags => index(Section::Tags),
            Page::Tag(tag) => {
                let description = cx.get(TagDescription(tag.clone())).await;
                Card::Title(Title {
                    text: tag,
                    label: Some(Section::Tags.name()),
                    prefix: Some("#"),
                    subtitle: Option::as_ref(&description).map(plain_text),
                    ..Default::default()
                })
            }
            Page::Document(document) => document_card(&cx, document).await,
            Page::Credits => {
                let credits = DocumentFile::of_page(SitePage::Credits);
                let credits = cx.get(DocumentSummary(credits)).await;
                titled(&credits.title, Section::Credits.lede())
            }
            Page::NotFound => titled(not_found::TITLE, Some(not_found::LEDE)),
            Page::Moved(_) => return None,
        })
    }
}

/// The card of a post, an update or a note.
async fn document_card<Q: Query>(cx: &Cx<Q>, document: DocumentFile) -> Card {
    let summary = cx.get(DocumentSummary(document.clone())).await;
    let directory = document.directory();
    let beside = cx.input(Dir(directory.to_path_buf())).unwrap_or_default();
    let hero = match beside.contains_key(HERO_IMAGE) {
        true => sources(cx, vec![directory.join(HERO_IMAGE)]).await.pop(),
        false => None,
    };
    let last_modified = match summary.last_modified {
        Some(last_modified) => last_modified,
        None => {
            let dates = cx.get(Dates(document.path().to_path_buf()));
            dates.await.last_commit
        }
    };
    Card::Title(Title {
        text: summary.title.clone(),
        label: document.route().section().map(Section::name),
        subtitle: Some(dates(&summary, last_modified)),
        hero,
        ..Default::default()
    })
}

/// When a document was published, and when it was last changed if that was on a later day.
fn dates(summary: &Summary, last_modified: DateTime<Utc>) -> String {
    let published = summary.datetime;
    let day = |date: DateTime<Utc>| date.format("%Y-%m-%d").to_string();
    match last_modified.date_naive() == published.date_naive() {
        true => day(published),
        false => format!("{} · updated {}", day(published), day(last_modified)),
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;
    use crate::site::{Outputs, testing::TestSite};

    /// Each view names the image by itself.
    #[tokio::test(flavor = "multi_thread")]
    async fn the_image_that_a_page_names_is_there() {
        let site = TestSite::fixture();
        let outputs = site.get(Outputs).await;
        for (path, page) in site.get(Pages).await {
            let html = site.get(page).await.text.unwrap();
            let named = html.split("<meta property=\"og:image\" content=\"").nth(1);
            let url = named.expect("each page names one").split('"').next();
            let image = url.unwrap().strip_prefix(CONFIG.base_url).unwrap();
            let image = Path::new(image.trim_start_matches('/'));
            assert!(outputs.contains_key(image), "{path:?}: {image:?}");
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn only_images_that_show_something_new_are_drawn_again() {
        const POST: &str = "content/blog/first-post/index.md";
        let site = TestSite::fixture();
        let changed = async |change: &dyn Fn()| -> Vec<String> {
            let before = site.get(Cards).await;
            change();
            let after = site.get(Cards).await;
            let paths = |cards: &Part| cards.outputs().map(|(path, _)| path.clone()).collect();
            let paths: [Vec<_>; 2] = [&before, &after].map(paths);
            assert_eq!(paths[0], paths[1]);
            let changed = before.outputs().zip(after.outputs());
            changed
                .filter(|(before, after)| before != after)
                .map(|(_, (path, _))| path.display().to_string())
                .collect()
        };
        let text = site.io().text(POST);
        let edited = text.clone() + "\n\nMore.\n";
        assert_eq!(changed(&|| site.save(POST, &edited)).await, [""; 0]);
        let retitled = text.replacen("The first post", "The very first post", 1);
        assert_eq!(
            changed(&|| site.save(POST, &retitled)).await,
            ["og-images/blog/first-post.png"]
        );
        let all = site.get(Cards).await.outputs().count();
        assert_eq!(
            changed(&|| site.save(icon::SOURCE, "another")).await.len(),
            all
        );
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn only_tokens_that_previews_use_draw_them_again() {
        let site = TestSite::fixture();
        let tokens = site.io().text(TOKENS);
        let before = site.get(Cards).await;
        site.save(TOKENS, tokens.clone() + "\n:root { --unused: 1px; }\n");
        assert_eq!(site.get(Cards).await, before);
        site.save(TOKENS, tokens.replace("--canvas-dark:", "--renamed:"));
        let cards = site.get(Cards).await;
        let error = Diagnostic::error(TOKENS, "the tokens have no --canvas-dark");
        assert_eq!(cards.diagnostics().collect::<Vec<_>>(), [&error]);
        assert!(cards.outputs().next().is_none() && !cards.is_complete());
    }

    const TOKENS: &str = "assets/styles/tokens.css";
}
