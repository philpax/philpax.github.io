use paxhtml::{Element, bumpalo::Bump, html};
use paxsite_content::ProjectStatus;

use super::{A, AProps, TagList, TagListProps, display_date};
use crate::{
    content::{Document, DocumentType},
    views::{ViewContext, document::DRAFT},
};

/// Facts shown in a full document heading or a listing summary.
#[derive(Clone, Copy)]
pub enum MetadataLayout {
    Document,
    Summary,
}

/// A document's facts and tags, with slashes between nonempty segments.
pub fn document_meta<'a>(
    context: ViewContext<'a>,
    document: &Document,
    layout: MetadataLayout,
    folders: Vec<(String, Option<String>)>,
) -> Element<'a> {
    let bump = context.bump;
    let full = matches!(layout, MetadataLayout::Document);
    let kind = full
        .then_some(match document.document_type {
            DocumentType::Blog => Some("Post"),
            DocumentType::Update => Some("Update"),
            DocumentType::Note | DocumentType::Page => None,
        })
        .flatten();
    let tags = document.tags().cloned().unwrap_or_default();
    let segments = [
        kind.map(|kind| ("metadata-kind", html! { in bump; <span>{kind}</span> })),
        Some(("metadata-date", document_time(context, document))),
        document.metadata.status.as_ref()
            .map(|status| ("metadata-status", project_status(bump, status, StatusYear::Trailing))),
        full.then(|| ("metadata-words", html! { in bump;
            <span>{format!("{} words", crate::util::number_to_comma_separated_string(document.word_count))}</span>
        })),
        document.metadata.authored_by.as_deref()
            .map(str::trim)
            .filter(|author| !author.is_empty())
            .map(|author| ("metadata-author", html! { in bump; <span>"by "<em>{author}</em></span> })),
        (!folders.is_empty()).then(|| ("metadata-folders", folder_path(bump, folders))),
        document.metadata.draft.then(|| ("metadata-draft", html! { in bump; <em>{DRAFT}</em> })),
        (!tags.is_empty()).then(|| ("metadata-tags", html! { in bump; <TagList tags={tags} /> })),
    ];
    let class = match layout {
        MetadataLayout::Document => "metadata metadata-document",
        MetadataLayout::Summary => "metadata metadata-summary",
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
pub fn document_time<'a>(context: ViewContext<'a>, document: &Document) -> Element<'a> {
    let bump = context.bump;
    let when = match document.document_type {
        DocumentType::Note => document
            .metadata
            .last_modified
            .or(document.metadata.datetime),
        _ => document.metadata.datetime,
    };
    let Some(when) = when else {
        context.missing_datetime(document);
        return Element::Empty;
    };
    html! { in bump;
        <time datetime={when.to_rfc3339()}>{display_date(when.date_naive())}</time>
    }
}

/// A note's parent folders, linking only to folders with an index page.
pub fn folder_path<'a>(bump: &'a Bump, folders: Vec<(String, Option<String>)>) -> Element<'a> {
    html! { in bump;
        <span class="dated-path">
            #{folders.into_iter().enumerate().map(|(i, (name, route))| html! { in bump;
                <>
                    {(i > 0).then(|| separator(bump))}
                    {match route {
                        Some(route) => html! { in bump; <A href={route}>{name}</A> },
                        None => html! { in bump; <span>{name}</span> },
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
    use super::*;
    use crate::{
        content::Content,
        diagnostics::{Diagnostic, Diagnostics},
        image_store::ImageStore,
        syntax::SyntaxHighlighter,
        views::ViewContextBase,
    };
    use chrono::TimeZone;

    fn render(
        document: &Document,
        layout: MetadataLayout,
        folders: Vec<(String, Option<String>)>,
    ) -> String {
        let (html, diagnostics) = render_with_diagnostics(document, layout, folders);
        assert_eq!(diagnostics, []);
        html
    }

    fn render_with_diagnostics(
        document: &Document,
        layout: MetadataLayout,
        folders: Vec<(String, Option<String>)>,
    ) -> (String, Vec<Diagnostic>) {
        let syntax = SyntaxHighlighter::default();
        let content = Content::empty();
        let image_store = ImageStore::new(&content);
        let base = ViewContextBase {
            website_author: "test",
            website_name: "test",
            website_description: "test",
            website_base_url: "https://example.com",
            syntax: &syntax,
            content: &content,
            image_store: &image_store,
            generation_date: chrono::DateTime::UNIX_EPOCH,
        };
        let bump = Bump::new();
        let diagnostics = Diagnostics::default();
        let context = base.with_bump(&bump, &diagnostics);
        let html =
            paxhtml::Document::new(&bump, [document_meta(context, document, layout, folders)])
                .write_to_string()
                .unwrap()
                .split_whitespace()
                .collect();
        (html, diagnostics.into_vec())
    }

    #[test]
    fn a_missing_date_is_an_error() {
        let mut post = document(DocumentType::Blog);
        post.base.source_path = "content/blog/a/index.md".into();
        post.base.metadata.datetime = None;
        let (html, diagnostics) = render_with_diagnostics(&post, MetadataLayout::Document, vec![]);
        assert_eq!(
            diagnostics
                .iter()
                .map(Diagnostic::to_string)
                .collect::<Vec<_>>(),
            ["error: content/blog/a/index.md: no datetime in the frontmatter"]
        );
        assert!(!html.contains("<time") && html.contains("1,234words"));
    }

    fn document(kind: DocumentType) -> Document {
        let mut document = Document::empty();
        document.base.document_type = kind;
        document.base.metadata.datetime =
            Some(chrono::Utc.with_ymd_and_hms(2025, 1, 1, 0, 0, 0).unwrap());
        document.base.metadata.last_modified =
            Some(chrono::Utc.with_ymd_and_hms(2025, 1, 2, 0, 0, 0).unwrap());
        document.word_count = 1234;
        document
    }

    #[test]
    fn document_and_summary_rows_separate_nonempty_segments() {
        for kind in [DocumentType::Blog, DocumentType::Update, DocumentType::Note] {
            let mut document = document(kind);
            for layout in [MetadataLayout::Document, MetadataLayout::Summary] {
                let html = render(&document, layout, vec![]);
                let full = matches!(layout, MetadataLayout::Document);
                let expected = if full {
                    1 + usize::from(kind != DocumentType::Note)
                } else {
                    0
                };
                assert_eq!(html.matches("aria-hidden=\"true\"").count(), expected);
                assert!(!html.contains("metadata-tags"));
                assert_eq!(html.contains("1,234words"), full);
                assert_eq!(
                    html.contains("<span>Post</span>"),
                    full && kind == DocumentType::Blog
                );
                assert_eq!(
                    html.contains("<span>Update</span>"),
                    full && kind == DocumentType::Update
                );
                let day = if kind == DocumentType::Note {
                    "02"
                } else {
                    "01"
                };
                assert!(html.contains(&format!("2025-01-{day}T00:00:00+00:00")));
            }
            document.base.metadata.draft = true;
            document.base.metadata.taxonomies = Some(paxsite_content::DocumentTaxonomies {
                tags: vec!["ai".into()],
            });
            for layout in [MetadataLayout::Document, MetadataLayout::Summary] {
                let html = render(&document, layout, vec![]);
                let expected = match layout {
                    MetadataLayout::Document => 3 + usize::from(kind != DocumentType::Note),
                    MetadataLayout::Summary => 2,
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
        note.base.metadata.taxonomies = Some(paxsite_content::DocumentTaxonomies {
            tags: vec!["ai".into()],
        });
        let html = render(
            &note,
            MetadataLayout::Summary,
            vec![
                ("AI".into(), Some("/notes/ai/".into())),
                ("Missing < &".into(), None),
            ],
        );
        assert!(html.contains("href=\"/notes/ai/\""));
        assert!(html.contains("<span>Missing&lt;&amp;</span>"));
        assert!(html.find("<time").unwrap() < html.find("dated-path").unwrap());
        assert!(html.find("dated-path").unwrap() < html.find("metadata-tags").unwrap());
        assert_eq!(html.matches("aria-hidden=\"true\">/</span>").count(), 3);
    }

    #[test]
    fn author_credits_are_escaped_and_separated_in_both_layouts() {
        let mut note = document(DocumentType::Note);
        note.base.metadata.authored_by = Some("Claude < & Opus".into());
        for layout in [MetadataLayout::Document, MetadataLayout::Summary] {
            let html = render(&note, layout, vec![]);
            assert!(html.contains("<span>by<em>Claude&lt;&amp;Opus</em></span>"));
            assert!(!html.contains("< &"));
            assert!(html.find("<time").unwrap() < html.find("metadata-author").unwrap());
            let expected = if matches!(layout, MetadataLayout::Document) {
                2
            } else {
                1
            };
            assert_eq!(
                html.matches("aria-hidden=\"true\">/</span>").count(),
                expected
            );
        }
        note.base.metadata.authored_by = Some(" \n ".into());
        for layout in [MetadataLayout::Document, MetadataLayout::Summary] {
            assert!(!render(&note, layout, vec![]).contains("metadata-author"));
        }
    }

    #[test]
    fn project_status_follows_the_date_and_precedes_the_folders() {
        let mut note = document(DocumentType::Note);
        note.base.metadata.status = Some(paxsite_content::ProjectStatus {
            kind: paxsite_content::ProjectStatusKind::Paused,
            year: Some(2019),
        });
        let html = render(
            &note,
            MetadataLayout::Document,
            vec![("Projects".into(), Some("/notes/projects/".into()))],
        );
        assert!(html.contains("metadata-status"));
        assert!(html.contains("status-paused"));
        assert!(html.contains("status-year"));
        assert!(html.contains("2019"));
        assert!(
            html.find(">paused").unwrap() < html.find("status-year").unwrap(),
            "the metadata row puts the year after the state word: {html}"
        );
        assert!(html.find("<time").unwrap() < html.find("metadata-status").unwrap());
        assert!(html.find("metadata-status").unwrap() < html.find("dated-path").unwrap());

        note.base.metadata.status = None;
        assert!(!render(&note, MetadataLayout::Document, vec![]).contains("metadata-status"));
    }

    #[test]
    fn notes_without_modification_dates_use_their_creation_date() {
        let mut note = document(DocumentType::Note);
        note.base.metadata.last_modified = None;
        assert!(
            render(&note, MetadataLayout::Summary, vec![]).contains("2025-01-01T00:00:00+00:00")
        );
    }
}
