use paxsite_content::{DocumentType, Tag, tags_path};

use super::{
    data::{Listed, TagPage},
    *,
};
use crate::views::{
    components::{A, AProps, TagLabel, TagLabelProps, TagLink, TagLinkProps},
    listings::{index_row, inline_markdown, page_head, summary_list},
};

/// Under the page's title, here and in its preview.
pub const LEDE: &str = "all tags across the 'site";

/// Every tag with the number of documents that have it.
pub fn index<'a>(context: ViewContext<'a>, tags: &[(Tag, usize)]) -> paxhtml::Document<'a> {
    let bump = context.bump;
    // Most used first, then alphabetical.
    let mut tags = tags.to_vec();
    tags.sort_by(|(a, a_count), (b, b_count)| b_count.cmp(a_count).then_with(|| a.cmp(b)));
    let max = tags.iter().map(|(_, count)| *count).max().unwrap_or(1);

    layout(
        context,
        SocialMeta {
            title: Some("Tags".to_string()),
            description: Some(format!("All tags on {}", context.website_name)),
            url: Some(Route::Tags.abs_url(context.website_base_url)),
            type_: Some("website".to_string()),
            ..Default::default()
        }
        .with_preview(
            context.website_base_url,
            &crate::og_image::page_image_path("tags"),
        ),
        CurrentPage::Tags,
        html! { in bump;
            <div class="frame-narrow page-column">
                {page_head(bump, html! { in bump; {CurrentPage::Tags.name()} }, Some(html! { in bump; {LEDE} }))}
                <div class="index-groups">
                    {index_row(
                        bump,
                        "subjects",
                        html! { in bump; "Subjects" },
                        Some(html! { in bump; {format!("{} {}", tags.len(), crate::util::pluralize("tag", tags.len()))} }),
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
            </div>
        },
    )
}

pub fn tag_alias_redirect<'a>(
    context: ViewContext<'a>,
    canonical_tag: &str,
) -> paxhtml::Document<'a> {
    let to_url = Route::Tag {
        tag_id: canonical_tag.to_string(),
    }
    .url_path();
    let og_image_url = format!(
        "{}{}",
        context.website_base_url,
        crate::og_image::tag_image_path(canonical_tag),
    );

    super::redirect(
        context.bump,
        context.website_base_url,
        &to_url,
        Some(&og_image_url),
    )
}

pub fn tag<'a>(context: ViewContext<'a>, page: &TagPage) -> paxhtml::Document<'a> {
    let bump = context.bump;
    let tag_id = &page.tag;
    if page.description.is_none() {
        context
            .diagnostics
            .error(&tags_path(), format!("no description for \"{tag_id}\""));
    }

    layout(
        context,
        SocialMeta {
            title: Some(format!("#{tag_id}")),
            description: Some(format!("All content tagged with {tag_id}")),
            url: Some(
                Route::Tag {
                    tag_id: tag_id.to_string(),
                }
                .abs_url(context.website_base_url),
            ),
            type_: Some("website".to_string()),
            article_tag: Some(tag_id.to_string()),
            ..Default::default()
        }
        .with_preview(
            context.website_base_url,
            &crate::og_image::tag_image_path(tag_id),
        ),
        CurrentPage::Tags,
        html! { in bump;
            <div class="frame-narrow page-column">
                {page_head(
                    bump,
                    html! { in bump; <TagLabel tag={tag_id.to_string()} /> },
                    page.description.as_ref().map(|description| inline_markdown(context, description, &tags_path())),
                )}
                <p><A href={Route::Tags.url_path()}>"All tags →"</A></p>
                {page.documents.is_empty().then(|| html! { in bump;
                    <p class="empty-message">"nothing has this tag"</p>
                })}
                {tag_groups(context, &page.documents)}
            </div>
        },
    )
}

fn tag_groups<'a>(context: ViewContext<'a>, documents: &[Listed]) -> Element<'a> {
    let bump = context.bump;
    html! { in bump;
        <div class="index-groups">
            #{[
                (DocumentType::Blog, "Posts"),
                (DocumentType::Update, "Updates"),
                (DocumentType::Note, "Notes"),
            ].into_iter().filter_map(|(kind, label)| {
                let mut group: Vec<_> = documents.iter()
                    .filter(|document| document.summary.document_type() == kind)
                    .collect();
                group.sort_by(|a, b| {
                    let (a, b) = (&a.summary, &b.summary);
                    b.date().cmp(&a.date()).then_with(|| a.location.id.cmp(&b.location.id))
                });
                (!group.is_empty()).then(|| index_row(
                    bump,
                    &crate::util::slugify(label),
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
    use paxsite_content::parse_markdown;

    use super::*;
    use crate::views::{
        data::Summary,
        testing::{self, document_page, render, render_document},
    };

    /// Published in January 2025 on one day, and changed on another.
    fn document(kind: DocumentType, title: &str, day: u32, modified_day: u32) -> Listed {
        let date = |day| chrono::Utc.with_ymd_and_hms(2025, 1, day, 0, 0, 0).single();
        let mut summary = match kind {
            DocumentType::Note => testing::note(&["shared"]),
            _ => testing::post("shared"),
        };
        summary.location.document_type = kind;
        summary = Summary {
            title: title.into(),
            title_markdown: parse_markdown(title),
            datetime: date(day),
            last_modified: date(modified_day),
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
    fn tag_alias_redirects_to_canonical_tag_with_canonical_preview() {
        let (html, _) = render_document(|context| tag_alias_redirect(context, "canonical"));
        let parsed = scraper::Html::parse_document(&html);
        let attribute = |selector: &str, name: &str| {
            let selector = scraper::Selector::parse(selector).unwrap();
            let element = parsed.select(&selector).next().unwrap();
            element.value().attr(name).unwrap().to_string()
        };
        assert_eq!(
            attribute("meta[http-equiv='refresh']", "content"),
            "0; url=/tags/canonical/"
        );
        assert_eq!(
            attribute("meta[property='og:image']", "content"),
            "https://philpax.me/og-images/tags/canonical.png"
        );
        assert_eq!(
            attribute("link[rel='canonical']", "href"),
            "https://philpax.me/tags/canonical/"
        );
        assert!(html.contains("<a href=\"/tags/canonical/\""));
        assert!(!html.contains("class=\"frame-narrow\""));
    }

    #[test]
    fn tags_are_listed_by_use_and_then_by_name() {
        let tags = [("b".into(), 1), ("c".into(), 2), ("a".into(), 1)];
        let (html, _) = render_document(|context| index(context, &tags));
        let at = |tag: &str| html.find(&format!("href=\"/tags/{tag}/\"")).unwrap();
        assert!(at("c") < at("a") && at("a") < at("b"));
    }

    #[test]
    fn tag_page_separates_document_types_with_identical_ids() {
        let html = render_tag(vec![
            document(DocumentType::Note, "The note", 1, 4),
            document(DocumentType::Blog, "The post", 2, 2),
            document(DocumentType::Update, "The update", 3, 3),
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

    #[test]
    fn a_tag_without_a_description_is_an_error() {
        let page = TagPage {
            tag: "new".into(),
            description: None,
            documents: vec![],
        };
        let (html, errors) = render_document(|context| tag(context, &page));
        assert!(html.contains("nothing has this tag"));
        assert_eq!(
            errors,
            ["error: content/tags.toml: no description for \"new\""]
        );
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
            document(DocumentType::Blog, "Old post", 1, 5),
            document(DocumentType::Note, "Old note", 3, 3),
            document(DocumentType::Note, "New note", 1, 4),
            document(DocumentType::Blog, "New post", 2, 2),
        ];
        let (html, _) = render(|context| tag_groups(context, &documents));
        assert!(html.find("New post").unwrap() < html.find("Old post").unwrap());
        assert!(html.find("New note").unwrap() < html.find("Old note").unwrap());
    }

    #[test]
    fn note_header_renders_native_tags() {
        let note = document(DocumentType::Note, "The note", 1, 4);
        let page = document_page((*note.summary).clone(), "", Some(""));
        let (html, _) = render(|context| document::head(context, &page));
        assert!(html.contains("href=\"/tags/shared/\""));
        assert!(html.contains("class=\"tag-list\""));
    }
}
