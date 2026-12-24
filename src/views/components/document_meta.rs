use paxhtml::{Element, bumpalo::Bump, html};
use paxsite_content::ProjectStatus;

use super::{TagList, TagListProps};
use crate::{
    components::{A, AProps, display_date},
    section::Section,
    util::number_to_comma_separated_string,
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
    let words = format!("{} words", number_to_comma_separated_string(word_count));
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
    let tags = document.tags.clone().filter(|tags| !tags.is_empty())?;
    Some(("metadata-tags", html! { in bump; <TagList tags={tags} /> }))
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use paxsite_content::{DocumentType, Stream};

    use super::*;
    use crate::views::testing;

    fn render(document: &Summary, word_count: Option<usize>, folders: &Folders) -> String {
        let (html, errors) = testing::render(|context| match word_count {
            Some(word_count) => document_meta(context, document, word_count),
            None => {
                let listed = Listed {
                    summary: Arc::new(document.clone()),
                    folders: Arc::new(folders.clone()),
                };
                summary_meta(context, &listed)
            }
        });
        assert_eq!(errors, [""; 0]);
        html.split_whitespace().collect()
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
        let html = render(&note, None, &folders);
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
