//! The blog and the updates: the list of each, and the pages of their posts.

use chrono::Datelike as _;
use paxhtml::{Document, Element, html};
use paxsite_content::{CONFIG, Stream};

use super::{
    ViewContext,
    data::{DocumentPage, Listed, StreamPage},
    document::{self, CONTENTS, Rendered},
    listings::{index_row, section_head, summary_list},
    page::{PageInfo, narrow, page},
};
use crate::{
    components::{Heading, HeadingProps},
    route::Route,
    section::Section,
};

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

/// A post beside its contents.
pub fn post<'a>(context: ViewContext<'a>, post: &DocumentPage) -> Document<'a> {
    let bump = context.bump;
    let Rendered { article, contents } = document::render(context, post);
    let aside = contents.map(|contents| {
        html! { in bump;
            <aside>
                <Heading level={2} id={"contents".to_string()} class={"aside-heading".to_string()}>{CONTENTS}</Heading>
                {contents}
            </aside>
        }
    });
    let content = html! { in bump;
        <div class="frame page-grid document-layout">
            {article}
            {aside}
        </div>
    };
    page(context, PageInfo::of(post), content)
}

// --- Private implementation details ---

/// The posts in a row for each year, newest first, or a line saying there are none.
fn year_groups<'a>(context: ViewContext<'a>, posts: &[Listed]) -> Element<'a> {
    let bump = context.bump;
    let year = |post: &Listed| post.summary.datetime.year();
    html! { in bump;
        <>
        {posts.is_empty().then(|| html! { in bump;
            <p class="empty-message">"nothing here yet"</p>
        })}
        <div class="index-groups">
            #{posts.chunk_by(|a, b| year(a) == year(b)).map(|group| {
                let year = year(&group[0]).to_string();
                index_row(
                    bump,
                    &year,
                    html! { in bump; {year.as_str()} },
                    None,
                    summary_list(context, group, "8"),
                )
            })}
        </div>
        </>
    }
}
