use paxhtml::bumpalo::Bump;

use crate::{Route, diagnostics::Diagnostics, elements::*, resolved::Resolved};

pub mod blog;
pub mod credits;
pub mod data;
pub mod document;
pub mod frontpage;
pub mod listings;
pub mod not_found;
pub mod notes;
pub mod tags;
pub mod updates;

pub mod components;
use components::{A, AProps, display_date};
#[cfg(test)]
pub mod testing;

/// Base context without bump allocator - can be shared across threads
#[derive(Copy, Clone)]
pub struct ViewContextBase<'a> {
    pub website_author: &'a str,
    pub website_name: &'a str,
    pub website_description: &'a str,
    pub website_base_url: &'a str,
    /// Everything outside the page that its Markdown refers to.
    pub resolved: &'a Resolved,
    /// When the site's sources were last committed.
    pub generation_date: chrono::DateTime<chrono::Utc>,
}
impl<'a> ViewContextBase<'a> {
    pub fn new(resolved: &'a Resolved, generation_date: chrono::DateTime<chrono::Utc>) -> Self {
        let config = paxsite_content::CONFIG;
        Self {
            website_author: config.author,
            website_name: config.name,
            website_description: config.description,
            website_base_url: config.base_url,
            resolved,
            generation_date,
        }
    }

    /// Create a ViewContext for one render, with its bump allocator and the sink for what
    /// is found wrong with it. Their lifetime must be shorter than the base context's.
    pub fn with_bump<'bump>(
        &self,
        bump: &'bump Bump,
        diagnostics: &'bump Diagnostics,
    ) -> ViewContext<'bump>
    where
        'a: 'bump,
    {
        ViewContext {
            bump,
            diagnostics,
            base: *self,
        }
    }
}

/// Full view context for one render
#[derive(Copy, Clone)]
pub struct ViewContext<'a> {
    pub bump: &'a Bump,
    pub diagnostics: &'a Diagnostics,
    base: ViewContextBase<'a>,
}
impl<'a> std::ops::Deref for ViewContext<'a> {
    type Target = ViewContextBase<'a>;
    fn deref(&self) -> &Self::Target {
        &self.base
    }
}

impl ViewContext<'_> {
    /// Reports a document with no date to show or sort it by.
    pub fn missing_datetime(&self, document: &data::Summary) {
        self.diagnostics
            .error(&document.source_path, "no datetime in the frontmatter");
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum CurrentPage {
    Home,
    Blog,
    Updates,
    Notes,
    Tags,
    Credits,
    NotFound,
}
impl CurrentPage {
    /// Sections the primary nav links to, in order.
    pub const NAV_PAGES: &'static [CurrentPage] = &[
        CurrentPage::Blog,
        CurrentPage::Updates,
        CurrentPage::Notes,
        CurrentPage::Tags,
    ];

    pub fn url_path(&self) -> String {
        match self {
            CurrentPage::Home => Route::Index.url_path(),
            CurrentPage::Blog => Route::Blog.url_path(),
            CurrentPage::Updates => Route::Updates.url_path(),
            CurrentPage::Notes => Route::Note { note_id: vec![] }.url_path(),
            CurrentPage::Tags => Route::Tags.url_path(),
            CurrentPage::Credits => Route::Credits.url_path(),
            CurrentPage::NotFound => Route::NotFound.url_path(),
        }
    }

    pub fn name(&self) -> &'static str {
        match self {
            CurrentPage::Home => "Home",
            CurrentPage::Blog => "Writing",
            CurrentPage::Updates => "Updates",
            CurrentPage::Notes => "Notes",
            CurrentPage::Tags => "Tags",
            CurrentPage::Credits => "Credits",
            CurrentPage::NotFound => "The right man in the wrong place…",
        }
    }

    /// The page's section, which picks its accent (`data-section` on the root). None on the front page.
    pub fn section(&self) -> Option<&'static str> {
        match self {
            CurrentPage::Home | CurrentPage::NotFound => None,
            CurrentPage::Blog => Some("blog"),
            CurrentPage::Updates => Some("updates"),
            CurrentPage::Notes => Some("notes"),
            CurrentPage::Tags => Some("tags"),
            CurrentPage::Credits => Some("credits"),
        }
    }
}

#[derive(Default)]
/// Metadata for social media platforms like Twitter and OpenGraph
pub struct SocialMeta {
    /// The title of the page for OpenGraph
    title: Option<String>,
    /// The description of the page for OpenGraph
    description: Option<String>,
    /// The image URL to display for OpenGraph
    image: Option<String>,
    /// The page's absolute URL; emitted as `og:url` and `rel="canonical"`.
    url: Option<String>,
    /// The type of content for OpenGraph (e.g. "article", "website")
    type_: Option<String>,
    /// The Twitter card type (e.g. "summary", "summary_large_image")
    twitter_card: Option<String>,
    /// The image URL to display for Twitter
    twitter_image: Option<String>,
    /// When the article was published (for OpenGraph article type)
    article_published_time: Option<chrono::DateTime<chrono::Utc>>,
    /// When the article was last modified (for OpenGraph article type)
    article_modified_time: Option<chrono::DateTime<chrono::Utc>>,
    /// A tag describing the article (for OpenGraph article type)
    article_tag: Option<String>,
    /// Whether to instruct robots not to index this page
    noindex: bool,
    /// AT-URI of the `site.standard.document` record for this page, if it has been
    /// published to the PDS. Emits a `<link rel="site.standard.document">` tag.
    standard_site_uri: Option<String>,
}
impl SocialMeta {
    /// For the page of a post or an update.
    pub fn of_post(context: ViewContext, document: &data::DocumentPage) -> Self {
        let summary = &document.summary;
        let description = summary.short.as_ref().unwrap_or(&document.body.description);
        Self {
            title: Some(summary.title.clone()),
            description: Some(crate::markdown::plain_text(description)),
            url: Some(
                summary
                    .location
                    .route_path()
                    .abs_url(context.website_base_url),
            ),
            type_: Some("article".to_string()),
            article_published_time: summary.datetime,
            article_tag: summary.tags.as_ref().map(|tags| tags.join(", ")),
            noindex: summary.draft,
            standard_site_uri: summary.standard_site_uri.clone(),
            ..Default::default()
        }
        .with_preview(context.website_base_url, &summary.location.og_image_path())
    }

    /// Uses the generated preview at `path` (see `crate::og_image`) as a large card.
    pub fn with_preview(self, base_url: &str, path: &str) -> Self {
        let url = format!("{base_url}{path}");
        Self {
            image: Some(url.clone()),
            twitter_card: Some("summary_large_image".to_string()),
            twitter_image: Some(url),
            ..self
        }
    }

    /// The full title of the page, including the website name
    pub fn full_title(&self, context: &ViewContext) -> String {
        let mut title = context.website_name.to_string();
        if let Some(meta_title) = &self.title {
            title = format!("{title}: {meta_title}");
        }
        title
    }

    /// The page's meta tags, as names and values, in the order they are written.
    pub fn into_social_meta(self, context: &ViewContext) -> Vec<(&'static str, String)> {
        [
            ("og:title", self.title.clone()),
            ("og:description", self.description.clone()),
            ("og:image", self.image),
            ("og:site_name", Some(context.website_name.into())),
            ("og:url", self.url),
            ("og:type", self.type_),
            ("twitter:card", self.twitter_card),
            ("twitter:title", self.title),
            ("twitter:description", self.description),
            ("twitter:image", self.twitter_image),
            (
                "article:published_time",
                self.article_published_time.map(|t| t.to_rfc3339()),
            ),
            (
                "article:modified_time",
                self.article_modified_time.map(|t| t.to_rfc3339()),
            ),
            ("article:author", Some(context.website_author.into())),
            ("article:tag", self.article_tag),
        ]
        .into_iter()
        .filter_map(|(k, v)| Some((k, v?)))
        .collect()
    }
}

pub fn layout<'a>(
    context: ViewContext<'a>,
    meta: SocialMeta,
    current_page: CurrentPage,
    inner: Element<'a>,
) -> paxhtml::Document<'a> {
    let bump = context.bump;
    // The filter's second input: the macro would write `in2` as `in-2`.
    let in2 = |input: &str| [paxhtml::Attribute::new(bump, "in2", input)];
    let standard_site_uri = meta.standard_site_uri.clone();
    // Drafts are noindex; a canonical would only contradict that.
    let canonical_url = if meta.noindex { None } else { meta.url.clone() };
    let section = current_page
        .section()
        .map(|section| paxhtml::Attribute::new(bump, "data-section", section));
    paxhtml::Document::new_with_doctype(
        bump,
        html! { in bump;
            <html lang="en-AU">
                <head>
                    <title>{meta.full_title(&context)}</title>
                    <meta charset="utf-8" />
                    <meta name="viewport" content="width=device-width, initial-scale=1" />
                    {canonical_url.map(|url| html! { in bump;
                        <link rel="canonical" href={url} />
                    })}
                    {meta.noindex.then(|| html! { in bump;
                        <meta name="robots" content="noindex, nofollow" />
                    })}
                    #{meta.into_social_meta(&context).into_iter().map(|(k, v)| {
                        html! { in bump;
                            <meta property={k} content={v} />
                        }
                    })}
                    <link rel="alternate" href={Route::BlogRss.url_path()} r#type="application/rss+xml" title={context.website_name} />
                    {standard_site_uri.map(|uri| html! { in bump;
                        <link rel="site.standard.document" href={uri} />
                    })}
                    // Applies the reader's chosen theme as a class on <html> before the sheet loads.
                    <script>{r#"(function(){var t=localStorage.getItem('theme');if(t==='dark'||t==='light')document.documentElement.classList.add(t);})()"#}</script>
                    <link rel="stylesheet" href={Route::Styles.url_path()} />
                    <script src={Route::Scripts.url_path()}></script>
                </head>
                <body class="site" {section}>
                    <a class="skip-link" href="#content">"Skip to content"</a>
                    {header(context, current_page)}
                    <main id="content">
                        {inner}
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

pub fn redirect<'bump>(
    bump: &'bump Bump,
    base_url: &str,
    to_url: &str,
    og_image_url: Option<&str>,
) -> paxhtml::Document<'bump> {
    // The meta refresh is already a permanent-redirect signal. The canonical is
    // belt and braces for the same target, so the two never disagree.
    let canonical_url = format!("{base_url}{to_url}");
    paxhtml::Document::new_with_doctype(
        bump,
        html! { in bump;
            <html lang="en-AU">
                <head>
                    <title>"Redirecting..."</title>
                    <meta charset="utf-8" />
                    <meta httpEquiv="refresh" content={format!("0; url={to_url}")} />
                    <link rel="canonical" href={canonical_url} />
                    {og_image_url.map(|url| html! { in bump;
                        <meta property="og:image" content={url} />
                    })}
                </head>
                <body>
                    <p>"Redirecting..."</p>
                    <p>
                        <a href={to_url} title="Click here if you are not redirected">
                            "Click here"
                        </a>
                    </p>
                </body>
            </html>
        },
    )
}

/// The header band on every page: wordmark, primary nav and shader. The theme
/// switch is added by script, since it needs one.
fn header<'a>(context: ViewContext<'a>, current_page: CurrentPage) -> Element<'a> {
    let bump = context.bump;
    html! { in bump;
        <header>
            <canvas class="header-shader" ariaHidden="true"></canvas>
            <div class="frame">
                // Not a heading; each page owns its own.
                <a href={Route::Index.url_path()} class="site-brand">
                    <img src={Route::Icon.url_path()} alt="" width="32" height="32" />
                    {context.website_name.to_lowercase()}
                </a>
                <nav ariaLabel="Primary">
                    <ul>
                        #{CurrentPage::NAV_PAGES.iter().map(|page| html! { in bump;
                            <li>
                                <A href={page.url_path()} current={*page == current_page}>{page.name()}</A>
                            </li>
                        })}
                    </ul>
                </nav>
            </div>
        </header>
    }
}

/// The colophon: generator, build date and licence.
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
                    <A href={Route::Credits.url_path()}>"credits"</A>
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

    #[test]
    fn meta_tags_keep_their_order() {
        let resolved = Resolved::default();
        let bump = Bump::new();
        let diagnostics = Diagnostics::default();
        let context = ViewContextBase::new(&resolved, chrono::DateTime::UNIX_EPOCH);
        let meta = SocialMeta {
            title: Some("Title".into()),
            type_: Some("article".into()),
            ..Default::default()
        }
        .with_preview("https://example.com", "/og.png");
        let names: Vec<_> = meta
            .into_social_meta(&context.with_bump(&bump, &diagnostics))
            .into_iter()
            .map(|(name, _)| name)
            .collect();
        assert_eq!(
            names,
            [
                "og:title",
                "og:image",
                "og:site_name",
                "og:type",
                "twitter:card",
                "twitter:title",
                "twitter:image",
                "article:author",
            ]
        );
    }
}
