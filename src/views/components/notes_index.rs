use std::sync::Arc;

use paxhtml::{Element, html};

use crate::{
    components::{A, AProps, Heading, HeadingProps},
    views::{
        ViewContext,
        components::{StatusYear, project_status},
        data::Summary,
        listings::{gap, inline_markdown},
    },
};

/// Compact child-page titles and excerpts, or nothing when there are no child pages.
pub fn notes_index<'a>(context: ViewContext<'a>, entries: &[Arc<Summary>]) -> Element<'a> {
    if entries.is_empty() {
        return Element::Empty;
    }
    let bump = context.bump;
    html! { in bump;
        <nav class="notes-index embed" ariaLabel="Notes in this folder">
            <ul class="stack" style={gap("4")}>
                #{entries.iter().map(|document| {
                    let title = inline_markdown(context, &document.title_markdown, &document.source_path);
                    html! { in bump;
                        <li class="notes-index-entry">
                            <Heading level={3} id={crate::util::slugify(&document.title)} contains_link={true}>
                                <A href={document.url_path()}>{title}</A>
                                {document.status.as_ref().map(|status| html! { in bump;
                                    <span class="notes-index-status">{project_status(bump, status, StatusYear::Leading)}</span>
                                })}
                            </Heading>
                            {document.excerpt.as_deref().map(|excerpt| html! { in bump; <p>{excerpt}</p> })}
                        </li>
                    }
                })}
            </ul>
        </nav>
    }
}
