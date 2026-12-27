//! The images that stand for pages where they are shared: which page has which.

use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

use chrono::{DateTime, Utc};
use paxsite_content::{
    CONFIG, DocumentFile, HERO_IMAGE, Kind, SectionId, Summary, dates, document_summary,
    tags::{tag_description, tags_section},
    tree::plain_text,
};
use paxsite_engine::{
    Cx,
    files::{self, sources},
    query,
};
use paxsite_images::{
    icon,
    share::{self, Card, Colours, Og, Style, Theme, Title},
};

use super::{
    outputs::{File, Output, Page},
    pages::pages,
};
use crate::{diagnostics::Diagnostic, layout::STYLES, views::not_found};

/// The image of every page. There are none if the tokens can't be read.
#[query]
pub async fn cards(cx: &Cx) -> Vec<File> {
    let tokens = cx.get(files::text(tokens_path())).await;
    let look = (tokens.as_ref().as_ref())
        .map_err(ToString::to_string)
        .and_then(|tokens| Look::parse(tokens).map_err(|error| format!("{error:#}")));
    let look = match look {
        Ok(look) => look,
        Err(error) => {
            cx.report(Diagnostic::error(tokens_path(), error));
            return vec![];
        }
    };
    let style = Arc::new(Style {
        author: CONFIG.author.to_string(),
        theme: look.theme,
        icon: sources(cx, [icon::SOURCE.into()]).await.remove(0),
        fonts: sources(cx, share::font_paths()).await,
    });

    let pages = cx.get(pages()).await;
    let pages: Vec<_> = pages.values().filter_map(File::as_page).collect();
    let cards = cx.all(pages.iter().map(|page| page_card((*page).clone())));
    let mut images = Vec::new();
    for (page, card) in pages.iter().zip(cards.await) {
        let (Some(route), Some(card)) = (page.route(), Option::clone(&card)) else {
            continue;
        };
        let source = match page {
            Page::Document(document) => Some(document.path()),
            _ => None,
        };
        let url = route.preview_url();
        // Outside the sections, a page has the colours of the first.
        let section = route.section().or(CONFIG.sections().next());
        let (_, colours) = (look.sections.iter())
            .find(|(other, _)| Some(*other) == section)
            .expect("each section has colours");
        let og = Og::new(&url, card, Arc::clone(colours), Arc::clone(&style));
        images.push(File::new(
            url.trim_start_matches('/'),
            Output::made(og),
            source,
        ));
    }
    images
}

// --- Private implementation details ---

/// The images are drawn with the colours and the measures of the stylesheet.
fn tokens_path() -> PathBuf {
    Path::new(STYLES).join("tokens.css")
}

struct Look {
    theme: Theme,
    sections: Vec<(SectionId, Arc<Colours>)>,
}

impl Look {
    fn parse(tokens: &str) -> anyhow::Result<Self> {
        let sections = CONFIG.sections().map(|section| {
            let colours = Colours::parse(tokens, section.name)?;
            Ok((section, Arc::new(colours)))
        });
        Ok(Self {
            theme: Theme::parse(tokens)?,
            sections: sections.collect::<anyhow::Result<_>>()?,
        })
    }
}

/// What is on the image of a page. `None` only for a redirect, which names
/// the image of the page it leads to.
#[query]
async fn page_card(cx: &Cx, page: Page) -> Option<Card> {
    let titled = |text: &str, subtitle: Option<&str>| {
        Card::Title(Title {
            text: text.to_string(),
            subtitle: subtitle.map(ToString::to_string),
            ..Default::default()
        })
    };
    Some(match page {
        Page::Front => Card::Wordmark,
        Page::Index(section) => titled(section.title, section.lede),
        Page::Tag(tag) => {
            let description = cx.get(tag_description(tag.clone())).await;
            Card::Title(Title {
                text: tag,
                label: Some(tags_section().title),
                prefix: Some("#"),
                subtitle: Option::as_ref(&description).map(plain_text),
                ..Default::default()
            })
        }
        Page::Document(document) => match document.location().section {
            Some(section) if section.kind == Kind::Page => {
                let summary = cx.get(document_summary(document)).await;
                titled(&summary.title, section.lede)
            }
            _ => document_card(cx, document).await,
        },
        Page::NotFound => titled(not_found::TITLE, Some(not_found::LEDE)),
        Page::Moved(_) => return None,
    })
}

async fn document_card(cx: &Cx, document: DocumentFile) -> Card {
    let summary = cx.get(document_summary(&document)).await;
    let hero = document.directory().join(HERO_IMAGE);
    let hero = match *cx.get(files::exists(&hero)).await {
        true => sources(cx, [hero]).await.pop(),
        false => None,
    };
    let last_modified = match summary.last_modified {
        Some(last_modified) => last_modified,
        None => cx.get(dates(document.path())).await.last_commit,
    };
    Card::Title(Title {
        text: summary.title.clone(),
        label: document.location().section.map(|section| section.title),
        subtitle: Some(dates_of(&summary, last_modified)),
        hero,
        ..Default::default()
    })
}

/// When a document was published, and when it was last changed if that was on a later day.
fn dates_of(summary: &Summary, last_modified: DateTime<Utc>) -> String {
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
    use crate::site::tests::{TestSite, problems};

    #[tokio::test(flavor = "multi_thread")]
    async fn only_images_that_show_something_new_are_drawn_again() {
        const POST: &str = "content/blog/first-post/index.md";
        let site = TestSite::fixture();
        let changed = async |path: &str, contents: &str| -> Vec<String> {
            let before = site.get(cards()).await;
            site.save(path, contents);
            let after = site.get(cards()).await;
            assert_eq!(before.len(), after.len());
            let changed = before.iter().zip(&after);
            changed
                .filter(|(before, after)| before != after)
                .map(|(_, after)| after.path.display().to_string())
                .collect()
        };
        let text = site.files().text(POST);
        assert_eq!(
            changed(POST, &(text.clone() + "\n\nMore.\n")).await,
            [""; 0]
        );
        let retitled = text.replacen("The first post", "The very first post", 1);
        let changed_images = changed(POST, &retitled).await;
        assert_eq!(changed_images, ["og-images/blog/first-post.png"]);
        let all = site.get(cards()).await.len();
        assert_eq!(changed(icon::SOURCE, "another").await.len(), all);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn only_tokens_that_previews_use_draw_them_again() {
        const TOKENS: &str = "assets/styles/tokens.css";
        let site = TestSite::fixture();
        let tokens = site.files().text(TOKENS);
        let before = site.get(cards()).await;
        site.save(TOKENS, tokens.clone() + "\n:root { --unused: 1px; }\n");
        assert_eq!(site.get(cards()).await, before);
        site.save(TOKENS, tokens.replace("--canvas-dark:", "--renamed:"));
        assert_eq!(site.get(cards()).await, []);
        assert_eq!(
            problems(&site, cards()).await,
            ["error: assets/styles/tokens.css: the tokens have no --canvas-dark"]
        );
    }
}
