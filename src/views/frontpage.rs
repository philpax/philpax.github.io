use paxhtml::bumpalo::Bump;

use super::{
    data::{FrontPage, ListenedAlbum},
    *,
};
use crate::{
    markdown::MarkdownConverter,
    views::{
        components::{Heading, HeadingProps},
        listings::{dated_list, summary_list},
    },
};

pub fn index<'a>(context: ViewContext<'a>, page: &FrontPage) -> paxhtml::Document<'a> {
    let bump = context.bump;
    let listening = &page.listening;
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

    layout(
        context,
        SocialMeta {
            description: Some(context.website_description.to_string()),
            url: Some(Route::Index.abs_url(context.website_base_url)),
            type_: Some("website".to_string()),
            ..Default::default()
        }
        .with_preview(
            context.website_base_url,
            &crate::og_image::page_image_path("index"),
        ),
        CurrentPage::Home,
        html! { in bump;
            <div class="frame-narrow home-page stack">
                <section class="page-column" ariaLabel="Introduction">
                    <Heading level={1} id={"page-title".to_string()}>"I've seen things you people wouldn't believe..."</Heading>
                    <div class="prose">
                        {MarkdownConverter::new(context, paxsite_content::about_path()).convert_blocks(&page.about.root)}
                    </div>
                </section>

                {section(bump, Section {
                    title: "Recent writing",
                    href: Some(Route::Blog.url_path()),
                    feed: Some(Route::BlogRss.url_path()),
                    section: Some("blog"),
                    tone: None,
                }, summary_list(context, &page.posts, "5"))}

                {section(bump, Section {
                    title: CurrentPage::Updates.name(),
                    href: Some(Route::Updates.url_path()),
                    feed: Some(Route::UpdatesRss.url_path()),
                    section: Some("updates"),
                    tone: None,
                }, dated_list(context, &page.updates))}

                {section(bump, Section {
                    title: CurrentPage::Notes.name(),
                    href: Some(CurrentPage::Notes.url_path()),
                    feed: None,
                    section: Some("notes"),
                    tone: None,
                }, dated_list(context, &page.notes))}

                {(!listening.albums.is_empty()).then(|| section(bump, Section {
                    title: listening.title,
                    href: listening.href.clone(),
                    feed: None,
                    section: None,
                    tone: Some("listening"),
                }, listening_list(bump, &listening.albums)))}

                {section(bump, Section {
                    title: "Elsewhere",
                    href: None,
                    feed: None,
                    section: None,
                    tone: Some("elsewhere"),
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

struct Section<'s> {
    title: &'s str,
    /// The rest of the section, if there's more than shown.
    href: Option<String>,
    /// The section's RSS feed, if any.
    feed: Option<String>,
    section: Option<&'static str>,
    tone: Option<&'static str>,
}

/// A front page block: a heading in the section's colour, with feed and "rest of" links.
fn section<'a>(bump: &'a Bump, props: Section, children: Element<'a>) -> Element<'a> {
    let attrs = [
        props
            .section
            .map(|s| paxhtml::Attribute::new(bump, "data-section", s)),
        props
            .tone
            .map(|t| paxhtml::Attribute::new(bump, "data-tone", t)),
    ];
    let feed = props.feed;
    html! { in bump;
        <section {attrs.into_iter().flatten()}>
            <header>
                <Heading level={2} id={crate::util::slugify(props.title)}>{props.title}</Heading>
                {props.href.map(|href| html! { in bump;
                    <p>
                        {feed.map(|feed| html! { in bump; <a href={feed}>"RSS"</a> })}
                        <A href={href}>"All →"</A>
                    </p>
                })}
            </header>
            {children}
        </section>
    }
}

/// Stand-in for missing cover art: the album's initials on a solid hue.
const COVER_HUES: [&str; 5] = ["post", "update", "note", "tag", "credits"];

fn listening_list<'a>(bump: &'a Bump, albums: &[ListenedAlbum]) -> Element<'a> {
    html! { in bump;
        <ol class="listening-list">
            #{albums.iter().enumerate().map(|(i, album)| {
                let cover = match &album.cover {
                    Some(src) => html! { in bump;
                        <img class="listening-cover" src={src.clone()} alt="" loading="lazy" />
                    },
                    None => html! { in bump;
                        <span class="listening-cover" ariaHidden="true" style={format!("--cover: var(--c-{}-solid)", COVER_HUES[i % COVER_HUES.len()])}>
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
