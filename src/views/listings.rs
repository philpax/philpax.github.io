//! Pieces shared by the indexes, tag pages and front page: page heads, index rows,
//! summaries and dated one-line rows.

use std::path::Path;

use chrono::Datelike;
use paxhtml::{Element, bumpalo::Bump, html};
use paxsite_content::md::Node;

use super::{
    ViewContext,
    components::{document_meta, document_time, folder_path},
    data::{Listed, Summary},
    document,
};
use crate::{
    components::{A, AProps, Heading, HeadingProps},
    markdown::{self, Mode, Origin},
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

/// Posts or updates grouped into index rows by year, newest first, or a line saying there
/// are none.
pub fn year_groups<'a>(context: ViewContext<'a>, documents: &[Listed]) -> Element<'a> {
    let bump = context.bump;
    let year = |doc: &Listed| doc.summary.datetime.map(|datetime| datetime.year());
    let mut years: Vec<i32> = vec![];
    for doc in documents {
        match year(doc) {
            Some(year) if !years.contains(&year) => years.push(year),
            Some(_) => {}
            None => context.missing_datetime(&doc.summary),
        }
    }
    html! { in bump;
        <>
        {documents.is_empty().then(|| html! { in bump;
            <p class="empty-message">"nothing here yet"</p>
        })}
        <div class="index-groups">
            #{years.into_iter().map(|group_year| {
                let group = documents.iter().filter(|d| year(d) == Some(group_year));
                index_row(
                    bump,
                    &group_year.to_string(),
                    html! { in bump; {group_year.to_string()} },
                    None,
                    summary_list(context, group, "8"),
                )
            })}
        </div>
        </>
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

/// A document's title, date, tags, parent folders and short description.
pub fn summary<'a>(context: ViewContext<'a>, Listed { summary, folders }: &Listed) -> Element<'a> {
    let bump = context.bump;
    let Summary { source_path, .. } = &**summary;
    let title = inline_markdown(context, &summary.title_markdown, source_path);
    let short = match summary.is_note() {
        true => (summary.excerpt.as_deref()).map(|excerpt| html! { in bump; {excerpt} }),
        false => (summary.short.as_ref()).map(|short| inline_markdown(context, short, source_path)),
    };
    html! { in bump;
        <article class="summary">
            <Heading level={3} id={crate::util::slugify(&summary.title)} contains_link={true}>
                <A href={summary.url_path()}>
                    <span>{title}</span>
                </A>
            </Heading>
            {document_meta(context, summary, None, folders)}
            {short.map(|short| html! { in bump; <p>{short}</p> })}
        </article>
    }
}

/// Dated one-liners for updates and notes. A note's parent folders stack under its title.
pub fn dated_list<'a>(context: ViewContext<'a>, documents: &[Listed]) -> Element<'a> {
    let bump = context.bump;
    html! { in bump;
        <ul class="stack" style={gap("2-5")}>
            #{documents.iter().map(|Listed { summary, folders }| html! { in bump;
                <li class="dated-row">
                    {document_time(context, summary)}
                    <span class="dated-entry">
                        <A href={summary.url_path()}>{summary.title.clone()}</A>
                        {summary.draft.then(|| html! { in bump; <em>{document::DRAFT}</em> })}
                        {(!folders.is_empty()).then(|| folder_path(bump, folders))}
                    </span>
                </li>
            })}
        </ul>
    }
}

/// A `.stack`'s gap, from the spacing scale.
pub fn gap(step: &str) -> String {
    format!("--stack: var(--s-{step})")
}

/// A line of Markdown from `source_path`, rendered inline without a paragraph: titles,
/// summaries, tag descriptions.
pub fn inline_markdown<'a>(
    context: ViewContext<'a>,
    markdown: &Node,
    source_path: &Path,
) -> Element<'a> {
    markdown::render(
        context.bump,
        context.markdown,
        markdown,
        Origin::any_page(source_path),
        Mode::Inline,
    )
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::views::testing::{note, post, render};

    #[test]
    fn note_paths_link_each_parent_and_use_slashes() {
        let note = Listed {
            summary: Arc::new(Summary {
                tags: Some(vec!["ai".into()]),
                excerpt: Some("A < B & C.".into()),
                ..note(&["AI", "Links", "Agents"])
            }),
            folders: Arc::new(vec![
                ("AI".into(), Some("/notes/ai/".into())),
                ("Links".into(), Some("/notes/ai/links/".into())),
            ]),
        };
        for (html, _) in [
            render(|context| dated_list(context, std::slice::from_ref(&note))),
            render(|context| summary(context, &note)),
        ] {
            assert!(html.contains("href=\"/notes/ai/\""));
            assert!(html.contains("href=\"/notes/ai/links/\""));
            assert!(html.contains("<span aria-hidden=\"true\"> / </span>"));
            assert!(!html.contains('·'));
            if html.contains("class=\"summary\"") {
                let meta = html
                    .split("class=\"metadata metadata-summary\"")
                    .nth(1)
                    .unwrap();
                assert!(meta.find("<time").unwrap() < meta.find("class=\"dated-path\"").unwrap());
                assert!(
                    meta.find("class=\"dated-path\"").unwrap()
                        < meta.find("class=\"tag-list\"").unwrap()
                );
                assert!(html.contains("<p>A &lt; B &amp; C.</p>"));
            }
        }
    }

    #[test]
    fn a_post_with_no_date_is_an_error_in_its_index() {
        let listed = |summary| Listed {
            summary: Arc::new(summary),
            folders: Arc::default(),
        };
        let undated = listed(Summary {
            datetime: None,
            ..post("a")
        });
        let dated = listed(post("b"));
        let (html, errors) = render(|context| year_groups(context, &[dated.clone(), undated]));
        assert!(html.contains("2025") && html.contains("href=\"/blog/b/\""));
        assert_eq!(
            errors,
            ["error: content/blog/a/index.md: no datetime in the frontmatter"]
        );
    }
}
