use paxhtml::{Element, bumpalo::Bump, html};

/// A footnote's marker with the note beside it. The note opens via `:target`
/// without script, and floats into the margin where there's room.
///
/// `number` is its place in the order of first reference.
pub fn footnote<'a>(
    bump: &'a Bump,
    identifier: &str,
    number: usize,
    note: Element<'a>,
) -> Element<'a> {
    let id = format!("fn-{identifier}");
    let number = number.to_string();
    html! { in bump;
        <span class="fn">
            <a class="fn-mark" href={format!("#{id}")} role="doc-noteref" ariaLabel={format!("Note {number}")}>
                {&number}
            </a>
            <span class="fn-note" id={id} role="doc-footnote">
                <span class="fn-num" ariaHidden="true">{&number}</span>
                {note}
            </span>
        </span>
    }
}
