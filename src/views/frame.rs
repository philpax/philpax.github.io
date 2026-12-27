//! The frame of every page: its metadata, its header and its footer.

use chrono::{DateTime, Utc};
use paxhtml::{Attribute, Document, Element, bumpalo::Bump, html};
use paxsite_content::{CONFIG, Kind, SectionId, md::plain_text, standard_site};

use super::{ViewContext, data::DocumentPage};
use crate::{
    components::{A, AProps, display_date},
    route::{Asset, Route, absolute},
};

/// A page's metadata, for browsers, search engines and link previews.
pub struct PageInfo {
    pub route: Route,
    /// Shown after the site's name, which stands alone if this is `None`.
    pub title: Option<String>,
    pub description: String,
    pub tags: Option<String>,
    /// Only for a post or an update.
    pub published: Option<DateTime<Utc>>,
    /// Only for a note.
    pub modified: Option<DateTime<Utc>>,
    /// Drafts are kept from search engines.
    pub is_draft: bool,
    /// The AT-URI of its `site.standard.document` record, if it has been published to the PDS.
    pub record: Option<String>,
}

impl PageInfo {
    pub fn new(route: Route, title: Option<String>, description: impl Into<String>) -> Self {
        Self {
            route,
            title,
            description: description.into(),
            tags: None,
            published: None,
            modified: None,
            is_draft: false,
            record: None,
        }
    }

    /// For the own page of a section.
    pub fn of_section(section: SectionId) -> Self {
        let (title, description) = match &section.description {
            Some(description) => (Some(section.title.to_string()), description),
            None => (None, &CONFIG.description),
        };
        Self::new(Route::Section(section), title, description)
    }

    pub fn of(document: &DocumentPage) -> Self {
        let summary = &document.summary;
        let description = summary.short.as_ref().unwrap_or(&document.body.description);
        Self {
            tags: summary.tags.as_ref().map(|tags| tags.join(", ")),
            published: (!summary.location.is_of(Kind::Notes)).then_some(summary.datetime),
            modified: summary.last_modified,
            is_draft: summary.draft,
            record: summary.standard_site_uri.clone(),
            ..Self::new(
                Route::from(&summary.location),
                Some(summary.title.clone()),
                plain_text(description),
            )
        }
    }
}

pub fn page<'a>(context: ViewContext<'a>, info: PageInfo, content: Element<'a>) -> Document<'a> {
    let bump = context.bump;
    // The filter's second input: the macro would write `in2` as `in-2`.
    let in2 = |input: &str| [Attribute::new(bump, "in2", input)];
    let section = info.route.section();
    let data_section = section.map(|section| Attribute::new(bump, "data-section", section.name));
    // Drafts are noindex, which a canonical URL would only contradict.
    let canonical_url = (info.route.canonical_url()).filter(|_| !info.is_draft);
    // Readers of feeds offer the first that a page names, so it names only one.
    let feed = CONFIG.sections().find(|section| section.feed.is_some());
    let title = match &info.title {
        Some(title) => format!("{}: {title}", CONFIG.name),
        None => CONFIG.name.to_string(),
    };
    Document::new_with_doctype(
        bump,
        html! { in bump;
            <html lang={CONFIG.language}>
                <head>
                    <title>{title}</title>
                    <meta charset="utf-8" />
                    <meta name="viewport" content="width=device-width, initial-scale=1" />
                    {canonical_url.map(|url| html! { in bump;
                        <link rel="canonical" href={url} />
                    })}
                    {info.is_draft.then(|| html! { in bump;
                        <meta name="robots" content="noindex, nofollow" />
                    })}
                    #{social_meta(&info).into_iter().map(|(name, value)| html! { in bump;
                        <meta property={name} content={value} />
                    })}
                    {feed.map(|section| html! { in bump;
                        <link rel="alternate" href={Asset::Feed(section).url()} r#type="application/rss+xml" title={CONFIG.name} />
                    })}
                    {info.record.map(|uri| html! { in bump;
                        <link rel={standard_site::DOCUMENT_NSID} href={uri} />
                    })}
                    <link rel="stylesheet" href={Asset::Stylesheet.url()} />
                    // Not deferred: it applies the reader's chosen theme before anything is drawn.
                    <script src={Asset::Script.url()}></script>
                </head>
                <body class="site" {data_section}>
                    <a class="skip-link" href="#content">"Skip to content"</a>
                    {header(bump, section)}
                    <main id="content">
                        {content}
                    </main>
                    // The gardens in the margins: decorative, shown only on wide windows. Beside
                    // main rather than in it, so they run to the foot of the page. The filter
                    // inks each drawing in the section's colour (see margins.css).
                    <div class="margin-gardens" ariaHidden="true">
                        <div class="garden-start"></div>
                        <div class="garden-end"></div>
                        <svg width="0" height="0">
                            <filter id="garden-ink" colorInterpolationFilters="sRGB">
                                <feColorMatrix r#type="luminanceToAlpha" result="luminance"></feColorMatrix>
                                <feComposite r#in="luminance" {in2("SourceAlpha")} operator="in" result="drawing"></feComposite>
                                <feFlood></feFlood>
                                <feComposite {in2("drawing")} operator="in"></feComposite>
                            </filter>
                        </svg>
                    </div>
                    {footer(context)}
                </body>
            </html>
        },
    )
}

/// A page in one narrow column, such as an index.
pub fn narrow<'a>(context: ViewContext<'a>, info: PageInfo, content: Element<'a>) -> Document<'a> {
    let content = html! { in context.bump;
        <div class="frame-narrow page-column">{content}</div>
    };
    page(context, info, content)
}

/// A page that leads to another, for an address that is no longer in use.
pub fn redirect<'a>(context: ViewContext<'a>, to: &Route) -> Document<'a> {
    let bump = context.bump;
    let url = to.url();
    Document::new_with_doctype(
        bump,
        html! { in bump;
            <html lang={CONFIG.language}>
                <head>
                    <title>"Redirecting..."</title>
                    <meta charset="utf-8" />
                    <meta httpEquiv="refresh" content={format!("0; url={url}")} />
                    // Search engines already take the refresh for a permanent redirect. This only
                    // confirms it.
                    <link rel="canonical" href={absolute(&url)} />
                    <meta property="og:image" content={absolute(&to.preview_url())} />
                </head>
                <body>
                    <p>"Redirecting..."</p>
                    <p>
                        <a href={url} title="Click here if you are not redirected">
                            "Click here"
                        </a>
                    </p>
                </body>
            </html>
        },
    )
}

// --- Private implementation details ---

/// The OpenGraph and Twitter properties, as names and values.
fn social_meta(info: &PageInfo) -> Vec<(&'static str, String)> {
    let kind = match info.published {
        Some(_) => "article",
        None => "website",
    };
    let image = absolute(&info.route.preview_url());
    let time = |time: Option<DateTime<Utc>>| time.map(|time| time.to_rfc3339());
    [
        ("og:title", info.title.clone()),
        ("og:description", Some(info.description.clone())),
        ("og:image", Some(image.clone())),
        ("og:site_name", Some(CONFIG.name.into())),
        ("og:url", info.route.canonical_url()),
        ("og:type", Some(kind.into())),
        ("twitter:card", Some("summary_large_image".into())),
        ("twitter:title", info.title.clone()),
        ("twitter:description", Some(info.description.clone())),
        ("twitter:image", Some(image)),
        ("article:published_time", time(info.published)),
        ("article:modified_time", time(info.modified)),
        ("article:author", Some(CONFIG.author.into())),
        ("article:tag", info.tags.clone()),
    ]
    .into_iter()
    .filter_map(|(name, value)| Some((name, value?)))
    .collect()
}

/// The theme switch is added by script, since it needs script to work.
fn header(bump: &Bump, current: Option<SectionId>) -> Element<'_> {
    html! { in bump;
        <header>
            <canvas class="header-shader" ariaHidden="true"></canvas>
            <div class="frame">
                // Not a heading, because each page has an `h1` of its own.
                <a href={Route::Front.url()} class="site-brand">
                    <img src={Asset::Icon.url()} alt="" width="32" height="32" />
                    {CONFIG.name.to_lowercase()}
                </a>
                <nav ariaLabel="Primary">
                    <ul>
                        #{CONFIG.sections().filter(|section| section.in_nav).map(|section| {
                            let is_current = current == Some(section);
                            html! { in bump;
                                <li>
                                    <A href={Route::Section(section).url()} current={is_current}>{section.title}</A>
                                </li>
                            }
                        })}
                    </ul>
                </nav>
            </div>
        </header>
    }
}

fn footer<'a>(context: ViewContext<'a>) -> Element<'a> {
    let bump = context.bump;
    let generated = context.generation_date;
    html! { in bump;
        <footer>
            <div class="frame">
                <p>
                    "generated by "
                    <A href={"https://github.com/philpax/philpax.github.io".to_string()}>"paxsite"</A>
                    " ("
                    <A href={Route::Section(SectionId::named("credits")).url()}>"credits"</A>
                    ") on "
                    <time datetime={generated.to_rfc3339()}>{display_date(generated.date_naive())}</time>
                </p>
                <p>
                    "public domain under "
                    <A href={"https://creativecommons.org/public-domain/cc0/".to_string()} title={"Creative Commons 0".to_string()}>"CC0"</A>
                    ": do whatever you like!"
                </p>
            </div>
        </footer>
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::views::testing::{self, document_page, render_document};

    fn attribute(html: &str, selector: &str, name: &str) -> Option<String> {
        let html = scraper::Html::parse_document(html);
        let selector = scraper::Selector::parse(selector).unwrap();
        let element = html.select(&selector).next()?;
        element.value().attr(name).map(ToString::to_string)
    }

    #[test]
    fn a_redirect_leads_to_the_page_and_shows_its_preview() {
        let tag = Route::Tag("canonical".into());
        let (html, _) = render_document(|context| redirect(context, &tag));
        let of = |selector, name| attribute(&html, selector, name).unwrap();
        assert_eq!(
            of("meta[http-equiv='refresh']", "content"),
            "0; url=/tags/canonical/"
        );
        assert_eq!(
            of("meta[property='og:image']", "content"),
            "https://philpax.me/og-images/tags/canonical.png"
        );
        assert_eq!(
            of("link[rel='canonical']", "href"),
            "https://philpax.me/tags/canonical/"
        );
        assert_eq!(of("a", "href"), "/tags/canonical/");
    }

    fn tags_page() -> Route {
        Route::Section(SectionId::named("tags"))
    }

    #[test]
    fn only_a_page_with_one_address_says_what_it_is() {
        let html = |info: fn() -> PageInfo| {
            let (html, _) = render_document(|context| page(context, info(), Element::Empty));
            html
        };
        let canonical = |html: &str| attribute(html, "link[rel='canonical']", "href");
        let tags = html(|| PageInfo::new(tags_page(), None, ""));
        assert_eq!(canonical(&tags).unwrap(), "https://philpax.me/tags/");
        let not_found = html(|| PageInfo::new(Route::NotFound, None, ""));
        assert_eq!(canonical(&not_found), None);
        let draft = html(|| PageInfo {
            is_draft: true,
            ..PageInfo::new(tags_page(), None, "")
        });
        assert_eq!(canonical(&draft), None);
        assert!(attribute(&draft, "meta[name='robots']", "content").is_some());
    }

    #[test]
    fn a_post_says_when_it_was_published_and_a_note_when_it_was_changed() {
        let html = |summary| {
            let document = document_page(summary, "", Some(""));
            let info = PageInfo::of(&document);
            let (html, _) = render_document(|context| page(context, info, Element::Empty));
            html
        };
        let time = |html: &str, name: &str| {
            let selector = format!("meta[property='article:{name}_time']");
            attribute(html, &selector, "content")
        };
        let post = html(testing::post("a"));
        let published = Some("2025-01-01T00:00:00+00:00".to_string());
        assert_eq!(time(&post, "published"), published);
        let note = html(testing::note(&["a"]));
        let modified = Some("2025-01-02T00:00:00+00:00".to_string());
        assert_eq!(
            (time(&note, "published"), time(&note, "modified")),
            (None, modified)
        );
    }
}
