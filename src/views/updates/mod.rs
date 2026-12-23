use super::{
    data::{DocumentPage, Listed},
    *,
};
use crate::views::{
    document,
    listings::{page_head, year_groups},
};

/// Under the page's title, here and in its preview.
pub const LEDE: &str = "what I've been up to";

pub fn index<'a>(context: ViewContext<'a>, documents: &[Listed]) -> paxhtml::Document<'a> {
    let bump = context.bump;
    layout(
        context,
        SocialMeta {
            title: Some("Updates".to_string()),
            description: Some(format!("All updates from {}", context.website_name)),
            url: Some(Route::Updates.abs_url(context.website_base_url)),
            type_: Some("website".to_string()),
            ..Default::default()
        }
        .with_preview(
            context.website_base_url,
            &crate::og_image::page_image_path("updates"),
        ),
        CurrentPage::Updates,
        html! { in bump;
            <div class="frame-narrow page-column">
                {page_head(bump, html! { in bump; {CurrentPage::Updates.name()} }, Some(html! { in bump; {LEDE} }))}
                {year_groups(context, documents)}
            </div>
        },
    )
}

pub fn post<'a>(context: ViewContext<'a>, document: &DocumentPage) -> paxhtml::Document<'a> {
    layout(
        context,
        SocialMeta::of_post(context, document),
        CurrentPage::Updates,
        document::page(context, document),
    )
}
