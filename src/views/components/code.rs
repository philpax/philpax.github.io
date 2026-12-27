use paxhtml::{Element, bumpalo::Bump, html};

/// `code` is already highlighted.
pub fn code_block<'a>(bump: &'a Bump, language: &str, code: Element<'a>) -> Element<'a> {
    html! { in bump;
        <pre>
            <span class="code-language">{language}</span>
            <code>{code}</code>
        </pre>
    }
}
