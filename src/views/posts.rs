//! A section of posts: the list of them, and their pages.

use chrono::Datelike as _;
use paxhtml::{Document, Element, html};

use super::{
    ViewContext,
    data::{DocumentPage, Listed, PostsPage},
    document::{self, CONTENTS, Rendered},
    frame::{PageInfo, narrow, page},
    listings::{index_row, section_head, summary_list},
};
use crate::components::{Heading, HeadingProps};

pub fn index<'a>(context: ViewContext<'a>, page: &PostsPage) -> Document<'a> {
    let PostsPage { section, posts } = page;
    let content = html! { in context.bump;
        <>
            {section_head(context.bump, *section)}
            {year_groups(context, posts)}
        </>
    };
    narrow(context, PageInfo::of_section(*section), content)
}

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

/// `posts` have to be in order of date, since only neighbours are grouped.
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
