use paxhtml::{Element, bumpalo::Bump, html};
use paxsite_content::slugify;

use super::{A, AProps, Heading, HeadingProps, gap, status_class};
use crate::views::listings::Listed;

pub fn notes_index<'a>(bump: &'a Bump, entries: &[Listed]) -> Element<'a> {
    if entries.is_empty() {
        return Element::Empty;
    }
    html! { in bump;
        <nav class="notes-index embed" ariaLabel="Notes in this folder">
            <ul class="stack" style={gap("4")}>
                #{entries.iter().map(|Listed { summary: document, title, short, .. }| {
                    html! { in bump;
                        <li class="notes-index-entry">
                            <Heading level={3} id={slugify(&document.title)} contains_link={true}>
                                <A href={document.url_path()}>{title.line(bump)}</A>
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
                            {short.as_ref().map(|short| html! { in bump; <p>{short.line(bump)}</p> })}
                        </li>
                    }
                })}
            </ul>
        </nav>
    }
}
