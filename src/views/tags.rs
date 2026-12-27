use paxhtml::{Element, bumpalo::Bump, html};
use paxsite_content::{
    CONFIG, SectionId, slugify,
    tags::{Tag, tag_description, tag_index, tag_members, tags_path, tags_section},
};
use paxsite_engine::Cx;

use super::{
    ViewContext,
    components::{A, AProps, tag_label, tag_link},
    frame::{PageInfo, narrow},
    listings::{Listed, index_row, page_head, section_head, summary_list},
    tree::{Origin, Text, prepare_line},
};
use crate::{site::Route, util::pluralize};

pub struct TagsPage {
    pub section: SectionId,
    pub tags: Vec<TagCount>,
}

#[derive(Clone)]
pub struct TagCount {
    pub tag: Tag,
    /// How many documents have it.
    pub count: usize,
}

impl TagsPage {
    pub async fn load(cx: &Cx, section: SectionId) -> Self {
        let index = cx.get(tag_index()).await;
        let tags = index.iter().map(|(tag, documents)| TagCount {
            tag: tag.clone(),
            count: documents.len(),
        });
        Self {
            section,
            tags: tags.collect(),
        }
    }
}

pub struct TagPage {
    pub tag: Tag,
    pub description: Option<Text>,
    pub documents: Vec<Listed>,
}

impl TagPage {
    pub async fn load(cx: &Cx, tag: Tag) -> Self {
        let documents = cx.get(tag_members(tag.clone())).await;
        let description = cx.get(tag_description(tag.clone())).await;
        Self {
            description: match &*description {
                Some(text) => Some(prepare_line(cx, text, Origin::any_page(&tags_path())).await),
                None => None,
            },
            documents: Listed::load_all(cx, &documents).await,
            tag,
        }
    }
}

pub fn index<'a>(context: ViewContext<'a>, page: &TagsPage) -> Element<'a> {
    let bump = context.bump;
    let mut tags = page.tags.clone();
    tags.sort_by(|a, b| (b.count.cmp(&a.count)).then_with(|| a.tag.cmp(&b.tag)));
    let max = tags.iter().map(|tag| tag.count).max().unwrap_or(1);

    let content = html! { in bump;
        <>
            {section_head(bump, page.section)}
            <div class="index-groups">
                {index_row(
                    bump,
                    "subjects",
                    html! { in bump; "Subjects" },
                    Some(html! { in bump; {format!("{} {}", tags.len(), pluralize("tag", tags.len()))} }),
                    html! { in bump;
                        <ul class="tag-index">
                            #{tags.iter().map(|TagCount { tag, count }| html! { in bump;
                                <li>
                                    {tag_link(bump, tag)}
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
    narrow(context, PageInfo::of_section(page.section), content)
}

pub fn tag<'a>(context: ViewContext<'a>, page: &TagPage) -> Element<'a> {
    let bump = context.bump;
    let tag = &page.tag;
    let description = page.description.as_ref();
    let description = description.map(|description| description.line(bump));
    let content = html! { in bump;
        <>
            {page_head(bump, tag_label(bump, tag), description)}
            <p><A href={Route::Section(tags_section()).url()}>"All tags →"</A></p>
            {page.documents.is_empty().then(|| html! { in bump;
                <p class="empty-message">"nothing has this tag"</p>
            })}
            {tag_groups(bump, &page.documents)}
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

fn tag_groups<'a>(bump: &'a Bump, documents: &[Listed]) -> Element<'a> {
    html! { in bump;
        <div class="index-groups">
            #{CONFIG.sections().filter_map(|section| {
                let label = format!("{}s", section.noun?);
                let mut group: Vec<_> = documents.iter()
                    .filter(|document| document.summary.location.section == Some(section))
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
                    summary_list(bump, group, "8"),
                ))
            })}
        </div>
    }
}

#[cfg(test)]
mod tests {
    use chrono::TimeZone as _;
    use paxsite_content::{Kind, SectionId, Summary};

    use super::*;
    use crate::views::testing::{self, listed, render, render_page};

    /// Published and last changed on these days of January 2025.
    fn document(section: &str, title: &str, day: u32, modified_day: u32) -> Listed {
        let date = |day| chrono::Utc.with_ymd_and_hms(2025, 1, day, 0, 0, 0).unwrap();
        let section = SectionId::named(section);
        let mut summary = match section.kind {
            Kind::Notes => testing::note(&["shared"]),
            _ => testing::post("shared"),
        };
        summary.location.section = Some(section);
        summary = Summary {
            title: title.into(),
            datetime: date(day),
            last_modified: Some(date(modified_day)),
            tags: Some(vec!["shared".into()]),
            ..summary
        };
        listed(summary, &[])
    }

    fn render_tag(documents: Vec<Listed>) -> String {
        let page = TagPage {
            tag: "shared".into(),
            description: Some(Text::plain("Shared subject".into())),
            documents,
        };
        render_page(|context| tag(context, &page))
    }

    #[test]
    fn tags_are_listed_by_use_and_then_by_name() {
        let tags = [("b", 1), ("c", 2), ("a", 1)].map(|(tag, count)| TagCount {
            tag: tag.into(),
            count,
        });
        let tags = TagsPage {
            section: tags_section(),
            tags: tags.into(),
        };
        let html = render_page(|context| index(context, &tags));
        let at = |tag: &str| html.find(&format!("href=\"/tags/{tag}/\"")).unwrap();
        assert!(at("c") < at("a") && at("a") < at("b"));
    }

    #[test]
    fn tag_page_separates_document_types_with_identical_ids() {
        let html = render_tag(vec![
            document("notes", "The note", 1, 4),
            document("blog", "The post", 2, 2),
            document("updates", "The update", 3, 3),
        ]);
        let html = html.split_whitespace().collect::<Vec<_>>().join(" ");
        let posts = html.find("<h2 id=\"posts\">").unwrap();
        let updates = html.find("<h2 id=\"updates\">").unwrap();
        let notes = html.find("<h2 id=\"notes\">").unwrap();
        assert!(posts < updates && updates < notes);
        assert!(html[posts..updates].contains("href=\"/blog/shared/\""));
        assert!(html[updates..notes].contains("href=\"/updates/shared/\""));
        assert!(html[notes..].contains("href=\"/notes/shared/\""));
        assert!(html[notes..].contains("2025-01-04T00:00:00+00:00"));
    }

    #[test]
    fn a_tag_can_have_no_description_and_no_documents() {
        let page = TagPage {
            tag: "new".into(),
            description: None,
            documents: vec![],
        };
        let html = render_page(|context| tag(context, &page));
        assert!(html.contains("nothing has this tag"));
    }

    #[test]
    fn note_only_tag_omits_empty_groups() {
        let html = render_tag(vec![document("notes", "The note", 1, 4)]);
        assert!(html.contains("<h2 id=\"notes\">"));
        assert!(!html.contains("<h2 id=\"posts\">"));
        assert!(!html.contains("<h2 id=\"updates\">"));
    }

    #[test]
    fn tag_groups_sort_posts_by_publication_and_notes_by_modification() {
        let documents = [
            document("blog", "Old post", 1, 5),
            document("notes", "Old note", 3, 3),
            document("notes", "New note", 1, 4),
            document("blog", "New post", 2, 2),
        ];
        let html = render(|bump| tag_groups(bump, &documents));
        assert!(html.find("New post").unwrap() < html.find("Old post").unwrap());
        assert!(html.find("New note").unwrap() < html.find("Old note").unwrap());
    }
}
