//! The page of a section that is one document.

use paxhtml::{Document, html};

use super::{
    ViewContext,
    data::DocumentPage,
    frame::{PageInfo, narrow},
    listings::page_head,
};

pub fn page<'a>(context: ViewContext<'a>, document: &DocumentPage) -> Document<'a> {
    let bump = context.bump;
    let summary = &document.summary;
    let title = context.line(&summary.title_markdown, &summary.source_path);
    let section = summary.location.section;
    let section = section.expect("the document is the page of a section");
    let lede = section.lede.map(|lede| html! { in bump; {lede} });
    let text = context.document(&document.body.root, &summary.source_path);
    let content = html! { in bump;
        <>
            {page_head(bump, html! { in bump; <span>{title}</span> }, lede)}
            <article class="prose">{text}</article>
        </>
    };
    narrow(context, PageInfo::of_section(section), content)
}
