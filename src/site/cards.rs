//! The images that stand for pages where they are shared: which page has which.

use std::{path::PathBuf, sync::Arc};

use chrono::{DateTime, Utc};
use paxsite_content::{CONFIG, HERO_IMAGE, SitePage, Stream, markdown_to_plaintext};
use paxsite_engine::{Cx, Level, Query};

use super::{
    catalogue::Catalogue,
    documents::DocumentFile,
    files::{Dates, SOURCES_LEVEL, Text, sources},
    inputs::Dir,
    outputs::{Output, Part, Rank},
    summaries::DocumentSummary,
    tags::{TagIndex, TagsFile},
};
use crate::{
    diagnostics::Diagnostic,
    icon,
    og_image::{self, Card, Colours, Og, Style, Theme, Title},
    route::Route,
    section::Section,
    styles,
    views::{data::Summary, not_found},
};

/// The image of every page. There are none if they can't be drawn.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Cards;

impl Query for Cards {
    type Output = Part;
    const LEVEL: Level = Level::above(&[
        Text::LEVEL,
        SOURCES_LEVEL,
        DocumentSummary::LEVEL,
        Catalogue::LEVEL,
        Dates::LEVEL,
        TagsFile::LEVEL,
        TagIndex::LEVEL,
    ]);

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

        let credits = DocumentFile::of_page(SitePage::Credits);
        let credits = cx.get(DocumentSummary(credits)).await;
        let mut cards = page_cards(&credits.title);
        cards.extend(document_cards(&cx).await);
        let tags = cx.get(TagsFile).await;
        for tag in cx.get(TagIndex).await.keys() {
            let description = tags.config.descriptions.get(tag);
            let title = Title {
                text: tag.clone(),
                label: Some(Section::Tags.name()),
                prefix: Some("#"),
                subtitle: description.map(|description| markdown_to_plaintext(description)),
                ..Default::default()
            };
            cards.push((Route::Tag(tag.clone()), Card::Title(title), None));
        }

        for (route, card, source) in cards {
            let url = route.preview_url();
            // Outside the sections, a page has the colours of the blog.
            let section = route.section().unwrap_or(Section::Stream(Stream::Blog));
            let (_, colours) = (look.sections.iter())
                .find(|(other, _)| *other == section)
                .expect("each section has colours");
            let path = url.trim_start_matches('/').into();
            let og = Og::new(&url, card, Arc::clone(colours), Arc::clone(&style));
            images.add(path, Rank::Own, Output::made(og), source.as_deref());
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

/// What is on the image of a page, and the document that the page is of, if it is of one.
type PageCard = (Route, Card, Option<PathBuf>);

/// The cards of the pages that are neither a document's nor a tag's.
fn page_cards(credits_title: &str) -> Vec<PageCard> {
    let titled = |text: &str, subtitle: Option<&str>| {
        Card::Title(Title {
            text: text.to_string(),
            subtitle: subtitle.map(ToString::to_string),
            ..Default::default()
        })
    };
    let credits = titled(credits_title, Section::Credits.lede());
    let not_found = titled(not_found::TITLE, Some(not_found::LEDE));
    let mut cards = vec![
        (Route::Front, Card::Wordmark),
        (Route::Section(Section::Credits), credits),
        (Route::NotFound, not_found),
    ];
    let indexes = Stream::ALL.map(Section::Stream).into_iter();
    cards.extend(indexes.chain([Section::Tags]).map(|section| {
        let card = titled(section.name(), section.lede());
        (Route::Section(section), card)
    }));
    let cards = cards.into_iter();
    cards.map(|(route, card)| (route, card, None)).collect()
}

/// The cards of the posts, the updates and the notes.
async fn document_cards<Q: Query>(cx: &Cx<Q>) -> Vec<PageCard> {
    let documents = cx.get(Catalogue).await;
    let documents = &documents.in_sections;
    let summaries = cx.all(documents.iter().cloned().map(DocumentSummary)).await;
    let mut cards = Vec::new();
    for (document, summary) in documents.iter().zip(&summaries) {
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
        let route = document.route();
        let title = Title {
            text: summary.title.clone(),
            label: route.section().map(Section::name),
            subtitle: Some(dates(summary, last_modified)),
            hero,
            ..Default::default()
        };
        let source = document.path().to_path_buf();
        cards.push((route, Card::Title(title), Some(source)));
    }
    cards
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
    use super::*;
    use crate::site::testing::TestSite;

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

    const TOKENS: &str = "assets/styles/site/tokens.css";
}
