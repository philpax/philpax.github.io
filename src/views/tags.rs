use std::path::Path;

use super::*;
use crate::{
    content::{DocumentType, TAG_DESCRIPTIONS_PATH},
    views::{
        components::{A, AProps, TagLabel, TagLabelProps, TagLink, TagLinkProps},
        listings::{index_row, inline_markdown, page_head, summary_list},
    },
};

/// Under the page's title, here and in its preview.
pub const LEDE: &str = "all tags across the 'site";

pub fn index<'a>(context: ViewContext<'a>) -> paxhtml::Document<'a> {
    let bump = context.bump;
    let content = &context.content;
    // Most used first, then alphabetical.
    let mut tags: Vec<(&String, usize)> = content
        .tags
        .iter()
        .map(|(tag, docs)| (tag, docs.len()))
        .collect();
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
                                        <TagLink tag={tag.to_string()} />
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

pub fn tag<'a>(context: ViewContext<'a>, tag_id: &str) -> paxhtml::Document<'a> {
    let bump = context.bump;
    let content = &context.content;

    let source_path = Path::new(TAG_DESCRIPTIONS_PATH);
    let description = content.tag_descriptions.get(tag_id).map(String::as_str);
    if description.is_none() {
        context
            .diagnostics
            .error(source_path, format!("no description for \"{tag_id}\""));
    }

    let tagged_documents: Vec<_> = content
        .tags
        .get(tag_id)
        .into_iter()
        .flatten()
        .filter_map(|(kind, id)| content.document_by_id(*kind, id))
        .collect();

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
                    description.map(|description| inline_markdown(context, description, source_path)),
                )}
                <p><A href={Route::Tags.url_path()}>"All tags →"</A></p>
                {tagged_documents.is_empty().then(|| html! { in bump;
                    <p class="empty-message">"nothing has this tag"</p>
                })}
                {tag_groups(context, &tagged_documents)}
            </div>
        },
    )
}

fn tag_groups<'a>(context: ViewContext<'a>, documents: &[&Document]) -> Element<'a> {
    let bump = context.bump;
    html! { in bump;
        <div class="index-groups">
            #{[
                (DocumentType::Blog, "Posts"),
                (DocumentType::Update, "Updates"),
                (DocumentType::Note, "Notes"),
            ].into_iter().filter_map(|(kind, label)| {
                let mut group: Vec<_> = documents.iter().copied()
                    .filter(|document| document.document_type == kind)
                    .collect();
                group.sort_by(|a, b| {
                    let when = |doc: &Document| match kind {
                        DocumentType::Note => doc.metadata.last_modified.or(doc.metadata.datetime),
                        _ => doc.metadata.datetime,
                    };
                    when(b).cmp(&when(a)).then_with(|| a.id.cmp(&b.id))
                });
                (!group.is_empty()).then(|| index_row(
                    bump,
                    &crate::util::slugify(label),
                    html! { in bump; {label} },
                    None,
                    summary_list(context, group.into_iter(), "8"),
                ))
            })}
        </div>
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::diagnostics::Diagnostics;
    use crate::{
        content::{Content, DocumentCollection, DocumentLeafNode},
        image_store::ImageStore,
        syntax::SyntaxHighlighter,
    };
    use paxhtml::bumpalo::Bump;
    use std::collections::HashMap;

    fn document(kind: DocumentType, title: &str, day: u32, modified_day: u32) -> Document {
        let mut document = Document::empty();
        document.base.document_type = kind;
        document.base.id = vec!["shared".into()];
        document.base.display_path = vec![title.into()];
        document.base.metadata.title = title.into();
        document.base.metadata.datetime = Some(
            chrono::DateTime::parse_from_rfc3339(&format!("2025-01-{day:02}T00:00:00Z"))
                .unwrap()
                .to_utc(),
        );
        document.base.metadata.last_modified = Some(
            chrono::DateTime::parse_from_rfc3339(&format!("2025-01-{modified_day:02}T00:00:00Z"))
                .unwrap()
                .to_utc(),
        );
        document.base.metadata.taxonomies = Some(paxsite_content::DocumentTaxonomies {
            tags: vec!["shared".into()],
        });
        document
    }

    fn render_tag(content: &Content) -> String {
        let syntax = SyntaxHighlighter::default();
        let image_store = ImageStore::new(content);
        let bump = Bump::new();
        let diagnostics = Diagnostics::default();
        let context = ViewContextBase {
            website_author: "test",
            website_name: "test",
            website_description: "test",
            website_base_url: "https://example.com",
            syntax: &syntax,
            content,
            image_store: &image_store,
            generation_date: chrono::Utc::now(),
        };
        tag(context.with_bump(&bump, &diagnostics), "shared")
            .write_to_string()
            .unwrap()
    }

    fn render_tag_alias_redirect(content: &Content, canonical_tag: &str) -> String {
        let syntax = SyntaxHighlighter::default();
        let image_store = ImageStore::new(content);
        let bump = Bump::new();
        let diagnostics = Diagnostics::default();
        let context = ViewContextBase {
            website_author: "test",
            website_name: "test",
            website_description: "test",
            website_base_url: "https://example.com",
            syntax: &syntax,
            content,
            image_store: &image_store,
            generation_date: chrono::Utc::now(),
        };
        tag_alias_redirect(context.with_bump(&bump, &diagnostics), canonical_tag)
            .write_to_string()
            .unwrap()
    }

    fn render_index(content: &Content) -> String {
        let syntax = SyntaxHighlighter::default();
        let image_store = ImageStore::new(content);
        let bump = Bump::new();
        let diagnostics = Diagnostics::default();
        let context = ViewContextBase {
            website_author: "test",
            website_name: "test",
            website_description: "test",
            website_base_url: "https://example.com",
            syntax: &syntax,
            content,
            image_store: &image_store,
            generation_date: chrono::Utc::now(),
        };
        index(context.with_bump(&bump, &diagnostics))
            .write_to_string()
            .unwrap()
    }

    #[test]
    fn tag_alias_redirects_to_canonical_tag_with_canonical_preview() {
        let html = render_tag_alias_redirect(&Content::empty(), "canonical");
        let parsed = scraper::Html::parse_document(&html);
        let refresh = scraper::Selector::parse("meta[http-equiv='refresh']").unwrap();
        assert_eq!(
            parsed
                .select(&refresh)
                .next()
                .unwrap()
                .value()
                .attr("content"),
            Some("0; url=/tags/canonical/")
        );
        let preview = scraper::Selector::parse("meta[property='og:image']").unwrap();
        assert_eq!(
            parsed
                .select(&preview)
                .next()
                .unwrap()
                .value()
                .attr("content"),
            Some("https://example.com/og-images/tags/canonical.png")
        );
        let canonical = scraper::Selector::parse("link[rel='canonical']").unwrap();
        assert_eq!(
            parsed
                .select(&canonical)
                .next()
                .unwrap()
                .value()
                .attr("href"),
            Some("https://example.com/tags/canonical/")
        );
        assert!(html.contains("<a href=\"/tags/canonical/\""));
        assert!(!html.contains("class=\"frame-narrow\""));
        assert!(!html.contains("class=\"tag-index\""));
        assert!(!html.contains("index-groups"));
        assert!(!html.contains("#alias"));
    }

    #[test]
    fn tag_index_omits_alias_names() {
        let mut content = Content::empty();
        content.tags.insert("canonical".into(), Vec::new());
        content
            .tag_aliases
            .insert("alias".into(), "canonical".into());

        let html = render_index(&content);
        assert!(html.contains("href=\"/tags/canonical/\""));
        assert!(!html.contains("href=\"/tags/alias/\""));
        assert!(!html.contains(">#alias<"));
    }

    #[test]
    fn tag_page_separates_document_types_with_identical_ids() {
        let mut content = Content::empty();
        content.blog = DocumentCollection {
            documents: vec![document(DocumentType::Blog, "The post", 2, 2)],
            document_key_to_id: HashMap::from([(vec!["shared".into()], 0)]),
        };
        content.updates = DocumentCollection {
            documents: vec![document(DocumentType::Update, "The update", 3, 3)],
            document_key_to_id: HashMap::from([(vec!["shared".into()], 0)]),
        };
        content.notes.documents.index = Some(DocumentLeafNode::Document(Box::new(document(
            DocumentType::Note,
            "The note",
            1,
            4,
        ))));
        content.tags.insert(
            "shared".into(),
            [DocumentType::Blog, DocumentType::Update, DocumentType::Note]
                .into_iter()
                .map(|kind| (kind, vec!["shared".into()]))
                .collect(),
        );
        content
            .tag_descriptions
            .insert("shared".into(), "Shared subject".into());
        let html = render_tag(&content);
        assert!(
            html.contains("<link rel=\"canonical\" href=\"https://example.com/tags/shared/\">")
        );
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
        let content = Content::empty();
        let syntax = SyntaxHighlighter::default();
        let image_store = ImageStore::new(&content);
        let bump = Bump::new();
        let diagnostics = Diagnostics::default();
        let context = ViewContextBase {
            website_author: "test",
            website_name: "test",
            website_description: "test",
            website_base_url: "https://example.com",
            syntax: &syntax,
            content: &content,
            image_store: &image_store,
            generation_date: chrono::Utc::now(),
        };
        let html = tag(context.with_bump(&bump, &diagnostics), "new")
            .write_to_string()
            .unwrap();
        assert!(html.contains("nothing has this tag"));
        let errors: Vec<_> = diagnostics
            .into_vec()
            .iter()
            .map(|d| d.to_string())
            .collect();
        assert_eq!(
            errors,
            ["error: content/tags.toml: no description for \"new\""]
        );
    }

    #[test]
    fn note_only_tag_omits_empty_groups() {
        let mut content = Content::empty();
        content.notes.documents.index = Some(DocumentLeafNode::Document(Box::new(document(
            DocumentType::Note,
            "The note",
            1,
            4,
        ))));
        content.tags.insert(
            "shared".into(),
            vec![(DocumentType::Note, vec!["shared".into()])],
        );
        content
            .tag_descriptions
            .insert("shared".into(), "Shared subject".into());
        let html = render_tag(&content)
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        assert!(html.contains("<h2 id=\"notes\">"));
        assert!(!html.contains("<h2 id=\"posts\">"));
        assert!(!html.contains("<h2 id=\"updates\">"));
    }

    #[test]
    fn tag_groups_sort_posts_by_publication_and_notes_by_modification() {
        let post_old = document(DocumentType::Blog, "Old post", 1, 5);
        let post_new = document(DocumentType::Blog, "New post", 2, 2);
        let note_old = document(DocumentType::Note, "Old note", 3, 3);
        let note_new = document(DocumentType::Note, "New note", 1, 4);
        let content = Content::empty();
        let syntax = SyntaxHighlighter::default();
        let image_store = ImageStore::new(&content);
        let bump = Bump::new();
        let diagnostics = Diagnostics::default();
        let context = ViewContextBase {
            website_author: "test",
            website_name: "test",
            website_description: "test",
            website_base_url: "https://example.com",
            syntax: &syntax,
            content: &content,
            image_store: &image_store,
            generation_date: chrono::Utc::now(),
        };
        let groups = tag_groups(
            context.with_bump(&bump, &diagnostics),
            &[&post_old, &note_old, &note_new, &post_new],
        );
        let html = paxhtml::Document::new(&bump, [groups])
            .write_to_string()
            .unwrap();
        assert!(html.find("New post").unwrap() < html.find("Old post").unwrap());
        assert!(html.find("New note").unwrap() < html.find("Old note").unwrap());
    }

    #[test]
    fn note_header_renders_native_tags() {
        let note = document(DocumentType::Note, "The note", 1, 4);
        let content = Content::empty();
        let syntax = SyntaxHighlighter::default();
        let image_store = ImageStore::new(&content);
        let bump = Bump::new();
        let diagnostics = Diagnostics::default();
        let context = ViewContextBase {
            website_author: "test",
            website_name: "test",
            website_description: "test",
            website_base_url: "https://example.com",
            syntax: &syntax,
            content: &content,
            image_store: &image_store,
            generation_date: chrono::Utc::now(),
        };
        let head = document::head(context.with_bump(&bump, &diagnostics), &note);
        let html = paxhtml::Document::new(&bump, [head])
            .write_to_string()
            .unwrap();
        assert!(html.contains("href=\"/tags/shared/\""));
        assert!(html.contains("class=\"tag-list\""));
    }
}
