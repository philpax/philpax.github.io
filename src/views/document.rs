//! One renderer for posts, updates and notes. A note differs in its breadcrumb, has no
//! kind in its meta row, and sits beside the notes rail instead of its own frame.

use paxhtml::{Element, bumpalo::Bump, html};

use super::{
    ViewContext,
    components::{
        A, AProps, Heading, HeadingProps, collect_pr_entries, document_meta, notes_index,
    },
    data::{DocumentPage, Folders},
    listings::{gap, inline_markdown},
};
use crate::{
    markdown::{HeadingHierarchy, MarkdownConverter},
    section::Section,
};

/// Heads a document's contents, in the aside, the disclosure and the notes rail.
pub const CONTENTS: &str = "Contents";
/// Marks a draft in its meta row and listings.
pub const DRAFT: &str = "draft";

/// A post or update page: the article beside its contents, in the wide frame.
pub fn page<'a>(context: ViewContext<'a>, document: &DocumentPage) -> Element<'a> {
    let bump = context.bump;
    let body = Body::new(context, document);
    let aside = body.toc.clone().map(|toc| {
        html! { in bump;
            <aside>
                <Heading level={2} id={"contents".to_string()} class={"aside-heading".to_string()}>{CONTENTS}</Heading>
                {toc}
            </aside>
        }
    });
    html! { in bump;
        <div class="frame page-grid document-layout">
            {article(context, document, body)}
            {aside}
        </div>
    }
}

/// A document's heading and body, with a contents disclosure between them (narrow pages only).
pub fn article<'a>(
    context: ViewContext<'a>,
    document: &DocumentPage,
    mut body: Body<'a>,
) -> Element<'a> {
    let bump = context.bump;
    let toc = body.toc.take().map(|toc| {
        html! { in bump;
            <details class="document-toc">
                <summary>{CONTENTS}</summary>
                {toc}
            </details>
        }
    });
    html! { in bump;
        <article class="document-content page-column">
            {head(context, document)}
            {toc}
            {body.into_prose(bump)}
        </article>
    }
}

/// A document's rendered body and, if it has enough headings, its contents.
pub struct Body<'a> {
    // Private: the blocks only leave through `into_prose`, so no view can render them
    // outside the prose container.
    blocks: Element<'a>,
    pub toc: Option<Element<'a>>,
}
impl<'a> Body<'a> {
    pub fn new(context: ViewContext<'a>, document: &DocumentPage) -> Self {
        let summary = &document.summary;
        let root = &document.body.root;
        let mut converter = MarkdownConverter::new(context, &summary.source_path);
        if !summary.is_note() {
            converter = converter
                .with_document_base_url(summary.url_path())
                .with_pr_entries(collect_pr_entries(context.resolved, root));
        }
        Self {
            blocks: html! { in context.bump;
                <>
                    {converter.convert_blocks(root)}
                    {notes_index(context, &document.children)}
                </>
            },
            toc: toc(context, document),
        }
    }

    /// The body in its prose container, which the prose rules are scoped to.
    pub fn into_prose(self, bump: &'a Bump) -> Element<'a> {
        html! { in bump; <div class="document-body prose">{self.blocks}</div> }
    }
}

/// The document heading: a note's breadcrumb, the title and summary, the meta row,
/// and a post's hero image.
pub fn head<'a>(context: ViewContext<'a>, document: &DocumentPage) -> Element<'a> {
    let bump = context.bump;
    let summary = &document.summary;
    let title = inline_markdown(context, &summary.title_markdown, &summary.source_path);
    let short = summary.short.as_ref().map(
        |short| html! { in bump; <p>{inline_markdown(context, short, &summary.source_path)}</p> },
    );
    let hero = document.hero_alt.as_deref().map(|alt| {
        let url = summary
            .location
            .route_path()
            .with_filename(paxsite_content::HERO_IMAGE)
            .url_path();
        html! { in bump; <img src={url} alt={alt} /> }
    });
    html! { in bump;
        <header class="document-header">
            {(summary.is_note() && !summary.location.id.is_empty())
                .then(|| breadcrumb(bump, &document.folders))}
            <hgroup>
                <Heading level={1} id={"page-title".to_string()}>{title}</Heading>
                {short}
            </hgroup>
            {document_meta(context, summary, Some(document.body.word_count), &vec![])}
            {hero}
        </header>
    }
}

// --- Private implementation details ---

/// The contents: a link to the top of the document, then an outline of every heading.
/// Posts need more than one heading; notes, which have no aside, need one.
fn toc<'a>(context: ViewContext<'a>, document: &DocumentPage) -> Option<Element<'a>> {
    let bump = context.bump;
    let summary = &document.summary;
    let headings = HeadingHierarchy::from_node(context, &document.body.root, &summary.source_path);
    let minimum = match summary.is_note() {
        true => 1,
        false => 2,
    };
    (count(&headings) >= minimum).then(|| {
        // Lowercase to match the headings when they're all lowercase.
        let introduction = if headings
            .iter()
            .all(|h| h.heading_text.to_lowercase() == h.heading_text)
        {
            "introduction"
        } else {
            "Introduction"
        };
        let introduction = html! { in bump; <li><a href="#">{introduction}</a></li> };
        html! { in bump;
            <nav ariaLabel="Table of contents" class="toc">
                {toc_list(bump, Some(introduction), &headings)}
            </nav>
        }
    })
}

fn count(headings: &[HeadingHierarchy]) -> usize {
    headings.iter().map(|h| 1 + count(&h.children)).sum()
}

fn toc_list<'a>(
    bump: &'a Bump,
    first: Option<Element<'a>>,
    headings: &[HeadingHierarchy<'a>],
) -> Element<'a> {
    html! { in bump;
        <ol class="stack" style={gap("1")}>
            {first}
            #{headings.iter().map(|h| html! { in bump;
                <li>
                    <a href={format!("#{}", crate::util::slugify(&h.heading_text))}>{h.heading.clone()}</a>
                    {(!h.children.is_empty()).then(|| toc_list(bump, None, &h.children))}
                </li>
            })}
        </ol>
    }
}

/// A note's breadcrumb: the notes, then each parent folder, linking to its page if it has one.
fn breadcrumb<'a>(bump: &'a Bump, folders: &Folders) -> Element<'a> {
    html! { in bump;
        <nav ariaLabel="Breadcrumb" class="breadcrumb">
            <ol>
                <li><A href={Section::Notes.route().url()}>{Section::Notes.name()}</A></li>
                #{folders.iter().map(|(name, route)| html! { in bump;
                    <li>
                        {match route {
                            Some(route) => html! { in bump; <A href={route.clone()}>{name.as_str()}</A> },
                            None => html! { in bump; {name.as_str()} },
                        }}
                    </li>
                })}
            </ol>
        </nav>
    }
}
