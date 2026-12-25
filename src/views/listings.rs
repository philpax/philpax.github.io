//! Pieces shared by the indexes, tag pages and front page: page heads, index rows,
//! summaries and dated one-line rows.

use paxhtml::{Element, bumpalo::Bump, html};
use paxsite_content::slugify;

use super::{
    ViewContext,
    components::{document_time, draft_label, folder_path, gap, summary_meta},
    data::{Listed, Summary},
};
use crate::{
    components::{A, AProps, Heading, HeadingProps},
    section::Section,
};

/// The heading of a section's own page: its name and the line under it.
pub fn section_head(bump: &Bump, section: Section) -> Element<'_> {
    let lede = section.lede().map(|lede| html! { in bump; {lede} });
    page_head(bump, html! { in bump; {section.name()} }, lede)
}

/// The heading that opens every index, tag page and plain page.
pub fn page_head<'a>(bump: &'a Bump, title: Element<'a>, lede: Option<Element<'a>>) -> Element<'a> {
    html! { in bump;
        <header class="page-head">
            <Heading level={1} id={"page-title".to_string()}>{title}</Heading>
            {lede.map(|lede| html! { in bump; <p>{lede}</p> })}
        </header>
    }
}

/// An index row: a margin label, entries in the column.
pub fn index_row<'a>(
    bump: &'a Bump,
    id: &str,
    label: Element<'a>,
    note: Option<Element<'a>>,
    children: Element<'a>,
) -> Element<'a> {
    html! { in bump;
        <section class="index-row">
            <header>
                <Heading level={2} id={id.to_string()}>{label}</Heading>
                {note.map(|note| html! { in bump; <p>{note}</p> })}
            </header>
            <div>{children}</div>
        </section>
    }
}

/// A column of summaries, `step` apart on the spacing scale.
pub fn summary_list<'a, 'd>(
    context: ViewContext<'a>,
    documents: impl IntoIterator<Item = &'d Listed>,
    step: &str,
) -> Element<'a> {
    let bump = context.bump;
    html! { in bump;
        <ul class="stack" style={gap(step)}>
            #{documents.into_iter().map(|doc| html! { in bump; <li>{summary(context, doc)}</li> })}
        </ul>
    }
}

/// Dated one-liners for updates and notes. A note's parent folders stack under its title.
pub fn dated_list<'a>(context: ViewContext<'a>, documents: &[Listed]) -> Element<'a> {
    let bump = context.bump;
    html! { in bump;
        <ul class="stack" style={gap("2-5")}>
            #{documents.iter().map(|Listed { summary, folders }| html! { in bump;
                <li class="dated-row">
                    {document_time(bump, summary)}
                    <span class="dated-entry">
                        <A href={summary.url_path()}>{summary.title.clone()}</A>
                        {draft_label(bump, summary)}
                        {folder_path(bump, folders)}
                    </span>
                </li>
            })}
        </ul>
    }
}

// --- Private implementation details ---

/// A document's title, date, tags, parent folders and short description.
fn summary<'a>(context: ViewContext<'a>, document: &Listed) -> Element<'a> {
    let bump = context.bump;
    let summary = &document.summary;
    let Summary { source_path, .. } = &**summary;
    let title = context.line(&summary.title_markdown, source_path);
    let short = match summary.is_note() {
        true => (summary.excerpt.as_deref()).map(|excerpt| html! { in bump; {excerpt} }),
        false => (summary.short.as_ref()).map(|short| context.line(short, source_path)),
    };
    html! { in bump;
        <article class="summary">
            <Heading level={3} id={slugify(&summary.title)} contains_link={true}>
                <A href={summary.url_path()}>
                    <span>{title}</span>
                </A>
            </Heading>
            {summary_meta(bump, document)}
            {short.map(|short| html! { in bump; <p>{short}</p> })}
        </article>
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::views::testing::{note, render};

    #[test]
    fn a_note_is_described_by_its_excerpt() {
        let note = Listed {
            summary: Arc::new(Summary {
                excerpt: Some("A < B & C.".into()),
                ..note(&["A"])
            }),
            folders: Arc::default(),
        };
        let (html, _) = render(|context| summary(context, &note));
        assert!(html.contains("<p>A &lt; B &amp; C.</p>"), "{html}");
    }
}
