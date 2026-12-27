//! Pieces shared by the indexes, tag pages and front page: page heads, index rows,
//! summaries and dated one-line rows.

use std::sync::Arc;

use futures_util::future::join_all;
use paxhtml::{Element, bumpalo::Bump, html};
use paxsite_content::{
    DocumentFile, SectionId, Summary, document_summary,
    notes::{ParentFolder, note_folders},
    slugify,
};
use paxsite_engine::Cx;

use super::{
    components::{
        A, AProps, Heading, HeadingProps, document_time, draft_label, folder_path, gap,
        summary_meta,
    },
    tree::{Origin, Text, prepare_line},
};

/// A document as other pages show it.
pub struct Listed {
    pub summary: Arc<Summary>,
    pub title: Text,
    /// Its short description, or the start of a note.
    pub short: Option<Text>,
    /// Those that a note is in, outermost first.
    pub folders: Arc<Vec<ParentFolder>>,
}

impl Listed {
    pub async fn load(cx: &Cx, document: &DocumentFile) -> Self {
        let (summary, folders) = futures_util::join!(
            cx.get(document_summary(document)),
            cx.get(note_folders(document))
        );
        let origin = Origin::any_page(document.path());
        let short = match &summary.short {
            Some(short) => Some(prepare_line(cx, short, origin).await),
            None => summary.excerpt.clone().map(Text::plain),
        };
        Self {
            title: prepare_line(cx, &summary.title_markdown, origin).await,
            short,
            summary,
            folders,
        }
    }

    pub async fn load_all(cx: &Cx, documents: &[DocumentFile]) -> Vec<Self> {
        join_all(documents.iter().map(|document| Self::load(cx, document))).await
    }
}

pub fn section_head(bump: &Bump, section: SectionId) -> Element<'_> {
    let lede = section.lede.map(|lede| html! { in bump; {lede} });
    page_head(bump, html! { in bump; {section.title} }, lede)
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

/// `label` and `note` are in the margin, and `children` in the column.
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
    bump: &'a Bump,
    documents: impl IntoIterator<Item = &'d Listed>,
    step: &str,
) -> Element<'a> {
    html! { in bump;
        <ul class="stack" style={gap(step)}>
            #{documents.into_iter().map(|doc| html! { in bump; <li>{summary(bump, doc)}</li> })}
        </ul>
    }
}

/// Dated one-liners for updates and notes. A note's parent folders stack under its title.
pub fn dated_list<'a>(bump: &'a Bump, documents: &[Listed]) -> Element<'a> {
    html! { in bump;
        <ul class="stack" style={gap("2-5")}>
            #{documents.iter().map(|Listed { summary, folders, .. }| html! { in bump;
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

fn summary<'a>(bump: &'a Bump, document: &Listed) -> Element<'a> {
    let Listed {
        summary,
        title,
        short,
        ..
    } = document;
    html! { in bump;
        <article class="summary">
            <Heading level={3} id={slugify(&summary.title)} contains_link={true}>
                <A href={summary.url_path()}>
                    <span>{title.line(bump)}</span>
                </A>
            </Heading>
            {summary_meta(bump, document)}
            {short.as_ref().map(|short| html! { in bump; <p>{short.line(bump)}</p> })}
        </article>
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::views::testing::{listed, note, render};

    #[test]
    fn a_note_is_described_by_its_excerpt() {
        let note = Summary {
            excerpt: Some("A < B & C.".into()),
            ..note(&["A"])
        };
        let html = render(|bump| summary(bump, &listed(note, &[])));
        assert!(html.contains("<p>A &lt; B &amp; C.</p>"), "{html}");
    }
}
