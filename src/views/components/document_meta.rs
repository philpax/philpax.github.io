use paxhtml::{Element, bumpalo::Bump, html};
use paxsite_content::ProjectStatus;

use super::{TagList, TagListProps};
use crate::{
    components::{A, AProps, display_date},
    section::Section,
    views::{
        ViewContext,
        data::{Folders, Summary},
        document::DRAFT,
    },
};

/// A document's facts and tags, with slashes between nonempty segments. A document's own
/// page also gives its kind and its word count; a list has neither.
pub fn document_meta<'a>(
    context: ViewContext<'a>,
    document: &Summary,
    word_count: Option<usize>,
    folders: &Folders,
) -> Element<'a> {
    let bump = context.bump;
    let section = Section::of(document.document_type());
    let kind = section.and_then(Section::document);
    let kind = kind.filter(|_| word_count.is_some() && !document.is_note());
    let tags = document.tags.clone().unwrap_or_default();
    let segments = [
        kind.map(|kind| ("metadata-kind", html! { in bump; <span>{kind}</span> })),
        Some(("metadata-date", document_time(context, document))),
        document.status.as_ref()
            .map(|status| ("metadata-status", project_status(bump, status, StatusYear::Trailing))),
        word_count.map(|count| ("metadata-words", html! { in bump;
            <span>{format!("{} words", crate::util::number_to_comma_separated_string(count))}</span>
        })),
        document.authored_by.as_deref()
            .map(str::trim)
            .filter(|author| !author.is_empty())
            .map(|author| ("metadata-author", html! { in bump; <span>"by "<em>{author}</em></span> })),
        (!folders.is_empty()).then(|| ("metadata-folders", folder_path(bump, folders))),
        document.draft.then(|| ("metadata-draft", html! { in bump; <em>{DRAFT}</em> })),
        (!tags.is_empty()).then(|| ("metadata-tags", html! { in bump; <TagList tags={tags} /> })),
    ];
    let class = match word_count {
        Some(_) => "metadata metadata-document",
        None => "metadata metadata-summary",
    };
    html! { in bump;
        <div class={class}>
            #{segments.into_iter().flatten().enumerate().map(|(i, (class, segment))| html! { in bump;
                <div class={format!("metadata-segment {class}")}>
                    {(i > 0).then(|| separator(bump))}
                    {segment}
                </div>
            })}
        </div>
    }
}

/// Where a status's year sits relative to its state word.
#[derive(Clone, Copy)]
pub enum StatusYear {
    /// `2026 | paused`, where the segments are spread across a band.
    Leading,
    /// `paused (2026)`, in a line of slash-separated metadata.
    Trailing,
}

/// A project's lifecycle state, in the state's own colour, with the year in the
/// faint ink on whichever side suits the context.
pub fn project_status<'a>(bump: &'a Bump, status: &ProjectStatus, year: StatusYear) -> Element<'a> {
    let kind = status.kind.label();
    let class = format!("status status-{kind}");
    match year {
        StatusYear::Leading => html! { in bump;
            <span class={class}>
                {status.year.map(|year| html! { in bump;
                    <>
                        <span class="status-year">{year.to_string()}</span>
                        <span class="status-separator" ariaHidden="true">" | "</span>
                    </>
                })}
                {kind}
            </span>
        },
        StatusYear::Trailing => html! { in bump;
            <span class={class}>
                {kind}
                {status.year.map(|year| html! { in bump;
                    <span class="status-year">{format!(" ({year})")}</span>
                })}
            </span>
        },
    }
}

/// Publish date of a post or update, or a note's last modification date.
pub fn document_time<'a>(context: ViewContext<'a>, document: &Summary) -> Element<'a> {
    let bump = context.bump;
    let Some(when) = document.date() else {
        context.missing_datetime(document);
        return Element::Empty;
    };
    html! { in bump;
        <time datetime={when.to_rfc3339()}>{display_date(when.date_naive())}</time>
    }
}

/// A note's parent folders, linking only to folders with an index page.
pub fn folder_path<'a>(bump: &'a Bump, folders: &Folders) -> Element<'a> {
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
}

fn separator(bump: &Bump) -> Element<'_> {
    html! { in bump; <span ariaHidden="true">" / "</span> }
}

#[cfg(test)]
mod tests {
    use paxsite_content::{DocumentType, Stream};

    use super::*;
    use crate::views::testing;

    fn render(document: &Summary, word_count: Option<usize>, folders: &Folders) -> String {
        let (html, errors) = render_with_errors(document, word_count, folders);
        assert_eq!(errors, [""; 0]);
        html
    }

    fn render_with_errors(
        document: &Summary,
        word_count: Option<usize>,
        folders: &Folders,
    ) -> (String, Vec<String>) {
        let (html, errors) =
            testing::render(|context| document_meta(context, document, word_count, folders));
        (html.split_whitespace().collect(), errors)
    }

    const BLOG: DocumentType = DocumentType::Post(Stream::Blog);
    const UPDATE: DocumentType = DocumentType::Post(Stream::Updates);

    /// On its own page and in a list.
    const LAYOUTS: [Option<usize>; 2] = [Some(1234), None];

    fn document(kind: DocumentType) -> Summary {
        let mut document = match kind {
            DocumentType::Note => testing::note(&["a"]),
            _ => testing::post("a"),
        };
        document.location.document_type = kind;
        document
    }

    #[test]
    fn a_missing_date_is_an_error() {
        let mut post = document(BLOG);
        post.datetime = None;
        let (html, errors) = render_with_errors(&post, Some(1234), &vec![]);
        assert_eq!(
            errors,
            ["error: content/blog/a/index.md: no datetime in the frontmatter"]
        );
        assert!(!html.contains("<time") && html.contains("1,234words"));
    }

    #[test]
    fn document_and_summary_rows_separate_nonempty_segments() {
        for kind in [BLOG, UPDATE, DocumentType::Note] {
            let mut document = document(kind);
            for words in LAYOUTS {
                let html = render(&document, words, &vec![]);
                let full = words.is_some();
                let expected = if full {
                    1 + usize::from(kind != DocumentType::Note)
                } else {
                    0
                };
                assert_eq!(html.matches("aria-hidden=\"true\"").count(), expected);
                assert!(!html.contains("metadata-tags"));
                assert_eq!(html.contains("1,234words"), full);
                assert_eq!(html.contains("<span>Post</span>"), full && kind == BLOG);
                assert_eq!(html.contains("<span>Update</span>"), full && kind == UPDATE);
                let day = if kind == DocumentType::Note {
                    "02"
                } else {
                    "01"
                };
                assert!(html.contains(&format!("2025-01-{day}T00:00:00+00:00")));
            }
            document.draft = true;
            document.tags = Some(vec!["ai".into()]);
            for words in LAYOUTS {
                let html = render(&document, words, &vec![]);
                let expected = match words {
                    Some(_) => 3 + usize::from(kind != DocumentType::Note),
                    None => 2,
                };
                assert_eq!(
                    html.matches("aria-hidden=\"true\">/</span>").count(),
                    expected
                );
                assert!(html.find("<time").unwrap() < html.find("<em>draft</em>").unwrap());
                assert!(html.find("<em>draft</em>").unwrap() < html.find("metadata-tags").unwrap());
                assert!(html.contains("href=\"/tags/ai/\""));
            }
        }
    }

    #[test]
    fn note_paths_appear_before_tags_and_keep_unlinked_folders() {
        let mut note = document(DocumentType::Note);
        note.tags = Some(vec!["ai".into()]);
        let folders = vec![
            ("AI".into(), Some("/notes/ai/".into())),
            ("Missing < &".into(), None),
        ];
        let html = render(&note, None, &folders);
        assert!(html.contains("href=\"/notes/ai/\""));
        assert!(html.contains("<span>Missing&lt;&amp;</span>"));
        assert!(html.find("<time").unwrap() < html.find("dated-path").unwrap());
        assert!(html.find("dated-path").unwrap() < html.find("metadata-tags").unwrap());
        assert_eq!(html.matches("aria-hidden=\"true\">/</span>").count(), 3);
    }

    #[test]
    fn author_credits_are_escaped_and_separated_in_both_layouts() {
        let mut note = document(DocumentType::Note);
        note.authored_by = Some("Claude < & Opus".into());
        for words in LAYOUTS {
            let html = render(&note, words, &vec![]);
            assert!(html.contains("<span>by<em>Claude&lt;&amp;Opus</em></span>"));
            assert!(!html.contains("< &"));
            assert!(html.find("<time").unwrap() < html.find("metadata-author").unwrap());
            assert_eq!(
                html.matches("aria-hidden=\"true\">/</span>").count(),
                1 + usize::from(words.is_some())
            );
        }
        note.authored_by = Some(" \n ".into());
        for words in LAYOUTS {
            assert!(!render(&note, words, &vec![]).contains("metadata-author"));
        }
    }

    #[test]
    fn project_status_follows_the_date_and_precedes_the_folders() {
        let mut note = document(DocumentType::Note);
        note.status = Some(ProjectStatus {
            kind: paxsite_content::ProjectStatusKind::Paused,
            year: Some(2019),
        });
        let folders = vec![("Projects".into(), Some("/notes/projects/".into()))];
        let html = render(&note, Some(1234), &folders);
        assert!(html.contains("metadata-status"));
        assert!(html.contains("status-paused"));
        assert!(html.contains("2019"));
        assert!(
            html.find(">paused").unwrap() < html.find("status-year").unwrap(),
            "the metadata row puts the year after the state word: {html}"
        );
        assert!(html.find("<time").unwrap() < html.find("metadata-status").unwrap());
        assert!(html.find("metadata-status").unwrap() < html.find("dated-path").unwrap());

        note.status = None;
        assert!(!render(&note, Some(1234), &vec![]).contains("metadata-status"));
    }

    #[test]
    fn notes_without_modification_dates_use_their_creation_date() {
        let mut note = document(DocumentType::Note);
        note.last_modified = None;
        assert!(render(&note, None, &vec![]).contains("2025-01-01T00:00:00+00:00"));
    }
}
