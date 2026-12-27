//! The page of a section that is one document.

use paxhtml::{Element, html};

use super::{
    ViewContext,
    document::DocumentPage,
    frame::{PageInfo, narrow},
    listings::page_head,
};

pub fn page<'a>(context: ViewContext<'a>, document: &DocumentPage) -> Element<'a> {
    let bump = context.bump;
    let title = document.title.line(bump);
    let section = document.summary.location.section;
    let section = section.expect("the document is the page of a section");
    let lede = section.lede.map(|lede| html! { in bump; {lede} });
    let content = html! { in bump;
        <>
            {page_head(bump, html! { in bump; <span>{title}</span> }, lede)}
            <article class="prose">{document.text.blocks(bump)}</article>
        </>
    };
    narrow(context, PageInfo::of_section(section), content)
}
