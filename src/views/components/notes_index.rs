use std::sync::Arc;

use paxhtml::{Element, html};

use crate::{
    components::{A, AProps, Heading, HeadingProps},
    views::{
        ViewContext,
        components::status_class,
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
                                    <span class="notes-index-status">
                                        <span class={status_class(status)}>
                                            {status.year.map(|year| html! { in bump;
                                                <>
                                                    <span class="status-year">{year.to_string()}</span>
                                                    <span class="status-separator" ariaHidden="true">" | "</span>
                                                </>
                                            })}
                                            {status.kind.label()}
                                        </span>
                                    </span>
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
