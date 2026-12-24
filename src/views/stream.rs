//! The blog and the updates: the list of each, and the pages of their posts.

use paxhtml::{Document, html};
use paxsite_content::{CONFIG, Stream};

use super::{
    ViewContext,
    data::{DocumentPage, StreamPage},
    document,
    listings::{section_head, year_groups},
    page::{PageInfo, narrow, page},
};
use crate::{route::Route, section::Section};

pub fn index<'a>(context: ViewContext<'a>, page: &StreamPage) -> Document<'a> {
    let StreamPage { stream, posts } = page;
    let (title, description) = match stream {
        Stream::Blog => (None, CONFIG.description.to_string()),
        Stream::Updates => (
            Some("Updates".to_string()),
            format!("All updates from {}", CONFIG.name),
        ),
    };
    let section = Section::Stream(*stream);
    let info = PageInfo::new(Route::Section(section), title, description);
    let content = html! { in context.bump;
        <>
            {section_head(context.bump, section)}
            {year_groups(context, posts)}
        </>
    };
    narrow(context, info, content)
}

pub fn post<'a>(context: ViewContext<'a>, post: &DocumentPage) -> Document<'a> {
    page(context, PageInfo::of(post), document::page(context, post))
}
