use paxhtml::{Document, html};
use paxsite_content::CONFIG;

use super::{
    ViewContext,
    page::{PageInfo, narrow},
};
use crate::{
    components::{A, AProps, Heading, HeadingProps},
    route::Route,
};

pub const TITLE: &str = "The right man in the wrong place…";
/// Under the title, finishing its sentence; here and in the page's preview.
pub const LEDE: &str =
    "can make all the difference in the world. But not this world. Alas, there’s nothing here.";

/// The page that GitHub Pages serves for unknown paths: a page head and a link home.
pub fn index<'a>(context: ViewContext<'a>, (): &()) -> Document<'a> {
    let bump = context.bump;
    let info = PageInfo::new(Route::NotFound, Some(TITLE.to_string()), CONFIG.description);
    let content = html! { in bump;
        <>
            <header class="page-head run-on">
                <Heading level={1} id={"page-title".to_string()}>{TITLE}</Heading>
                <p>{LEDE}</p>
            </header>
            <article class="prose">
                <p><A href={Route::Front.url()}>"Back to the front page"</A></p>
            </article>
        </>
    };
    narrow(context, info, content)
}
