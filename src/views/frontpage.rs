use paxhtml::{Attribute, Document, Element, bumpalo::Bump, html};
use paxsite_content::{CONFIG, SitePage, Stream};

use super::{
    ViewContext,
    data::{FrontPage, ListenedAlbum},
    listings::{dated_list, summary_list},
    page::{self, PageInfo},
};
use crate::{
    components::{A, AProps, Heading, HeadingProps},
    markdown::{self, Mode, Origin},
    route::{Asset, Route},
    section::Section,
};

pub fn index<'a>(context: ViewContext<'a>, page: &FrontPage) -> Document<'a> {
    let bump = context.bump;
    let listening = &page.listening;
    let [blog, updates, notes, _] = Section::NAV;
    let introduction = markdown::render(
        bump,
        context.markdown,
        &page.about.root,
        Origin::own_page(&SitePage::About.path()),
        Mode::Blocks,
    );
    // Elsewhere buttons: `(image in static/88x31, site)`.
    let list_88x31 = [
        ("philpax.png", "https://philpax.me"),
        ("ackwell.png", "https://ackwell.au"),
        ("arcanedisgea.png", "https://arcanedisgea.com"),
        ("blooym.webp", "https://blooym.dev"),
        ("lun4.gif", "https://l4.pm"),
        ("notnite.png", "https://notnite.com"),
        ("goatcorp.png", "https://goatcorp.github.io"),
        ("88x31.png", "https://eightyeightthirty.one"),
    ];

    page::page(
        context,
        PageInfo::new(Route::Front, None, CONFIG.description),
        html! { in bump;
            <div class="frame-narrow home-page stack">
                <section class="page-column" ariaLabel="Introduction">
                    <Heading level={1} id={"page-title".to_string()}>"I've seen things you people wouldn't believe..."</Heading>
                    <div class="prose">{introduction}</div>
                </section>

                {block(bump, Block {
                    title: "Recent writing",
                    href: Some(blog.route().url()),
                    feed: Some(Asset::Feed(Stream::Blog)),
                    colours: Colours::Section(blog),
                }, summary_list(context, &page.posts, "5"))}

                {block(bump, Block {
                    title: updates.name(),
                    href: Some(updates.route().url()),
                    feed: Some(Asset::Feed(Stream::Updates)),
                    colours: Colours::Section(updates),
                }, dated_list(context, &page.updates))}

                {block(bump, Block {
                    title: notes.name(),
                    href: Some(notes.route().url()),
                    feed: None,
                    colours: Colours::Section(notes),
                }, dated_list(context, &page.notes))}

                {(!listening.albums.is_empty()).then(|| block(bump, Block {
                    title: listening.title,
                    href: listening.href.clone(),
                    feed: None,
                    colours: Colours::Tone("listening"),
                }, listening_list(bump, &listening.albums)))}

                {block(bump, Block {
                    title: "Elsewhere",
                    href: None,
                    feed: None,
                    colours: Colours::Tone("elsewhere"),
                }, html! { in bump;
                    <ul class="button-list">
                        #{list_88x31.iter().map(|(img, url)| html! { in bump;
                            <li>
                                <a href={url}>
                                    <img src={format!("/88x31/{img}")} alt={host(url)} width="88" height="31" />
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

struct Block<'s> {
    title: &'s str,
    /// Where the rest is, if there's more than shown.
    href: Option<String>,
    feed: Option<Asset>,
    colours: Colours,
}

enum Colours {
    Section(Section),
    /// The stylesheet's name for the colour of a block that is no section.
    Tone(&'static str),
}

/// A part of the front page: a heading in its own colour, with links to its feed and the rest.
fn block<'a>(bump: &'a Bump, props: Block, children: Element<'a>) -> Element<'a> {
    let colours = match props.colours {
        Colours::Section(section) => Attribute::new(bump, "data-section", section.directory()),
        Colours::Tone(tone) => Attribute::new(bump, "data-tone", tone),
    };
    let feed = props.feed;
    html! { in bump;
        <section {[colours]}>
            <header>
                <Heading level={2} id={crate::util::slugify(props.title)}>{props.title}</Heading>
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
                    // The album's initials, on the colour of one section after another.
                    None => html! { in bump;
                        <span class="listening-cover" ariaHidden="true" style={format!("--cover: var(--c-{}-solid)", Section::ALL[i % Section::ALL.len()].token())}>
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

fn link_or_text<'a>(bump: &'a Bump, href: Option<&str>, text: &str) -> Element<'a> {
    match href {
        Some(href) => html! { in bump; <A href={href.to_string()}>{text.to_string()}</A> },
        None => html! { in bump; {text.to_string()} },
    }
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

/// A site's host name, used as its button's alt text.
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
