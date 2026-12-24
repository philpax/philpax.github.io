use paxhtml::{Document, Element, html};
use paxsite_content::{CONFIG, tags_path};

use super::{
    ViewContext,
    components::{TagLabel, TagLabelProps, TagLink, TagLinkProps},
    data::{Listed, TagPage, TagsPage},
    listings::{index_row, inline_markdown, page_head, section_head, summary_list},
    page::{PageInfo, narrow},
};
use crate::{
    components::{A, AProps},
    route::Route,
    section::Section,
    util::{pluralize, slugify},
};

pub fn index<'a>(context: ViewContext<'a>, TagsPage(tags): &TagsPage) -> Document<'a> {
    let bump = context.bump;
    // Most used first, then alphabetical.
    let mut tags = tags.clone();
    tags.sort_by(|(a, a_count), (b, b_count)| b_count.cmp(a_count).then_with(|| a.cmp(b)));
    let max = tags.iter().map(|(_, count)| *count).max().unwrap_or(1);

    let content = html! { in bump;
        <>
            {section_head(bump, Section::Tags)}
            <div class="index-groups">
                {index_row(
                    bump,
                    "subjects",
                    html! { in bump; "Subjects" },
                    Some(html! { in bump; {format!("{} {}", tags.len(), pluralize("tag", tags.len()))} }),
                    html! { in bump;
                        <ul class="tag-index">
                            #{tags.iter().map(|(tag, count)| html! { in bump;
                                <li>
                                    <TagLink tag={tag.clone()} />
                                    <span ariaHidden="true" class="tag-index-bar" style={format!("width: {:.1}%", *count as f64 / max as f64 * 100.0)}></span>
                                    <span class="tag-index-count">{count.to_string()}</span>
                                </li>
                            })}
                        </ul>
                    },
                )}
            </div>
        </>
    };
    let description = format!("All tags on {}", CONFIG.name);
    let info = PageInfo::new(
        Route::Section(Section::Tags),
        Some("Tags".to_string()),
        description,
    );
    narrow(context, info, content)
}

pub fn tag<'a>(context: ViewContext<'a>, page: &TagPage) -> Document<'a> {
    let bump = context.bump;
    let tag = &page.tag;
    let description = (page.description.as_ref())
        .map(|description| inline_markdown(context, description, &tags_path()));
    let content = html! { in bump;
        <>
            {page_head(bump, html! { in bump; <TagLabel tag={tag.clone()} /> }, description)}
            <p><A href={Route::Section(Section::Tags).url()}>"All tags →"</A></p>
            {page.documents.is_empty().then(|| html! { in bump;
                <p class="empty-message">"nothing has this tag"</p>
            })}
            {tag_groups(context, &page.documents)}
        </>
    };
    let info = PageInfo {
        tags: Some(tag.clone()),
        ..PageInfo::new(
            Route::Tag(tag.clone()),
            Some(format!("#{tag}")),
            format!("All content tagged with {tag}"),
        )
    };
    narrow(context, info, content)
}

// --- Private implementation details ---

fn tag_groups<'a>(context: ViewContext<'a>, documents: &[Listed]) -> Element<'a> {
    let bump = context.bump;
    html! { in bump;
        <div class="index-groups">
            #{Section::NAV.into_iter().filter_map(|section| {
                let label = pluralize(section.document()?, 2);
                let mut group: Vec<_> = documents.iter()
                    .filter(|document| Section::of(document.summary.document_type()) == Some(section))
                    .collect();
                group.sort_by(|a, b| {
                    let (a, b) = (&a.summary, &b.summary);
                    b.date().cmp(&a.date()).then_with(|| a.location.id.cmp(&b.location.id))
                });
                (!group.is_empty()).then(|| index_row(
                    bump,
                    &slugify(&label),
                    html! { in bump; {label} },
                    None,
                    summary_list(context, group, "8"),
                ))
            })}
        </div>
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use chrono::TimeZone as _;
    use paxsite_content::{DocumentType, Stream, parse_markdown};

    use super::*;
    use crate::views::{
        data::Summary,
        document,
        testing::{self, document_page, render, render_document},
    };

    const BLOG: DocumentType = DocumentType::Post(Stream::Blog);
    const UPDATE: DocumentType = DocumentType::Post(Stream::Updates);

    /// Published in January 2025 on one day, and changed on another.
    fn document(kind: DocumentType, title: &str, day: u32, modified_day: u32) -> Listed {
        let date = |day| chrono::Utc.with_ymd_and_hms(2025, 1, day, 0, 0, 0).unwrap();
        let mut summary = match kind {
            DocumentType::Note => testing::note(&["shared"]),
            _ => testing::post("shared"),
        };
        summary.location.document_type = kind;
        summary = Summary {
            title: title.into(),
            title_markdown: parse_markdown(title),
            datetime: date(day),
            last_modified: Some(date(modified_day)),
            tags: Some(vec!["shared".into()]),
            ..summary
        };
        Listed {
            summary: Arc::new(summary),
            folders: Arc::default(),
        }
    }

    fn render_tag(documents: Vec<Listed>) -> String {
        let page = TagPage {
            tag: "shared".into(),
            description: Some(parse_markdown("Shared subject")),
            documents,
        };
        let (html, errors) = render_document(|context| tag(context, &page));
        assert_eq!(errors, [""; 0]);
        html
    }

    #[test]
    fn tags_are_listed_by_use_and_then_by_name() {
        let tags = [("b", 1), ("c", 2), ("a", 1)];
        let tags = TagsPage(tags.map(|(tag, count)| (tag.into(), count)).into());
        let (html, _) = render_document(|context| index(context, &tags));
        let at = |tag: &str| html.find(&format!("href=\"/tags/{tag}/\"")).unwrap();
        assert!(at("c") < at("a") && at("a") < at("b"));
    }

    #[test]
    fn tag_page_separates_document_types_with_identical_ids() {
        let html = render_tag(vec![
            document(DocumentType::Note, "The note", 1, 4),
            document(BLOG, "The post", 2, 2),
            document(UPDATE, "The update", 3, 3),
        ]);
        assert!(html.contains("<link rel=\"canonical\" href=\"https://philpax.me/tags/shared/\">"));
        let html = html.split_whitespace().collect::<Vec<_>>().join(" ");
        let posts = html.find("<h2 id=\"posts\">").unwrap();
        let updates = html.find("<h2 id=\"updates\">").unwrap();
        let notes = html.find("<h2 id=\"notes\">").unwrap();
        assert!(posts < updates && updates < notes);
        assert!(html[posts..updates].contains("href=\"/blog/shared/\""));
        assert!(html[updates..notes].contains("href=\"/updates/shared/\""));
        assert!(html[notes..].contains("href=\"/notes/shared/\""));
        assert!(html[notes..].contains("2025-01-04T00:00:00+00:00"));
        for group in [&html[posts..updates], &html[updates..notes], &html[notes..]] {
            assert!(group.contains("<article class=\"summary\">"));
            assert!(group.contains("<div class=\"metadata metadata-summary\">"));
            assert!(group.find("<h3").unwrap() < group.find("<time").unwrap());
            assert!(!group.contains("class=\"dated-row\""));
        }
    }

    /// That is an error of the site rather than of the page.
    #[test]
    fn a_tag_can_have_no_description_and_no_documents() {
        let page = TagPage {
            tag: "new".into(),
            description: None,
            documents: vec![],
        };
        let (html, errors) = render_document(|context| tag(context, &page));
        assert!(html.contains("nothing has this tag"));
        assert_eq!(errors, [""; 0]);
    }

    #[test]
    fn note_only_tag_omits_empty_groups() {
        let html = render_tag(vec![document(DocumentType::Note, "The note", 1, 4)]);
        assert!(html.contains("<h2 id=\"notes\">"));
        assert!(!html.contains("<h2 id=\"posts\">"));
        assert!(!html.contains("<h2 id=\"updates\">"));
    }

    #[test]
    fn tag_groups_sort_posts_by_publication_and_notes_by_modification() {
        let documents = [
            document(BLOG, "Old post", 1, 5),
            document(DocumentType::Note, "Old note", 3, 3),
            document(DocumentType::Note, "New note", 1, 4),
            document(BLOG, "New post", 2, 2),
        ];
        let (html, _) = render(|context| tag_groups(context, &documents));
        assert!(html.find("New post").unwrap() < html.find("Old post").unwrap());
        assert!(html.find("New note").unwrap() < html.find("Old note").unwrap());
    }

    #[test]
    fn note_header_renders_native_tags() {
        let note = document(DocumentType::Note, "The note", 1, 4);
        let page = document_page((*note.summary).clone(), "", Some(""));
        let (html, _) = render(|context| document::render(context, &page).article);
        assert!(html.contains("href=\"/tags/shared/\""));
        assert!(html.contains("class=\"tag-list\""));
    }
}
