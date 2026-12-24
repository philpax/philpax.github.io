use paxhtml::{Element, bumpalo::Bump, html};
use paxsite_content::ProjectStatus;

use super::tag_list;
use crate::{
    components::{A, AProps, display_date},
    counts::with_commas,
    section::Section,
    views::{
        ViewContext,
        data::{Folders, Listed, Summary},
    },
};

/// The facts and tags under the title of a document's own page.
pub fn document_meta<'a>(
    context: ViewContext<'a>,
    document: &Summary,
    word_count: usize,
) -> Element<'a> {
    let bump = context.bump;
    let section = Section::of(document.document_type());
    // A note has its breadcrumb instead.
    let kind = section
        .and_then(Section::document)
        .filter(|_| !document.is_note());
    let words = format!("{} words", with_commas(word_count));
    let segments = [
        kind.map(|kind| ("metadata-kind", html! { in bump; <span>{kind}</span> })),
        Some(date(bump, document)),
        status(bump, document),
        Some(("metadata-words", html! { in bump; <span>{words}</span> })),
        author(bump, document),
        draft(bump, document),
        tags(bump, document),
    ];
    row(bump, "metadata-document", segments)
}

/// The facts and tags under a document's title in a list.
pub fn summary_meta<'a>(
    context: ViewContext<'a>,
    Listed { summary, folders }: &Listed,
) -> Element<'a> {
    let bump = context.bump;
    let segments = [
        Some(date(bump, summary)),
        status(bump, summary),
        author(bump, summary),
        folder_path(bump, folders).map(|path| ("metadata-folders", path)),
        draft(bump, summary),
        tags(bump, summary),
    ];
    row(bump, "metadata-summary", segments)
}

/// Publish date of a post or update, or a note's last modification date.
pub fn document_time<'a>(bump: &'a Bump, document: &Summary) -> Element<'a> {
    let when = document.date();
    html! { in bump;
        <time datetime={when.to_rfc3339()}>{display_date(when.date_naive())}</time>
    }
}

/// A note's parent folders, linking only to folders with an index page. Nothing if it is in none.
pub fn folder_path<'a>(bump: &'a Bump, folders: &Folders) -> Option<Element<'a>> {
    (!folders.is_empty()).then(|| {
        html! { in bump;
            <span class="dated-path">
                #{folders.iter().enumerate().map(|(i, (name, route))| html! { in bump;
                    <>
                        {(i > 0).then(|| separator(bump))}
                        {match route {
                            Some(route) => html! { in bump; <A href={route.clone()}>{name.as_str()}</A> },
                            None => html! { in bump; <span>{name.as_str()}</span> },
                        }}
                    </>
                })}
            </span>
        }
    })
}

/// Marks a draft.
pub fn draft_label<'a>(bump: &'a Bump, document: &Summary) -> Option<Element<'a>> {
    (document.draft).then(|| html! { in bump; <em>"draft"</em> })
}

/// The classes of a project's status, which give it the colour of its state.
pub fn status_class(status: &ProjectStatus) -> String {
    format!("status status-{}", status.kind.label())
}

// --- Private implementation details ---

/// A fact, with the class of its segment.
type Segment<'a> = (&'static str, Element<'a>);

fn row<'a, const N: usize>(
    bump: &'a Bump,
    class: &str,
    segments: [Option<Segment<'a>>; N],
) -> Element<'a> {
    html! { in bump;
        <div class={format!("metadata {class}")}>
            #{segments.into_iter().flatten().enumerate().map(|(i, (class, segment))| html! { in bump;
                <div class={format!("metadata-segment {class}")}>
                    {(i > 0).then(|| separator(bump))}
                    {segment}
                </div>
            })}
        </div>
    }
}

fn separator(bump: &Bump) -> Element<'_> {
    html! { in bump; <span ariaHidden="true">" / "</span> }
}

fn date<'a>(bump: &'a Bump, document: &Summary) -> Segment<'a> {
    ("metadata-date", document_time(bump, document))
}

/// A project's state and its year: `paused (2026)`.
fn status<'a>(bump: &'a Bump, document: &Summary) -> Option<Segment<'a>> {
    let status = document.status.as_ref()?;
    let year = status.year.map(|year| {
        html! { in bump; <span class="status-year">{format!(" ({year})")}</span> }
    });
    let status = html! { in bump;
        <span class={status_class(status)}>{status.kind.label()}{year}</span>
    };
    Some(("metadata-status", status))
}

fn author<'a>(bump: &'a Bump, document: &Summary) -> Option<Segment<'a>> {
    let author = document.authored_by.as_deref()?.trim();
    (!author.is_empty()).then(|| {
        (
            "metadata-author",
            html! { in bump; <span>"by "<em>{author}</em></span> },
        )
    })
}

fn draft<'a>(bump: &'a Bump, document: &Summary) -> Option<Segment<'a>> {
    draft_label(bump, document).map(|label| ("metadata-draft", label))
}

fn tags<'a>(bump: &'a Bump, document: &Summary) -> Option<Segment<'a>> {
    let tags = document.tags.as_ref().filter(|tags| !tags.is_empty())?;
    Some(("metadata-tags", tag_list(bump, tags)))
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use paxsite_content::ProjectStatusKind;

    use super::*;
    use crate::views::testing::{note, post, render};

    /// The text of a document's row on its own page and in a list.
    fn rows(document: &Summary, folders: &Folders) -> [String; 2] {
        let listed = Listed {
            summary: Arc::new(document.clone()),
            folders: Arc::new(folders.clone()),
        };
        let (page, _) = render(|context| document_meta(context, document, 1234));
        let (list, _) = render(|context| summary_meta(context, &listed));
        let text = |html: String| {
            let html = scraper::Html::parse_fragment(&html);
            let text: String = html.root_element().text().collect();
            text.split_whitespace().collect::<Vec<_>>().join(" ")
        };
        [page, list].map(text)
    }

    fn everything(document: Summary) -> Summary {
        Summary {
            status: Some(ProjectStatus {
                kind: ProjectStatusKind::Paused,
                year: Some(2019),
            }),
            authored_by: Some(" Someone ".into()),
            draft: true,
            tags: Some(vec!["ai".into(), "xr".into()]),
            ..document
        }
    }

    #[test]
    fn a_row_has_the_facts_there_are_in_order() {
        let folders = vec![
            ("AI".into(), Some("/notes/ai/".into())),
            ("No page".into(), None),
        ];
        for (document, folders, expected) in [
            (
                post("a"),
                vec![],
                ["Post / 2025-01-01 / 1,234 words", "2025-01-01"],
            ),
            (
                everything(post("a")),
                vec![],
                [
                    "Post / 2025-01-01 / paused (2019) / 1,234 words / by Someone / draft / #ai #xr",
                    "2025-01-01 / paused (2019) / by Someone / draft / #ai #xr",
                ],
            ),
            (
                everything(note(&["AI", "No page", "A"])),
                folders,
                [
                    "2025-01-02 / paused (2019) / 1,234 words / by Someone / draft / #ai #xr",
                    "2025-01-02 / paused (2019) / by Someone / AI / No page / draft / #ai #xr",
                ],
            ),
        ] {
            assert_eq!(rows(&document, &folders), expected);
        }
    }

    #[test]
    fn a_blank_author_is_none() {
        let blank = Summary {
            authored_by: Some(" \n ".into()),
            ..post("a")
        };
        assert_eq!(rows(&blank, &vec![]), rows(&post("a"), &vec![]));
    }

    #[test]
    fn notes_without_modification_dates_use_their_creation_date() {
        let unmodified = Summary {
            last_modified: None,
            ..note(&["a"])
        };
        let [_, list] = rows(&unmodified, &vec![]);
        assert_eq!(list, "2025-01-01");
    }

    #[test]
    fn only_folders_with_a_page_are_links() {
        let folders = vec![
            ("AI".into(), Some("/notes/ai/".into())),
            ("No page".into(), None),
        ];
        let (html, _) = render(|context| folder_path(context.bump, &folders).unwrap());
        assert!(html.contains("<a href=\"/notes/ai/\""), "{html}");
        assert_eq!(html.matches("<a ").count(), 1, "{html}");
    }
}
