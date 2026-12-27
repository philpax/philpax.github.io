//! The front page.

use std::sync::Arc;

use futures_util::future::join_all;
use paxhtml::{Attribute, Element, bumpalo::Bump, html};
use paxsite_content::{
    CONFIG, DocumentFile, FrontPage as SectionBlock, ListStyle, SectionId, document_body,
    introduction_path, newest, slugify,
};
use paxsite_engine::Cx;

use super::{
    ViewContext,
    components::{A, AProps, Heading, HeadingProps, link_or_text},
    frame::{self, PageInfo},
    listings::{Listed, dated_list, summary_list},
    tree::{Origin, Text, prepare},
};
use crate::site::{Asset, Route, most_listened};

pub struct FrontPage {
    pub introduction: Text,
    pub blocks: Vec<Block>,
    pub listening: Arc<Listening>,
}

/// The newest documents of a section.
pub struct Block {
    pub section: SectionId,
    pub documents: Vec<Listed>,
}

impl FrontPage {
    pub async fn load(cx: &Cx) -> Self {
        let path = introduction_path();
        let introduction = DocumentFile::at(&path).expect("it is a document");
        let introduction = async {
            let body = cx.get(document_body(introduction)).await;
            prepare(cx, &body.root, Origin::own_page(&path)).await
        };
        let blocks = CONFIG.sections().filter_map(|section| {
            let count = section.on_front_page.as_ref()?.count;
            Some(async move {
                let newest = cx.get(newest(section, count)).await;
                Block {
                    section,
                    documents: Listed::load_all(cx, &newest).await,
                }
            })
        });
        // At once: reading the music library takes longer than most pages do.
        let (listening, introduction, blocks) =
            futures_util::join!(cx.get(most_listened()), introduction, join_all(blocks));
        Self {
            introduction,
            blocks,
            listening,
        }
    }
}

/// The front page's listening block.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Listening {
    pub title: &'static str,
    /// The page of the whole library.
    pub href: Option<String>,
    pub albums: Vec<ListenedAlbum>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ListenedAlbum {
    pub artist: String,
    pub album: String,
    pub plays: u64,
    /// Cover art URL, if the export saved one.
    pub cover: Option<String>,
    /// The album's and artist's locations in the library.
    pub album_href: Option<String>,
    pub artist_href: Option<String>,
}

pub fn index<'a>(context: ViewContext<'a>, page: &FrontPage) -> Element<'a> {
    let bump = context.bump;
    let listening = &page.listening;

    frame::page(
        context,
        PageInfo::new(Route::Front, None, &CONFIG.description),
        html! { in bump;
            <div class="frame-narrow home-page stack">
                <section class="page-column" ariaLabel="Introduction">
                    <Heading level={1} id={"page-title".to_string()}>"I've seen things you people wouldn't believe..."</Heading>
                    <div class="prose">{page.introduction.blocks(bump)}</div>
                </section>

                #{page.blocks.iter().filter_map(|block| section_block(bump, block))}

                {(!listening.albums.is_empty()).then(|| block(bump, BlockProps {
                    title: listening.title,
                    href: listening.href.clone(),
                    feed: None,
                    colours: Colours::Tone("listening"),
                }, listening_list(bump, &listening.albums)))}

                {block(bump, BlockProps {
                    title: "Elsewhere",
                    href: None,
                    feed: None,
                    colours: Colours::Tone("elsewhere"),
                }, html! { in bump;
                    <ul class="button-list">
                        #{BUTTONS.iter().map(|Button { image, site }| html! { in bump;
                            <li>
                                <a href={site}>
                                    <img src={format!("/88x31/{image}")} alt={host(site)} width="88" height="31" />
                                </a>
                            </li>
                        })}
                    </ul>
                })}
            </div>
        },
    )
}

// --- Private implementation details ---

/// A button that leads to another site.
struct Button {
    /// In `static/88x31/`.
    image: &'static str,
    site: &'static str,
}

const BUTTONS: &[Button] = &[
    Button {
        image: "philpax.png",
        site: "https://philpax.me",
    },
    Button {
        image: "ackwell.png",
        site: "https://ackwell.au",
    },
    Button {
        image: "arcanedisgea.png",
        site: "https://arcanedisgea.com",
    },
    Button {
        image: "blooym.webp",
        site: "https://blooym.dev",
    },
    Button {
        image: "lun4.gif",
        site: "https://l4.pm",
    },
    Button {
        image: "notnite.png",
        site: "https://notnite.com",
    },
    Button {
        image: "goatcorp.png",
        site: "https://goatcorp.github.io",
    },
    Button {
        image: "88x31.png",
        site: "https://eightyeightthirty.one",
    },
];

struct BlockProps<'s> {
    title: &'s str,
    /// The page with the rest, if there is one.
    href: Option<String>,
    feed: Option<Asset>,
    colours: Colours,
}

/// The newest documents of a section. `None` if the section has no place on the front page.
fn section_block<'a>(bump: &'a Bump, block: &Block) -> Option<Element<'a>> {
    let Block { section, documents } = block;
    let SectionBlock { title, style, .. } = section.on_front_page.as_ref()?;
    let props = BlockProps {
        title,
        href: Some(Route::Section(*section).url()),
        feed: section.feed.as_ref().map(|_| Asset::Feed(*section)),
        colours: Colours::Section(*section),
    };
    let list = match style {
        ListStyle::Summaries => summary_list(bump, documents, "5"),
        ListStyle::Dated => dated_list(bump, documents),
    };
    Some(self::block(bump, props, list))
}

enum Colours {
    Section(SectionId),
    /// For a block that is no section: the name of its colour in the stylesheet.
    Tone(&'static str),
}

fn block<'a>(bump: &'a Bump, props: BlockProps, children: Element<'a>) -> Element<'a> {
    let colours = match props.colours {
        Colours::Section(section) => Attribute::new(bump, "data-section", section.name),
        Colours::Tone(tone) => Attribute::new(bump, "data-tone", tone),
    };
    let feed = props.feed;
    html! { in bump;
        <section {[colours]}>
            <header>
                <Heading level={2} id={slugify(props.title)}>{props.title}</Heading>
                {props.href.map(|href| html! { in bump;
                    <p>
                        {feed.map(|feed| html! { in bump; <a href={feed.url()}>"RSS"</a> })}
                        <A href={href}>"All →"</A>
                    </p>
                })}
            </header>
            {children}
        </section>
    }
}

fn listening_list<'a>(bump: &'a Bump, albums: &[ListenedAlbum]) -> Element<'a> {
    html! { in bump;
        <ol class="listening-list">
            #{albums.iter().enumerate().map(|(i, album)| {
                let cover = match &album.cover {
                    Some(src) => html! { in bump;
                        <img class="listening-cover" src={src.clone()} alt="" loading="lazy" />
                    },
                    None => html! { in bump;
                        <span class="listening-cover" ariaHidden="true" {cover_colour(bump, i)}>
                            {initials(&album.album)}
                        </span>
                    },
                };
                html! { in bump;
                    <li>
                        // Duplicates the title's link, so hidden from tab order and accessibility tree.
                        {match &album.album_href {
                            Some(href) => html! { in bump;
                                <a href={href.clone()} class="listening-cover-link" tabindex="-1" ariaHidden="true">{cover}</a>
                            },
                            None => cover,
                        }}
                        <span class="listening-album">
                            <span>{link_or_text(bump, album.album_href.as_deref(), &album.album)}</span>
                            <span class="listening-artist">{link_or_text(bump, album.artist_href.as_deref(), &album.artist)}</span>
                        </span>
                        <span class="listening-plays">{format!("{} plays", album.plays)}</span>
                    </li>
                }
            })}
        </ol>
    }
}

/// Albums without a picture have the colours of the sections, in turn.
fn cover_colour(bump: &Bump, index: usize) -> Option<Attribute<'_>> {
    let section = CONFIG.sections().cycle().nth(index)?;
    Some(Attribute::new(bump, "data-section", section.name))
}

/// The first letters of a title's first two words, or its first two letters if one word.
fn initials(title: &str) -> String {
    let words: Vec<&str> = title
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect();
    let mark: String = match words.as_slice() {
        [] => title.to_string(),
        [word] => word.chars().take(2).collect(),
        [first, second, ..] => first
            .chars()
            .take(1)
            .chain(second.chars().take(1))
            .collect(),
    };
    mark.to_uppercase()
}

fn host(url: &str) -> &str {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    rest.split('/').next().unwrap_or(rest)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn initials_of_titles() {
        assert_eq!(initials("The Fragile"), "TF");
        assert_eq!(initials("LOTTERY"), "LO");
        assert_eq!(initials("Balance 020: Deetron"), "B0");
        assert_eq!(initials("Umineko no Naku Koro Ni"), "UN");
    }

    #[test]
    fn hosts_of_urls() {
        assert_eq!(host("https://l4.pm"), "l4.pm");
        assert_eq!(host("https://goatcorp.github.io/x"), "goatcorp.github.io");
    }
}
