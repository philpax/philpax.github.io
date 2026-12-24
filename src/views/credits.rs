use paxhtml::{Document, html};
use paxsite_content::CONFIG;

use super::{
    ViewContext,
    data::DocumentPage,
    listings::{inline_markdown, page_head},
    page::{PageInfo, narrow},
};
use crate::{
    markdown::{self, Mode, Origin},
    route::Route,
    section::Section,
};

pub fn index<'a>(context: ViewContext<'a>, credits: &DocumentPage) -> Document<'a> {
    let bump = context.bump;
    let summary = &credits.summary;
    let title = inline_markdown(context, &summary.title_markdown, &summary.source_path);
    let lede = Section::Credits
        .lede()
        .map(|lede| html! { in bump; {lede} });
    let text = markdown::render(
        bump,
        context.markdown,
        &credits.body.root,
        Origin::own_page(&summary.source_path),
        Mode::Blocks,
    );
    let info = PageInfo::new(Route::Section(Section::Credits), None, CONFIG.description);
    let content = html! { in bump;
        <>
            {page_head(bump, html! { in bump; <span>{title}</span> }, lede)}
            <article class="prose">{text}</article>
        </>
    };
    narrow(context, info, content)
}
