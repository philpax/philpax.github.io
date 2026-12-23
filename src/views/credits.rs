use super::{data::DocumentPage, *};

use crate::{
    markdown::MarkdownConverter,
    views::listings::{inline_markdown, page_head},
};

/// Under the page's title, here and in its preview.
pub const LEDE: &str = "who’s to blame for this, then?";

pub fn index<'a>(context: ViewContext<'a>, credits: &DocumentPage) -> paxhtml::Document<'a> {
    let bump = context.bump;
    let summary = &credits.summary;

    layout(
        context,
        SocialMeta {
            description: Some(context.website_description.to_string()),
            url: Some(Route::Credits.abs_url(context.website_base_url)),
            type_: Some("website".to_string()),
            ..Default::default()
        }
        .with_preview(
            context.website_base_url,
            &crate::og_image::page_image_path("credits"),
        ),
        CurrentPage::Credits,
        html! { in bump;
            <div class="frame-narrow page-column">
                {page_head(
                    bump,
                    html! { in bump; <span>{inline_markdown(context, &summary.title_markdown, &summary.source_path)}</span> },
                    Some(html! { in bump; {LEDE} }),
                )}
                <article class="prose">
                    {MarkdownConverter::new(context, &summary.source_path).convert_blocks(&credits.body.root)}
                </article>
            </div>
        },
    )
}
